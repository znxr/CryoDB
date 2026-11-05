use std::{future::Future, sync::Arc, time::Instant};

use db::DbError;
use domain::{ConnectionId, ConsoleLevel};
use gpui::{Context, Task};

use crate::{error::SessionError, session::Session, stores::console_log};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransactionStep {
    Begin,
    Commit,
    Rollback,
}

impl TransactionStep {
    fn label(self, driver: domain::DriverKind) -> &'static str {
        match self {
            Self::Begin => db::begin_statement(driver).unwrap_or("BEGIN"),
            Self::Commit => "COMMIT",
            Self::Rollback => "ROLLBACK",
        }
    }
}

impl Session {
    pub fn supports_manual_transactions(&self, id: ConnectionId) -> bool {
        self.connection(id).is_some_and(|connection| {
            db::supports_transactions(connection.driver) && !connection.read_only
        })
    }

    pub fn transaction_step(
        &mut self,
        id: ConnectionId,
        db_session: db::Session,
        step: TransactionStep,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SessionError>> {
        let Some(connection) = self.connection(id) else {
            return Task::ready(Err(SessionError::UnknownConnection(id)));
        };
        let source: Arc<str> = connection.name.clone();
        let label = step.label(connection.driver);
        self.control(source, label, cx, async move {
            match step {
                TransactionStep::Begin => db_session.begin().await,
                TransactionStep::Commit => db_session.commit().await,
                TransactionStep::Rollback => db_session.rollback().await,
            }
        })
    }

    pub fn release_db_session(&self, db_session: db::Session) {
        runtime::spawn(async move { db_session.release().await });
    }

    fn control(
        &mut self,
        source: Arc<str>,
        label: &'static str,
        cx: &mut Context<Self>,
        op: impl Future<Output = Result<(), DbError>> + Send + 'static,
    ) -> Task<Result<(), SessionError>> {
        let receiver = runtime::spawn_result(async move {
            let started = Instant::now();
            let result = op.await;
            (result, started.elapsed())
        });
        cx.spawn(async move |_, cx| {
            let Ok((result, elapsed)) = receiver.await else {
                return Err(SessionError::Cancelled);
            };
            cx.update(|cx| {
                console_log(
                    cx,
                    ConsoleLevel::Query,
                    source.clone(),
                    label,
                    Some(elapsed),
                );
                if let Err(error) = &result {
                    console_log(cx, ConsoleLevel::Error, source, error.to_string(), None);
                }
            })
            .ok();
            result.map_err(SessionError::from)
        })
    }
}
