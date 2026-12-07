use std::path::{Path, PathBuf};

use sqlx::{
    Executor, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

use super::{
    POOL_IDLE_TIMEOUT, POOL_MAX_CONNECTIONS, POOL_MAX_LIFETIME, STATEMENT_CACHE_CAPACITY,
    options::is_setting_name,
};
use crate::{error::DbError, params::ConnectParams};

async fn resolve(params: &ConnectParams) -> Result<PathBuf, DbError> {
    let path = params
        .file
        .clone()
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| DbError::InvalidConfig(String::from("SQLite file is required.")))?;
    let metadata = tokio::fs::metadata(&path).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            DbError::InvalidConfig(format!(
                "SQLite file could not be found: {}",
                path.display()
            ))
        } else {
            crate::error::classify_connect_message(params.driver, &error.to_string())
        }
    })?;
    if !metadata.is_file() {
        return Err(DbError::InvalidConfig(String::from(
            "SQLite path must point to a file.",
        )));
    }
    Ok(tokio::fs::canonicalize(&path).await.unwrap_or(path))
}

pub(crate) async fn connect(params: &ConnectParams) -> Result<SqlitePool, DbError> {
    let path = resolve(params).await?;
    let mut options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(false)
        .read_only(params.read_only)
        .foreign_keys(true)
        .statement_cache_capacity(STATEMENT_CACHE_CAPACITY);
    for (key, value) in &params.options {
        let key = key.trim();
        if is_setting_name(key) && !key.eq_ignore_ascii_case("query_only") {
            options = options.pragma(key.to_owned(), value.trim().to_owned());
        }
    }
    let startup = params.startup_statements();
    SqlitePoolOptions::new()
        .max_connections(POOL_MAX_CONNECTIONS)
        .min_connections(0)
        .acquire_timeout(params.connect_timeout)
        .idle_timeout(POOL_IDLE_TIMEOUT)
        .max_lifetime(POOL_MAX_LIFETIME)
        .after_connect(move |conn, _| {
            let startup = startup.clone();
            Box::pin(async move {
                for statement in startup {
                    conn.execute(sqlx::AssertSqlSafe(statement)).await?;
                }
                Ok(())
            })
        })
        .connect_with(options)
        .await
        .map_err(|error| DbError::connect(params.driver, &error))
}

pub async fn create_sqlite_file(path: &Path) -> Result<PathBuf, DbError> {
    if path.as_os_str().is_empty() {
        return Err(DbError::InvalidConfig(String::from(
            "SQLite file path is required.",
        )));
    }
    if tokio::fs::try_exists(path).await.unwrap_or(false) {
        return Err(DbError::InvalidConfig(String::from(
            "SQLite file already exists.",
        )));
    }
    let io = |error: std::io::Error| DbError::Other(error.to_string());
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        tokio::fs::create_dir_all(parent).await.map_err(io)?;
    }
    tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .await
        .map_err(io)?;
    Ok(tokio::fs::canonicalize(path)
        .await
        .unwrap_or_else(|_| path.to_path_buf()))
}
