use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use domain::{ConnectionStatus, ConsoleLevel, ExecutionStatus, NotificationLevel, fixtures};
use gpui::Task;
use session::{ConsoleStore, HistoryRecord, HistoryStore};
use ui::prelude::*;

use crate::{
    QueryItem,
    sql::{first_line, from_table},
};

const RUN_DELAY: Duration = Duration::from_millis(700);

pub(crate) struct Running {
    _task: Task<()>,
    started: Instant,
}

impl Running {
    fn elapsed_ms(&self) -> u32 {
        u32::try_from(self.started.elapsed().as_millis()).unwrap_or(u32::MAX)
    }
}

impl QueryItem {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    fn connection_label(&self, cx: &App) -> (Arc<str>, ConnectionStatus) {
        self.session
            .read(cx)
            .connection(self.document.doc.connection)
            .map_or(
                (Arc::from("Unknown connection"), ConnectionStatus::Failed),
                |connection| (connection.name.clone(), connection.status),
            )
    }

    fn has_statement(&self, cx: &mut Context<Self>) -> bool {
        if self.document.doc.text.trim().is_empty() {
            session::notify(
                cx,
                NotificationLevel::Warning,
                "Nothing to run",
                "Write a statement first, then press Ctrl Enter.",
            );
            return false;
        }
        true
    }

    pub fn run(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            session::notify(
                cx,
                NotificationLevel::Info,
                "Query already running",
                "Wait for it to finish or press Stop to cancel it.",
            );
            return;
        }
        if !self.has_statement(cx) {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RUN_DELAY).await;
            this.update(cx, |item, cx| item.finish_run(cx)).ok();
        });
        self.running = Some(Running {
            _task: task,
            started: Instant::now(),
        });
        self.results_open = true;
        cx.notify();
    }

    fn finish_run(&mut self, cx: &mut Context<Self>) {
        let Some(running) = self.running.take() else {
            return;
        };
        let wall_ms = running.elapsed_ms();
        let doc = &self.document.doc;
        let connection = doc.connection;
        let statement = doc.text.clone();
        let summary = first_line(&statement);
        let (source, status) = self.connection_label(cx);

        if matches!(
            status,
            ConnectionStatus::Failed | ConnectionStatus::Disconnected
        ) {
            let error: Arc<str> = Arc::from(format!(
                "could not reach {source}: connection is {}",
                status.label().to_lowercase()
            ));
            ConsoleStore::global(cx).update(cx, |console, cx| {
                console.push(ConsoleLevel::Error, source.clone(), error.clone(), None, cx);
            });
            HistoryStore::global(cx).update(cx, |history, cx| {
                history.record(
                    HistoryRecord {
                        connection,
                        statement,
                        duration_ms: wall_ms,
                        rows: None,
                        status: ExecutionStatus::Failed,
                        error: Some(error.clone()),
                    },
                    cx,
                );
            });
            session::notify(
                cx,
                NotificationLevel::Error,
                "Query failed",
                format!("{source}: {error}"),
            );
            cx.notify();
            return;
        }

        let needs_result = self.results.read(cx).row_count().is_none();
        let fallback = needs_result
            .then(|| from_table(&statement))
            .flatten()
            .map(|table| fixtures::dataset_for(&table));
        self.results.update(cx, |results, cx| {
            if let Some(result) = fallback {
                results.set_result(Some(result), cx);
            }
            results.run(cx);
        });
        let results = self.results.read(cx);
        let rows = results.row_count();
        let duration_ms = results
            .elapsed_ms()
            .and_then(|elapsed| u32::try_from(elapsed).ok())
            .unwrap_or(wall_ms);
        ConsoleStore::global(cx).update(cx, |console, cx| {
            console.push(ConsoleLevel::Query, source, summary, Some(duration_ms), cx);
        });
        HistoryStore::global(cx).update(cx, |history, cx| {
            history.record(
                HistoryRecord {
                    connection,
                    statement,
                    duration_ms,
                    rows: rows.and_then(|rows| u64::try_from(rows).ok()),
                    status: ExecutionStatus::Success,
                    error: None,
                },
                cx,
            );
        });
        self.results_open = true;
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(running) = self.running.take() else {
            return false;
        };
        let duration_ms = running.elapsed_ms();
        drop(running);
        let (source, _) = self.connection_label(cx);
        let doc = &self.document.doc;
        let record = HistoryRecord {
            connection: doc.connection,
            statement: doc.text.clone(),
            duration_ms,
            rows: None,
            status: ExecutionStatus::Cancelled,
            error: Some(Arc::from("canceling statement due to user request")),
        };
        ConsoleStore::global(cx).update(cx, |console, cx| {
            console.push(
                ConsoleLevel::Warning,
                source,
                "Statement cancelled by user",
                Some(duration_ms),
                cx,
            );
        });
        HistoryStore::global(cx).update(cx, |history, cx| {
            history.record(record, cx);
        });
        cx.notify();
        true
    }

    pub fn explain(&mut self, cx: &mut Context<Self>) {
        if !self.has_statement(cx) {
            return;
        }
        let (source, _) = self.connection_label(cx);
        let summary = first_line(&self.document.doc.text);
        let cost = 40 + self.document.doc.text.len() % 900;
        self.results.update(cx, |results, cx| results.run(cx));
        self.results_open = true;
        ConsoleStore::global(cx).update(cx, |console, cx| {
            console.push(
                ConsoleLevel::Notice,
                source.clone(),
                format!("EXPLAIN {summary}"),
                Some(12),
                cx,
            );
        });
        session::notify(
            cx,
            NotificationLevel::Info,
            "Execution plan ready",
            format!("{source}: estimated cost 0.42..{cost}.18, plan shown in the results pane."),
        );
        cx.notify();
    }
}
