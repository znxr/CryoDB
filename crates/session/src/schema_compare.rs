use domain::{
    ColumnDefinition, ColumnType, DriverKind, ForeignKeyDefinition, IndexDefinition, TableStructure,
};

use crate::{
    compare::{SchemaDiff, schema_diff},
    edits::string_literal,
    schema_sql::{AlterColumn, ColumnShape, alter_column_sql, supports_alter_column},
    sql_text::{qualified_ident, quote_ident},
    transfer::{TransferColumn, create_table_sql, target_type},
};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TableChange {
    OnlySource,
    OnlyTarget,
    Changed,
    Same,
}

#[derive(Clone, Debug)]
pub struct TableDelta {
    pub name: String,
    pub change: TableChange,
    pub source: Option<TableStructure>,
    pub target: Option<TableStructure>,
    pub columns: Vec<SchemaDiff>,
    pub missing_indexes: Vec<IndexDefinition>,
    pub extra_indexes: Vec<IndexDefinition>,
    pub missing_keys: Vec<ForeignKeyDefinition>,
    pub extra_keys: Vec<ForeignKeyDefinition>,
}

impl TableDelta {
    pub fn difference_count(&self) -> usize {
        self.columns.len()
            + self.missing_indexes.len()
            + self.extra_indexes.len()
            + self.missing_keys.len()
            + self.extra_keys.len()
    }

    pub fn summary(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for diff in &self.columns {
            lines.push(match (&diff.source, &diff.target) {
                (Some(source), None) => format!("+ {} {source}", diff.column),
                (None, Some(target)) => format!("- {} {target}", diff.column),
                (Some(source), Some(target)) => {
                    format!("~ {} {target} → {source}", diff.column)
                }
                (None, None) => diff.column.to_string(),
            });
        }
        let index = |index: &IndexDefinition| {
            format!(
                "{}index {} ({})",
                if index.unique { "unique " } else { "" },
                index.name,
                index.columns.join(", ")
            )
        };
        lines.extend(
            self.missing_indexes
                .iter()
                .map(|i| format!("+ {}", index(i))),
        );
        lines.extend(self.extra_indexes.iter().map(|i| format!("- {}", index(i))));
        let key = |key: &ForeignKeyDefinition| {
            format!(
                "foreign key ({}) → {} ({})",
                key.columns.join(", "),
                key.references_table,
                key.references_columns.join(", ")
            )
        };
        lines.extend(self.missing_keys.iter().map(|k| format!("+ {}", key(k))));
        lines.extend(self.extra_keys.iter().map(|k| format!("- {}", key(k))));
        lines
    }
}

fn same_names(left: &[std::sync::Arc<str>], right: &[std::sync::Arc<str>]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

fn same_index(left: &IndexDefinition, right: &IndexDefinition) -> bool {
    left.unique == right.unique && same_names(&left.columns, &right.columns)
}

fn bare_table(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name).trim_matches('"')
}

fn same_key(left: &ForeignKeyDefinition, right: &ForeignKeyDefinition) -> bool {
    same_names(&left.columns, &right.columns)
        && bare_table(&left.references_table)
            .eq_ignore_ascii_case(bare_table(&right.references_table))
        && same_names(&left.references_columns, &right.references_columns)
}

fn plain_indexes(structure: &TableStructure) -> impl Iterator<Item = &IndexDefinition> {
    structure
        .indexes
        .iter()
        .filter(|index| !index.primary && !index.columns.is_empty())
}

