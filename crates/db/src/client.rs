use std::{
    fmt,
    sync::Arc,
    time::{Duration, Instant},
};

use domain::{DriverKind, SchemaObject, TableStructure};
use sqlx::Row;

use crate::{
    cancel::CancelToken,
    catalog::{self, IdAllocator},
    connect,
    error::DbError,
    execute::{self, Context},
    explain::{self, Plan},
    meta::{bounded, my_text},
    outcome::{ExecuteOptions, Output, StatementOutcome},
    params::{Backend, ConnectParams},
    pool::{Lease, Pool},
    session::Session,
    sql::{self, quote},
    structure, version,
    version::ServerVersion,
};

struct Inner {
    pool: Pool,
    driver: DriverKind,
    read_only: bool,
    database: Option<String>,
    endpoint: String,
    ids: IdAllocator,
}

#[derive(Clone)]
pub struct Client(Arc<Inner>);

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("driver", &self.0.driver)
            .field("endpoint", &self.0.endpoint)
            .field("database", &self.0.database)
            .field("read_only", &self.0.read_only)
            .finish()
    }
}

impl Client {
    pub async fn connect(params: ConnectParams) -> Result<Self, DbError> {
        let pool = connect::open(&params).await?;
        Ok(Self(Arc::new(Inner {
            pool,
            driver: params.driver,
            read_only: params.read_only,
            database: params.database_name().map(str::to_owned),
            endpoint: params.endpoint(),
            ids: IdAllocator::default(),
        })))
    }

    pub fn driver(&self) -> DriverKind {
        self.0.driver
    }

    pub fn is_read_only(&self) -> bool {
        self.0.read_only
    }

    pub fn endpoint(&self) -> &str {
        &self.0.endpoint
    }

    pub fn default_database(&self) -> Option<&str> {
        self.0.database.as_deref()
    }

    pub fn default_schema(&self) -> &str {
        match self.0.pool.backend() {
            Backend::Postgres => "public",
            Backend::MySql => self.0.database.as_deref().unwrap_or_default(),
            Backend::Sqlite => "main",
        }
    }

    pub fn is_closed(&self) -> bool {
        self.0.pool.is_closed()
    }

    pub(crate) fn pool(&self) -> &Pool {
        &self.0.pool
    }

