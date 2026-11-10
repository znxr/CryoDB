pub(crate) mod common;
pub(crate) mod pool;

#[cfg(feature = "cassandra")]
mod cassandra;
#[cfg(feature = "clickhouse")]
mod clickhouse;
#[cfg(feature = "duckdb")]
mod duck;
#[cfg(feature = "elasticsearch")]
mod elastic;
#[cfg(feature = "redis")]
pub(crate) mod kv;
#[cfg(feature = "mongodb")]
mod mongo;
#[cfg(feature = "mongodb")]
pub(crate) use mongo::split_script as mongo_script_ranges;
#[cfg(feature = "sqlserver")]
mod mssql;
#[cfg(feature = "oracle")]
mod ora;

use domain::{DriverKind, TableStructure};

use crate::{
    cancel::CancelToken, catalog::model::RawDatabase, error::DbError, execute::ScriptRun,
    explain::Plan, outcome::ExecuteOptions, params::ConnectParams, version::ServerVersion,
};

pub(crate) enum Driver {
    #[cfg(feature = "sqlserver")]
    SqlServer(mssql::Driver),
    #[cfg(feature = "clickhouse")]
    ClickHouse(clickhouse::Driver),
    #[cfg(feature = "duckdb")]
    DuckDb(duck::Driver),
    #[cfg(feature = "redis")]
    Redis(kv::Driver),
    #[cfg(feature = "mongodb")]
    Mongo(mongo::Driver),
    #[cfg(feature = "cassandra")]
    Cassandra(cassandra::Driver),
    #[cfg(feature = "oracle")]
    Oracle(ora::Driver),
    #[cfg(feature = "elasticsearch")]
    Elastic(elastic::Driver),
    #[cfg(not(any(
        feature = "sqlserver",
        feature = "clickhouse",
        feature = "duckdb",
        feature = "redis",
        feature = "mongodb",
        feature = "cassandra",
        feature = "oracle",
        feature = "elasticsearch"
    )))]
    Never(std::convert::Infallible),
}

pub(crate) enum Conn {
    #[cfg(feature = "sqlserver")]
    SqlServer(Box<mssql::Conn>),
    #[cfg(feature = "clickhouse")]
    ClickHouse(clickhouse::Conn),
    #[cfg(feature = "duckdb")]
    DuckDb(duck::Conn),
    #[cfg(feature = "redis")]
    Redis(kv::Conn),
    #[cfg(feature = "mongodb")]
    Mongo(mongo::Conn),
    #[cfg(feature = "cassandra")]
    Cassandra(cassandra::Conn),
    #[cfg(feature = "oracle")]
    Oracle(ora::Conn),
    #[cfg(feature = "elasticsearch")]
    Elastic(elastic::Conn),
    #[cfg(not(any(
        feature = "sqlserver",
        feature = "clickhouse",
        feature = "duckdb",
        feature = "redis",
        feature = "mongodb",
        feature = "cassandra",
        feature = "oracle",
        feature = "elasticsearch"
    )))]
    Never(std::convert::Infallible),
}

macro_rules! each {
    ($value:expr, $driver:ident => $body:expr) => {
        match $value {
            #[cfg(feature = "sqlserver")]
            Driver::SqlServer($driver) => $body,
            #[cfg(feature = "clickhouse")]
            Driver::ClickHouse($driver) => $body,
            #[cfg(feature = "duckdb")]
            Driver::DuckDb($driver) => $body,
            #[cfg(feature = "redis")]
            Driver::Redis($driver) => $body,
            #[cfg(feature = "mongodb")]
            Driver::Mongo($driver) => $body,
            #[cfg(feature = "cassandra")]
            Driver::Cassandra($driver) => $body,
            #[cfg(feature = "oracle")]
            Driver::Oracle($driver) => $body,
            #[cfg(feature = "elasticsearch")]
            Driver::Elastic($driver) => $body,
            #[cfg(not(any(
                feature = "sqlserver",
                feature = "clickhouse",
                feature = "duckdb",
                feature = "redis",
                feature = "mongodb",
                feature = "cassandra",
                feature = "oracle",
                feature = "elasticsearch"
            )))]
            Driver::Never(never) => match *never {},
        }
    };
}

