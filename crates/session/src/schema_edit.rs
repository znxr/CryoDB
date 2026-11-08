use domain::DriverKind;

use crate::{
    schema_sql::{AlterColumn, ColumnShape, alter_column_sql},
    sql_text::{qualified_ident, quote_ident},
};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NewColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SchemaChange {
    CreateTable {
        schema: String,
        name: String,
        columns: Vec<NewColumn>,
    },
    RenameTable {
        schema: String,
        from: String,
        to: String,
    },
    DropTable {
        schema: String,
        name: String,
    },
    AddColumn {
        schema: String,
        table: String,
        column: NewColumn,
    },
    RenameColumn {
        schema: String,
        table: String,
        from: String,
        to: String,
    },
    DropColumn {
        schema: String,
        table: String,
        column: String,
    },
    AlterColumn {
        schema: String,
        table: String,
        column: String,
        before: ColumnShape,
        after: ColumnShape,
        ddl: String,
    },
    AddForeignKey {
        schema: String,
        table: String,
        columns: Vec<String>,
        target_schema: String,
        target_table: String,
        target_columns: Vec<String>,
    },
    DropForeignKey {
        schema: String,
        table: String,
        name: String,
    },
}

impl SchemaChange {
    pub fn summary(&self) -> String {
        match self {
            Self::CreateTable { name, columns, .. } => {
                format!("Create table {name} ({} columns)", columns.len())
            }
            Self::RenameTable { from, to, .. } => format!("Rename table {from} → {to}"),
            Self::DropTable { name, .. } => format!("Drop table {name}"),
            Self::AddColumn { table, column, .. } => {
                format!("Add column {table}.{} {}", column.name, column.data_type)
            }
            Self::RenameColumn {
                table, from, to, ..
            } => format!("Rename column {table}.{from} → {to}"),
            Self::DropColumn { table, column, .. } => format!("Drop column {table}.{column}"),
            Self::AlterColumn {
                table,
                column,
                before,
                after,
                ..
            } => {
                let null = |shape: &ColumnShape| if shape.nullable { "NULL" } else { "NOT NULL" };
                format!(
                    "Change column {table}.{column} {} {} → {} {}",
                    before.data_type,
                    null(before),
                    after.data_type,
                    null(after)
                )
            }
            Self::AddForeignKey {
                table,
                columns,
                target_table,
                target_columns,
                ..
            } => format!(
                "Add foreign key {table}({}) → {target_table}({})",
                columns.join(", "),
                target_columns.join(", ")
            ),
            Self::DropForeignKey { table, name, .. } => {
                format!("Drop foreign key {name} on {table}")
            }
        }
    }

    pub fn is_destructive(&self) -> bool {
        matches!(
            self,
            Self::DropTable { .. }
                | Self::DropColumn { .. }
                | Self::DropForeignKey { .. }
                | Self::AlterColumn { .. }
        )
    }
}

pub fn supports_schema_edit(driver: DriverKind) -> bool {
    matches!(
        driver,
        DriverKind::Postgres
            | DriverKind::CockroachDb
            | DriverKind::MySql
            | DriverKind::MariaDb
            | DriverKind::Sqlite
            | DriverKind::DuckDb
            | DriverKind::SqlServer
    )
}

pub fn transactional_ddl(driver: DriverKind) -> bool {
    matches!(
        driver,
        DriverKind::Postgres | DriverKind::Sqlite | DriverKind::SqlServer | DriverKind::DuckDb
    )
}

pub fn valid_identifier(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name.len() <= 63 && !name.chars().any(|ch| ch.is_control())
}

pub fn valid_type(data_type: &str) -> bool {
    let data_type = data_type.trim();
    !data_type.is_empty()
        && data_type.len() <= 64
        && data_type
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || " _(),[]".contains(ch))
        && !data_type.to_ascii_lowercase().contains("--")
}

fn column_sql(driver: DriverKind, column: &NewColumn) -> Result<String, String> {
    if !valid_identifier(&column.name) {
        return Err(format!("“{}” is not a valid column name.", column.name));
    }
    if !valid_type(&column.data_type) {
        return Err(format!(
            "“{}” is not a valid type for {}.",
            column.data_type, column.name
        ));
    }
    Ok(format!(
        "{} {}{}",
        quote_ident(driver, column.name.trim()),
        column.data_type.trim(),
        if column.nullable { "" } else { " NOT NULL" }
    ))
}

