use std::sync::Arc;

use domain::{ColumnType, DriverKind, ObjectKind, ResultSet, SchemaObject, Value};

use crate::{
    edits::{string_literal, value_literal},
    session::Session,
    sql_text::{qualified_ident, quote_ident},
};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TransferColumn {
    pub name: String,
    pub source_type: String,
    pub ty: ColumnType,
    pub nullable: bool,
    pub primary_key: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Family {
    Postgres,
    MySql,
    Sqlite,
    SqlServer,
    Oracle,
    ClickHouse,
    Other,
}

fn family(driver: DriverKind) -> Family {
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb | DriverKind::DuckDb => Family::Postgres,
        DriverKind::MySql | DriverKind::MariaDb => Family::MySql,
        DriverKind::Sqlite => Family::Sqlite,
        DriverKind::SqlServer => Family::SqlServer,
        DriverKind::Oracle => Family::Oracle,
        DriverKind::ClickHouse => Family::ClickHouse,
        _ => Family::Other,
    }
}

fn length(source_type: &str) -> Option<String> {
    let open = source_type.find('(')?;
    let close = source_type[open..].find(')')? + open;
    let inner = source_type[open + 1..close].trim();
    (!inner.is_empty()
        && inner
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == ',' || ch == ' '))
    .then(|| inner.replace(' ', ""))
}

fn is_float(source_type: &str) -> bool {
    let lower = source_type.to_ascii_lowercase();
    ["real", "double", "float", "binary_double", "binary_float"]
        .iter()
        .any(|name| lower.contains(name))
}

fn is_date_only(source_type: &str) -> bool {
    let lower = source_type.to_ascii_lowercase();
    lower.contains("date") && !lower.contains("time")
}

pub fn target_type(source: DriverKind, target: DriverKind, column: &TransferColumn) -> String {
    let (from, to) = (family(source), family(target));
    if from == to && from != Family::Other && !column.source_type.trim().is_empty() {
        return column.source_type.clone();
    }
    let size = length(&column.source_type);
    let key = column.primary_key;
    let text = |size: Option<String>| -> String {
        match (to, size) {
            (Family::MySql, Some(n)) => format!("VARCHAR({n})"),
            (Family::MySql, None) if key => "VARCHAR(255)".into(),
            (Family::MySql, None) => "TEXT".into(),
            (Family::SqlServer, Some(n)) => format!("NVARCHAR({n})"),
            (Family::SqlServer, None) if key => "NVARCHAR(450)".into(),
            (Family::SqlServer, None) => "NVARCHAR(MAX)".into(),
            (Family::Oracle, Some(n)) => format!("VARCHAR2({n})"),
            (Family::Oracle, None) if key => "VARCHAR2(4000)".into(),
            (Family::Oracle, None) => "CLOB".into(),
            (Family::ClickHouse, _) => "String".into(),
            (Family::Postgres, Some(n)) => format!("varchar({n})"),
            _ => "TEXT".into(),
        }
    };
    let pick = |pg: &str, my: &str, lite: &str, ms: &str, ora: &str, ch: &str| -> String {
        match to {
            Family::Postgres | Family::Other => pg,
            Family::MySql => my,
            Family::Sqlite => lite,
            Family::SqlServer => ms,
            Family::Oracle => ora,
            Family::ClickHouse => ch,
        }
        .to_string()
    };
    match column.ty {
        ColumnType::Integer => pick("integer", "INT", "INTEGER", "INT", "NUMBER(10)", "Int32"),
        ColumnType::BigInt => pick(
            "bigint",
            "BIGINT",
            "INTEGER",
            "BIGINT",
            "NUMBER(19)",
            "Int64",
        ),
        ColumnType::Decimal if is_float(&column.source_type) => pick(
            "double precision",
            "DOUBLE",
            "REAL",
            "FLOAT",
            "BINARY_DOUBLE",
            "Float64",
        ),
        ColumnType::Decimal => match size {
            Some(size) => pick(
                &format!("numeric({size})"),
                &format!("DECIMAL({size})"),
                "NUMERIC",
                &format!("DECIMAL({size})"),
                &format!("NUMBER({size})"),
                &format!("Decimal({size})"),
            ),
            None => pick(
                "numeric",
                "DECIMAL(38,10)",
                "NUMERIC",
                "DECIMAL(38,10)",
                "NUMBER",
                "Decimal(38,10)",
            ),
        },
        ColumnType::Uuid => pick(
            "uuid",
            "CHAR(36)",
            "TEXT",
            "UNIQUEIDENTIFIER",
            "VARCHAR2(36)",
            "UUID",
        ),
        ColumnType::Boolean => pick(
            "boolean",
            "TINYINT(1)",
            "INTEGER",
            "BIT",
            "NUMBER(1)",
            "Bool",
        ),
        ColumnType::Timestamp if is_date_only(&column.source_type) => {
            pick("date", "DATE", "TEXT", "DATE", "DATE", "Date")
        }
        ColumnType::Timestamp => pick(
            "timestamp",
            "DATETIME(6)",
            "TEXT",
            "DATETIME2",
            "TIMESTAMP",
            "DateTime64(6)",
        ),
        ColumnType::Json => pick("jsonb", "JSON", "TEXT", "NVARCHAR(MAX)", "CLOB", "String"),
        ColumnType::Text | ColumnType::Enum => text(size),
    }
}