pub(crate) fn supports(driver: DriverKind) -> bool {
    let compiled: &[DriverKind] = &[
        #[cfg(feature = "sqlserver")]
        DriverKind::SqlServer,
        #[cfg(feature = "clickhouse")]
        DriverKind::ClickHouse,
        #[cfg(feature = "duckdb")]
        DriverKind::DuckDb,
        #[cfg(feature = "redis")]
        DriverKind::Redis,
        #[cfg(feature = "mongodb")]
        DriverKind::MongoDb,
        #[cfg(feature = "cassandra")]
        DriverKind::Cassandra,
        #[cfg(feature = "oracle")]
        DriverKind::Oracle,
        #[cfg(feature = "elasticsearch")]
        DriverKind::Elasticsearch,
    ];
    compiled.contains(&driver)
}

impl Driver {
    pub(crate) async fn connect(params: &ConnectParams) -> Result<Self, DbError> {
        match params.driver {
            #[cfg(feature = "sqlserver")]
            DriverKind::SqlServer => mssql::Driver::connect(params).await.map(Self::SqlServer),
            #[cfg(feature = "clickhouse")]
            DriverKind::ClickHouse => clickhouse::Driver::connect(params)
                .await
                .map(Self::ClickHouse),
            #[cfg(feature = "duckdb")]
            DriverKind::DuckDb => duck::Driver::connect(params).await.map(Self::DuckDb),
            #[cfg(feature = "redis")]
            DriverKind::Redis => kv::Driver::connect(params).await.map(Self::Redis),
            #[cfg(feature = "mongodb")]
            DriverKind::MongoDb => mongo::Driver::connect(params).await.map(Self::Mongo),
            #[cfg(feature = "cassandra")]
            DriverKind::Cassandra => cassandra::Driver::connect(params)
                .await
                .map(Self::Cassandra),
            #[cfg(feature = "oracle")]
            DriverKind::Oracle => ora::Driver::connect(params).await.map(Self::Oracle),
            #[cfg(feature = "elasticsearch")]
            DriverKind::Elasticsearch => elastic::Driver::connect(params).await.map(Self::Elastic),
            other => Err(DbError::UnsupportedDriver(other)),
        }
    }

    pub(crate) fn default_schema(&self) -> &str {
        each!(self, driver => driver.default_schema())
    }

    pub(crate) fn is_closed(&self) -> bool {
        each!(self, driver => driver.is_closed())
    }

    pub(crate) async fn close(&self) {
        each!(self, driver => driver.close().await)
    }

    pub(crate) async fn ping(&self) -> Result<(), DbError> {
        each!(self, driver => driver.ping().await)
    }

    pub(crate) async fn server_version(&self) -> Result<ServerVersion, DbError> {
        each!(self, driver => driver.server_version().await)
    }

    pub(crate) async fn databases(&self) -> Result<Vec<String>, DbError> {
        each!(self, driver => driver.databases().await)
    }

    pub(crate) async fn catalog(
        &self,
        requested: Option<&str>,
    ) -> Result<Vec<RawDatabase>, DbError> {
        each!(self, driver => driver.catalog(requested).await)
    }

    pub(crate) async fn structure(
        &self,
        schema: &str,
        table: &str,
    ) -> Result<TableStructure, DbError> {
        each!(self, driver => driver.structure(schema, table).await)
    }

