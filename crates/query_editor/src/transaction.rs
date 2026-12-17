use std::mem;

use domain::{ConnectionId, DriverKind, NotificationLevel};
use gpui::Task;
use session::{
    SessionError, TransactionStep,
    db::{self, CancelToken, DbError, ExecuteOptions, StatementOutcome},
};
use ui::prelude::*;

use crate::QueryItem;

pub(crate) struct Executed {
    pub result: Result<Vec<StatementOutcome>, SessionError>,
    pub detached: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum EndReason {
    Disconnected,
    TargetChanged,
    Reset,
}

impl EndReason {
    fn detail(self) -> &'static str {
        match self {
            Self::Disconnected => t("The connection closed"),
            Self::TargetChanged => t("The tab switched to another connection"),
            Self::Reset => t("The connection was reset after a cancelled or failed statement"),
        }
    }
}

fn first_words(statement: &str) -> (String, String) {
    let mut words = db::sql::strip_leading_comments(statement)
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase);
    let first = words.next().unwrap_or_default();
    let second = words.next().unwrap_or_default();
    (first, second)
}

pub(crate) fn ends_transaction(statement: &str) -> bool {
    match first_words(statement) {
        (first, second) if first == "rollback" => second != "to",
        (first, _) => first == "commit" || first == "end",
    }
}

fn unsupported_reason(driver: DriverKind) -> String {
    ui::tf(
        "{} runs every statement on its own. Manual transactions are not available.",
        &[&driver.name()],
    )
}

impl QueryItem {
    pub(crate) fn manual_transactions(&self, cx: &App) -> bool {
        !self.auto_commit
            && self
                .session
                .read(cx)
                .supports_manual_transactions(self.document.doc.connection)
    }

    pub(crate) fn auto_commit_blocker(&self, cx: &App) -> Option<String> {
        let connection = self
            .session
            .read(cx)
            .connection(self.document.doc.connection)?;
        if !db::supports_transactions(connection.driver) {
            return Some(unsupported_reason(connection.driver));
        }
        if connection.read_only {
            return Some(String::from(t(
                "Read-only connections run each statement in its own read-only transaction.",
            )));
        }
        if self.transaction_open {
            return Some(String::from(t(
                "Commit or roll back the open transaction first.",
            )));
        }
        if self.running.is_some() || self.transaction_busy.is_some() {
            return Some(String::from(t("Wait for the running statement to finish.")));
        }
        None
    }

    pub(crate) fn effective_auto_commit(&self, cx: &App) -> bool {
        !self.manual_transactions(cx)
    }

    pub(crate) fn toggle_auto_commit(&mut self, cx: &mut Context<Self>) {
        if self.auto_commit_blocker(cx).is_some() {
            return;
        }
        self.auto_commit = !self.auto_commit;
        if self.auto_commit
            && let Some(db_session) = self.manual_session.take()
        {
            self.session.read(cx).release_db_session(db_session);
        }
        cx.notify();
    }

    pub(crate) fn execute_in_transaction(
        &mut self,
        id: ConnectionId,
        sql: String,
        options: ExecuteOptions,
        cancel: CancelToken,
        cx: &mut Context<Self>,
    ) -> Task<Executed> {
        let session = self.session.clone();
        let existing = self.manual_session.clone();
        let begin = !self.transaction_open;
        cx.spawn(async move |this, cx| {
            let failed = |error: SessionError| Executed {
                result: Err(error),
                detached: false,
            };
            let db_session = match existing {
                Some(db_session) => db_session,
                None => {
                    let Ok(open) =
                        session.update(cx, |session, cx| session.open_db_session(id, cx))
                    else {
                        return failed(SessionError::Closed);
                    };
                    let opened = match open.await {
                        Ok(opened) => opened,
                        Err(error) => return failed(error),
                    };
                    let kept = this
                        .update(cx, |item, _| {
                            let current = item.document.doc.connection == id && !item.auto_commit;
                            if current {
                                item.manual_session = Some(opened.clone());
                            }
                            current
                        })
                        .unwrap_or(false);
                    if !kept {
                        session
                            .update(cx, |session, _| session.release_db_session(opened))
                            .ok();
                        return failed(SessionError::Cancelled);
                    }
                    opened
                }
            };
            if begin {
                let Ok(step) = session.update(cx, |session, cx| {
                    session.transaction_step(id, db_session.clone(), TransactionStep::Begin, cx)
                }) else {
                    return failed(SessionError::Closed);
                };
                if let Err(error) = step.await {
                    return failed(error);
                }
                let marked = this.update(cx, |item, cx| {
                    item.transaction_open = true;
                    cx.notify();
                });
                if marked.is_err() {
                    session
                        .update(cx, |session, _| session.release_db_session(db_session))
                        .ok();
                    return failed(SessionError::Cancelled);
                }
            }
            let Ok(execute) = session.update(cx, |session, cx| {
                session.execute_in(id, db_session.clone(), sql, options, cancel, cx)
            }) else {
                return failed(SessionError::Closed);
            };
            let result = execute.await;
            let detached = !db_session.is_attached().await;
            Executed { result, detached }
        })
    }