fn columns_list(driver: DriverKind, columns: &[String]) -> Result<String, String> {
    if columns.is_empty() || columns.iter().any(|column| !valid_identifier(column)) {
        return Err(String::from("Pick at least one valid column."));
    }
    Ok(columns
        .iter()
        .map(|column| quote_ident(driver, column.trim()))
        .collect::<Vec<_>>()
        .join(", "))
}

fn constraint_name(table: &str, columns: &[String], target: &str) -> String {
    let mut name = format!("fk_{table}_{}_{target}", columns.join("_"));
    name.retain(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    name.truncate(63);
    name
}

fn mssql_literal(text: &str) -> String {
    format!("N'{}'", text.replace('\'', "''"))
}

pub fn change_sql(driver: DriverKind, change: &SchemaChange) -> Result<Vec<String>, String> {
    if !supports_schema_edit(driver) {
        return Err(format!(
            "{} schemas can't be edited from the diagram.",
            driver.name()
        ));
    }
    let statement = match change {
        SchemaChange::CreateTable {
            schema,
            name,
            columns,
        } => {
            if !valid_identifier(name) {
                return Err(format!("“{name}” is not a valid table name."));
            }
            if columns.is_empty() {
                return Err(String::from("A new table needs at least one column."));
            }
            let mut parts = columns
                .iter()
                .map(|column| column_sql(driver, column).map(|sql| format!("    {sql}")))
                .collect::<Result<Vec<_>, _>>()?;
            let keys: Vec<String> = columns
                .iter()
                .filter(|column| column.primary_key)
                .map(|column| column.name.clone())
                .collect();
            if !keys.is_empty() {
                parts.push(format!(
                    "    PRIMARY KEY ({})",
                    columns_list(driver, &keys)?
                ));
            }
            format!(
                "CREATE TABLE {} (\n{}\n)",
                qualified_ident(driver, schema, name.trim()),
                parts.join(",\n")
            )
        }
        SchemaChange::RenameTable { schema, from, to } => {
            if !valid_identifier(to) {
                return Err(format!("“{to}” is not a valid table name."));
            }
            let table = qualified_ident(driver, schema, from);
            match driver {
                DriverKind::MySql | DriverKind::MariaDb => format!(
                    "RENAME TABLE {table} TO {}",
                    qualified_ident(driver, schema, to.trim())
                ),
                DriverKind::SqlServer => format!(
                    "EXEC sp_rename {}, {}",
                    mssql_literal(&if schema.is_empty() {
                        from.clone()
                    } else {
                        format!("{schema}.{from}")
                    }),
                    mssql_literal(to.trim())
                ),
                _ => format!(
                    "ALTER TABLE {table} RENAME TO {}",
                    quote_ident(driver, to.trim())
                ),
            }
        }
        SchemaChange::DropTable { schema, name } => {
            format!("DROP TABLE {}", qualified_ident(driver, schema, name))
        }
        SchemaChange::AddColumn {
            schema,
            table,
            column,
        } => {
            let keyword = if driver == DriverKind::SqlServer {
                "ADD"
            } else {
                "ADD COLUMN"
            };
            format!(
                "ALTER TABLE {} {keyword} {}",
                qualified_ident(driver, schema, table),
                column_sql(driver, column)?
            )
        }
        SchemaChange::RenameColumn {
            schema,
            table,
            from,
            to,
        } => {
            if !valid_identifier(to) {
                return Err(format!("“{to}” is not a valid column name."));
            }
            match driver {
                DriverKind::SqlServer => format!(
                    "EXEC sp_rename {}, {}, 'COLUMN'",
                    mssql_literal(&if schema.is_empty() {
                        format!("{table}.{from}")
                    } else {
                        format!("{schema}.{table}.{from}")
                    }),
                    mssql_literal(to.trim())
                ),
                _ => format!(
                    "ALTER TABLE {} RENAME COLUMN {} TO {}",
                    qualified_ident(driver, schema, table),
                    quote_ident(driver, from),
                    quote_ident(driver, to.trim())
                ),
            }
        }
        SchemaChange::DropColumn {
            schema,
            table,
            column,
        } => format!(
            "ALTER TABLE {} DROP COLUMN {}",
            qualified_ident(driver, schema, table),
            quote_ident(driver, column)
        ),
        SchemaChange::AlterColumn {
            schema,
            table,
            column,
            before,
            after,
            ddl,
        } => {
            if !valid_type(&after.data_type) {
                return Err(format!("“{}” is not a valid type.", after.data_type));
            }
            return alter_column_sql(&AlterColumn {
                driver,
                schema,
                table,
                column,
                before: before.clone(),
                after: after.clone(),
                ddl,
            })
            .map(|statements| {
                statements
                    .into_iter()
                    .map(|statement| statement.trim_end_matches(';').to_string())
                    .collect()
            });
        }
        SchemaChange::AddForeignKey {
            schema,
            table,
            columns,
            target_schema,
            target_table,
            target_columns,
        } => {
            if matches!(driver, DriverKind::Sqlite | DriverKind::DuckDb) {
                return Err(format!(
                    "{} can't add foreign keys to existing tables.",
                    driver.name()
                ));
            }
            if columns.len() != target_columns.len() {
                return Err(String::from(
                    "Both sides of a foreign key need the same number of columns.",
                ));
            }
            format!(
                "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
                qualified_ident(driver, schema, table),
                quote_ident(driver, &constraint_name(table, columns, target_table)),
                columns_list(driver, columns)?,
                qualified_ident(driver, target_schema, target_table),
                columns_list(driver, target_columns)?
            )
        }
        SchemaChange::DropForeignKey {
            schema,
            table,
            name,
        } => match driver {
            DriverKind::Sqlite | DriverKind::DuckDb => {
                return Err(format!(
                    "{} can't drop foreign keys from existing tables.",
                    driver.name()
                ));
            }
            DriverKind::MySql | DriverKind::MariaDb => format!(
                "ALTER TABLE {} DROP FOREIGN KEY {}",
                qualified_ident(driver, schema, table),
                quote_ident(driver, name)
            ),
            _ => format!(
                "ALTER TABLE {} DROP CONSTRAINT {}",
                qualified_ident(driver, schema, table),
                quote_ident(driver, name)
            ),
        },
    };
    Ok(vec![statement])
}

pub fn changes_sql(driver: DriverKind, changes: &[SchemaChange]) -> Result<Vec<String>, String> {
    let mut statements = Vec::new();
    for change in changes {
        statements.extend(change_sql(driver, change)?);
    }
    Ok(statements)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, data_type: &str, key: bool) -> NewColumn {
        NewColumn {
            name: name.into(),
            data_type: data_type.into(),
            nullable: !key,
            primary_key: key,
        }
    }

    #[test]
    fn creates_tables_with_keys() {
        let sql = change_sql(
            DriverKind::Postgres,
            &SchemaChange::CreateTable {
                schema: "public".into(),
                name: "invoices".into(),
                columns: vec![
                    column("id", "bigint", true),
                    column("total", "numeric(10,2)", false),
                ],
            },
        )
        .unwrap();
        assert_eq!(
            sql[0],
            "CREATE TABLE \"public\".\"invoices\" (\n    \"id\" bigint NOT NULL,\n    \"total\" numeric(10,2),\n    PRIMARY KEY (\"id\")\n)"
        );
    }

    #[test]
    fn rejects_injection_in_types_and_names() {
        let bad_type = SchemaChange::AddColumn {
            schema: String::new(),
            table: "t".into(),
            column: column("x", "int; DROP TABLE t", false),
        };
        assert!(change_sql(DriverKind::Postgres, &bad_type).is_err());
        let quoted = change_sql(
            DriverKind::MySql,
            &SchemaChange::RenameColumn {
                schema: String::new(),
                table: "t".into(),
                from: "a".into(),
                to: "b` ; DROP TABLE t; --".into(),
            },
        )
        .unwrap();
        assert!(quoted[0].contains("`b`` ; DROP TABLE t; --`"));
    }

    #[test]
    fn uses_each_dialect() {
        let fk = SchemaChange::AddForeignKey {
            schema: "app".into(),
            table: "orders".into(),
            columns: vec!["customer_id".into()],
            target_schema: "app".into(),
            target_table: "customers".into(),
            target_columns: vec!["id".into()],
        };
        assert!(
            change_sql(DriverKind::MySql, &fk).unwrap()[0]
                .contains("REFERENCES `app`.`customers` (`id`)")
        );
        assert!(change_sql(DriverKind::Sqlite, &fk).is_err());
        let rename = SchemaChange::RenameTable {
            schema: "dbo".into(),
            from: "a".into(),
            to: "b".into(),
        };
        assert_eq!(
            change_sql(DriverKind::SqlServer, &rename).unwrap()[0],
            "EXEC sp_rename N'dbo.a', N'b'"
        );
        let drop = SchemaChange::DropForeignKey {
            schema: String::new(),
            table: "orders".into(),
            name: "fk".into(),
        };
        assert!(change_sql(DriverKind::MariaDb, &drop).unwrap()[0].contains("DROP FOREIGN KEY"));
    }

    #[test]
    fn alters_column_types() {
        let shape = |data_type: &str, nullable: bool| ColumnShape {
            data_type: data_type.into(),
            nullable,
            default: None,
        };
        let change = |data_type: &str, nullable: bool| SchemaChange::AlterColumn {
            schema: "public".into(),
            table: "orders".into(),
            column: "note".into(),
            before: shape("text", true),
            after: shape(data_type, nullable),
            ddl: String::new(),
        };
        assert_eq!(
            change_sql(DriverKind::Postgres, &change("varchar(80)", false)).unwrap(),
            vec![
                "ALTER TABLE \"public\".\"orders\" ALTER COLUMN \"note\" TYPE varchar(80) USING \"note\"::varchar(80)",
                "ALTER TABLE \"public\".\"orders\" ALTER COLUMN \"note\" SET NOT NULL",
            ]
        );
        assert_eq!(
            change_sql(DriverKind::MySql, &change("varchar(80)", true)).unwrap(),
            vec!["ALTER TABLE `public`.`orders` MODIFY COLUMN `note` varchar(80) NULL"]
        );
        assert!(change_sql(DriverKind::Postgres, &change("int; DROP TABLE t", true)).is_err());
        assert!(change_sql(DriverKind::Sqlite, &change("integer", true)).is_err());
        assert!(change("integer", true).is_destructive());
    }
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;

    #[test]
    fn generated_sql_runs_on_sqlite() {
        let dir = std::env::temp_dir().join(format!("cryo-schema-edit-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("edit.db");
        let _ = std::fs::remove_file(&file);
        let changes = vec![
            SchemaChange::CreateTable {
                schema: String::new(),
                name: "invoices".into(),
                columns: vec![NewColumn {
                    name: "id".into(),
                    data_type: "integer".into(),
                    nullable: false,
                    primary_key: true,
                }],
            },
            SchemaChange::AddColumn {
                schema: String::new(),
                table: "invoices".into(),
                column: NewColumn {
                    name: "amount".into(),
                    data_type: "numeric(10,2)".into(),
                    nullable: true,
                    primary_key: false,
                },
            },
            SchemaChange::RenameColumn {
                schema: String::new(),
                table: "invoices".into(),
                from: "amount".into(),
                to: "total".into(),
            },
            SchemaChange::RenameTable {
                schema: String::new(),
                from: "invoices".into(),
                to: "bills".into(),
            },
            SchemaChange::DropColumn {
                schema: String::new(),
                table: "bills".into(),
                column: "total".into(),
            },
        ];
        let statements = changes_sql(DriverKind::Sqlite, &changes).unwrap();
        runtime::block_on(async {
            db::create_sqlite_file(&file).await.unwrap();
            let client = db::Client::connect(db::ConnectParams::sqlite(&file))
                .await
                .unwrap();
            let db_session = client.session().await.unwrap();
            for statement in &statements {
                let outcomes = db_session
                    .execute(
                        statement,
                        db::ExecuteOptions::default(),
                        db::CancelToken::new(),
                    )
                    .await
                    .unwrap();
                assert!(
                    outcomes.iter().all(|outcome| outcome.is_ok()),
                    "{statement}: {outcomes:?}"
                );
            }
            db_session.release().await;
            let outcomes = client
                .execute(
                    "SELECT id FROM bills",
                    db::ExecuteOptions::default(),
                    db::CancelToken::new(),
                )
                .await
                .unwrap();
            assert!(outcomes[0].is_ok());
            client.close().await;
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
