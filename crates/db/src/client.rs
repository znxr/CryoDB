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
    native,
    outcome::{ExecuteOptions, Output, StatementOutcome},
    params::{Backend, ConnectParams},
    pool::{Lease, Pool},
    session::Session,
    sql::{self, quote},
    structure, version,
    version::ServerVersion,
};

pub(crate) enum Engine {
    Sql(Pool),
    Native(Box<native::Driver>),
}

struct Inner {
    engine: Engine,
    driver: DriverKind,
    read_only: bool,
    database: Option<String>,
    endpoint: String,
    ids: IdAllocator,
    tunnel_warning: Option<String>,
    _tunnel: Option<crate::tunnel::Tunnel>,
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

fn tunnel_socket_name(params: &ConnectParams, port: u16) -> Option<String> {
    if params.ssl_mode != crate::params::SslMode::VerifyFull || native::supports(params.driver) {
        return None;
    }
    match params.driver {
        DriverKind::Postgres | DriverKind::CockroachDb => Some(format!(".s.PGSQL.{port}")),
        DriverKind::MySql | DriverKind::MariaDb => Some(String::from("mysql.sock")),
        _ => None,
    }
}

fn dials_tunnel_itself(params: &ConnectParams) -> bool {
    match params.driver {
        DriverKind::SqlServer => params.ssl_mode.verifies_certificate(),
        DriverKind::Redis => params.ssl_mode == crate::params::SslMode::VerifyFull,
        DriverKind::ClickHouse => {
            let host = params.host_name();
            params.ssl_mode == crate::params::SslMode::VerifyFull
                && !host.contains("://")
                && host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_err()
        }
        _ => false,
    }
}

impl Client {
    pub async fn connect(mut params: ConnectParams) -> Result<Self, DbError> {
        crate::auth::prepare(&mut params).await?;
        let endpoint = params.endpoint();
        let tunnel = match params.ssh.take() {
            Some(ssh) => {
                let target_host = params.host_name().to_string();
                let Some(target_port) = params.effective_port() else {
                    return Err(DbError::InvalidConfig(String::from(
                        "Set the database port to connect through an SSH tunnel.",
                    )));
                };
                params.tunneled = true;
                let socket_name = tunnel_socket_name(&params, target_port);
                let tunnel = crate::tunnel::open(
                    &ssh,
                    &target_host,
                    target_port,
                    params.connect_timeout,
                    socket_name.as_deref(),
                )
                .await?;
                match tunnel.socket.clone() {
                    Some(path) => {
                        params.host = target_host;
                        params.port = Some(target_port);
                        params.tunnel_socket = Some(path);
                    }
                    None if dials_tunnel_itself(&params) => {
                        params.port = Some(target_port);
                        params.tunnel_port = Some(tunnel.local_port);
                    }
                    None => {
                        params.host = String::from("127.0.0.1");
                        params.port = Some(tunnel.local_port);
                    }
                }
                Some((tunnel, ssh.host))
            }
            None => None,
        };
        let engine = if native::supports(params.driver) {
            Engine::Native(Box::new(native_connect(&params).await?))
        } else {
            Engine::Sql(connect::open(&params).await?)
        };
        let native = matches!(engine, Engine::Native(_));
        let client = Self(Arc::new(Inner {
            engine,
            driver: params.driver,
            read_only: params.read_only,
            database: params.database_name().map(str::to_owned),
            endpoint: match tunnel.as_ref() {
                Some((_, bastion)) => format!("{endpoint} via SSH {bastion}"),
                None => endpoint,
            },
            ids: IdAllocator::default(),
            tunnel_warning: tunnel
                .as_ref()
                .and_then(|(tunnel, _)| tunnel.warning.clone()),
            _tunnel: tunnel.map(|(tunnel, _)| tunnel),
        }));
        if native {
            client.run_startup(&params).await?;
        }
        if params.tls13_required
            && let Err(error) = client.verify_tls13().await
        {
            client.close().await;
            return Err(error);
        }
        Ok(client)
    }

    async fn verify_tls13(&self) -> Result<(), DbError> {
        let Some((sql, column)) = tls_version_sql(self.0.driver) else {
            return Err(DbError::InvalidConfig(String::from(
                "Cryo cannot verify the TLS version for this driver. Set the minimum TLS version to Any.",
            )));
        };
        let options = ExecuteOptions {
            row_limit: Some(1),
            read_only: true,
            ..ExecuteOptions::default()
        };
        let outcomes = self.execute(sql, options, CancelToken::new()).await?;
        if let Some(error) = outcomes.iter().find_map(StatementOutcome::error) {
            return Err(DbError::Tls {
                driver: self.0.driver.name(),
                detail: format!("Could not check the TLS version: {error}"),
            });
        }
        let version = outcomes
            .iter()
            .find_map(StatementOutcome::rows)
            .and_then(|rows| rows.cell(0, column).cloned());
        let version = match version {
            Some(domain::Value::Text(text)) => text.into_owned(),
            _ => String::new(),
        };
        if is_tls13(&version) {
            return Ok(());
        }
        let negotiated = if version.trim().is_empty() {
            String::from("no TLS")
        } else {
            version
        };
        Err(DbError::Tls {
            driver: self.0.driver.name(),
            detail: format!("The connection requires TLS 1.3 but negotiated {negotiated}."),
        })
    }

