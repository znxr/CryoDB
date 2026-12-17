use domain::{ConnectionId, NotificationLevel};
use gpui::Focusable;
use results::{ResultsEvent, ResultsView};
use session::db::{CancelToken, ExecuteOptions, StatementOutcome};
use ui::prelude::*;

use crate::{QueryItem, execution::row_limit};

impl QueryItem {
    pub(crate) fn results_event(
        &mut self,
        _: Entity<ResultsView>,
        event: &ResultsEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            ResultsEvent::ApplyChanges {
                connection,
                statements,
            } => self.apply_changes(*connection, statements.clone(), cx),
            ResultsEvent::Reload {
                connection,
                statement,
                row_limit,
            } => self.reload_results(*connection, statement.clone(), *row_limit, cx),
        }
    }

    fn shared_session(&self, connection: ConnectionId) -> Option<session::db::Session> {
        (self.transaction_open && self.document.doc.connection == connection)
            .then(|| self.manual_session.clone())
            .flatten()
    }

    fn apply_changes(
        &mut self,
        connection: ConnectionId,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let existing = self.shared_session(connection);
        let in_transaction = existing.is_some();
        let task = self.session.update(cx, |session, cx| {
            session.apply_edits(connection, statements, existing, cx)
        });
        self.edits_task = Some(cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |item, cx| {
                item.edits_task = None;
                item.results.update(cx, |results, cx| {
                    results.finish_apply(outcome, in_transaction, cx)
                });
            })
            .ok();
        }));
    }

    fn reload_results(
        &mut self,
        connection: ConnectionId,
        statement: String,
        limit: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let session = self.session.read(cx);
        let Some(profile) = session.connection(connection) else {
            return;
        };
        let options = ExecuteOptions::default()
            .with_row_limit(Some(limit.unwrap_or_else(|| row_limit(profile))));
        let existing = self.shared_session(connection);
        let task = self.session.update(cx, |session, cx| match existing {
            Some(db_session) => session.execute_in(
                connection,
                db_session,
                statement,
                options,
                CancelToken::new(),
                cx,
            ),
            None => {
                session.execute_untracked(connection, statement, options, CancelToken::new(), cx)
            }
        });
        self.edits_task = Some(cx.spawn(async move |this, cx| {
            let outcomes = task.await;
            this.update(cx, |item, cx| {
                item.edits_task = None;
                let loaded = outcomes
                    .map_err(|error| error.to_string())
                    .and_then(|outcomes| {
                        if let Some(error) = outcomes.iter().find_map(StatementOutcome::error) {
                            return Err(error.to_string());
                        }
                        outcomes
                            .iter()
                            .rev()
                            .find_map(StatementOutcome::rows)
                            .map(|rows| rows.shared())
                            .ok_or_else(|| String::from(t("The statement returned no rows.")))
                    });
                item.results.update(cx, |results, cx| match loaded {
                    Ok(rows) => results.replace_rows(rows, cx),
                    Err(message) => results.reload_failed(message, cx),
                });
            })
            .ok();
        }));
    }

    pub(crate) fn switch_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.results.read(cx).focus_handle(cx);
        if grid.contains_focused(window, cx) {
            window.focus(&self.focus_handle);
        } else if self
            .results
            .update(cx, |results, cx| results.focus_grid(window, cx))
        {
            self.results_open = true;
        }
        cx.notify();
    }

    pub(crate) fn blocked_by_changes(&mut self, cx: &mut Context<Self>) -> bool {
        let count = self.results.read(cx).pending_change_count();
        if count == 0 {
            return false;
        }
        session::notify(
            cx,
            NotificationLevel::Warning,
            t("Unsaved changes in the results"),
            if count == 1 {
                ui::tf(
                    "{} · Save or discard the edited cell before running again.",
                    &[&self.document.doc.title],
                )
            } else {
                ui::tf(
                    "{} · Save or discard the {} changes before running again.",
                    &[&self.document.doc.title, &count],
                )
            },
        );
        self.results_open = true;
        cx.notify();
        true
    }
}
