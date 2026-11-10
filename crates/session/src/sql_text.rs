use std::sync::Arc;

use domain::{ConnectionId, DriverKind, ObjectKind, QueryLanguage, SchemaObject};

use crate::session::Session;

pub const PREVIEW_ROWS: usize = 500;

pub fn quote_ident(driver: DriverKind, name: &str) -> String {
    match driver {
        DriverKind::MySql | DriverKind::MariaDb => format!("`{}`", name.replace('`', "``")),
        DriverKind::ClickHouse => {
            format!("`{}`", name.replace('\\', "\\\\").replace('`', "``"))
        }
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

pub fn redis_quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            ch if ch.is_ascii_control() => quoted.push_str(&format!("\\x{:02x}", ch as u32)),
            ch => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

pub fn qualified_ident(driver: DriverKind, schema: &str, table: &str) -> String {
    if schema.is_empty() || driver == DriverKind::Elasticsearch {
        quote_ident(driver, table)
    } else {
        format!(
            "{}.{}",
            quote_ident(driver, schema),
            quote_ident(driver, table)
        )
    }
}

pub fn select_rows(driver: DriverKind, schema: &str, table: &str, limit: usize) -> String {
    let quoted = qualified_ident(driver, schema, table);
    match (driver.info().language, driver) {
        (QueryLanguage::MongoQuery, _) => {
            format!("db.getCollection({table:?}).find({{}}).limit({limit})")
        }
        (QueryLanguage::RedisCommands, _) => {
            format!("SCAN 0 MATCH {} COUNT {limit}", redis_quote(table))
        }
        (_, DriverKind::SqlServer) => format!("SELECT TOP {limit} *\nFROM {quoted};"),
        (_, DriverKind::Oracle) => {
            format!("SELECT *\nFROM {quoted}\nFETCH FIRST {limit} ROWS ONLY;")
        }
        _ => format!("SELECT *\nFROM {quoted}\nLIMIT {limit};"),
    }
}

struct Found {
    container: Option<Arc<str>>,
    database: Option<Arc<str>>,
}

fn collect_matches(
    objects: &[SchemaObject],
    name: &str,
    container: Option<&Arc<str>>,
    database: Option<&Arc<str>>,
    found: &mut Vec<Found>,
) {
    for object in objects {
        match object.kind {
            ObjectKind::Database => collect_matches(
                &object.children,
                name,
                Some(&object.name),
                Some(&object.name),
                found,
            ),
            ObjectKind::Schema => {
                collect_matches(&object.children, name, Some(&object.name), database, found)
            }
            ObjectKind::Group => {
                collect_matches(&object.children, name, container, database, found)
            }
            kind if kind.is_queryable() && object.name.as_ref() == name => found.push(Found {
                container: container.cloned(),
                database: database.cloned(),
            }),
            _ => {}
        }
    }
}

pub fn relation_container(
    objects: &[SchemaObject],
    name: &str,
    preferred_database: Option<&str>,
) -> Option<Arc<str>> {
    let mut found = Vec::new();
    collect_matches(objects, name, None, None, &mut found);
    let preferred = found
        .iter()
        .position(|found| found.database.as_deref() == preferred_database)
        .unwrap_or(0);
    found.into_iter().nth(preferred)?.container
}

impl Session {
    pub fn relation_schema(&self, id: ConnectionId, name: &str) -> Option<String> {
        let connection = self.connection(id)?;
        relation_container(&connection.objects, name, connection.database.as_deref())
            .map(|container| container.to_string())
            .or_else(|| {
                matches!(connection.driver, DriverKind::MySql | DriverKind::MariaDb)
                    .then(|| connection.database.as_deref().map(str::to_string))
                    .flatten()
            })
            .filter(|schema| !schema.is_empty())
    }

    pub fn select_rows_sql(&self, id: ConnectionId, name: &str) -> String {
        let Some(connection) = self.connection(id) else {
            return select_rows(DriverKind::Postgres, "", name, PREVIEW_ROWS);
        };
        let driver = connection.driver;
        if driver.info().language != QueryLanguage::Sql {
            return select_rows(driver, "", name, PREVIEW_ROWS);
        }
        let container =
            relation_container(&connection.objects, name, connection.database.as_deref());
        match container {
            Some(container) => select_rows(driver, &container, name, PREVIEW_ROWS),
            None => {
                let (schema, table) = name.rsplit_once('.').unwrap_or(("", name));
                select_rows(driver, schema, table, PREVIEW_ROWS)
            }
        }
    }
}

fn find_column_type(objects: &[SchemaObject], column: &str) -> Option<Arc<str>> {
    objects.iter().find_map(|object| {
        if object.kind == ObjectKind::Column && object.name.eq_ignore_ascii_case(column) {
            object.detail.clone()
        } else {
            find_column_type(&object.children, column)
        }
    })
}

impl Session {
    pub fn catalog_column_type(&self, id: ConnectionId, column: &str) -> Option<Arc<str>> {
        let connection = self.connection(id)?;
        find_column_type(&connection.objects, column)
    }
}

fn outline_into(objects: &[SchemaObject], prefix: &str, out: &mut String, limit: usize) {
    for object in objects {
        if out.len() >= limit {
            return;
        }
        match object.kind {
            ObjectKind::Database | ObjectKind::Schema => {
                let prefix = if matches!(object.kind, ObjectKind::Schema) {
                    format!("{}.", object.name)
                } else {
                    String::new()
                };
                outline_into(&object.children, &prefix, out, limit);
            }
            ObjectKind::Group => outline_into(&object.children, prefix, out, limit),
            kind if kind.is_queryable() => {
                let columns: Vec<String> = object
                    .children
                    .iter()
                    .filter(|child| child.kind == ObjectKind::Column)
                    .map(|child| match &child.detail {
                        Some(detail) => format!("{} {detail}", child.name),
                        None => child.name.to_string(),
                    })
                    .collect();
                out.push_str(&format!(
                    "{prefix}{}({})\n",
                    object.name,
                    columns.join(", ")
                ));
            }
            _ => {}
        }
    }
}

impl Session {
    pub fn catalog_outline(&self, id: ConnectionId, limit: usize) -> String {
        let Some(connection) = self.connection(id) else {
            return String::new();
        };
        let mut out = String::new();
        outline_into(&connection.objects, "", &mut out, limit);
        if out.len() > limit {
            let mut cut = limit;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use domain::ObjectId;

    use super::*;

    #[test]
    fn opening_keys_and_tables_cannot_inject_commands() {
        assert_eq!(
            select_rows(DriverKind::Redis, "", "x\nFLUSHALL\n#", 500),
            "SCAN 0 MATCH \"x\\nFLUSHALL\\n#\" COUNT 500"
        );
        assert_eq!(
            select_rows(DriverKind::Redis, "", "user:*", 10),
            "SCAN 0 MATCH \"user:*\" COUNT 10"
        );
        assert_eq!(
            quote_ident(DriverKind::ClickHouse, "t\\\" `x`"),
            "`t\\\\\" ``x```"
        );
    }

    fn node(kind: ObjectKind, name: &str, children: Vec<SchemaObject>) -> SchemaObject {
        SchemaObject {
            id: ObjectId(0),
            kind,
            name: name.into(),
            detail: None,
            children,
        }
    }

    #[test]
    fn mysql_identifiers_use_backticks() {
        assert_eq!(
            select_rows(DriverKind::MariaDb, "shop", "order`s", 10),
            "SELECT *\nFROM `shop`.`order``s`\nLIMIT 10;"
        );
    }

    #[test]
    fn postgres_and_sqlite_use_double_quotes() {
        assert_eq!(
            select_rows(DriverKind::Postgres, "public", "users", 5),
            "SELECT *\nFROM \"public\".\"users\"\nLIMIT 5;"
        );
        assert_eq!(
            select_rows(DriverKind::Sqlite, "", "a\"b", 5),
            "SELECT *\nFROM \"a\"\"b\"\nLIMIT 5;"
        );
    }

    #[test]
    fn sql_server_uses_top() {
        assert_eq!(
            select_rows(DriverKind::SqlServer, "dbo", "t", 3),
            "SELECT TOP 3 *\nFROM \"dbo\".\"t\";"
        );
    }

    #[test]
    fn containers_prefer_the_selected_database() {
        let table = || node(ObjectKind::Table, "users", Vec::new());
        let tables = || node(ObjectKind::Group, "Tables", vec![table()]);
        let objects = vec![
            node(ObjectKind::Database, "archive", vec![tables()]),
            node(ObjectKind::Database, "shop", vec![tables()]),
        ];
        assert_eq!(
            relation_container(&objects, "users", Some("shop")).as_deref(),
            Some("shop")
        );
        assert_eq!(
            relation_container(&objects, "users", None).as_deref(),
            Some("archive")
        );
    }

    #[test]
    fn schemas_win_over_databases() {
        let objects = vec![node(
            ObjectKind::Database,
            "app",
            vec![node(
                ObjectKind::Schema,
                "sales",
                vec![node(
                    ObjectKind::Group,
                    "Tables",
                    vec![node(ObjectKind::Table, "orders", Vec::new())],
                )],
            )],
        )];
        assert_eq!(
            relation_container(&objects, "orders", Some("app")).as_deref(),
            Some("sales")
        );
        assert_eq!(relation_container(&objects, "missing", None), None);
    }
}

const TYPE_KEYWORDS: [&str; 34] = [
    "drop",
    "create",
    "alter",
    "insert",
    "update",
    "delete",
    "exec",
    "execute",
    "grant",
    "revoke",
    "truncate",
    "select",
    "default",
    "references",
    "check",
    "generated",
    "as",
    "merge",
    "use",
    "go",
    "begin",
    "declare",
    "call",
    "shutdown",
    "primary",
    "unique",
    "constraint",
    "collate",
    "on",
    "returning",
    "into",
    "from",
    "where",
    "comment",
];

pub fn safe_type_name(data_type: &str) -> bool {
    let text = data_type.trim();
    if text.is_empty() || text.len() > 255 {
        return false;
    }
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '(' if depth == 0 => depth = 1,
            ')' if depth == 1 => depth = 0,
            '(' | ')' => return false,
            '\'' if depth == 1 => loop {
                match chars.next() {
                    None | Some('\\') => return false,
                    Some(inner) if inner.is_control() => return false,
                    Some('\'') if chars.peek() == Some(&'\'') => {
                        chars.next();
                    }
                    Some('\'') => break,
                    Some(_) => {}
                }
            },
            ch if depth == 1 => {
                if !(ch.is_ascii_alphanumeric() || ch == ',' || ch == ' ') {
                    return false;
                }
            }
            ch => {
                if !(ch.is_ascii_alphanumeric() || " _.[]".contains(ch)) {
                    return false;
                }
            }
        }
    }
    if depth != 0 {
        return false;
    }
    let outside: String = {
        let mut out = String::new();
        let mut inside = false;
        for ch in text.chars() {
            match ch {
                '(' => inside = true,
                ')' => inside = false,
                ch if !inside => out.push(ch.to_ascii_lowercase()),
                _ => {}
            }
        }
        out
    };
    !outside
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .any(|word| TYPE_KEYWORDS.contains(&word))
}

pub fn redact_secrets(statement: &str) -> String {
    let lower = statement.to_ascii_lowercase();
    let bytes = statement.as_bytes();
    let mut out = String::with_capacity(statement.len());
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = ["password", "identified by"]
        .iter()
        .filter_map(|keyword| {
            lower[search..]
                .find(keyword)
                .map(|at| search + at + keyword.len())
        })
        .min()
    {
        let mut at = found;
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || bytes[at] == b'=') {
            at += 1;
        }
        if at < bytes.len() && (bytes[at] == b'N' || bytes[at] == b'n' || bytes[at] == b'E') {
            at += 1;
        }
        search = found;
        if at >= bytes.len() || bytes[at] != b'\'' {
            continue;
        }
        let mut end = at + 1;
        while end < bytes.len() {
            match bytes[end] {
                b'\\' => end += 2,
                b'\'' if bytes.get(end + 1) == Some(&b'\'') => end += 2,
                b'\'' => break,
                _ => end += 1,
            }
        }
        let end = (end + 1).min(bytes.len());
        if !statement.is_char_boundary(end) {
            continue;
        }
        out.push_str(&statement[copied..at]);
        out.push_str("'••••••'");
        copied = end;
        search = end;
    }
    out.push_str(&statement[copied..]);
    out
}

#[cfg(test)]
mod safety_tests {
    use super::*;

    #[test]
    fn only_plain_type_names_are_safe() {
        for good in [
            "integer",
            "character varying(30)",
            "numeric(10,2)",
            "timestamp(3) with time zone",
            "double precision",
            "int unsigned",
            "text[]",
            "enum('a','it''s')",
            "nvarchar(max)",
            "order_status",
        ] {
            assert!(safe_type_name(good), "{good}");
        }
        for bad in [
            "",
            "int); DROP TABLE users; --",
            "int) DROP TABLE dbo.users CREATE TABLE zz (a int",
            "int DROP TABLE users",
            "int DEFAULT volatile_fn()",
            "int default 5",
            "te\nxt",
            "int -- x",
            "int /* x */",
            "text $$x$$",
            "\"quoted\"",
            "enum('a\\')",
            "enum('a')) x (",
            "int((1))",
            "int REFERENCES other",
        ] {
            assert!(!safe_type_name(bad), "{bad}");
        }
    }

    #[test]
    fn passwords_are_hidden_in_logged_statements() {
        assert_eq!(
            redact_secrets("CREATE ROLE \"a\" WITH LOGIN PASSWORD 's3''cret' VALID UNTIL 'x';"),
            "CREATE ROLE \"a\" WITH LOGIN PASSWORD '••••••' VALID UNTIL 'x';"
        );
        assert_eq!(
            redact_secrets(
                "alter user bob identified by 'p\\'w' ; create user c IDENTIFIED BY 'z'"
            ),
            "alter user bob identified by '••••••' ; create user c IDENTIFIED BY '••••••'"
        );
        assert_eq!(
            redact_secrets("ALTER LOGIN x WITH PASSWORD = N'ñandú'"),
            "ALTER LOGIN x WITH PASSWORD = N'••••••'"
        );
        assert_eq!(
            redact_secrets("SELECT password FROM users WHERE password IS NULL"),
            "SELECT password FROM users WHERE password IS NULL"
        );
        assert_eq!(
            redact_secrets("SET PASSWORD 'open"),
            "SET PASSWORD '••••••'"
        );
    }
}