pub fn create_table_sql(
    source: DriverKind,
    target: DriverKind,
    schema: &str,
    table: &str,
    columns: &[TransferColumn],
) -> String {
    let name = qualified_ident(target, schema, table);
    let mut lines: Vec<String> = columns
        .iter()
        .map(|column| {
            let ty = target_type(source, target, column);
            let ty =
                if family(target) == Family::ClickHouse && column.nullable && !column.primary_key {
                    format!("Nullable({ty})")
                } else {
                    ty
                };
            let null = match family(target) {
                Family::ClickHouse => "",
                _ if column.nullable && !column.primary_key => "",
                _ => " NOT NULL",
            };
            format!("    {} {ty}{null}", quote_ident(target, &column.name))
        })
        .collect();
    let keys: Vec<String> = columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| quote_ident(target, &column.name))
        .collect();
    if family(target) == Family::ClickHouse {
        let order = if keys.is_empty() {
            "tuple()".to_string()
        } else {
            format!("({})", keys.join(", "))
        };
        return format!(
            "CREATE TABLE {name} (\n{}\n) ENGINE = MergeTree ORDER BY {order};",
            lines.join(",\n")
        );
    }
    if !keys.is_empty() {
        lines.push(format!("    PRIMARY KEY ({})", keys.join(", ")));
    }
    format!("CREATE TABLE {name} (\n{}\n);", lines.join(",\n"))
}

fn literal(driver: DriverKind, value: &Value) -> String {
    match (family(driver), value) {
        (Family::Oracle | Family::Sqlite, Value::Bool(flag)) => u8::from(*flag).to_string(),
        (Family::MySql, Value::Bool(flag)) => u8::from(*flag).to_string(),
        (_, Value::Text(text)) => string_literal(driver, text),
        _ => value_literal(driver, value),
    }
}

pub fn insert_statements(
    target: DriverKind,
    schema: &str,
    table: &str,
    rows: &dyn ResultSet,
    batch: usize,
) -> Vec<String> {
    let name = qualified_ident(target, schema, table);
    let columns = rows
        .columns()
        .iter()
        .map(|column| quote_ident(target, &column.name))
        .collect::<Vec<_>>()
        .join(", ");
    let width = rows.columns().len();
    let tuple = |row: usize| {
        let values = (0..width)
            .map(|column| literal(target, &rows.value(row, column)))
            .collect::<Vec<_>>()
            .join(", ");
        format!("({values})")
    };
    let batch = match family(target) {
        Family::SqlServer => batch.clamp(1, 1000),
        Family::Oracle => 1,
        _ => batch.max(1),
    };
    let mut statements = Vec::new();
    let mut row = 0;
    while row < rows.row_count() {
        let end = (row + batch).min(rows.row_count());
        let values = (row..end).map(tuple).collect::<Vec<_>>().join(",\n");
        statements.push(format!("INSERT INTO {name} ({columns}) VALUES\n{values};"));
        row = end;
    }
    statements
}

pub fn empty_table_sql(target: DriverKind, schema: &str, table: &str) -> String {
    let name = qualified_ident(target, schema, table);
    match family(target) {
        Family::Sqlite => format!("DELETE FROM {name};"),
        _ => format!("TRUNCATE TABLE {name};"),
    }
}