pub fn compare_schemas(source: &[TableStructure], target: &[TableStructure]) -> Vec<TableDelta> {
    let find = |tables: &'_ [TableStructure], name: &str| {
        tables
            .iter()
            .find(|table| table.name.eq_ignore_ascii_case(name))
            .cloned()
    };
    let empty = |name: &str, change: TableChange| TableDelta {
        name: name.to_string(),
        change,
        source: None,
        target: None,
        columns: Vec::new(),
        missing_indexes: Vec::new(),
        extra_indexes: Vec::new(),
        missing_keys: Vec::new(),
        extra_keys: Vec::new(),
    };
    let mut deltas = Vec::new();
    for table in source {
        let Some(other) = find(target, &table.name) else {
            deltas.push(TableDelta {
                source: Some(table.clone()),
                ..empty(&table.name, TableChange::OnlySource)
            });
            continue;
        };
        let mut delta = TableDelta {
            columns: schema_diff(&table.columns, &other.columns),
            missing_indexes: plain_indexes(table)
                .filter(|index| !plain_indexes(&other).any(|found| same_index(found, index)))
                .cloned()
                .collect(),
            extra_indexes: plain_indexes(&other)
                .filter(|index| !plain_indexes(table).any(|found| same_index(found, index)))
                .cloned()
                .collect(),
            missing_keys: table
                .foreign_keys
                .iter()
                .filter(|key| !other.foreign_keys.iter().any(|found| same_key(found, key)))
                .cloned()
                .collect(),
            extra_keys: other
                .foreign_keys
                .iter()
                .filter(|key| !table.foreign_keys.iter().any(|found| same_key(found, key)))
                .cloned()
                .collect(),
            source: Some(table.clone()),
            target: Some(other),
            ..empty(&table.name, TableChange::Same)
        };
        if delta.difference_count() > 0 {
            delta.change = TableChange::Changed;
        }
        deltas.push(delta);
    }
    for table in target {
        if find(source, &table.name).is_none() {
            deltas.push(TableDelta {
                target: Some(table.clone()),
                ..empty(&table.name, TableChange::OnlyTarget)
            });
        }
    }
    deltas.sort_by(|left, right| {
        let rank = |delta: &TableDelta| match delta.change {
            TableChange::OnlySource => 0,
            TableChange::Changed => 1,
            TableChange::OnlyTarget => 2,
            TableChange::Same => 3,
        };
        rank(left)
            .cmp(&rank(right))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    deltas
}

pub(crate) fn column_type(data_type: &str) -> ColumnType {
    let lower = data_type.trim().to_ascii_lowercase();
    let base = lower.split('(').next().unwrap_or_default().trim();
    match base {
        "bigint" | "int8" | "bigserial" | "int64" | "uint64" => ColumnType::BigInt,
        "integer" | "int" | "int4" | "smallint" | "int2" | "tinyint" | "mediumint" | "serial"
        | "int32" | "int16" | "uint32" | "uint16" | "uint8" => ColumnType::Integer,
        "numeric" | "decimal" | "real" | "double" | "double precision" | "float" | "float4"
        | "float8" | "money" | "number" | "float32" | "float64" => ColumnType::Decimal,
        "boolean" | "bool" | "bit" => ColumnType::Boolean,
        "uuid" | "uniqueidentifier" => ColumnType::Uuid,
        "json" | "jsonb" => ColumnType::Json,
        _ if base.starts_with("timestamp") || base.starts_with("date") || base == "time" => {
            ColumnType::Timestamp
        }
        _ => ColumnType::Text,
    }
}

fn transfer_column(column: &ColumnDefinition) -> TransferColumn {
    TransferColumn {
        name: column.name.to_string(),
        source_type: column.data_type.to_string(),
        ty: column_type(&column.data_type),
        nullable: column.nullable,
        primary_key: column.primary_key,
    }
}

fn index_sql(driver: DriverKind, table: &str, bare: &str, index: &IndexDefinition) -> String {
    let columns = index
        .columns
        .iter()
        .map(|column| quote_ident(driver, column))
        .collect::<Vec<_>>()
        .join(", ");
    let name = if index.name.is_empty() {
        format!("{bare}_{}_idx", index.columns.join("_"))
    } else {
        index.name.to_string()
    };
    format!(
        "CREATE {}INDEX {} ON {table} ({columns});",
        if index.unique { "UNIQUE " } else { "" },
        quote_ident(driver, &name)
    )
}

fn drop_index_sql(
    driver: DriverKind,
    schema: &str,
    table: &str,
    index: &IndexDefinition,
) -> String {
    let name = quote_ident(driver, &index.name);
    match driver {
        DriverKind::MySql | DriverKind::MariaDb | DriverKind::SqlServer => {
            format!("DROP INDEX {name} ON {table};")
        }
        DriverKind::Postgres | DriverKind::CockroachDb if !schema.is_empty() => {
            format!(
                "DROP INDEX {};",
                qualified_ident(driver, schema, &index.name)
            )
        }
        _ => format!("DROP INDEX {name};"),
    }
}

fn key_sql(driver: DriverKind, schema: &str, table: &str, key: &ForeignKeyDefinition) -> String {
    let list = |columns: &[std::sync::Arc<str>]| {
        columns
            .iter()
            .map(|column| quote_ident(driver, column))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let constraint = if key.name.is_empty() {
        String::new()
    } else {
        format!("CONSTRAINT {} ", quote_ident(driver, &key.name))
    };
    format!(
        "ALTER TABLE {table} ADD {constraint}FOREIGN KEY ({}) REFERENCES {} ({}) ON DELETE {} ON UPDATE {};",
        list(&key.columns),
        qualified_ident(driver, schema, bare_table(&key.references_table)),
        list(&key.references_columns),
        key.on_delete.label(),
        key.on_update.label()
    )
}

fn drop_key_sql(driver: DriverKind, table: &str, key: &ForeignKeyDefinition) -> Option<String> {
    if key.name.is_empty() {
        return None;
    }
    let name = quote_ident(driver, &key.name);
    Some(match driver {
        DriverKind::MySql | DriverKind::MariaDb => {
            format!("ALTER TABLE {table} DROP FOREIGN KEY {name};")
        }
        _ => format!("ALTER TABLE {table} DROP CONSTRAINT {name};"),
    })
}

fn note(text: String) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    format!("-- {flat}")
}

fn safe_type(data_type: &str) -> bool {
    let quotes = data_type.matches('"').count() + data_type.matches('`').count();
    !data_type.trim().is_empty()
        && !data_type.chars().any(char::is_control)
        && !data_type.contains([';', '\'', '\\'])
        && !data_type.contains("--")
        && !data_type.contains("/*")
        && quotes.is_multiple_of(2)
}

fn quoted_literal(text: &str) -> bool {
    let Some(inner) = text
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    else {
        return false;
    };
    !inner.contains('\\')
        && !inner.chars().any(char::is_control)
        && !inner.replace("''", "").contains('\'')
}

fn default_clause(driver: DriverKind, default: &str) -> Option<String> {
    const KEYWORDS: [&str; 10] = [
        "null",
        "true",
        "false",
        "current_timestamp",
        "current_date",
        "current_time",
        "now()",
        "current_timestamp()",
        "gen_random_uuid()",
        "uuid()",
    ];
    let value = default.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    let plain = value.parse::<f64>().is_ok_and(f64::is_finite)
        || KEYWORDS.contains(&value.to_ascii_lowercase().as_str())
        || quoted_literal(value);
    if plain {
        return Some(format!(" DEFAULT {value}"));
    }
    matches!(driver, DriverKind::MySql | DriverKind::MariaDb)
        .then(|| format!(" DEFAULT {}", string_literal(driver, value)))
}

pub struct MigrationTarget<'a> {
    pub source_driver: DriverKind,
    pub driver: DriverKind,
    pub schema: &'a str,
    pub drop_extra: bool,
}

