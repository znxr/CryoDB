use domain::{DriverKind, ResultSet, Value};
use i18n::t;

use crate::{edits::string_literal, sql_text::quote_ident};

pub const ROLE_PARAMETERS: [&str; 4] = ["search_path", "statement_timeout", "work_mem", "role"];

pub const ROLES_QUERY: &str = "SELECT r.rolname, r.rolcanlogin, r.rolsuper, r.rolinherit, r.rolcreatedb, \
r.rolcreaterole, r.rolreplication, r.rolbypassrls, r.rolconnlimit, \
COALESCE(to_char(r.rolvaliduntil, 'YYYY-MM-DD HH24:MI:SS'), '') AS valid_until, \
COALESCE((SELECT string_agg(p.rolname, ',' ORDER BY p.rolname) FROM pg_auth_members m \
JOIN pg_roles p ON p.oid = m.roleid WHERE m.member = r.oid), '') AS member_of, \
COALESCE((SELECT string_agg(c.rolname, ',' ORDER BY c.rolname) FROM pg_auth_members m \
JOIN pg_roles c ON c.oid = m.member WHERE m.roleid = r.oid), '') AS members, \
COALESCE(array_to_string(r.rolconfig, E'\\n'), '') AS config, \
COALESCE(shobj_description(r.oid, 'pg_authid'), '') AS comment \
FROM pg_roles r WHERE r.rolname !~ '^pg_' ORDER BY r.rolname";

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Role {
    pub name: String,
    pub login: bool,
    pub superuser: bool,
    pub inherit: bool,
    pub create_db: bool,
    pub create_role: bool,
    pub replication: bool,
    pub bypass_rls: bool,
    pub connection_limit: i64,
    pub valid_until: String,
    pub member_of: Vec<String>,
    pub members: Vec<String>,
    pub parameters: Vec<(String, String)>,
    pub comment: String,
}

impl Default for Role {
    fn default() -> Self {
        Self {
            name: String::new(),
            login: true,
            superuser: false,
            inherit: true,
            create_db: false,
            create_role: false,
            replication: false,
            bypass_rls: false,
            connection_limit: -1,
            valid_until: String::new(),
            member_of: Vec::new(),
            members: Vec::new(),
            parameters: Vec::new(),
            comment: String::new(),
        }
    }
}

impl Role {
    pub fn parameter(&self, name: &str) -> &str {
        self.parameters
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value.as_str())
    }
}

pub fn role_list(text: &str) -> Vec<String> {
    let mut names: Vec<String> = text
        .split([',', '\n'])
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
}

fn text(value: Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Text(text) => text.into_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(int) => int.to_string(),
        Value::Float(float) => float.to_string(),
    }
}

fn flag(value: Value) -> bool {
    match value {
        Value::Bool(flag) => flag,
        Value::Int(int) => int != 0,
        Value::Text(text) => matches!(text.as_ref(), "t" | "true" | "1"),
        _ => false,
    }
}

pub fn parse_roles(rows: &dyn ResultSet) -> Vec<Role> {
    (0..rows.row_count())
        .map(|row| {
            let at = |column: usize| rows.value(row, column);
            let parameters = text(at(12))
                .lines()
                .filter_map(|line| line.split_once('='))
                .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
                .collect();
            Role {
                name: text(at(0)),
                login: flag(at(1)),
                superuser: flag(at(2)),
                inherit: flag(at(3)),
                create_db: flag(at(4)),
                create_role: flag(at(5)),
                replication: flag(at(6)),
                bypass_rls: flag(at(7)),
                connection_limit: match at(8) {
                    Value::Int(limit) => limit,
                    other => text(other).parse().unwrap_or(-1),
                },
                valid_until: text(at(9)),
                member_of: role_list(&text(at(10))),
                members: role_list(&text(at(11))),
                parameters,
                comment: text(at(13)),
            }
        })
        .collect()
}

fn option(on: bool, yes: &str, no: &str) -> String {
    if on { yes } else { no }.to_string()
}

fn options(role: &Role, original: Option<&Role>) -> Vec<String> {
    let base = Role::default();
    let compare = original.unwrap_or(&base);
    let fresh = original.is_none();
    let mut out = Vec::new();
    let flags = [
        (role.login, compare.login, "LOGIN", "NOLOGIN"),
        (
            role.superuser,
            compare.superuser,
            "SUPERUSER",
            "NOSUPERUSER",
        ),
        (role.inherit, compare.inherit, "INHERIT", "NOINHERIT"),
        (role.create_db, compare.create_db, "CREATEDB", "NOCREATEDB"),
        (
            role.create_role,
            compare.create_role,
            "CREATEROLE",
            "NOCREATEROLE",
        ),
        (
            role.replication,
            compare.replication,
            "REPLICATION",
            "NOREPLICATION",
        ),
        (
            role.bypass_rls,
            compare.bypass_rls,
            "BYPASSRLS",
            "NOBYPASSRLS",
        ),
    ];
    for (now, before, yes, no) in flags {
        if fresh || now != before {
            out.push(option(now, yes, no));
        }
    }
    if role.connection_limit != compare.connection_limit {
        out.push(format!("CONNECTION LIMIT {}", role.connection_limit));
    }
    let valid = role.valid_until.trim();
    if valid != compare.valid_until.trim() {
        if valid.is_empty() {
            out.push("VALID UNTIL 'infinity'".into());
        } else {
            out.push(format!(
                "VALID UNTIL {}",
                string_literal(DriverKind::Postgres, valid)
            ));
        }
    }
    out
}

