use std::sync::Arc;

use super::dialect::Dialect;
use crate::{ColumnDefinition, TableKind, TableStructure};

pub(super) fn render(dialect: Dialect, structure: &TableStructure) -> String {
    match dialect {
        Dialect::Postgres => postgres(structure),
        Dialect::MySql => mysql(structure),
        Dialect::ClickHouse => clickhouse(structure),
        Dialect::Sqlite => embedded(structure, &structure.name),
        Dialect::DuckDb => embedded(
            structure,
            &format!("{}.{}", structure.schema, structure.name),
        ),
        Dialect::Document => document(structure),
        Dialect::KeyValue => format!(
            "-- Redis keys have no schema; inspect them with SCAN and TYPE\nSCAN 0 MATCH {} COUNT 100",
            structure.name
        ),
    }
}

fn postgres(structure: &TableStructure) -> String {
    let qualified = format!("{}.{}", structure.schema, structure.name);
    match structure.kind {
        TableKind::View => format!(
            "CREATE OR REPLACE VIEW {qualified} AS\n{};\n\nALTER VIEW {qualified} OWNER TO {};",
            view_query(structure),
            structure.owner
        ),
        TableKind::MaterializedView => format!(
            "CREATE MATERIALIZED VIEW {qualified} AS\n{}\nWITH DATA;\n\nALTER MATERIALIZED VIEW {qualified} OWNER TO {};",
            view_query(structure),
            structure.owner
        ),
        TableKind::Table => postgres_table(structure, &qualified),
    }
}

fn postgres_table(structure: &TableStructure, qualified: &str) -> String {
    let width = name_width(&structure.columns);
    let mut body: Vec<String> = structure
        .columns
        .iter()
        .map(|column| {
            let not_null = if column.nullable { "" } else { " NOT NULL" };
            let default = column
                .default
                .as_deref()
                .map(|value| format!(" DEFAULT {value}"))
                .unwrap_or_default();
            format!(
                "    {:<width$} {}{not_null}{default}",
                column.name, column.data_type
            )
        })
        .collect();

    if let Some(primary) = structure.indexes.iter().find(|index| index.primary) {
        body.push(format!(
            "    CONSTRAINT {} PRIMARY KEY ({})",
            primary.name,
            primary.columns.join(", ")
        ));
    }
    body.extend(structure.foreign_keys.iter().map(|foreign_key| {
        format!(
            "    CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
            foreign_key.name,
            foreign_key.columns.join(", "),
            foreign_key.references_table,
            foreign_key.references_columns.join(", ")
        )
    }));

    let mut sections = vec![
        format!("CREATE TABLE {qualified} (\n{}\n);", body.join(",\n")),
        format!("ALTER TABLE {qualified} OWNER TO {};", structure.owner),
    ];
    let indexes: Vec<String> = structure
        .indexes
        .iter()
        .filter(|index| !index.primary)
        .map(|index| {
            let unique = if index.unique { "UNIQUE " } else { "" };
            format!(
                "CREATE {unique}INDEX {} ON {qualified} USING {} ({});",
                index.name,
                index.method,
                index.columns.join(", ")
            )
        })
        .collect();
    if !indexes.is_empty() {
        sections.push(indexes.join("\n"));
    }
    sections.join("\n\n")
}

fn mysql(structure: &TableStructure) -> String {
    let name = &structure.name;
    if structure.kind != TableKind::Table {
        return format!(
            "CREATE ALGORITHM=UNDEFINED SQL SECURITY DEFINER VIEW `{name}` AS\n{};",
            view_query(structure)
        );
    }

    let mut body: Vec<String> = structure
        .columns
        .iter()
        .map(|column| {
            let nullability = if column.nullable {
                " DEFAULT NULL"
            } else {
                " NOT NULL"
            };
            let auto_increment = if column.primary_key && column.data_type.contains("int") {
                " AUTO_INCREMENT"
            } else {
                ""
            };
            format!(
                "  `{}` {}{nullability}{auto_increment}",
                column.name, column.data_type
            )
        })
        .collect();
    if let Some(primary) = structure.indexes.iter().find(|index| index.primary) {
        body.push(format!("  PRIMARY KEY ({})", backticked(&primary.columns)));
    }
    body.extend(
        structure
            .indexes
            .iter()
            .filter(|index| !index.primary)
            .map(|index| format!("  KEY `{}` ({})", index.name, backticked(&index.columns))),
    );
    body.extend(structure.foreign_keys.iter().map(|foreign_key| {
        let target = foreign_key
            .references_table
            .rsplit('.')
            .next()
            .unwrap_or(&foreign_key.references_table);
        format!(
            "  CONSTRAINT `{}` FOREIGN KEY ({}) REFERENCES `{target}` ({})",
            foreign_key.name,
            backticked(&foreign_key.columns),
            backticked(&foreign_key.references_columns)
        )
    }));
    format!(
        "CREATE TABLE `{name}` (\n{}\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;",
        body.join(",\n")
    )
}

