pub(crate) mod common;
mod mysql;
mod pg_ddl;
mod postgres;
mod sqlite;
mod sqlite_parse;

use domain::TableStructure;

use crate::{error::DbError, pool::Pool};

pub(crate) async fn load(
    pool: &Pool,
    schema: &str,
    table: &str,
) -> Result<TableStructure, DbError> {
    match pool {
        Pool::Postgres(pool) => postgres::load(pool, schema, table).await,
        Pool::MySql(pool) => mysql::load(pool, schema, table).await,
        Pool::Sqlite(pool) => sqlite::load(pool, schema, table).await,
    }
}