pub fn role_sql(
    original: Option<&Role>,
    role: &Role,
    password: &str,
) -> Result<Vec<String>, String> {
    let name = role.name.trim();
    if name.is_empty() {
        return Err(t("The role needs a name").into());
    }
    if role.connection_limit < -1 {
        return Err(t("The connection limit is -1 (no limit) or more").into());
    }
    let driver = DriverKind::Postgres;
    let quoted = quote_ident(driver, name);
    let mut statements = Vec::new();
    let mut with = options(role, original);
    if !password.is_empty() {
        with.push(format!("PASSWORD {}", string_literal(driver, password)));
    }
    let empty = Role::default();
    match original {
        None => statements.push(format!("CREATE ROLE {quoted} WITH {};", with.join(" "))),
        Some(original) => {
            if original.name != name {
                statements.push(format!(
                    "ALTER ROLE {} RENAME TO {quoted};",
                    quote_ident(driver, &original.name)
                ));
            }
            if !with.is_empty() {
                statements.push(format!("ALTER ROLE {quoted} WITH {};", with.join(" ")));
            }
        }
    }
    let before = original.unwrap_or(&empty);
    let quote_all = |names: &[&String]| {
        names
            .iter()
            .map(|name| quote_ident(driver, name))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let removed: Vec<&String> = before
        .member_of
        .iter()
        .filter(|name| !role.member_of.contains(name))
        .collect();
    if !removed.is_empty() {
        statements.push(format!("REVOKE {} FROM {quoted};", quote_all(&removed)));
    }
    let added: Vec<&String> = role
        .member_of
        .iter()
        .filter(|name| !before.member_of.contains(name))
        .collect();
    if !added.is_empty() {
        statements.push(format!("GRANT {} TO {quoted};", quote_all(&added)));
    }
    let removed: Vec<&String> = before
        .members
        .iter()
        .filter(|name| !role.members.contains(name))
        .collect();
    if !removed.is_empty() {
        statements.push(format!("REVOKE {quoted} FROM {};", quote_all(&removed)));
    }
    let added: Vec<&String> = role
        .members
        .iter()
        .filter(|name| !before.members.contains(name))
        .collect();
    if !added.is_empty() {
        statements.push(format!("GRANT {quoted} TO {};", quote_all(&added)));
    }
    for parameter in ROLE_PARAMETERS {
        let now = role.parameter(parameter).trim();
        let was = before.parameter(parameter).trim();
        if now == was {
            continue;
        }
        if now.is_empty() {
            statements.push(format!("ALTER ROLE {quoted} RESET {parameter};"));
        } else {
            statements.push(format!(
                "ALTER ROLE {quoted} SET {parameter} = {};",
                string_literal(driver, now)
            ));
        }
    }
    let comment = role.comment.trim();
    if comment != before.comment.trim() {
        statements.push(if comment.is_empty() {
            format!("COMMENT ON ROLE {quoted} IS NULL;")
        } else {
            format!(
                "COMMENT ON ROLE {quoted} IS {};",
                string_literal(driver, comment)
            )
        });
    }
    Ok(statements)
}

pub fn drop_role_sql(name: &str) -> String {
    format!("DROP ROLE {};", quote_ident(DriverKind::Postgres, name))
}

pub fn mask_password(statement: &str, password: &str) -> String {
    if password.is_empty() {
        return statement.to_string();
    }
    statement.replace(&string_literal(DriverKind::Postgres, password), "'••••••'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_role_with_memberships() {
        let mut role = Role {
            name: "report er".into(),
            member_of: vec!["readers".into()],
            ..Role::default()
        };
        role.parameters
            .push(("statement_timeout".into(), "30s".into()));
        let sql = role_sql(None, &role, "s3'cret").unwrap();
        assert_eq!(
            sql,
            vec![
                "CREATE ROLE \"report er\" WITH LOGIN NOSUPERUSER INHERIT NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS PASSWORD 's3''cret';",
                "GRANT \"readers\" TO \"report er\";",
                "ALTER ROLE \"report er\" SET statement_timeout = '30s';",
            ]
        );
        assert!(mask_password(&sql[0], "s3'cret").ends_with("PASSWORD '••••••';"));
    }

    #[test]
    fn alter_only_what_changed() {
        let original = Role {
            name: "app".into(),
            member_of: vec!["a".into(), "b".into()],
            parameters: vec![("work_mem".into(), "64MB".into())],
            valid_until: "2030-01-01 00:00:00".into(),
            ..Role::default()
        };
        let mut role = original.clone();
        role.name = "app_v2".into();
        role.create_db = true;
        role.member_of = vec!["b".into(), "c".into()];
        role.parameters.clear();
        role.valid_until.clear();
        assert_eq!(
            role_sql(Some(&original), &role, "").unwrap(),
            vec![
                "ALTER ROLE \"app\" RENAME TO \"app_v2\";",
                "ALTER ROLE \"app_v2\" WITH CREATEDB VALID UNTIL 'infinity';",
                "REVOKE \"a\" FROM \"app_v2\";",
                "GRANT \"c\" TO \"app_v2\";",
                "ALTER ROLE \"app_v2\" RESET work_mem;",
            ]
        );
        assert!(role_sql(Some(&original), &original, "").unwrap().is_empty());
    }
}
