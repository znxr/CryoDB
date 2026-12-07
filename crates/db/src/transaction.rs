use domain::DriverKind;

use crate::{
    cancel::CancelToken,
    error::DbError,
    outcome::{ExecuteOptions, StatementOutcome},
    session::Session,
};

pub fn begin_statement(driver: DriverKind) -> Option<&'static str> {
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb | DriverKind::Sqlite => Some("BEGIN"),
        DriverKind::MySql | DriverKind::MariaDb => Some("START TRANSACTION"),
        DriverKind::SqlServer => Some("BEGIN TRAN"),
        DriverKind::DuckDb => Some("BEGIN TRANSACTION"),
        DriverKind::Oracle
        | DriverKind::ClickHouse
        | DriverKind::MongoDb
        | DriverKind::Redis
        | DriverKind::Cassandra
        | DriverKind::Elasticsearch => None,
    }
}

pub fn supports_transactions(driver: DriverKind) -> bool {
    begin_statement(driver).is_some()
}

fn rollback_statement(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::SqlServer => "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION",
        _ => "ROLLBACK",
    }
}

fn commit_statement(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::SqlServer => "IF @@TRANCOUNT > 0 COMMIT TRANSACTION",
        _ => "COMMIT",
    }
}

fn first_failure(outcomes: Vec<StatementOutcome>) -> Result<(), DbError> {
    match outcomes
        .into_iter()
        .find_map(|outcome| outcome.output.err())
    {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

impl Session {
    async fn control(&self, statement: &str) -> Result<(), DbError> {
        let options = ExecuteOptions {
            row_limit: None,
            collect_warnings: false,
            ..ExecuteOptions::default()
        };
        let outcomes = self.execute(statement, options, CancelToken::new()).await?;
        first_failure(outcomes)
    }

    fn transaction_driver(&self) -> Result<DriverKind, DbError> {
        let driver = self.client().driver();
        if !supports_transactions(driver) {
            return Err(DbError::UnsupportedDriver(driver));
        }
        if self.client().is_read_only() {
            return Err(DbError::ReadOnlyStatement);
        }
        Ok(driver)
    }

    pub async fn begin(&self) -> Result<(), DbError> {
        let driver = self.transaction_driver()?;
        let statement = begin_statement(driver).ok_or(DbError::UnsupportedDriver(driver))?;
        self.control(statement).await
    }

    pub async fn commit(&self) -> Result<(), DbError> {
        let driver = self.transaction_driver()?;
        if !self.is_attached().await {
            return Err(DbError::Closed);
        }
        self.control(commit_statement(driver)).await
    }

    pub async fn rollback(&self) -> Result<(), DbError> {
        let driver = self.transaction_driver()?;
        if !self.is_attached().await {
            return Ok(());
        }
        self.control(rollback_statement(driver)).await
    }

    pub async fn release(&self) {
        if self.is_attached().await && self.transaction_driver().is_ok() {
            let _ = self
                .control(rollback_statement(self.client().driver()))
                .await;
        }
        self.reset().await;
    }
}