    pub(crate) fn context(&self, pooled: bool) -> Context<'_> {
        Context {
            pool: &self.0.pool,
            driver: self.0.driver,
            connection_read_only: self.0.read_only,
            pooled,
        }
    }

    pub async fn ping(&self) -> Result<Duration, DbError> {
        let started = Instant::now();
        let mut conn = self.0.pool.acquire().await?;
        execute::statement::simple(&mut conn, "SELECT 1")
            .await
            .map_err(DbError::metadata)?;
        Ok(started.elapsed())
    }

    pub async fn server_version(&self) -> Result<ServerVersion, DbError> {
        let raw: String = match &self.0.pool {
            Pool::Postgres(pool) => sqlx::query_scalar("SELECT version()").fetch_one(pool).await,
            Pool::MySql(pool) => sqlx::query("SELECT VERSION()")
                .fetch_one(pool)
                .await
                .map(|row| my_text(&row, 0)),
            Pool::Sqlite(pool) => {
                sqlx::query_scalar("SELECT sqlite_version()")
                    .fetch_one(pool)
                    .await
            }
        }
        .map_err(DbError::metadata)?;
        Ok(version::parse(self.0.driver, &raw))
    }

    pub async fn databases(&self) -> Result<Vec<Arc<str>>, DbError> {
        let names = bounded("Database list load", async {
            match &self.0.pool {
                Pool::Postgres(pool) => catalog::postgres::databases(pool).await,
                Pool::MySql(pool) => catalog::mysql::databases(pool).await,
                Pool::Sqlite(pool) => catalog::sqlite::databases(pool).await,
            }
        })
        .await?;
        Ok(names.into_iter().map(Arc::from).collect())
    }

    pub async fn catalog(&self, database: Option<&str>) -> Result<Vec<SchemaObject>, DbError> {
        bounded(
            "Catalog load",
            catalog::load(&self.0.pool, &self.0.ids, database, self.default_database()),
        )
        .await
    }

    pub async fn structure(&self, schema: &str, table: &str) -> Result<TableStructure, DbError> {
        let schema = match schema.trim() {
            "" => self.default_schema(),
            given => given,
        };
        bounded(
            "Table structure load",
            structure::load(&self.0.pool, schema, table),
        )
        .await
    }

    pub async fn completion_columns(
        &self,
        schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<Arc<str>>, DbError> {
        let names: Vec<String> = bounded("Column suggestion load", async {
            match &self.0.pool {
                Pool::Postgres(pool) => sqlx::query_scalar(
                    "SELECT a.attname::text FROM pg_attribute a \
                     JOIN pg_class c ON c.oid = a.attrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
                     WHERE n.nspname = COALESCE($1, current_schema()) AND c.relname = $2 \
                     AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum",
                )
                .bind(schema)
                .bind(table)
                .fetch_all(pool)
                .await,
                Pool::MySql(pool) => sqlx::query(
                    "SELECT column_name FROM information_schema.columns \
                     WHERE table_schema = COALESCE(?, DATABASE()) AND table_name = ? ORDER BY ordinal_position",
                )
                .bind(schema)
                .bind(table)
                .fetch_all(pool)
                .await
                .map(|rows| rows.iter().map(|row| my_text(row, 0)).collect()),
                Pool::Sqlite(pool) => sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT name FROM pragma_table_info({}, {}) ORDER BY cid",
                    quote::literal(Backend::Sqlite, table),
                    quote::literal(Backend::Sqlite, schema.unwrap_or("main"))
                )))
                .fetch_all(pool)
                .await
                .map(|rows| rows.iter().filter_map(|row| row.try_get(0).ok()).collect()),
            }
            .map_err(DbError::metadata)
        })
        .await?;
        Ok(names.into_iter().map(Arc::from).collect())
    }

    pub async fn execute(
        &self,
        sql: &str,
        options: ExecuteOptions,
        cancel: CancelToken,
    ) -> Result<Vec<StatementOutcome>, DbError> {
        let mut lease = Lease::new(self.0.pool.acquire().await?);
        let run =
            execute::run_script(lease.conn(), &self.context(true), sql, &options, &cancel).await;
        lease.finish(run.as_ref().is_ok_and(|run| run.poisoned));
        run.map(|run| run.outcomes)
    }

    pub async fn session(&self) -> Result<Session, DbError> {
        let conn = self.0.pool.acquire().await?;
        Ok(Session::new(self.clone(), conn))
    }

    pub async fn explain(&self, sql: &str) -> Result<Plan, DbError> {
        let statement = sql::split_statements(sql)
            .into_iter()
            .next()
            .ok_or(DbError::EmptyQuery)?;
        let body = statement.executable();
        let options = ExecuteOptions {
            row_limit: Some(10_000),
            collect_warnings: false,
            ..ExecuteOptions::read_only()
        };
        let backend = self.0.pool.backend();
        let attempts: Vec<String> = match backend {
            Backend::Postgres => vec![format!("EXPLAIN {body}")],
            Backend::MySql => vec![
                format!("EXPLAIN FORMAT=TREE {body}"),
                format!("EXPLAIN {body}"),
            ],
            Backend::Sqlite => vec![format!("EXPLAIN QUERY PLAN {body}")],
        };
        let mut last_error = DbError::EmptyQuery;
        for (attempt, text) in attempts.iter().enumerate() {
            let outcomes = self
                .execute(text, options.clone(), CancelToken::new())
                .await?;
            let Some(outcome) = outcomes.into_iter().next() else {
                continue;
            };
            match outcome.output {
                Ok(Output::Rows(rows)) => {
                    let text = match backend {
                        Backend::Postgres => explain::single_column_text(&rows),
                        Backend::MySql if attempt == 0 => explain::single_column_text(&rows),
                        Backend::MySql => explain::render_table(&rows),
                        Backend::Sqlite => explain::render_sqlite_plan(&sqlite_nodes(&rows)),
                    };
                    return Ok(Plan {
                        text: text.into(),
                        rows,
                    });
                }
                Ok(Output::Affected(_)) => {}
                Err(error) => last_error = error,
            }
        }
        Err(last_error)
    }

    pub async fn close(&self) {
        self.0.pool.close().await;
    }
}

fn sqlite_nodes(rows: &crate::result::QueryResult) -> Vec<(i64, i64, String)> {
    rows.rows()
        .iter()
        .filter_map(|row| {
            let number = |index: usize| match row.get(index)? {
                domain::Value::Int(value) => Some(*value),
                _ => None,
            };
            Some((number(0)?, number(1)?, explain::value_text(row.get(3)?)))
        })
        .collect()
}
