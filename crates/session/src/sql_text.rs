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
    if schema.is_empty() {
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
