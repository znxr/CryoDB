use std::{
    ops::Range,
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

use crate::{
    QueryItem,
    params::Bound,
    target::{RunScope, RunTarget, TargetKind, run_target, statement_count},
    transaction::{EndReason, Executed},
};

const TICK: Duration = Duration::from_millis(100);
const FLASH: Duration = Duration::from_millis(450);
const LONG_QUERY: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug)]
pub(crate) enum RunStage {
    Asked,
    Filled,
    Confirmed,
}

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
        String::from(t("1 row"))
    } else {
        tf("{} rows", &[&count])
    }
}

pub(crate) fn row_limit(connection: &Connection) -> usize {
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
                    tf("{} returned in {}", &[&rows_label(count), &took]),
                ));
                if rows.is_truncated() {
                    messages.push(ResultMessage::new(
                        MessageLevel::Warning,
                        tf(
                            "Showing the first {} only. The connection's row limit stopped the fetch.",
                            &[&rows_label(count)],
                        ),
                    ));
                }
            }
            Ok(Output::Affected(count)) => messages.push(ResultMessage::new(
                MessageLevel::Success,
                tf("{} affected in {}", &[&rows_label(*count), &took]),
            )),
            Err(error) if error.is_cancelled() => messages.push(ResultMessage::new(
                MessageLevel::Warning,
                tf("Cancelled after {}", &[&took]),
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

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn error_span(
    text: &str,
    statement: &Range<usize>,
    position: Option<usize>,
    message: &str,
) -> Option<Range<usize>> {
    if let Some(position) = position {
        let mut start = position.min(text.len());
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        if text[start..]
            .trim_start_matches([';', ' ', '\n'])
            .is_empty()
        {
            let end = text[..start].trim_end_matches([';', ' ', '\n']).len();
            let word = text[..end].trim_end_matches(is_word).len();
            let start = word.min(end - text[..end].chars().next_back().map_or(0, char::len_utf8));
            return (start < end).then_some(start..end);
        }
        let rest = &text[start..];
        let word = rest.len() - rest.trim_start_matches(is_word).len();
        let length = word.max(rest.chars().next().map_or(0, char::len_utf8));
        return Some(start..start + length);
    }
    let body = text.get(statement.clone())?;
    let quoted = message
        .split(['\'', '"', '`'])
        .skip(1)
        .step_by(2)
        .chain(message.rsplit(": ").next())
        .filter_map(|name| name.rsplit('.').next())
        .filter(|name| !name.is_empty() && name.chars().all(is_word));
    for name in quoted {
        let mut found = body.match_indices(name).filter(|(index, _)| {
            !body[..*index].ends_with(is_word) && !body[index + name.len()..].starts_with(is_word)
        });
        if let (Some((index, _)), None) = (found.next(), found.next()) {
            let start = statement.start + index;
            return Some(start..start + name.len());
        }
    }
    None
}

impl QueryItem {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub(crate) fn has_statement(&self) -> bool {
        !self.document.doc.text.trim().is_empty()
    }

    pub(crate) fn run_target(&self, scope: RunScope, cx: &App) -> Option<RunTarget> {
        let scope = if self.pristine { RunScope::All } else { scope };
        let doc = &self.document;
        run_target(
            self.language(cx),
            &doc.doc.text,
            doc.selected_range(),
            doc.cursor_offset(),
            scope,
        )
    }

    pub(crate) fn run_label(&self, cx: &App) -> &'static str {
        match self
            .run_target(RunScope::Current, cx)
            .map(|target| target.kind)
        {
            Some(TargetKind::Selection) => t("Run selection"),
            Some(TargetKind::Statement)
                if statement_count(self.language(cx), &self.document.doc.text) > 1 =>
            {
                t("Run statement")
            }
            _ => t("Run"),
        }
    }

    pub fn run(&mut self, cx: &mut Context<Self>) {
        self.run_scope(RunScope::Current, cx);
    }

    pub fn run_all(&mut self, cx: &mut Context<Self>) {
        self.run_scope(RunScope::All, cx);
    }

    fn run_scope(&mut self, scope: RunScope, cx: &mut Context<Self>) {
        if self.params.is_some() {
            self.submit_params(cx);
            return;
        }
        self.start_run(scope, RunStage::Asked, cx);
    }

    pub(crate) fn start_run(&mut self, scope: RunScope, stage: RunStage, cx: &mut Context<Self>) {
        self.confirm_run = None;
        self.error_range = None;
        self.fix = None;
        self.last_failure = None;
        if self.running.is_some() || self.transaction_busy.is_some() {
            return;
        }
        if self.run_target(scope, cx).is_none() {
            return;
        }
        if self.blocked_by_changes(cx) {
            return;
        }
        if stage == RunStage::Asked
            && crate::editor_settings(cx).format_on_run
            && !self.document.has_selection()
            && self.can_format(cx)
        {
            self.format(cx);
        }
        let Some(target) = self.run_target(scope, cx) else {
            return;
        };
        self.results_open = true;
        let language = self.language(cx);
        let id = self.document.doc.connection;
        let session = self.session.read(cx);
        let Some(connection) = session.connection(id) else {
            self.show_missing_connection(cx);
            return;
        };
        if session.client(id).is_none() {
            self.pending_run = session.is_connecting(id).then_some(scope);
            self.show_not_connected(None, cx);
            return;
        }
        let options = ExecuteOptions::default().with_row_limit(Some(row_limit(connection)));
        let connection = connection.clone();
        let Some(bound) = self.bind_params(target.range.clone(), stage, scope, false, cx) else {
            return;
        };
        let sql = bound.sql.clone();
        if stage < RunStage::Confirmed
            && let Some((risks, production)) =
                crate::guard::needs_confirmation(&connection, language, &sql)
        {
            self.confirm_run = Some(crate::guard::ConfirmRun {
                scope,
                sql: self.document.doc.text[target.range.clone()].to_string(),
                range: target.range,
                risks,
                production,
            });
            cx.notify();
            return;
        }
        let cancel = CancelToken::new();
        let execute = if self.manual_transactions(cx) {
            self.execute_in_transaction(id, sql, options, cancel.clone(), cx)
        } else {
            let execute = self.session.update(cx, |session, cx| {
                session.execute(id, sql, options, cancel.clone(), cx)
            });
            cx.spawn(async move |_, _| Executed {
                result: execute.await,
                detached: false,
            })
        };
        let task = cx.spawn(async move |this, cx| {
            let executed = execute.await;
            this.update(cx, |item, cx| item.finish_run(executed, &bound, cx))
                .ok();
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
        self.flash_range(target.range, cx);
        cx.notify();
    }

    fn flash_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let start = self.document.cursor_at(range.start).line;
        let end = self.document.cursor_at(range.end).line;
        self.flash = Some(start..end + 1);
        self.flash_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            this.update(cx, |item, cx| {
                item.flash = None;
                item.flash_task = None;
                cx.notify();
            })
            .ok();
        }));
    }

    fn finish_run(&mut self, executed: Executed, bound: &Bound, cx: &mut Context<Self>) {
        let Some(running) = self.running.take() else {
            return;
        };
        let wall = running.elapsed();
        if let Ok(outcomes) = &executed.result {
            self.track_transaction(outcomes);
        }
        let failed = match &executed.result {
            Ok(outcomes) => outcomes.iter().any(|outcome| !outcome.is_ok()),
            Err(_) => true,
        };
        if wall >= LONG_QUERY
            && !running.is_cancelling()
            && cx.active_window().is_none()
            && crate::editor_settings(cx).notify_long_queries
        {
            let title = if failed {
                t("Query failed")
            } else {
                t("Query finished")
            };
            let body = format!("{} · {}", self.document.doc.title, duration_label(wall));
            crate::desktop::notify(title.to_string(), body, cx);
        }
        match executed.result {
            Ok(outcomes) => self.show_outcomes(&outcomes, wall, bound, cx),
            Err(error) => self.show_error(&error, wall, bound, cx),
        }
        if executed.detached {
            self.end_transaction(EndReason::Reset, cx);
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
                t("Query cancelled"),
                tf("Stopped after {}.", &[&duration_label(wall)]),
                cx,
            );
        });
    }

    fn show_outcomes(
        &mut self,
        outcomes: &[StatementOutcome],
        wall: Duration,
        bound: &Bound,
        cx: &mut Context<Self>,
    ) {
        let messages = outcome_messages(outcomes);
        if let Some(failed) = outcomes.iter().find(|outcome| !outcome.is_ok()) {
            match failed.error() {
                Some(error) if error.is_cancelled() => self.show_cancelled(wall, cx),
                Some(error) => {
                    let range = bound.document_offset(failed.span.start)
                        ..bound.document_offset(failed.span.end);
                    let position = error
                        .position()
                        .map(|position| bound.document_offset(position));
                    self.error_range = error_span(
                        &self.document.doc.text,
                        &range,
                        position,
                        &error.to_string(),
                    );
                    let offset = self
                        .error_range
                        .as_ref()
                        .map(|range| range.start)
                        .or(position)
                        .unwrap_or(range.start);
                    self.last_failure = self.document.doc.text.get(range.clone()).map(|sql| {
                        crate::ai_fix::FailedRun {
                            range,
                            sql: sql.to_string(),
                            error: error.to_string(),
                        }
                    });
                    self.show_failure(error.to_string(), Some(offset), cx);
                    self.offer_fix(cx);
                }
                None => {}
            }
            self.results
                .update(cx, |results, cx| results.set_messages(messages, cx));
            return;
        }
        let sets: Vec<_> = outcomes
            .iter()
            .filter_map(StatementOutcome::rows)
            .map(|rows| rows.shared())
            .collect();
        if !sets.is_empty() {
            let connection = self.document.doc.connection;
            self.results.update(cx, |results, cx| {
                results.set_connection(Some(connection), cx);
                results.set_results(sets, cx);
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
            (0, 1) => String::from(t("Statement executed")),
            (0, count) => tf("{} statements executed", &[&count]),
            (affected, _) => tf("{} affected", &[&rows_label(affected)]),
        };
        let mut detail = tf("Finished in {}", &[&duration_label(elapsed)]);
        if affected > 0 && outcomes.len() > 1 {
            detail.push(' ');
            detail.push_str(&tf("across {} statements", &[&outcomes.len()]));
        }
        detail.push('.');
        match warning_count(outcomes) {
            0 => {}
            1 => {
                detail.push(' ');
                detail.push_str(t("1 warning in Messages."));
            }
            count => {
                detail.push(' ');
                detail.push_str(&tf("{} warnings in Messages.", &[&count]));
            }
        }
        self.results.update(cx, |results, cx| {
            results.show_notice(IconName::CheckCircle, title, detail, cx);
            results.set_messages(messages, cx);
        });
    }

    fn show_error(
        &mut self,
        error: &SessionError,
        wall: Duration,
        bound: &Bound,
        cx: &mut Context<Self>,
    ) {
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
        let offset = error
            .position()
            .map(|position| bound.document_offset(position));
        let text = &self.document.doc.text;
        self.error_range = error_span(text, &(0..text.len()), offset, "");
        self.show_failure(error.to_string(), offset, cx);
        let message = ResultMessage::new(MessageLevel::Error, error.to_string());
        self.results
            .update(cx, |results, cx| results.set_messages(vec![message], cx));
    }

    fn show_failure(&mut self, message: String, offset: Option<usize>, cx: &mut Context<Self>) {
        let title = match offset {
            Some(offset) => {
                self.reveal_offset(offset, cx);
                tf(
                    "Query failed at line {}",
                    &[&(self.document.cursor.line + 1)],
                )
            }
            None => String::from(t("Query failed")),
        };
        self.results.update(cx, |results, cx| {
            results.show_notice(IconName::XCircle, title, message, cx);
        });
    }

    fn offer_fix(&mut self, cx: &mut Context<Self>) {
        if self.last_failure.is_none() || !self.ai_fix_available(cx) {
            return;
        }
        let weak = cx.entity().downgrade();
        self.results.update(cx, |results, cx| {
            results.set_notice_action(
                t("Fix with AI"),
                IconName::Sparkles,
                move |_, cx| {
                    weak.update(cx, |item, cx| item.start_fix(cx)).ok();
                },
                cx,
            );
        });
    }

    fn reveal_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.document.move_to_offset(offset);
        self.completion = None;
        self.scroll_to_cursor();
        cx.notify();
    }

    fn show_missing_connection(&mut self, cx: &mut Context<Self>) {
        self.results.update(cx, |results, cx| {
            results.show_notice(
                IconName::AlertTriangle,
                t("Connection not found"),
                t("This tab's connection was removed. Pick another one from the toolbar."),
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
                    tf("Connecting to {}…", &[&name]),
                    t("The query runs as soon as the connection is open."),
                    cx,
                );
                return;
            }
            let detail = reason.unwrap_or_else(|| String::from(t("Connect to run this query.")));
            results.show_notice(
                IconName::Unplug,
                tf("{} is not connected", &[&name]),
                detail,
                cx,
            );
            results.set_notice_action(
                t("Connect"),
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
        self.pending_run.get_or_insert(RunScope::Current);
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
                        if let Some(scope) = item.pending_run.take() {
                            item.run_scope(scope, cx);
                        }
                    }
                    Err(error) => {
                        if item.pending_run.take().is_some() {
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
                if status != Some(ConnectionStatus::Connected) {
                    self.end_transaction(EndReason::Disconnected, cx);
                }
                match status {
                    Some(ConnectionStatus::Connected) => {
                        if let Some(scope) = self.pending_run.take() {
                            self.run_scope(scope, cx);
                        }
                    }
                    Some(ConnectionStatus::Failed | ConnectionStatus::Disconnected)
                        if self.pending_run.is_some() =>
                    {
                        self.pending_run = None;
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
                self.end_transaction(EndReason::Disconnected, cx);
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
                        tf("Couldn't switch to {}", &[&database]),
                        error.to_string(),
                    );
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn explain(&mut self, cx: &mut Context<Self>) {
        self.params = None;
        self.confirm_run = None;
        self.explain_stage(RunStage::Asked, cx);
    }

    pub(crate) fn explain_stage(&mut self, stage: RunStage, cx: &mut Context<Self>) {
        let Some(target) = self.run_target(RunScope::Current, cx) else {
            return;
        };
        let connection = self.document.doc.connection;
        let Some(bound) = self.bind_params(target.range, stage, RunScope::Current, true, cx) else {
            return;
        };
        self.results
            .update(cx, |results, cx| results.explain(connection, bound.sql, cx));
        self.results_open = true;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(text: &str, position: Option<usize>, message: &str) -> Option<String> {
        error_span(text, &(0..text.len()), position, message).map(|range| text[range].to_string())
    }

    #[test]
    fn underlines_the_token_at_the_position() {
        let sql = "SELECT * FORM users;";
        assert_eq!(span(sql, Some(9), "").as_deref(), Some("FORM"));
        assert_eq!(span("SELECT 1 +;", Some(10), "").as_deref(), Some("+"));
        assert_eq!(span("SELECT a FROM", Some(13), "").as_deref(), Some("FROM"));
        assert_eq!(span("SELECT ñandú", Some(8), "").as_deref(), Some("ñandú"));
        assert_eq!(span("", Some(4), ""), None);
    }

    #[test]
    fn finds_the_name_in_the_message_only_when_it_is_unique() {
        let sql = "SELECT nme FROM users WHERE id = 1";
        assert_eq!(
            span(sql, None, "no such column: nme").as_deref(),
            Some("nme")
        );
        assert_eq!(
            span(sql, None, "Unknown column 'u.nme' in 'field list'").as_deref(),
            Some("nme")
        );
        assert_eq!(span("SELECT a FROM a", None, "no such table: a"), None);
        assert_eq!(span(sql, None, "UNIQUE constraint failed"), None);
    }
}