pub fn migration_sql(deltas: &[TableDelta], into: &MigrationTarget) -> Vec<String> {
    let driver = into.driver;
    let alters_keys = !matches!(driver, DriverKind::Sqlite);
    let mut statements = Vec::new();
    let mut keys = Vec::new();
    for delta in deltas {
        let table = qualified_ident(driver, into.schema, &delta.name);
        match (&delta.change, &delta.source, &delta.target) {
            (TableChange::OnlySource, Some(source), _) => {
                let columns: Vec<TransferColumn> =
                    source.columns.iter().map(transfer_column).collect();
                if let Some(odd) = columns
                    .iter()
                    .find(|column| !safe_type(&target_type(into.source_driver, driver, column)))
                {
                    statements.push(note(format!(
                        "{table}: the type of {} can't be written safely, create this table by hand",
                        odd.name
                    )));
                    continue;
                }
                statements.push(create_table_sql(
                    into.source_driver,
                    driver,
                    into.schema,
                    &delta.name,
                    &columns,
                ));
                for index in plain_indexes(source) {
                    statements.push(index_sql(driver, &table, &delta.name, index));
                }
                for key in &source.foreign_keys {
                    if alters_keys {
                        keys.push(key_sql(driver, into.schema, &table, key));
                    } else {
                        keys.push(note(format!(
                            "{table}: SQLite can't add the foreign key on ({}) to an existing table",
                            key.columns.join(", ")
                        )));
                    }
                }
            }
            (TableChange::OnlyTarget, _, Some(_)) if into.drop_extra => {
                statements.push(format!("DROP TABLE {table};"));
            }
            (TableChange::Changed, Some(source), Some(target)) => {
                for diff in &delta.columns {
                    let column = quote_ident(driver, &diff.column);
                    let from = source
                        .columns
                        .iter()
                        .find(|column| column.name.eq_ignore_ascii_case(&diff.column));
                    let to = target
                        .columns
                        .iter()
                        .find(|column| column.name.eq_ignore_ascii_case(&diff.column));
                    match (from, to) {
                        (Some(from), None) => {
                            let ty =
                                target_type(into.source_driver, driver, &transfer_column(from));
                            if !safe_type(&ty) {
                                statements.push(note(format!(
                                    "{table}.{column}: its type can't be written safely, add this column by hand"
                                )));
                                continue;
                            }
                            let default = from
                                .default
                                .as_deref()
                                .filter(|_| into.source_driver == driver)
                                .and_then(|default| default_clause(driver, default));
                            let skipped = from.default.is_some() && default.is_none();
                            let default = default.unwrap_or_default();
                            let required = !from.nullable && !default.is_empty();
                            statements.push(format!(
                                "ALTER TABLE {table} ADD COLUMN {column} {ty}{default}{};",
                                if required { " NOT NULL" } else { "" }
                            ));
                            if skipped {
                                statements.push(note(format!(
                                    "{table}.{column} has a default in the source that was left out; set it by hand"
                                )));
                            }
                            if !from.nullable && !required {
                                statements.push(note(format!(
                                    "{table}.{column} is NOT NULL in the source; fill it, then add the constraint"
                                )));
                            }
                        }
                        (None, Some(_)) if into.drop_extra => {
                            statements.push(format!("ALTER TABLE {table} DROP COLUMN {column};"));
                        }
                        (Some(from), Some(to)) => {
                            let wanted =
                                target_type(into.source_driver, driver, &transfer_column(from));
                            let change = AlterColumn {
                                driver,
                                schema: into.schema,
                                table: &delta.name,
                                column: &to.name,
                                before: ColumnShape {
                                    data_type: to.data_type.to_string(),
                                    nullable: to.nullable,
                                    default: to.default.as_ref().map(|d| d.to_string()),
                                },
                                after: ColumnShape {
                                    data_type: wanted,
                                    nullable: from.nullable,
                                    default: to.default.as_ref().map(|d| d.to_string()),
                                },
                                ddl: &target.ddl,
                            };
                            let writable = safe_type(&change.after.data_type)
                                && change.after.default.as_deref().is_none_or(|default| {
                                    default_clause(driver, default).is_some()
                                });
                            match alter_column_sql(&change) {
                                Ok(sql) if writable && supports_alter_column(driver) => {
                                    statements.extend(sql.into_iter().map(|statement| {
                                        if statement.trim_end().ends_with(';') {
                                            statement
                                        } else {
                                            format!("{statement};")
                                        }
                                    }));
                                }
                                _ => statements.push(note(format!(
                                    "{table}.{column}: this engine can't change a column in place ({} → {})",
                                    to.data_type, from.data_type
                                ))),
                            }
                        }
                        _ => {}
                    }
                }
                for index in &delta.missing_indexes {
                    statements.push(index_sql(driver, &table, &delta.name, index));
                }
                for key in &delta.missing_keys {
                    if alters_keys {
                        keys.push(key_sql(driver, into.schema, &table, key));
                    }
                }
                if into.drop_extra {
                    for index in &delta.extra_indexes {
                        statements.push(drop_index_sql(driver, into.schema, &table, index));
                    }
                    if alters_keys {
                        statements.extend(
                            delta
                                .extra_keys
                                .iter()
                                .filter_map(|key| drop_key_sql(driver, &table, key)),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    statements.extend(keys);
    statements
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use domain::{ConnectionId, ReferentialAction, TableKind, TableStats};

    use super::*;

    fn column(name: &str, data_type: &str, nullable: bool, primary_key: bool) -> ColumnDefinition {
        ColumnDefinition {
            position: 0,
            name: Arc::from(name),
            data_type: Arc::from(data_type),
            nullable,
            default: None,
            primary_key,
            unique: false,
            foreign_key: None,
            comment: None,
        }
    }

    fn table(name: &str, columns: Vec<ColumnDefinition>) -> TableStructure {
        TableStructure {
            connection: ConnectionId(1),
            schema: Arc::from("public"),
            name: Arc::from(name),
            kind: TableKind::Table,
            owner: Arc::from(""),
            comment: None,
            columns,
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            constraints: Vec::new(),
            triggers: Vec::new(),
            stats: TableStats {
                rows_estimate: 0,
                total_size: Arc::from(""),
                table_size: Arc::from(""),
                index_size: Arc::from(""),
                toast_size: Arc::from(""),
                seq_scans: 0,
                index_scans: 0,
                live_tuples: 0,
                dead_tuples: 0,
                last_vacuum: Arc::from(""),
                last_analyze: Arc::from(""),
            },
            ddl: Arc::from(""),
        }
    }

    fn index(name: &str, columns: &[&str], unique: bool) -> IndexDefinition {
        IndexDefinition {
            name: Arc::from(name),
            columns: columns.iter().map(|column| Arc::from(*column)).collect(),
            unique,
            primary: false,
            method: Arc::from("btree"),
            size: Arc::from(""),
            scans: 0,
        }
    }

    fn schemas() -> (Vec<TableStructure>, Vec<TableStructure>) {
        let mut orders = table(
            "orders",
            vec![
                column("id", "integer", false, true),
                column("user_id", "integer", false, false),
                column("note", "text", true, false),
                column("total", "numeric(10,2)", false, false),
            ],
        );
        orders.indexes = vec![index("orders_user_idx", &["user_id"], false)];
        orders.foreign_keys = vec![ForeignKeyDefinition {
            name: Arc::from("orders_user_fk"),
            columns: vec![Arc::from("user_id")],
            references_table: Arc::from("users"),
            references_columns: vec![Arc::from("id")],
            on_delete: ReferentialAction::Cascade,
            on_update: ReferentialAction::NoAction,
        }];
        let users = table("users", vec![column("id", "integer", false, true)]);
        let mut old_orders = table(
            "orders",
            vec![
                column("id", "integer", false, true),
                column("user_id", "integer", true, false),
                column("legacy", "text", true, false),
            ],
        );
        old_orders.indexes = vec![index("orders_legacy_idx", &["legacy"], false)];
        let audit = table("audit", vec![column("id", "integer", false, true)]);
        (vec![orders, users.clone()], vec![old_orders, audit])
    }

    #[test]
    fn tables_are_classified_and_sorted_by_what_changes() {
        let (source, target) = schemas();
        let deltas = compare_schemas(&source, &target);
        let shape: Vec<(&str, &TableChange)> = deltas
            .iter()
            .map(|delta| (delta.name.as_str(), &delta.change))
            .collect();
        assert_eq!(
            shape,
            [
                ("users", &TableChange::OnlySource),
                ("orders", &TableChange::Changed),
                ("audit", &TableChange::OnlyTarget),
            ]
        );
        let orders = &deltas[1];
        assert_eq!(orders.columns.len(), 4);
        assert_eq!(orders.missing_indexes.len(), 1);
        assert_eq!(orders.extra_indexes.len(), 1);
        assert_eq!(orders.missing_keys.len(), 1);
        assert!(
            orders
                .summary()
                .iter()
                .any(|line| line.starts_with("+ note"))
        );
        assert_eq!(
            compare_schemas(&source, &source)[0].change,
            TableChange::Same
        );
    }

    #[test]
    fn the_migration_adds_first_and_only_drops_when_asked() {
        let (source, target) = schemas();
        let deltas = compare_schemas(&source, &target);
        let into = |drop_extra| MigrationTarget {
            source_driver: DriverKind::Postgres,
            driver: DriverKind::Postgres,
            schema: "public",
            drop_extra,
        };
        let safe = migration_sql(&deltas, &into(false)).join("\n");
        assert!(safe.contains("CREATE TABLE \"public\".\"users\""), "{safe}");
        assert!(safe.contains("ALTER TABLE \"public\".\"orders\" ADD COLUMN \"note\" text;"));
        assert!(safe.contains("ADD COLUMN \"total\" numeric(10,2);"));
        assert!(safe.contains("is NOT NULL in the source"));
        assert!(safe.contains("ALTER COLUMN \"user_id\" SET NOT NULL"));
        assert!(
            safe.contains(
                "CREATE INDEX \"orders_user_idx\" ON \"public\".\"orders\" (\"user_id\");"
            )
        );
        assert!(!safe.contains("DROP"), "{safe}");
        let key = safe.find("FOREIGN KEY").unwrap();
        assert!(key > safe.find("CREATE TABLE").unwrap());
        assert!(safe.contains("REFERENCES \"public\".\"users\" (\"id\") ON DELETE CASCADE"));
        let full = migration_sql(&deltas, &into(true)).join("\n");
        assert!(full.contains("DROP TABLE \"public\".\"audit\";"));
        assert!(full.contains("DROP COLUMN \"legacy\";"));
        assert!(full.contains("DROP INDEX \"public\".\"orders_legacy_idx\";"));
    }

    #[test]
    fn other_engines_get_their_own_syntax() {
        let (source, target) = schemas();
        let deltas = compare_schemas(&source, &target);
        let mysql = migration_sql(
            &deltas,
            &MigrationTarget {
                source_driver: DriverKind::Postgres,
                driver: DriverKind::MySql,
                schema: "",
                drop_extra: true,
            },
        )
        .join("\n");
        assert!(
            mysql.contains("DROP INDEX `orders_legacy_idx` ON `orders`;"),
            "{mysql}"
        );
        assert!(mysql.contains("CREATE TABLE `users`"));
        let sqlite = migration_sql(
            &deltas,
            &MigrationTarget {
                source_driver: DriverKind::Sqlite,
                driver: DriverKind::Sqlite,
                schema: "",
                drop_extra: false,
            },
        )
        .join("\n");
        assert!(!sqlite.contains("FOREIGN KEY"), "{sqlite}");
        assert!(sqlite.contains("can't change a column in place"));
    }

    #[test]
    fn hostile_names_types_and_defaults_stay_inert() {
        let mut evil = column("a\nDROP TABLE users; --", "integer", false, false);
        evil.default = None;
        let mut sneaky = column("status", "text", true, false);
        sneaky.default = Some(Arc::from("0; DROP TABLE users; --"));
        let odd = column("kind", "int; DROP TABLE users", true, false);
        let mut fine = column("state", "text", false, false);
        fine.default = Some(Arc::from("'it''s new'"));
        let source = vec![table(
            "orders",
            vec![
                column("id", "integer", false, true),
                evil,
                sneaky,
                odd,
                fine,
            ],
        )];
        let target = vec![table("orders", vec![column("id", "integer", false, true)])];
        let deltas = compare_schemas(&source, &target);
        for driver in [DriverKind::Postgres, DriverKind::MySql] {
            let script = migration_sql(
                &deltas,
                &MigrationTarget {
                    source_driver: driver,
                    driver,
                    schema: "",
                    drop_extra: true,
                },
            );
            for statement in &script {
                if statement.starts_with("--") {
                    assert_eq!(statement.lines().count(), 1, "{statement}");
                } else {
                    assert!(!statement.contains("DEFAULT 0; DROP"), "{statement}");
                    assert!(!statement.contains("int; DROP"), "{statement}");
                }
            }
            let text = script.join("\n");
            assert!(text.contains("DEFAULT 'it''s new' NOT NULL"), "{text}");
            assert!(text.contains("can't be written safely"), "{text}");
        }
        assert_eq!(
            default_clause(DriverKind::Postgres, "nextval('s'); DROP"),
            None
        );
        assert_eq!(
            default_clause(DriverKind::MySql, "a'b").as_deref(),
            Some(" DEFAULT 'a''b'")
        );
        assert_eq!(
            default_clause(DriverKind::Postgres, "42").as_deref(),
            Some(" DEFAULT 42")
        );
        assert!(!quoted_literal("'a' || pg_sleep(1) || 'b'"));
        assert!(!safe_type("text\n; DROP"));
        assert!(safe_type("numeric(10,2)"));
    }
}
