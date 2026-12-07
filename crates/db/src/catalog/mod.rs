pub(crate) mod ids;
pub(crate) mod model;
pub(crate) mod mysql;
pub(crate) mod postgres;
pub(crate) mod sqlite;
pub(crate) mod tree;

use domain::SchemaObject;

pub(crate) use ids::IdAllocator;
pub use tree::{GROUP_FUNCTIONS, GROUP_SEQUENCES, GROUP_TABLES, GROUP_VIEWS};

use crate::{error::DbError, pool::Pool};

pub(crate) async fn load(
    pool: &Pool,
    ids: &IdAllocator,
    requested: Option<&str>,
    fallback: Option<&str>,
) -> Result<Vec<SchemaObject>, DbError> {
    let raw = match pool {
        Pool::Postgres(pool) => postgres::catalog(pool).await?,
        Pool::MySql(pool) => mysql::catalog(pool, requested, fallback).await?,
        Pool::Sqlite(pool) => sqlite::catalog(pool).await?,
    };
    Ok(tree::build(&mut ids.lock(), raw))
}
