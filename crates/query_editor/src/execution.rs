use std::{
    mem,
    time::{Duration, Instant},
};

use domain::{Connection, ConnectionStatus, ResultSet};
use gpui::Task;
use results::{MessageLevel, ResultMessage};
use session::{
    SessionError, SessionEvent,
    db::{
        CancelToken, DEFAULT_ROW_LIMIT, DbError, ExecuteOptions, NoticeLevel, Output,
        StatementOutcome,
    },
};
use ui::prelude::*;

use crate::QueryItem;

const TICK: Duration = Duration::from_millis(100);

pub(crate) struct Running {
    _task: Task<()>,
    _ticker: Task<()>,
    cancel: CancelToken,
    started: Instant,
}

impl Running {
    pub(crate) fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub(crate) fn is_cancelling(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

pub(crate) fn duration_label(elapsed: Duration) -> String {
    let millis = elapsed.as_millis();
    if millis < 1_000 {
        format!("{millis} ms")
    } else {
        format!("{:.2} s", elapsed.as_secs_f64())
    }
}

fn rows_label(count: u64) -> String {
    if count == 1 {
        String::from("1 row")
    } else {
        format!("{count} rows")
    }
}

fn row_limit(connection: &Connection) -> usize {
    connection
        .profile
        .options
        .row_limit
        .and_then(|limit| usize::try_from(limit).ok())
        .filter(|limit| *limit > 0)
        .unwrap_or(DEFAULT_ROW_LIMIT)
}

fn one_line(statement: &str) -> String {
    statement.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn outcome_messages(outcomes: &[StatementOutcome]) -> Vec<ResultMessage> {
    let mut messages = Vec::new();
    for outcome in outcomes {
        messages.push(ResultMessage::new(
            MessageLevel::Statement,
            one_line(&outcome.statement),
        ));
        let took = duration_label(outcome.elapsed);
        match &outcome.output {
            Ok(Output::Rows(rows)) => {
                let count = rows.row_count() as u64;
                messages.push(ResultMessage::new(
                    MessageLevel::Success,
                    format!("{} returned in {took}", rows_label(count)),
                ));
                if rows.is_truncated() {
                    messages.push(ResultMessage::new(
                        MessageLevel::Warning,
                        format!(
                            "Showing the first {} only. The connection's row limit stopped the fetch.",
                            rows_label(count)
                        ),
                    ));
                }
            }
            Ok(Output::Affected(count)) => messages.push(ResultMessage::new(
                MessageLevel::Success,
                format!("{} affected in {took}", rows_label(*count)),
            )),
            Err(error) if error.is_cancelled() => messages.push(ResultMessage::new(
                MessageLevel::Warning,
                format!("Cancelled after {took}"),
            )),
            Err(error) => messages.push(ResultMessage::new(MessageLevel::Error, error.to_string())),
        }
        for notice in &outcome.notices {
            let level = match notice.level {
                NoticeLevel::Note => MessageLevel::Info,
                NoticeLevel::Warning => MessageLevel::Warning,
                NoticeLevel::Error => MessageLevel::Error,
            };
            let text = match &notice.code {
                Some(code) => format!("{code}: {}", notice.message),
                None => notice.message.to_string(),
            };
            messages.push(ResultMessage::new(level, text));
        }
    }
    messages
}

fn warning_count(outcomes: &[StatementOutcome]) -> usize {
    outcomes
        .iter()
        .flat_map(|outcome| &outcome.notices)
        .filter(|notice| notice.level != NoticeLevel::Note)
        .count()
}

impl QueryItem {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub(crate) fn has_statement(&self) -> bool {
        !self.document.doc.text.trim().is_empty()
    }

    pub fn run(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || !self.has_statement() {
            return;
        }
        self.results_open = true;
        let id = self.document.doc.connection;
        let session = self.session.read(cx);
        let Some(connection) = session.connection(id) else {
            self.show_missing_connection(cx);
            return;
        };
        if session.client(id).is_none() {
            self.pending_run = session.is_connecting(id);
            self.show_not_connected(None, cx);
            return;
        }
        let options = ExecuteOptions::default().with_row_limit(Some(row_limit(connection)));
        let sql = self.document.doc.text.to_string();
        let cancel = CancelToken::new();
        let execute = self.session.update(cx, |session, cx| {
            session.execute(id, sql, options, cancel.clone(), cx)
        });
        let task = cx.spawn(async move |this, cx| {
            let result = execute.await;
            this.update(cx, |item, cx| item.finish_run(result, cx)).ok();
        });
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        self.running = Some(Running {
            _task: task,
            _ticker: ticker,
            cancel,
            started: Instant::now(),
        });
        cx.notify();
    }

    fn finish_run(
        &mut self,
        result: Result<Vec<StatementOutcome>, SessionError>,
        cx: &mut Context<Self>,
    ) {
        let Some(running) = self.running.take() else {
            return;
        };
        let wall = running.elapsed();
        match result {
            Ok(outcomes) => self.show_outcomes(&outcomes, wall, cx),
            Err(error) => self.show_error(&error, wall, cx),
        }
        self.results_open = true;
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        let Some(running) = self.running.as_ref() else {
            return;
        };
        if running.is_cancelling() {
            let wall = running.elapsed();
            self.running = None;
            self.show_cancelled(wall, cx);
        } else {
            running.cancel.cancel();
        }
        cx.notify();
    }

    fn show_cancelled(&mut self, wall: Duration, cx: &mut Context<Self>) {
        self.results.update(cx, |results, cx| {
            results.show_notice(
                IconName::Stop,
                "Query cancelled",
                format!("Stopped after {}.", duration_label(wall)),
                cx,
            );
        });
    }

    fn show_outcomes(
        &mut self,
        outcomes: &[StatementOutcome],
        wall: Duration,
        cx: &mut Context<Self>,
    ) {
        let messages = outcome_messages(outcomes);
        if let Some(failed) = outcomes.iter().find(|outcome| !outcome.is_ok()) {
            match failed.error() {
                Some(error) if error.is_cancelled() => self.show_cancelled(wall, cx),
                Some(error) => {
                    let offset = error.position().unwrap_or(failed.span.start);
                    self.show_failure(error.to_string(), Some(offset), cx);
                }
                None => {}
            }
            self.results
                .update(cx, |results, cx| results.set_messages(messages, cx));
            return;
        }
        if let Some(rows) = outcomes.iter().rev().find_map(StatementOutcome::rows) {
            let rows = rows.shared();
            self.results.update(cx, |results, cx| {
                results.set_result(Some(rows), cx);
                results.set_messages(messages, cx);
                results.show_data(cx);
            });
            return;
        }
        let affected: u64 = outcomes
            .iter()
            .filter_map(StatementOutcome::rows_affected)
            .sum();
        let elapsed: Duration = outcomes.iter().map(|outcome| outcome.elapsed).sum();
        let title = match (affected, outcomes.len()) {
            (0, 1) => String::from("Statement executed"),
            (0, count) => format!("{count} statements executed"),
            (affected, _) => format!("{} affected", rows_label(affected)),
        };
        let mut detail = format!("Finished in {}", duration_label(elapsed));
        if affected > 0 && outcomes.len() > 1 {
            detail.push_str(&format!(" across {} statements", outcomes.len()));
        }
        detail.push('.');
        match warning_count(outcomes) {
            0 => {}
            1 => detail.push_str(" 1 warning in Messages."),
            count => detail.push_str(&format!(" {count} warnings in Messages.")),
        }
        self.results.update(cx, |results, cx| {
            results.show_notice(IconName::CheckCircle, title, detail, cx);
            results.set_messages(messages, cx);
        });
    }

    fn show_error(&mut self, error: &SessionError, wall: Duration, cx: &mut Context<Self>) {
        if error.is_cancelled() {
            self.show_cancelled(wall, cx);
            return;
        }
        let lost_connection = matches!(error, SessionError::NotConnected(_))
            || error.db().is_some_and(DbError::is_connection_problem);
        if lost_connection {
            self.show_not_connected(Some(error.to_string()), cx);
            return;
        }
        self.show_failure(error.to_string(), error.position(), cx);
        let message = ResultMessage::new(MessageLevel::Error, error.to_string());
        self.results
            .update(cx, |results, cx| results.set_messages(vec![message], cx));
    }

    fn show_failure(&mut self, message: String, offset: Option<usize>, cx: &mut Context<Self>) {
        let title = match offset {
            Some(offset) => {
                self.reveal_offset(offset, cx);
                format!("Query failed at line {}", self.document.cursor.line + 1)
            }
            None => String::from("Query failed"),
        };
        self.results.update(cx, |results, cx| {
            results.show_notice(IconName::XCircle, title, message, cx);
        });
    }

    fn reveal_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.document.move_to_offset(offset);
        self.completion = None;
        self.scroll.scroll_to_item(self.document.cursor.line);
        cx.notify();
    }

    fn show_missing_connection(&mut self, cx: &mut Context<Self>) {
        self.results.update(cx, |results, cx| {
            results.show_notice(
                IconName::AlertTriangle,
                "Connection not found",
                "This tab's connection was removed. Pick another one from the toolbar.",
                cx,
            );
        });
        cx.notify();
    }

    fn show_not_connected(&mut self, reason: Option<String>, cx: &mut Context<Self>) {
        let id = self.document.doc.connection;
        let session = self.session.read(cx);
        let Some(connection) = session.connection(id) else {
            self.show_missing_connection(cx);
            return;
        };
        let name = connection.name.clone();
        let connecting = session.is_connecting(id);
        let reason = reason.or_else(|| {
            (connection.status == ConnectionStatus::Failed)
                .then(|| connection.error.as_deref().map(str::to_string))
                .flatten()
        });
        let weak = cx.entity().downgrade();
        self.results.update(cx, |results, cx| {
            if connecting {
                results.show_notice(
                    IconName::Loader,
                    format!("Connecting to {name}…"),
                    "The query runs as soon as the connection is open.",
                    cx,
                );
                return;
            }
            let detail = reason.unwrap_or_else(|| String::from("Connect to run this query."));
            results.show_notice(
                IconName::Unplug,
                format!("{name} is not connected"),
                detail,
                cx,
            );
            results.set_notice_action(
                "Connect",
                IconName::Plug,
                move |_, cx| {
                    weak.update(cx, |item, cx| item.connect_and_run(cx)).ok();
                },
                cx,
            );
        });
        cx.notify();
    }

    fn connect_and_run(&mut self, cx: &mut Context<Self>) {
        let id = self.document.doc.connection;
        let connect = self
            .session
            .update(cx, |session, cx| session.connect(id, None, cx));
        self.pending_run = true;
        self.show_not_connected(None, cx);
        cx.spawn(async move |this, cx| {
            let result = connect.await;
            this.update(cx, |item, cx| {
                if item.document.doc.connection != id {
                    return;
                }
                match result {
                    Ok(()) => {
                        item.session
                            .update(cx, |session, cx| session.activate(id, cx));
                        if mem::take(&mut item.pending_run) {
                            item.run(cx);
                        }
                    }
                    Err(error) => {
                        if mem::take(&mut item.pending_run) {
                            let reason = (!error.is_cancelled()).then(|| error.to_string());
                            item.show_not_connected(reason, cx);
                        }
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn session_event(&mut self, event: &SessionEvent, cx: &mut Context<Self>) {
        let id = self.document.doc.connection;
        match *event {
            SessionEvent::StatusChanged(changed) if changed == id => {
                let status = self
                    .session
                    .read(cx)
                    .connection(id)
                    .map(|connection| connection.status);
                match status {
                    Some(ConnectionStatus::Connected) => {
                        if mem::take(&mut self.pending_run) {
                            self.run(cx);
                        }
                    }
                    Some(ConnectionStatus::Failed | ConnectionStatus::Disconnected)
                        if self.pending_run =>
                    {
                        self.pending_run = false;
                        self.show_not_connected(None, cx);
                    }
                    _ => {}
                }
                self.refresh_databases(cx);
            }
            SessionEvent::CatalogLoaded(changed) | SessionEvent::ConnectionUpdated(changed)
                if changed == id =>
            {
                self.refresh_databases(cx);
            }
            SessionEvent::ConnectionRemoved(changed) if changed == id => {
                self.databases = None;
                cx.notify();
            }
            _ => {}
        }
    }

    pub(crate) fn refresh_databases(&mut self, cx: &mut Context<Self>) {
        let id = self.document.doc.connection;
        let session = self.session.read(cx);
        if !session.supports_database_switch(id) || session.client(id).is_none() {
            self.databases = None;
            self.databases_task = None;
            return;
        }
        let load = self
            .session
            .update(cx, |session, cx| session.databases(id, cx));
        self.databases_task = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |item, cx| {
                item.databases_task = None;
                if item.document.doc.connection != id {
                    return;
                }
                item.databases = Some(result.unwrap_or_default());
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn switch_database(&mut self, database: SharedString, cx: &mut Context<Self>) {
        let id = self.document.doc.connection;
        let switch = self.session.update(cx, |session, cx| {
            session.switch_database(id, database.to_string(), cx)
        });
        cx.spawn(async move |_, cx| {
            if let Err(error) = switch.await
                && !error.is_cancelled()
            {
                cx.update(|cx| {
                    session::notify(
                        cx,
                        domain::NotificationLevel::Error,
                        format!("Couldn't switch to {database}"),
                        error.to_string(),
                    );
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn explain(&mut self, cx: &mut Context<Self>) {
        if !self.has_statement() {
            return;
        }
        let (connection, sql) = (self.document.doc.connection, self.document.doc.text.clone());
        self.results.update(cx, |results, cx| {
            results.explain(connection, sql.to_string(), cx)
        });
        self.results_open = true;
        cx.notify();
    }
}