    async fn run_startup(&self, params: &ConnectParams) -> Result<(), DbError> {
        let Some(sql) = params
            .startup_sql
            .as_deref()
            .filter(|sql| !sql.trim().is_empty())
        else {
            return Ok(());
        };
        let options = ExecuteOptions {
            row_limit: Some(1),
            ..ExecuteOptions::default()
        };
        let outcomes = self.execute(sql, options, CancelToken::new()).await?;
        match outcomes.iter().find_map(StatementOutcome::error) {
            Some(error) => {
                self.close().await;
                Err(DbError::InvalidConfig(format!(
                    "Startup SQL failed: {error}"
                )))
            }
            None => Ok(()),
        }
    }

    pub fn driver(&self) -> DriverKind {
        self.0.driver
    }

    pub fn tunnel_warning(&self) -> Option<&str> {
        self.0.tunnel_warning.as_deref()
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
        let pool = match &self.0.engine {
            Engine::Sql(pool) => pool,
            Engine::Native(driver) => return driver.default_schema(),
        };
        match pool.backend() {
            Backend::Postgres => "public",
            Backend::MySql => self.0.database.as_deref().unwrap_or_default(),
            Backend::Sqlite => "main",
        }
    }

    pub fn is_closed(&self) -> bool {
        match &self.0.engine {
            Engine::Sql(pool) => pool.is_closed(),
            Engine::Native(driver) => driver.is_closed(),
        }
    }

    pub(crate) fn engine(&self) -> &Engine {
        &self.0.engine
    }

