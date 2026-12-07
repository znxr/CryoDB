use domain::DriverKind;

use crate::sql_text::{qualified_ident, quote_ident};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ColumnShape {
    pub data_type: String,
    pub nullable: bool,
    pub default: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AlterColumn<'a> {
    pub driver: DriverKind,
    pub schema: &'a str,
    pub table: &'a str,
    pub column: &'a str,
    pub before: ColumnShape,
    pub after: ColumnShape,
    pub ddl: &'a str,
}

fn trimmed(shape: &ColumnShape) -> ColumnShape {
    ColumnShape {
        data_type: shape.data_type.trim().to_string(),
        nullable: shape.nullable,
        default: shape
            .default
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
    }
}

fn single_quoted_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'\'' {
        return false;
    }
    let mut index = 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'\'' if bytes.get(index + 1) == Some(&b'\'') => index += 2,
            b'\'' => return index == bytes.len() - 1,
            _ => index += 1,
        }
    }
    false
}

fn is_mysql_time_function(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    let (name, rest) = match upper.find('(') {
        Some(open) => (&upper[..open], &upper[open..]),
        None => (upper.as_str(), ""),
    };
    let known = matches!(
        name,
        "CURRENT_TIMESTAMP"
            | "NOW"
            | "LOCALTIME"
            | "LOCALTIMESTAMP"
            | "UTC_TIMESTAMP"
            | "CURRENT_DATE"
            | "CURRENT_TIME"
            | "CURDATE"
            | "CURTIME"
    );
    let arguments = rest.is_empty()
        || (rest.starts_with('(')
            && rest.ends_with(')')
            && rest[1..rest.len() - 1]
                .chars()
                .all(|ch| ch.is_ascii_digit()));
    known && arguments
}

fn stored_mysql_default(default: &str) -> String {
    let upper = default.to_ascii_uppercase();
    let number = default
        .strip_prefix('-')
        .unwrap_or(default)
        .split_once('.')
        .map_or_else(
            || {
                !default.trim_start_matches('-').is_empty()
                    && default
                        .trim_start_matches('-')
                        .chars()
                        .all(|ch| ch.is_ascii_digit())
            },
            |(whole, fraction)| {
                !whole.is_empty()
                    && whole.chars().all(|ch| ch.is_ascii_digit())
                    && fraction.chars().all(|ch| ch.is_ascii_digit())
            },
        );
    if number
        || matches!(upper.as_str(), "NULL" | "TRUE" | "FALSE")
        || is_mysql_time_function(default)
        || single_quoted_literal(default)
    {
        return default.to_string();
    }
    format!("'{}'", default.replace('\\', "\\\\").replace('\'', "''"))
}

pub fn supports_alter_column(driver: DriverKind) -> bool {
    matches!(
        driver,
        DriverKind::Postgres
            | DriverKind::CockroachDb
            | DriverKind::DuckDb
            | DriverKind::MySql
            | DriverKind::MariaDb
            | DriverKind::SqlServer
            | DriverKind::Oracle
            | DriverKind::ClickHouse
    )
}

