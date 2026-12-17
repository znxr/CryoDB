use std::time::Instant;

use domain::{ConnectionId, ConsoleLevel, DriverKind};
use gpui::{Context, Task};
use i18n::t;

use crate::{
    SessionError,
    edits::{AppliedEdits, edit_options, run_statements},
    session::Session,
};

impl Session {
    pub fn apply_edits(
        &mut self,
        id: ConnectionId,
        statements: Vec<String>,
        existing: Option<db::Session>,
        cx: &mut Context<Self>,
    ) -> Task<Result<AppliedEdits, SessionError>> {
        let client = match self.client_for(id) {
            Ok(client) => client,
            Err(error) => return Task::ready(Err(error)),
        };
        let Some(connection) = self.connection(id) else {
            return Task::ready(Err(SessionError::UnknownConnection(id)));
        };
        if connection.read_only {
            return Task::ready(Err(SessionError::Unsupported(String::from(t(
                "This connection is read-only.",
            )))));
        }
        let options = edit_options(
            connection.driver,
            connection.database.as_deref().map(str::to_string),
        );
        let logged = statements.clone();
        let keyed = connection.driver == DriverKind::Redis;
        let receiver = runtime::spawn_result(async move {
            let started = Instant::now();
            let result = match existing {
                _ if keyed => client
                    .apply_key_edits(&statements, options.database.as_deref())
                    .await
                    .map(|()| vec![1; statements.len()]),
                Some(db_session) => run_statements(&db_session, &statements, &options, false).await,
                None => {
                    async {
                        let db_session = client.session().await?;
                        let result = match db_session.begin().await {
                            Ok(()) => {
                                match run_statements(&db_session, &statements, &options, true).await
                                {
                                    Ok(affected) => db_session.commit().await.map(|()| affected),
                                    Err(error) => {
                                        let _ = db_session.rollback().await;
                                        Err(error)
                                    }
                                }
                            }
                            Err(error) => Err(error),
                        };
                        db_session.release().await;
                        result
                    }
                    .await
                }
            };
            (result, started.elapsed())
        });
        cx.spawn(async move |this, cx| {
            let Ok((result, elapsed)) = receiver.await else {
                return Err(SessionError::Cancelled);
            };
            this.update(cx, |this, cx| {
                for statement in &logged {
                    this.log(Some(id), ConsoleLevel::Query, statement.clone(), None, cx);
                }
                match &result {
                    Ok(affected) => {
                        let total: u64 = affected.iter().sum();
                        this.log(
                            Some(id),
                            ConsoleLevel::Debug,
                            i18n::tf("{} rows affected", &[&total]),
                            Some(elapsed),
                            cx,
                        );
                    }
                    Err(error) => {
                        this.log(Some(id), ConsoleLevel::Error, error.to_string(), None, cx)
                    }
                }
            })
            .ok();
            result
                .map(|affected| AppliedEdits { affected, elapsed })
                .map_err(SessionError::from)
        })
    }
}
