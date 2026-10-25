use std::collections::HashMap;

use sqlx::SqlitePool;

use super::model::{DatabaseContent, RawColumn, RawDatabase, RawRelation, RawSchema, RelationKind};
use crate::{error::DbError, params::Backend, sql::quote};

pub(crate) async fn databases(pool: &SqlitePool) -> Result<Vec<String>, DbError> {
    let rows: Vec<(i64, String, Option<String>)> = sqlx::query_as("PRAGMA database_list")
        .fetch_all(pool)
        .await
        .map_err(DbError::metadata)?;
    let mut names: Vec<String> = rows
        .into_iter()
        .map(|(_, name, _)| name)
        .filter(|name| name != "temp")
        .collect();
    if names.is_empty() {
        names.push(String::from("main"));
    }
    Ok(names)
}

fn stat_rows(stat: &str) -> Option<u64> {
    stat.split_whitespace().next()?.parse().ok()
}

async fn columns_bulk(
    pool: &SqlitePool,
    schema: &str,
) -> Result<Vec<(String, String, String, i64)>, sqlx::Error> {
    let statement = format!(
        "SELECT m.name, p.name, p.type, p.pk FROM {}.sqlite_master m \
         JOIN pragma_table_info(m.name, {}) p \
         WHERE m.type IN ('table', 'view') AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
         ORDER BY m.name, p.cid",
        quote::identifier(Backend::Sqlite, schema),
        quote::literal(Backend::Sqlite, schema)
    );
    sqlx::query_as(sqlx::AssertSqlSafe(statement))
        .fetch_all(pool)
        .await
}

async fn columns_each(
    pool: &SqlitePool,
    schema: &str,
    tables: &[String],
) -> Vec<(String, String, String, i64)> {
    let mut all = Vec::new();
    for table in tables {
        let statement = format!(
            "SELECT name, type, pk FROM pragma_table_info({}, {}) ORDER BY cid",
            quote::literal(Backend::Sqlite, table),
            quote::literal(Backend::Sqlite, schema)
        );
        let rows: Vec<(String, String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(statement))
            .fetch_all(pool)
            .await
            .unwrap_or_default();
        all.extend(
            rows.into_iter()
                .map(|(name, data_type, pk)| (table.clone(), name, data_type, pk)),
        );
    }
    all
}

pub(crate) async fn load(pool: &SqlitePool, schema: &str) -> Result<RawSchema, DbError> {
    let objects: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT type, name FROM {}.sqlite_master \
         WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name",
        quote::identifier(Backend::Sqlite, schema)
    )))
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;

    let stats: HashMap<String, u64> =
        sqlx::query_as::<_, (String, String)>(sqlx::AssertSqlSafe(format!(
            "SELECT tbl, stat FROM {}.sqlite_stat1",
            quote::identifier(Backend::Sqlite, schema)
        )))
        .fetch_all(pool)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(table, stat)| stat_rows(&stat).map(|rows| (table, rows)))
        .collect();

    let mut raw = RawSchema::named(schema);
    let mut index = HashMap::new();
    for (kind, name) in objects {
        let kind = if kind == "view" {
            RelationKind::View
        } else {
            RelationKind::Table
        };
        index.insert(name.clone(), raw.relations.len());
        raw.relations.push(RawRelation {
            rows: (kind == RelationKind::Table)
                .then(|| stats.get(&name).copied())
                .flatten(),
            name,
            kind,
            columns: Vec::new(),
        });
    }

    let columns = match columns_bulk(pool, schema).await {
        Ok(columns) => columns,
        Err(_) => {
            let names: Vec<String> = raw.relations.iter().map(|r| r.name.clone()).collect();
            columns_each(pool, schema, &names).await
        }
    };
    for (table, name, data_type, pk) in columns {
        if let Some(position) = index.get(&table) {
            raw.relations[*position].columns.push(RawColumn {
                name,
                data_type,
                primary: pk > 0,
            });
        }
    }
    Ok(raw)
}

pub(crate) async fn catalog(pool: &SqlitePool) -> Result<Vec<RawDatabase>, DbError> {
    let mut databases = Vec::new();
    for name in self::databases(pool).await? {
        let schema = load(pool, &name).await?;
        databases.push(RawDatabase {
            name,
            content: Some(DatabaseContent::Flat(schema)),
        });
    }
    Ok(databases)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_stat1_starts_with_the_row_count() {
        assert_eq!(stat_rows("1200 3 1"), Some(1200));
        assert_eq!(stat_rows(""), None);
    }
}
