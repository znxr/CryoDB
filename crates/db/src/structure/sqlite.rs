use std::sync::Arc;

use domain::{
    ColumnDefinition, ConnectionId, ConstraintDefinition, ConstraintKind, ForeignKeyDefinition,
    IndexDefinition, TableKind, TableStructure, TriggerDefinition,
};
use sqlx::SqlitePool;

use super::{
    common::{
        NOT_APPLICABLE, empty_stats, link_keys, names, referential_action, unique_constraint,
    },
    sqlite_parse::{parse_checks, parse_trigger},
};
use crate::{error::DbError, format::pretty_size, params::Backend, sql::quote};

type ColumnRow = (i64, String, String, i64, Option<String>, i64, i64);
type IndexListRow = (i64, String, i64, String, i64);
type ForeignKeyRow = (i64, i64, String, String, Option<String>, String, String);

fn lit(value: &str) -> String {
    quote::literal(Backend::Sqlite, value)
}

async fn dbstat_size(pool: &SqlitePool, schema: &str, objects: &[String]) -> Option<u64> {
    if objects.is_empty() {
        return Some(0);
    }
    let list = objects
        .iter()
        .map(|name| lit(name))
        .collect::<Vec<_>>()
        .join(", ");
    let statement = format!(
        "SELECT COALESCE(SUM(pgsize), 0) FROM dbstat({}) WHERE name IN ({list})",
        lit(schema)
    );
    sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(statement))
        .fetch_one(pool)
        .await
        .ok()
        .and_then(|size| u64::try_from(size).ok())
}

