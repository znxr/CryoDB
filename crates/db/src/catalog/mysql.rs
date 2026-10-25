use std::collections::HashMap;

use sqlx::MySqlPool;

use super::model::{
    DatabaseContent, RawColumn, RawDatabase, RawRelation, RawRoutine, RawSchema, RawSequence,
    RelationKind,
};
use crate::{
    error::DbError,
    meta::{my_number, my_text},
};

pub(crate) const SYSTEM_DATABASES: &[&str] = &["information_schema", "performance_schema", "sys"];

pub(crate) async fn databases(pool: &MySqlPool) -> Result<Vec<String>, DbError> {
    let rows =
        sqlx::query("SELECT schema_name FROM information_schema.schemata ORDER BY schema_name")
            .fetch_all(pool)
            .await
            .map_err(DbError::metadata)?;
    Ok(rows.iter().map(|row| my_text(row, 0)).collect())
}

pub(crate) async fn current_database(pool: &MySqlPool) -> Option<String> {
    let row = sqlx::query("SELECT DATABASE()")
        .fetch_one(pool)
        .await
        .ok()?;
    crate::meta::my_opt_text(&row, 0).filter(|name| !name.is_empty())
}

pub(crate) async fn load(pool: &MySqlPool, database: &str) -> Result<RawSchema, DbError> {
    let mut schema = RawSchema::named(database);
    let tables = sqlx::query(
        "SELECT table_name, table_type, table_rows FROM information_schema.tables \
         WHERE table_schema = ? ORDER BY table_name",
    )
    .bind(database)
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;
    let mut index: HashMap<String, usize> = HashMap::new();
    for row in &tables {
        let name = my_text(row, 0);
        let kind = my_text(row, 1).to_ascii_uppercase();
        if kind == "SEQUENCE" {
            schema.sequences.push(RawSequence {
                name,
                data_type: String::from("bigint"),
            });
            continue;
        }
        let kind = if kind.contains("VIEW") {
            RelationKind::View
        } else {
            RelationKind::Table
        };
        index.insert(name.clone(), schema.relations.len());
        schema.relations.push(RawRelation {
            name,
            kind,
            rows: (kind == RelationKind::Table)
                .then(|| my_number::<u64>(row, 2))
                .flatten(),
            columns: Vec::new(),
        });
    }

    let columns = sqlx::query(
        "SELECT table_name, column_name, column_type, column_key FROM information_schema.columns \
         WHERE table_schema = ? ORDER BY table_name, ordinal_position",
    )
    .bind(database)
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;
    for row in &columns {
        if let Some(position) = index.get(&my_text(row, 0)) {
            schema.relations[*position].columns.push(RawColumn {
                name: my_text(row, 1),
                data_type: my_text(row, 2),
                primary: my_text(row, 3).eq_ignore_ascii_case("PRI"),
            });
        }
    }

    let parameters = sqlx::query(
        "SELECT specific_name, data_type FROM information_schema.parameters \
         WHERE specific_schema = ? AND ordinal_position > 0 \
         ORDER BY specific_name, ordinal_position",
    )
    .bind(database)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let mut signatures: HashMap<String, Vec<String>> = HashMap::new();
    for row in &parameters {
        signatures
            .entry(my_text(row, 0))
            .or_default()
            .push(my_text(row, 1));
    }
    let routines = sqlx::query(
        "SELECT routine_name, specific_name FROM information_schema.routines \
         WHERE routine_schema = ? ORDER BY routine_name",
    )
    .bind(database)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    for row in &routines {
        let signature = signatures
            .get(&my_text(row, 1))
            .map(|types| types.join(", "))
            .unwrap_or_default();
        schema.routines.push(RawRoutine {
            name: my_text(row, 0),
            signature,
        });
    }
    Ok(schema)
}

pub(crate) async fn catalog(
    pool: &MySqlPool,
    requested: Option<&str>,
    fallback: Option<&str>,
) -> Result<Vec<RawDatabase>, DbError> {
    let names: Vec<String> = databases(pool)
        .await?
        .into_iter()
        .filter(|name| !SYSTEM_DATABASES.contains(&name.to_ascii_lowercase().as_str()))
        .collect();
    let target = match requested.or(fallback) {
        Some(name) => Some(name.to_owned()),
        None => current_database(pool).await,
    };
    let mut databases = Vec::with_capacity(names.len());
    for name in names {
        let content = if target.as_deref() == Some(name.as_str()) {
            Some(DatabaseContent::Flat(load(pool, &name).await?))
        } else {
            None
        };
        databases.push(RawDatabase { name, content });
    }
    Ok(databases)
}