fn collect_tables(
    objects: &[SchemaObject],
    container: Option<&Arc<str>>,
    database: Option<&Arc<str>>,
    active: Option<&str>,
    out: &mut Vec<(String, String)>,
) {
    for object in objects {
        match object.kind {
            ObjectKind::Database => {
                if active.is_none_or(|active| *active == *object.name) {
                    collect_tables(
                        &object.children,
                        Some(&object.name),
                        Some(&object.name),
                        active,
                        out,
                    );
                }
            }
            ObjectKind::Schema => {
                collect_tables(&object.children, Some(&object.name), database, active, out)
            }
            ObjectKind::Group => collect_tables(&object.children, container, database, active, out),
            ObjectKind::Table => out.push((
                container.map(|name| name.to_string()).unwrap_or_default(),
                object.name.to_string(),
            )),
            _ => {}
        }
    }
}

impl Session {
    pub fn catalog_tables(&self, id: domain::ConnectionId) -> Vec<(String, String)> {
        let Some(connection) = self.connection(id) else {
            return Vec::new();
        };
        let mut tables = Vec::new();
        collect_tables(
            &connection.objects,
            None,
            None,
            connection.database.as_deref(),
            &mut tables,
        );
        if tables.is_empty() {
            collect_tables(&connection.objects, None, None, None, &mut tables);
        }
        tables
    }
}

#[cfg(test)]
mod tests {
    use std::{borrow::Cow, time::Duration};

    use domain::Column;

    use super::*;

    fn column(name: &str, source_type: &str, ty: ColumnType, primary_key: bool) -> TransferColumn {
        TransferColumn {
            name: name.into(),
            source_type: source_type.into(),
            ty,
            nullable: !primary_key,
            primary_key,
        }
    }

    #[test]
    fn maps_types_between_engines() {
        let columns = [
            column("id", "bigint", ColumnType::BigInt, true),
            column("name", "character varying(80)", ColumnType::Text, false),
            column("price", "numeric(10,2)", ColumnType::Decimal, false),
            column("ratio", "double precision", ColumnType::Decimal, false),
            column("born", "date", ColumnType::Timestamp, false),
            column("active", "boolean", ColumnType::Boolean, false),
        ];
        assert_eq!(
            create_table_sql(
                DriverKind::Postgres,
                DriverKind::MariaDb,
                "shop",
                "people",
                &columns
            ),
            "CREATE TABLE `shop`.`people` (\n    `id` BIGINT NOT NULL,\n    `name` VARCHAR(80),\n    `price` DECIMAL(10,2),\n    `ratio` DOUBLE,\n    `born` DATE,\n    `active` TINYINT(1),\n    PRIMARY KEY (`id`)\n);"
        );
        assert_eq!(
            create_table_sql(
                DriverKind::Postgres,
                DriverKind::CockroachDb,
                "",
                "t",
                &columns[..2]
            ),
            "CREATE TABLE \"t\" (\n    \"id\" bigint NOT NULL,\n    \"name\" character varying(80),\n    PRIMARY KEY (\"id\")\n);"
        );
    }

    struct Rows(Vec<Column>, Vec<Vec<Value>>);

    impl ResultSet for Rows {
        fn columns(&self) -> &[Column] {
            &self.0
        }
        fn row_count(&self) -> usize {
            self.1.len()
        }
        fn value(&self, row: usize, column: usize) -> Value {
            self.1[row][column].clone()
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn statement(&self) -> &str {
            ""
        }
    }

    #[test]
    fn inserts_in_batches() {
        let col = |name: &str| Column {
            name: Arc::from(name),
            ty: ColumnType::Text,
            primary_key: false,
            nullable: true,
            source_type: None,
        };
        let rows = Rows(
            vec![col("id"), col("ok"), col("note")],
            (1..=3)
                .map(|id| {
                    vec![
                        Value::Int(id),
                        Value::Bool(id % 2 == 0),
                        if id == 3 {
                            Value::Null
                        } else {
                            Value::Text(Cow::Owned(format!("it's {id}")))
                        },
                    ]
                })
                .collect(),
        );
        assert_eq!(
            insert_statements(DriverKind::Sqlite, "", "t", &rows, 2),
            vec![
                "INSERT INTO \"t\" (\"id\", \"ok\", \"note\") VALUES\n(1, 0, 'it''s 1'),\n(2, 1, 'it''s 2');",
                "INSERT INTO \"t\" (\"id\", \"ok\", \"note\") VALUES\n(3, 0, NULL);",
            ]
        );
        assert_eq!(
            insert_statements(DriverKind::Oracle, "", "t", &rows, 500).len(),
            3
        );
    }
}