fn clickhouse(structure: &TableStructure) -> String {
    let qualified = format!("{}.{}", structure.schema, structure.name);
    let sort_key = structure
        .columns
        .first()
        .map_or("tuple()", |column| &column.name);
    match structure.kind {
        TableKind::View => format!("CREATE VIEW {qualified} AS\n{};", view_query(structure)),
        TableKind::MaterializedView => format!(
            "CREATE MATERIALIZED VIEW {qualified}\nENGINE = SummingMergeTree\nORDER BY {sort_key}\nAS {};",
            view_query(structure)
        ),
        TableKind::Table => {
            let body: Vec<String> = structure
                .columns
                .iter()
                .map(|column| format!("    `{}` {}", column.name, column.data_type))
                .collect();
            format!(
                "CREATE TABLE {qualified}\n(\n{}\n)\nENGINE = MergeTree\nORDER BY {sort_key}\nSETTINGS index_granularity = 8192;",
                body.join(",\n")
            )
        }
    }
}

fn embedded(structure: &TableStructure, qualified: &str) -> String {
    if structure.kind != TableKind::Table {
        return format!("CREATE VIEW {qualified} AS\n{};", view_query(structure));
    }
    let width = name_width(&structure.columns);
    let body: Vec<String> = structure
        .columns
        .iter()
        .map(|column| {
            let primary = if column.primary_key {
                " PRIMARY KEY"
            } else {
                ""
            };
            format!("    {:<width$} {}{primary}", column.name, column.data_type)
        })
        .collect();
    format!("CREATE TABLE {qualified} (\n{}\n);", body.join(",\n"))
}

fn document(structure: &TableStructure) -> String {
    format!(
        "db.createCollection(\"{}\", {{\n  validator: {{ $jsonSchema: {{ bsonType: \"object\", required: [\"_id\"] }} }},\n  validationLevel: \"moderate\"\n}})",
        structure.name
    )
}

fn view_query(structure: &TableStructure) -> String {
    if let Some(query) = known_view_query(&structure.name) {
        return query.to_owned();
    }
    let columns: Vec<&str> = structure
        .columns
        .iter()
        .map(|column| &*column.name)
        .collect();
    format!(
        "SELECT {}\nFROM {}.{}_source",
        columns.join(", "),
        structure.schema,
        structure.name
    )
}

fn known_view_query(name: &str) -> Option<&'static str> {
    match name {
        "active_subscriptions" => Some(
            "SELECT u.id AS user_id, u.plan\nFROM public.users AS u\nWHERE u.active AND u.plan <> 'free'",
        ),
        "revenue_by_month" => Some(
            "SELECT date_trunc('month', o.placed_at)::date AS month, sum(o.total) AS revenue\nFROM public.orders AS o\nWHERE o.status = 'paid'\nGROUP BY 1",
        ),
        "daily_metrics" => Some(
            "SELECT u.created_at::date AS day, count(*) AS signups\nFROM public.users AS u\nGROUP BY 1",
        ),
        "hourly_rollup" => Some(
            "SELECT toStartOfHour(ts) AS hour, count() AS events\nFROM analytics.events\nGROUP BY hour",
        ),
        "v_balances" => Some(
            "SELECT c.account_id, SUM(c.amount) - COALESCE(SUM(r.amount), 0) AS balance\nFROM charges c\nLEFT JOIN refunds r ON r.charge_id = c.id\nGROUP BY c.account_id",
        ),
        _ => None,
    }
}

fn name_width(columns: &[ColumnDefinition]) -> usize {
    columns
        .iter()
        .map(|column| column.name.chars().count())
        .max()
        .unwrap_or(0)
}

fn backticked(names: &[Arc<str>]) -> String {
    names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}
