use std::collections::HashMap;

use sqlx::PgPool;

use super::model::{
    DatabaseContent, RawColumn, RawDatabase, RawRelation, RawRoutine, RawSchema, RawSequence,
    RelationKind,
};
use crate::error::DbError;

pub(crate) const USER_SCHEMAS: &str = "(n.nspname NOT LIKE 'pg\\_%' AND n.nspname NOT IN ('information_schema', 'crdb_internal', 'pg_extension'))";

pub(crate) async fn databases(pool: &PgPool) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar(
        "SELECT datname::text FROM pg_database WHERE datallowconn AND NOT datistemplate ORDER BY datname",
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)
}

pub(crate) async fn current_database(pool: &PgPool) -> Result<String, DbError> {
    sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(pool)
        .await
        .map_err(DbError::metadata)
}

fn relation_kind(code: &str) -> Option<RelationKind> {
    match code {
        "r" | "p" | "f" => Some(RelationKind::Table),
        "v" => Some(RelationKind::View),
        "m" => Some(RelationKind::MaterializedView),
        _ => None,
    }
}

fn row_estimate(value: Option<f64>) -> Option<u64> {
    value
        .filter(|rows| rows.is_finite() && *rows >= 0.0)
        .map(|rows| rows.round() as u64)
}

async fn relations(pool: &PgPool) -> Result<Vec<(String, String, String, Option<f64>)>, DbError> {
    let partitioned = format!(
        "SELECT n.nspname::text, c.relname::text, c.relkind::text, c.reltuples::float8 \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S') AND NOT c.relispartition AND {USER_SCHEMAS} \
         ORDER BY 1, 2"
    );
    match sqlx::query_as(sqlx::AssertSqlSafe(partitioned))
        .fetch_all(pool)
        .await
    {
        Ok(rows) => Ok(rows),
        Err(_) => sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT n.nspname::text, c.relname::text, c.relkind::text, c.reltuples::float8 \
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S') AND {USER_SCHEMAS} ORDER BY 1, 2"
        )))
        .fetch_all(pool)
        .await
        .map_err(DbError::metadata),
    }
}

pub(crate) async fn load(pool: &PgPool) -> Result<Vec<RawSchema>, DbError> {
    let mut schemas: Vec<RawSchema> =
        sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!(
            "SELECT n.nspname::text FROM pg_namespace n WHERE {USER_SCHEMAS} \
         ORDER BY CASE WHEN n.nspname = 'public' THEN 0 ELSE 1 END, n.nspname"
        )))
        .fetch_all(pool)
        .await
        .map_err(DbError::metadata)?
        .into_iter()
        .map(RawSchema::named)
        .collect();
    let mut schema_index: HashMap<String, usize> = schemas
        .iter()
        .enumerate()
        .map(|(index, schema)| (schema.name.clone(), index))
        .collect();
    let mut schema_slot = |schemas: &mut Vec<RawSchema>, name: &str| -> usize {
        *schema_index.entry(name.to_owned()).or_insert_with(|| {
            schemas.push(RawSchema::named(name));
            schemas.len() - 1
        })
    };

    let mut relation_index: HashMap<(String, String), (usize, usize)> = HashMap::new();
    let mut sequences: Vec<(usize, String)> = Vec::new();
    for (schema, name, kind, rows) in relations(pool).await? {
        let slot = schema_slot(&mut schemas, &schema);
        if kind == "S" {
            sequences.push((slot, name));
            continue;
        }
        let Some(kind) = relation_kind(&kind) else {
            continue;
        };
        let relations = &mut schemas[slot].relations;
        relation_index.insert((schema, name.clone()), (slot, relations.len()));
        relations.push(RawRelation {
            name,
            kind,
            rows: (kind != RelationKind::View)
                .then(|| row_estimate(rows))
                .flatten(),
            columns: Vec::new(),
        });
    }

    let columns: Vec<(String, String, String, String, bool)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT n.nspname::text, c.relname::text, a.attname::text, format_type(a.atttypid, a.atttypmod), \
         COALESCE(a.attnum = ANY(pk.indkey), false) \
         FROM pg_attribute a \
         JOIN pg_class c ON c.oid = a.attrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         LEFT JOIN pg_index pk ON pk.indrelid = c.oid AND pk.indisprimary \
         WHERE a.attnum > 0 AND NOT a.attisdropped AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND {USER_SCHEMAS} \
         ORDER BY n.nspname, c.relname, a.attnum"
    )))
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;
    for (schema, relation, name, data_type, primary) in columns {
        if let Some((slot, index)) = relation_index.get(&(schema, relation)) {
            schemas[*slot].relations[*index].columns.push(RawColumn {
                name,
                data_type,
                primary,
            });
        }
    }

    let routines: Vec<(String, String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT n.nspname::text, p.proname::text, COALESCE(pg_get_function_identity_arguments(p.oid), '') \
         FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
         WHERE {USER_SCHEMAS} AND NOT EXISTS ( \
           SELECT 1 FROM pg_depend d WHERE d.objid = p.oid AND d.deptype = 'e') \
         ORDER BY 1, 2, 3"
    )))
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    for (schema, name, signature) in routines {
        let slot = schema_slot(&mut schemas, &schema);
        schemas[slot].routines.push(RawRoutine { name, signature });
    }

    let sequence_types: HashMap<(usize, String), String> =
        sqlx::query_as::<_, (String, String, String)>(sqlx::AssertSqlSafe(format!(
            "SELECT n.nspname::text, c.relname::text, format_type(s.seqtypid, NULL) \
             FROM pg_sequence s JOIN pg_class c ON c.oid = s.seqrelid \
             JOIN pg_namespace n ON n.oid = c.relnamespace WHERE {USER_SCHEMAS}"
        )))
        .fetch_all(pool)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(schema, name, data_type)| {
            schema_index_lookup(&schemas, &schema).map(|slot| ((slot, name), data_type))
        })
        .collect();
    for (slot, name) in sequences {
        let data_type = sequence_types
            .get(&(slot, name.clone()))
            .cloned()
            .unwrap_or_else(|| String::from("bigint"));
        schemas[slot]
            .sequences
            .push(RawSequence { name, data_type });
    }
    Ok(schemas)
}

fn schema_index_lookup(schemas: &[RawSchema], name: &str) -> Option<usize> {
    schemas.iter().position(|schema| schema.name == name)
}

pub(crate) async fn catalog(pool: &PgPool) -> Result<Vec<RawDatabase>, DbError> {
    let current = current_database(pool).await?;
    let mut names = databases(pool).await.unwrap_or_default();
    if !names.contains(&current) {
        names.insert(0, current.clone());
    }
    let mut schemas = Some(load(pool).await?);
    Ok(names
        .into_iter()
        .map(|name| {
            if name == current {
                RawDatabase {
                    name,
                    content: schemas.take().map(DatabaseContent::Schemas),
                }
            } else {
                RawDatabase::unloaded(name)
            }
        })
        .collect())
}