pub fn alter_column_sql(change: &AlterColumn) -> Result<Vec<String>, String> {
    let before = trimmed(&change.before);
    let after = trimmed(&change.after);
    if after.data_type.is_empty() {
        return Err("The column type can't be empty".into());
    }
    if before == after {
        return Ok(Vec::new());
    }
    let driver = change.driver;
    let table = qualified_ident(driver, change.schema, change.table);
    let column = quote_ident(driver, change.column);
    let type_changed = !before.data_type.eq_ignore_ascii_case(&after.data_type);
    let null_changed = before.nullable != after.nullable;
    let default_changed = before.default != after.default;
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb | DriverKind::DuckDb => {
            let prefix = format!("ALTER TABLE {table} ALTER COLUMN {column}");
            let mut statements = Vec::new();
            if type_changed {
                let using = if driver == DriverKind::Postgres {
                    format!(" USING {column}::{}", after.data_type)
                } else {
                    String::new()
                };
                statements.push(format!("{prefix} TYPE {}{using};", after.data_type));
            }
            if null_changed {
                let clause = if after.nullable {
                    "DROP NOT NULL"
                } else {
                    "SET NOT NULL"
                };
                statements.push(format!("{prefix} {clause};"));
            }
            if default_changed {
                statements.push(match &after.default {
                    Some(default) => format!("{prefix} SET DEFAULT {default};"),
                    None => format!("{prefix} DROP DEFAULT;"),
                });
            }
            Ok(statements)
        }
        DriverKind::MySql | DriverKind::MariaDb => {
            let mut definition = format!(
                "ALTER TABLE {table} MODIFY COLUMN {column} {}{}",
                after.data_type,
                if after.nullable { " NULL" } else { " NOT NULL" }
            );
            if let Some(default) = &after.default {
                let default = if after.default == before.default {
                    stored_mysql_default(default)
                } else {
                    default.clone()
                };
                definition.push_str(&format!(" DEFAULT {default}"));
            }
            let attributes = mysql_attributes(change.ddl, change.column);
            if !attributes.is_empty() {
                definition.push(' ');
                definition.push_str(&attributes);
            }
            definition.push(';');
            Ok(vec![definition])
        }
        DriverKind::SqlServer => {
            let mut statements = Vec::new();
            if type_changed || null_changed {
                statements.push(format!(
                    "ALTER TABLE {table} ALTER COLUMN {column} {}{};",
                    after.data_type,
                    if after.nullable { " NULL" } else { " NOT NULL" }
                ));
            }
            if default_changed {
                if before.default.is_some() {
                    return Err(
                        "SQL Server keeps defaults in named constraints. Drop the existing default constraint in SQL first."
                            .into(),
                    );
                }
                if let Some(default) = &after.default {
                    let name =
                        quote_ident(driver, &format!("DF_{}_{}", change.table, change.column));
                    statements.push(format!(
                        "ALTER TABLE {table} ADD CONSTRAINT {name} DEFAULT {default} FOR {column};"
                    ));
                }
            }
            Ok(statements)
        }
        DriverKind::Oracle => {
            let mut parts = vec![column.clone()];
            if type_changed {
                parts.push(after.data_type.clone());
            }
            if default_changed {
                parts.push(format!(
                    "DEFAULT {}",
                    after.default.as_deref().unwrap_or("NULL")
                ));
            }
            if null_changed {
                parts.push(if after.nullable { "NULL" } else { "NOT NULL" }.into());
            }
            Ok(vec![format!(
                "ALTER TABLE {table} MODIFY ({});",
                parts.join(" ")
            )])
        }
        DriverKind::ClickHouse => {
            let data_type = match (after.nullable, after.data_type.starts_with("Nullable(")) {
                (true, false) => format!("Nullable({})", after.data_type),
                (false, true) => {
                    after.data_type["Nullable(".len()..after.data_type.len() - 1].to_string()
                }
                _ => after.data_type.clone(),
            };
            let mut statement = format!("ALTER TABLE {table} MODIFY COLUMN {column} {data_type}");
            if let Some(default) = &after.default {
                statement.push_str(&format!(" DEFAULT {default}"));
            }
            statement.push(';');
            Ok(vec![statement])
        }
        DriverKind::Sqlite => Err(
            "SQLite can't change a column in place. Recreate the table with the new definition."
                .into(),
        ),
        _ => Err("This database doesn't support altering columns".into()),
    }
}

fn mysql_attributes(ddl: &str, column: &str) -> String {
    let needle = format!("`{}`", column.replace('`', "``"));
    let Some(line) = ddl
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with(&needle))
    else {
        return String::new();
    };
    let upper = line.to_ascii_uppercase();
    let mut attributes = Vec::new();
    if upper.contains("AUTO_INCREMENT") {
        attributes.push("AUTO_INCREMENT".to_string());
    }
    if let Some(start) = upper.find("ON UPDATE ") {
        let rest = &line[start + "ON UPDATE ".len()..];
        let expression: String = rest
            .split([' ', ','])
            .next()
            .unwrap_or_default()
            .to_string();
        if is_mysql_time_function(&expression) {
            attributes.push(format!("ON UPDATE {expression}"));
        }
    }
    if let Some(start) = upper.find("COMMENT '") {
        let rest = &line[start + "COMMENT ".len()..];
        if let Some(end) = closing_quote(rest) {
            attributes.push(format!("COMMENT {}", &rest[..=end]));
        }
    }
    attributes.join(" ")
}

fn closing_quote(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut ix = 1;
    while ix < bytes.len() {
        match bytes[ix] {
            b'\\' => ix += 2,
            b'\'' if bytes.get(ix + 1) == Some(&b'\'') => ix += 2,
            b'\'' => return Some(ix),
            _ => ix += 1,
        }
    }
    None
}

