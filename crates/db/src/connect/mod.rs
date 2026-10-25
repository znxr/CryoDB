mod mysql;
pub(crate) mod options;
mod postgres;
mod sqlite;
mod tls;

use std::time::Duration;

pub use sqlite::create_sqlite_file;

use crate::{
    error::DbError,
    params::{Backend, ConnectParams},
    pool::Pool,
};

pub(crate) const POOL_MAX_CONNECTIONS: u32 = 3;
pub(crate) const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const POOL_MAX_LIFETIME: Duration = Duration::from_secs(600);
pub(crate) const STATEMENT_CACHE_CAPACITY: usize = 32;

pub(crate) async fn open(params: &ConnectParams) -> Result<Pool, DbError> {
    let backend = params.backend()?;
    let limit = params.connect_timeout.max(Duration::from_secs(1));
    let connecting = async {
        match backend {
            Backend::Postgres => postgres::connect(params).await.map(Pool::Postgres),
            Backend::MySql => mysql::connect(params).await.map(Pool::MySql),
            Backend::Sqlite => sqlite::connect(params).await.map(Pool::Sqlite),
        }
    };
    match tokio::time::timeout(limit, connecting).await {
        Ok(result) => result,
        Err(_) => Err(DbError::ConnectTimeout {
            driver: params.driver.name(),
            seconds: limit.as_secs(),
        }),
    }
}