    pub(crate) fn context<'a>(&self, pool: &'a Pool, pooled: bool) -> Context<'a> {
        Context {
            pool,
            driver: self.0.driver,
            connection_read_only: self.0.read_only,
            pooled,
        }
    }

    fn native_options(&self, options: ExecuteOptions) -> ExecuteOptions {
        ExecuteOptions {
            read_only: options.read_only || self.0.read_only,
            ..options
        }
    }

    pub async fn ping(&self) -> Result<Duration, DbError> {
        let started = Instant::now();
        match &self.0.engine {
            Engine::Sql(pool) => {
                let mut conn = pool.acquire().await?;
                execute::statement::simple(&mut conn, "SELECT 1")
                    .await
                    .map_err(DbError::metadata)?;
            }
            Engine::Native(driver) => bounded("Ping", driver.ping()).await?,
        }
        Ok(started.elapsed())
    }

    pub async fn server_version(&self) -> Result<ServerVersion, DbError> {
        let pool = match &self.0.engine {
            Engine::Sql(pool) => pool,
            Engine::Native(driver) => {
                return bounded("Server version load", driver.server_version()).await;
            }
        };
        let raw: String = match pool {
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
        let pool = match &self.0.engine {
            Engine::Sql(pool) => pool,
            Engine::Native(driver) => {
                let names = bounded("Database list load", driver.databases()).await?;
                return Ok(names.into_iter().map(Arc::from).collect());
            }
        };
        let names = bounded("Database list load", async {
            match pool {
                Pool::Postgres(pool) => catalog::postgres::databases(pool).await,
                Pool::MySql(pool) => catalog::mysql::databases(pool).await,
                Pool::Sqlite(pool) => catalog::sqlite::databases(pool).await,
            }
        })
        .await?;
        Ok(names.into_iter().map(Arc::from).collect())
    }

    pub async fn catalog(&self, database: Option<&str>) -> Result<Vec<SchemaObject>, DbError> {
        match &self.0.engine {
            Engine::Sql(pool) => {
                bounded(
                    "Catalog load",
                    catalog::load(pool, &self.0.ids, database, self.default_database()),
                )
                .await
            }
            Engine::Native(driver) => {
                let raw = bounded("Catalog load", driver.catalog(database)).await?;
                Ok(catalog::tree::build(&mut self.0.ids.lock(), raw))
            }
        }
    }

    pub async fn structure(&self, schema: &str, table: &str) -> Result<TableStructure, DbError> {
        let schema = match schema.trim() {
            "" => self.default_schema(),
            given => given,
        };
        match &self.0.engine {
            Engine::Sql(pool) => {
                bounded("Table structure load", structure::load(pool, schema, table)).await
            }
            Engine::Native(driver) => {
                bounded("Table structure load", driver.structure(schema, table)).await
            }
        }
    }

    pub async fn completion_columns(
        &self,
        schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<Arc<str>>, DbError> {
        let pool = match &self.0.engine {
            Engine::Sql(pool) => pool,
            Engine::Native(driver) => {
                let names = bounded(
                    "Column suggestion load",
                    driver.completion_columns(schema, table),
                )
                .await?;
                return Ok(names.into_iter().map(Arc::from).collect());
            }
        };
        let names: Vec<String> = bounded("Column suggestion load", async {
            match pool {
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
        let pool = match &self.0.engine {
            Engine::Sql(pool) => pool,
            Engine::Native(driver) => {
                let options = self.native_options(options);
                return driver
                    .execute(None, sql, &options, &cancel)
                    .await
                    .map(|run| run.outcomes);
            }
        };
        let mut lease = Lease::new(pool.acquire().await?);
        let run = execute::run_script(
            lease.conn(),
            &self.context(pool, true),
            sql,
            &options,
            &cancel,
        )
        .await;
        lease.finish(run.as_ref().is_ok_and(|run| run.poisoned));
        run.map(|run| run.outcomes)
    }

    pub(crate) async fn native_execute(
        &self,
        conn: Option<&mut native::Conn>,
        sql: &str,
        options: ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<execute::ScriptRun, DbError> {
        match &self.0.engine {
            Engine::Native(driver) => {
                let options = self.native_options(options);
                driver.execute(conn, sql, &options, cancel).await
            }
            Engine::Sql(_) => Err(DbError::UnsupportedDriver(self.0.driver)),
        }
    }

    pub async fn session(&self) -> Result<Session, DbError> {
        match &self.0.engine {
            Engine::Sql(pool) => {
                let conn = pool.acquire().await?;
                Ok(Session::new(self.clone(), conn))
            }
            Engine::Native(driver) => {
                let conn = driver.session().await?;
                Ok(Session::native(self.clone(), conn))
            }
        }
    }

    pub async fn apply_key_edits(
        &self,
        statements: &[String],
        database: Option<&str>,
    ) -> Result<(), DbError> {
        match &self.0.engine {
            Engine::Native(driver) => driver.apply_key_edits(statements, database).await,
            Engine::Sql(_) => Err(DbError::UnsupportedDriver(self.0.driver)),
        }
    }

    pub async fn explain(&self, sql: &str) -> Result<Plan, DbError> {
        let pool = match &self.0.engine {
            Engine::Sql(pool) => pool,
            Engine::Native(driver) => return driver.explain(sql).await,
        };
        let statement = sql::split_statements_for(self.0.driver, sql)
            .into_iter()
            .next()
            .ok_or(DbError::EmptyQuery)?;
        let body = statement.executable();
        let options = ExecuteOptions {
            row_limit: Some(10_000),
            collect_warnings: false,
            ..ExecuteOptions::read_only()
        };
        let backend = pool.backend();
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
        match &self.0.engine {
            Engine::Sql(pool) => pool.close().await,
            Engine::Native(driver) => driver.close().await,
        }
    }
}

async fn native_connect(params: &ConnectParams) -> Result<native::Driver, DbError> {
    let limit = params.connect_timeout.max(Duration::from_secs(1));
    match tokio::time::timeout(limit, native::Driver::connect(params)).await {
        Ok(result) => result,
        Err(_) => Err(DbError::ConnectTimeout {
            driver: params.driver.name(),
            seconds: limit.as_secs(),
        }),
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

pub fn verifies_tls_version(driver: DriverKind) -> bool {
    tls_version_sql(driver).is_some()
}

fn tls_version_sql(driver: DriverKind) -> Option<(&'static str, usize)> {
    match driver {
        DriverKind::Postgres => Some((
            "SELECT version FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
            0,
        )),
        DriverKind::MySql | DriverKind::MariaDb => {
            Some(("SHOW SESSION STATUS LIKE 'Ssl_version'", 1))
        }
        _ => None,
    }
}

fn is_tls13(version: &str) -> bool {
    let version = version.trim().to_ascii_uppercase();
    version == "TLSV1.3" || version == "TLS 1.3" || version == "TLS1.3"
}

#[cfg(test)]
mod tls_tests {
    use super::*;

    #[test]
    fn only_tls13_passes_the_minimum() {
        assert!(is_tls13("TLSv1.3"));
        assert!(!is_tls13("TLSv1.2"));
        assert!(!is_tls13(""));
        assert!(verifies_tls_version(DriverKind::Postgres));
        assert!(!verifies_tls_version(DriverKind::Sqlite));
    }
}