    pub(crate) async fn completion_columns(
        &self,
        schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<String>, DbError> {
        each!(self, driver => driver.completion_columns(schema, table).await)
    }

    #[allow(unreachable_patterns, unused_variables)]
    pub(crate) async fn apply_key_edits(
        &self,
        statements: &[String],
        database: Option<&str>,
    ) -> Result<(), DbError> {
        match self {
            #[cfg(feature = "redis")]
            Self::Redis(driver) => driver.apply_edits(statements, database).await,
            _ => Err(DbError::Other(String::from(
                "Grid changes are saved this way only on Redis.",
            ))),
        }
    }

    pub(crate) async fn explain(&self, sql: &str) -> Result<Plan, DbError> {
        each!(self, driver => driver.explain(sql).await)
    }

    pub(crate) async fn session(&self) -> Result<Conn, DbError> {
        match self {
            #[cfg(feature = "sqlserver")]
            Self::SqlServer(driver) => driver
                .session()
                .await
                .map(|conn| Conn::SqlServer(Box::new(conn))),
            #[cfg(feature = "clickhouse")]
            Self::ClickHouse(driver) => driver.session().await.map(Conn::ClickHouse),
            #[cfg(feature = "duckdb")]
            Self::DuckDb(driver) => driver.session().await.map(Conn::DuckDb),
            #[cfg(feature = "redis")]
            Self::Redis(driver) => driver.session().await.map(Conn::Redis),
            #[cfg(feature = "mongodb")]
            Self::Mongo(driver) => driver.session().await.map(Conn::Mongo),
            #[cfg(feature = "cassandra")]
            Self::Cassandra(driver) => driver.session().await.map(Conn::Cassandra),
            #[cfg(feature = "oracle")]
            Self::Oracle(driver) => driver.session().await.map(Conn::Oracle),
            #[cfg(feature = "elasticsearch")]
            Self::Elastic(driver) => driver.session().await.map(Conn::Elastic),
            #[cfg(not(any(
                feature = "sqlserver",
                feature = "clickhouse",
                feature = "duckdb",
                feature = "redis",
                feature = "mongodb",
                feature = "cassandra",
                feature = "oracle",
                feature = "elasticsearch"
            )))]
            Self::Never(never) => match *never {},
        }
    }

    pub(crate) async fn execute(
        &self,
        conn: Option<&mut Conn>,
        script: &str,
        options: &ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<ScriptRun, DbError> {
        match self {
            #[cfg(feature = "sqlserver")]
            Self::SqlServer(driver) => {
                let conn = match conn {
                    Some(Conn::SqlServer(conn)) => Some(conn.as_mut()),
                    _ => None,
                };
                driver.execute(conn, script, options, cancel).await
            }
            #[cfg(feature = "clickhouse")]
            Self::ClickHouse(driver) => {
                let conn = match conn {
                    Some(Conn::ClickHouse(conn)) => Some(conn),
                    _ => None,
                };
                driver.execute(conn, script, options, cancel).await
            }
            #[cfg(feature = "duckdb")]
            Self::DuckDb(driver) => {
                let conn = match conn {
                    Some(Conn::DuckDb(conn)) => Some(conn),
                    _ => None,
                };
                driver.execute(conn, script, options, cancel).await
            }
            #[cfg(feature = "redis")]
            Self::Redis(driver) => {
                let conn = match conn {
                    Some(Conn::Redis(conn)) => Some(conn),
                    _ => None,
                };
                driver.execute(conn, script, options, cancel).await
            }
            #[cfg(feature = "mongodb")]
            Self::Mongo(driver) => {
                let conn = match conn {
                    Some(Conn::Mongo(conn)) => Some(conn),
                    _ => None,
                };
                driver.execute(conn, script, options, cancel).await
            }
            #[cfg(feature = "cassandra")]
            Self::Cassandra(driver) => {
                let conn = match conn {
                    Some(Conn::Cassandra(conn)) => Some(conn),
                    _ => None,
                };
                driver.execute(conn, script, options, cancel).await
            }
            #[cfg(feature = "oracle")]
            Self::Oracle(driver) => {
                let conn = match conn {
                    Some(Conn::Oracle(conn)) => Some(conn),
                    _ => None,
                };
                driver.execute(conn, script, options, cancel).await
            }
            #[cfg(feature = "elasticsearch")]
            Self::Elastic(driver) => {
                let conn = match conn {
                    Some(Conn::Elastic(conn)) => Some(conn),
                    _ => None,
                };
                driver.execute(conn, script, options, cancel).await
            }
            #[cfg(not(any(
                feature = "sqlserver",
                feature = "clickhouse",
                feature = "duckdb",
                feature = "redis",
                feature = "mongodb",
                feature = "cassandra",
                feature = "oracle",
                feature = "elasticsearch"
            )))]
            Self::Never(never) => {
                let _ = (conn, script, options, cancel);
                match *never {}
            }
        }
    }
}