pub(crate) async fn load(
    pool: &SqlitePool,
    schema: &str,
    table: &str,
) -> Result<TableStructure, DbError> {
    let master = quote::identifier(Backend::Sqlite, schema);
    let (object_type, table_sql): (String, Option<String>) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT type, sql FROM {master}.sqlite_master WHERE name = ? AND type IN ('table', 'view')"
    )))
    .bind(table)
    .fetch_optional(pool)
    .await
    .map_err(DbError::metadata)?
    .ok_or_else(|| DbError::NotFound(format!("Table {schema}.{table}")))?;
    let kind = if object_type == "view" {
        TableKind::View
    } else {
        TableKind::Table
    };
    let table_sql = table_sql.unwrap_or_default();

    let column_rows: Vec<ColumnRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT cid, name, type, \"notnull\", dflt_value, pk, hidden FROM pragma_table_xinfo({}, {}) ORDER BY cid",
        lit(table),
        lit(schema)
    )))
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;
    let mut primary_columns: Vec<(i64, String)> = Vec::new();
    let mut columns: Vec<ColumnDefinition> = Vec::new();
    for (cid, name, data_type, not_null, default, pk, hidden) in column_rows {
        if hidden == 1 {
            continue;
        }
        if pk > 0 {
            primary_columns.push((pk, name.clone()));
        }
        columns.push(ColumnDefinition {
            position: u16::try_from(cid + 1).unwrap_or(u16::MAX),
            name: name.into(),
            data_type: data_type.into(),
            nullable: not_null == 0 && pk == 0,
            default: default.map(Into::into),
            primary_key: pk > 0,
            unique: false,
            foreign_key: None,
            comment: None,
        });
    }
    primary_columns.sort();

    let index_rows: Vec<IndexListRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT seq, name, \"unique\", origin, partial FROM pragma_index_list({}, {})",
        lit(table),
        lit(schema)
    )))
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let mut indexes: Vec<IndexDefinition> = Vec::new();
    let mut index_names: Vec<String> = Vec::new();
    for (_, name, unique, origin, _) in &index_rows {
        let keys: Vec<(i64, Option<String>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT seqno, name FROM pragma_index_info({}, {}) ORDER BY seqno",
            lit(name),
            lit(schema)
        )))
        .fetch_all(pool)
        .await
        .unwrap_or_default();
        index_names.push(name.clone());
        indexes.push(IndexDefinition {
            name: name.as_str().into(),
            columns: names(
                keys.into_iter()
                    .map(|(_, column)| column.unwrap_or_else(|| String::from("(expression)"))),
            ),
            unique: *unique != 0,
            primary: origin == "pk",
            method: "btree".into(),
            size: NOT_APPLICABLE.into(),
            scans: 0,
        });
    }
    if !primary_columns.is_empty() && !indexes.iter().any(|index| index.primary) {
        indexes.insert(
            0,
            IndexDefinition {
                name: format!("{table}_rowid").into(),
                columns: names(primary_columns.iter().map(|(_, name)| name.clone())),
                unique: true,
                primary: true,
                method: "rowid".into(),
                size: NOT_APPLICABLE.into(),
                scans: 0,
            },
        );
    }

    let foreign_rows: Vec<ForeignKeyRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT id, seq, \"table\", \"from\", \"to\", on_update, on_delete FROM pragma_foreign_key_list({}, {}) ORDER BY id, seq",
        lit(table),
        lit(schema)
    )))
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let mut foreign_keys: Vec<ForeignKeyDefinition> = Vec::new();
    let mut current_id = None;
    for (id, _, target, from, to, on_update, on_delete) in foreign_rows {
        if current_id != Some(id) {
            current_id = Some(id);
            foreign_keys.push(ForeignKeyDefinition {
                name: format!("{table}_{from}_fkey").into(),
                columns: Vec::new(),
                references_table: target.as_str().into(),
                references_columns: Vec::new(),
                on_delete: referential_action(&on_delete),
                on_update: referential_action(&on_update),
            });
        }
        if let Some(key) = foreign_keys.last_mut() {
            key.columns.push(from.into());
            key.references_columns
                .push(to.unwrap_or_else(|| String::from("rowid")).into());
        }
    }
    link_keys(&mut columns, &indexes, &foreign_keys, schema);

    let mut constraints: Vec<ConstraintDefinition> = index_rows
        .iter()
        .filter(|row| row.3 == "u")
        .filter_map(|row| indexes.iter().find(|index| *index.name == *row.1))
        .map(|index| unique_constraint(&index.name, &index.columns))
        .collect();
    constraints.extend(
        parse_checks(&table_sql)
            .into_iter()
            .enumerate()
            .map(|(number, check)| ConstraintDefinition {
                name: check
                    .name
                    .unwrap_or_else(|| format!("{table}_check{}", number + 1))
                    .into(),
                kind: ConstraintKind::Check,
                definition: format!("CHECK ({})", check.expression).into(),
            }),
    );

    let trigger_rows: Vec<(String, Option<String>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT name, sql FROM {master}.sqlite_master WHERE type = 'trigger' AND tbl_name = ? ORDER BY name"
    )))
    .bind(table)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let triggers: Vec<TriggerDefinition> = trigger_rows
        .iter()
        .map(|(name, sql)| {
            let parsed = parse_trigger(sql.as_deref().unwrap_or_default());
            TriggerDefinition {
                name: name.as_str().into(),
                timing: parsed.timing,
                events: names(parsed.events),
                function: parsed.body.into(),
                enabled: true,
            }
        })
        .collect();

    let index_sql: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT sql FROM {master}.sqlite_master WHERE type = 'index' AND tbl_name = ? AND sql IS NOT NULL ORDER BY name"
    )))
    .bind(table)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let mut sections = vec![format!("{};", table_sql.trim().trim_end_matches(';'))];
    if !index_sql.is_empty() {
        sections.push(
            index_sql
                .iter()
                .map(|sql| format!("{};", sql.trim_end_matches(';')))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    sections.extend(
        trigger_rows
            .iter()
            .filter_map(|(_, sql)| sql.as_ref())
            .map(|sql| format!("{};", sql.trim().trim_end_matches(';'))),
    );

    let rows = if kind == TableKind::Table {
        let counted = format!(
            "SELECT COUNT(*) FROM {}",
            quote::qualified(Backend::Sqlite, schema, table)
        );
        sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(counted))
            .fetch_one(pool)
            .await
            .ok()
            .and_then(|count| u64::try_from(count).ok())
            .unwrap_or(0)
    } else {
        0
    };
    let mut stats = empty_stats(rows, NOT_APPLICABLE);
    if kind == TableKind::Table
        && let (Some(table_bytes), Some(index_bytes)) = (
            dbstat_size(pool, schema, &[table.to_owned()]).await,
            dbstat_size(pool, schema, &index_names).await,
        )
    {
        stats.total_size = pretty_size(table_bytes + index_bytes).into();
        stats.table_size = pretty_size(table_bytes).into();
        stats.index_size = pretty_size(index_bytes).into();
    }

    Ok(TableStructure {
        connection: ConnectionId(0),
        schema: schema.into(),
        name: table.into(),
        kind,
        owner: NOT_APPLICABLE.into(),
        comment: None::<Arc<str>>,
        columns,
        indexes,
        foreign_keys,
        constraints,
        triggers,
        stats,
        ddl: sections.join("\n\n").into(),
    })
}