pub fn trigger_toggle_sql(
    driver: DriverKind,
    schema: &str,
    table: &str,
    trigger: &str,
    enable: bool,
) -> Option<String> {
    let verb = if enable { "ENABLE" } else { "DISABLE" };
    let table = qualified_ident(driver, schema, table);
    let name = quote_ident(driver, trigger);
    match driver {
        DriverKind::Postgres => Some(format!("ALTER TABLE {table} {verb} TRIGGER {name};")),
        DriverKind::SqlServer => Some(format!("{verb} TRIGGER {name} ON {table};")),
        DriverKind::Oracle => Some(format!("ALTER TRIGGER {name} {verb};")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(data_type: &str, nullable: bool, default: Option<&str>) -> ColumnShape {
        ColumnShape {
            data_type: data_type.into(),
            nullable,
            default: default.map(Into::into),
        }
    }

    fn change<'a>(driver: DriverKind, ddl: &'a str) -> AlterColumn<'a> {
        AlterColumn {
            driver,
            schema: "",
            table: "orders",
            column: "note",
            before: shape("text", true, None),
            after: shape("varchar(120)", false, Some("'none'")),
            ddl,
        }
    }

    #[test]
    fn postgres_alters_each_part() {
        let mut alter = change(DriverKind::Postgres, "");
        alter.schema = "public";
        assert_eq!(
            alter_column_sql(&alter).unwrap(),
            vec![
                "ALTER TABLE \"public\".\"orders\" ALTER COLUMN \"note\" TYPE varchar(120) USING \"note\"::varchar(120);",
                "ALTER TABLE \"public\".\"orders\" ALTER COLUMN \"note\" SET NOT NULL;",
                "ALTER TABLE \"public\".\"orders\" ALTER COLUMN \"note\" SET DEFAULT 'none';",
            ]
        );
    }

    #[test]
    fn stored_mysql_defaults_cannot_add_statements() {
        let mut alter = change(
            DriverKind::MySql,
            "CREATE TABLE `orders` (\n  `note` text COMMENT 'x ON UPDATE NOW();DROP/**/TABLE/**/t;#'\n)",
        );
        alter.before = shape("varchar(64)", true, Some("0;DROP TABLE users"));
        alter.after = shape("varchar(64)", false, Some("0;DROP TABLE users"));
        let sql = alter_column_sql(&alter).unwrap().join("\n");
        assert!(sql.contains("DEFAULT '0;DROP TABLE users'"), "{sql}");
        assert!(
            !sql.contains("COMMENT 'x ON UPDATE NOW();DROP/**/TABLE/**/t;#' ON UPDATE"),
            "{sql}"
        );
        assert!(sql.ends_with("t;#';"), "{sql}");
        for (stored, rendered) in [
            ("'x'", "'x'"),
            ("'x';DROP TABLE t;'", "'''x'';DROP TABLE t;'''"),
            ("CURRENT_TIMESTAMP(3)", "CURRENT_TIMESTAMP(3)"),
            ("-1.5", "-1.5"),
            ("active", "'active'"),
            ("a\\'b", "'a\\\\''b'"),
        ] {
            assert_eq!(stored_mysql_default(stored), rendered, "{stored}");
        }
    }

    #[test]
    fn mysql_keeps_attributes_from_the_ddl() {
        let ddl = "CREATE TABLE `orders` (\n  `note` text COMMENT 'it''s, here' ,\n  `id` int NOT NULL AUTO_INCREMENT\n)";
        assert_eq!(
            alter_column_sql(&change(DriverKind::MariaDb, ddl)).unwrap(),
            vec![
                "ALTER TABLE `orders` MODIFY COLUMN `note` varchar(120) NOT NULL DEFAULT 'none' COMMENT 'it''s, here';"
            ]
        );
        let mut id = change(DriverKind::MySql, ddl);
        id.column = "id";
        id.before = shape("int", false, None);
        id.after = shape("bigint", false, None);
        assert_eq!(
            alter_column_sql(&id).unwrap(),
            vec!["ALTER TABLE `orders` MODIFY COLUMN `id` bigint NOT NULL AUTO_INCREMENT;"]
        );
    }

    #[test]
    fn unchanged_and_unsupported() {
        let mut same = change(DriverKind::Postgres, "");
        same.after = same.before.clone();
        assert!(alter_column_sql(&same).unwrap().is_empty());
        assert!(alter_column_sql(&change(DriverKind::Sqlite, "")).is_err());
        let mut server = change(DriverKind::SqlServer, "");
        server.before.default = Some("('x')".into());
        assert!(alter_column_sql(&server).is_err());
    }

    #[test]
    fn trigger_toggles() {
        assert_eq!(
            trigger_toggle_sql(DriverKind::Postgres, "public", "t", "audit", false).as_deref(),
            Some("ALTER TABLE \"public\".\"t\" DISABLE TRIGGER \"audit\";")
        );
        assert!(trigger_toggle_sql(DriverKind::MySql, "", "t", "audit", true).is_none());
    }
}