    pub(crate) fn track_transaction(&mut self, outcomes: &[StatementOutcome]) {
        if self.manual_session.is_none() {
            return;
        }
        let closed = outcomes
            .iter()
            .filter(|outcome| outcome.is_ok())
            .any(|outcome| ends_transaction(&outcome.statement));
        if closed {
            self.transaction_open = false;
        }
    }

    pub fn commit(&mut self, cx: &mut Context<Self>) {
        self.finish_transaction(TransactionStep::Commit, cx);
    }

    pub fn rollback(&mut self, cx: &mut Context<Self>) {
        self.finish_transaction(TransactionStep::Rollback, cx);
    }

    pub(crate) fn can_finish_transaction(&self) -> bool {
        self.transaction_open && self.running.is_none() && self.transaction_busy.is_none()
    }

    fn finish_transaction(&mut self, step: TransactionStep, cx: &mut Context<Self>) {
        if !self.can_finish_transaction() {
            return;
        }
        let Some(db_session) = self.manual_session.clone() else {
            self.transaction_open = false;
            cx.notify();
            return;
        };
        let id = self.document.doc.connection;
        let task = self.session.update(cx, |session, cx| {
            session.transaction_step(id, db_session, step, cx)
        });
        self.transaction_busy = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |item, cx| item.transaction_finished(step, result, cx))
                .ok();
        }));
        cx.notify();
    }

    fn transaction_finished(
        &mut self,
        step: TransactionStep,
        result: Result<(), SessionError>,
        cx: &mut Context<Self>,
    ) {
        self.transaction_busy = None;
        let title = self.document.doc.title.clone();
        match (step, result) {
            (TransactionStep::Commit, Ok(())) => {
                self.transaction_open = false;
                session::notify(
                    cx,
                    NotificationLevel::Success,
                    t("Transaction committed"),
                    tf("{} · Changes are now visible to other sessions.", &[&title]),
                );
            }
            (_, Ok(())) => {
                self.transaction_open = false;
                session::notify(
                    cx,
                    NotificationLevel::Info,
                    t("Transaction rolled back"),
                    tf("{} · Uncommitted changes were discarded.", &[&title]),
                );
            }
            (_, Err(error)) => {
                let lost = matches!(error.db(), Some(DbError::Closed))
                    || error.db().is_some_and(DbError::is_connection_problem);
                if lost {
                    self.transaction_open = false;
                }
                let title = match step {
                    TransactionStep::Commit => t("Commit failed"),
                    _ => t("Rollback failed"),
                };
                let detail = if lost {
                    tf("{} The transaction is no longer open.", &[&error])
                } else {
                    error.to_string()
                };
                session::notify(cx, NotificationLevel::Error, title, detail);
            }
        }
        cx.notify();
    }

    pub(crate) fn end_transaction(&mut self, reason: EndReason, cx: &mut Context<Self>) {
        let was_open = mem::take(&mut self.transaction_open);
        self.transaction_busy = None;
        if reason != EndReason::Reset
            && let Some(db_session) = self.manual_session.take()
        {
            self.session.read(cx).release_db_session(db_session);
        }
        if was_open {
            let title = self.document.doc.title.clone();
            session::notify(
                cx,
                NotificationLevel::Warning,
                t("Transaction rolled back"),
                ui::tf(
                    "{} · {}. Uncommitted changes were rolled back.",
                    &[&title, &reason.detail()],
                ),
            );
        }
        cx.notify();
    }

    pub(crate) fn release_transaction(&mut self, cx: &mut App) {
        let Some(db_session) = self.manual_session.take() else {
            return;
        };
        self.session.read(cx).release_db_session(db_session);
        if mem::take(&mut self.transaction_open) {
            session::notify(
                cx,
                NotificationLevel::Warning,
                t("Transaction rolled back"),
                ui::tf(
                    "{} was closed with an open transaction. Uncommitted changes were rolled back.",
                    &[&self.document.doc.title],
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_statements_that_close_the_transaction() {
        assert!(ends_transaction("COMMIT"));
        assert!(ends_transaction("-- done\ncommit work;"));
        assert!(ends_transaction("ROLLBACK;"));
        assert!(ends_transaction("END"));
        assert!(!ends_transaction("ROLLBACK TO SAVEPOINT a"));
        assert!(!ends_transaction("SELECT 1"));
        assert!(!ends_transaction("committed_at"));
    }
}
