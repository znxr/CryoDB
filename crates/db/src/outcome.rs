use std::{ops::Range, sync::Arc, time::Duration};

use crate::{error::DbError, result::QueryResult};

pub const DEFAULT_ROW_LIMIT: usize = 1_000;

#[derive(Clone, Debug)]
pub struct ExecuteOptions {
    pub row_limit: Option<usize>,
    pub read_only: bool,
    pub database: Option<String>,
    pub continue_on_error: bool,
    pub collect_warnings: bool,
    pub single_statement: bool,
}

impl Default for ExecuteOptions {
    fn default() -> Self {
        Self {
            row_limit: Some(DEFAULT_ROW_LIMIT),
            read_only: false,
            database: None,
            continue_on_error: false,
            collect_warnings: true,
            single_statement: false,
        }
    }
}

impl ExecuteOptions {
    pub fn read_only() -> Self {
        Self {
            read_only: true,
            ..Self::default()
        }
    }

    pub fn single_statement(mut self) -> Self {
        self.single_statement = true;
        self
    }

    pub fn with_row_limit(mut self, limit: Option<usize>) -> Self {
        self.row_limit = limit;
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NoticeLevel {
    Note,
    Warning,
    Error,
}

impl NoticeLevel {
    pub(crate) fn parse(raw: &str) -> Self {
        match raw.to_ascii_lowercase().as_str() {
            "error" => Self::Error,
            "note" | "info" | "notice" => Self::Note,
            _ => Self::Warning,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Notice {
    pub level: NoticeLevel,
    pub code: Option<Arc<str>>,
    pub message: Arc<str>,
}

#[derive(Clone, Debug)]
pub enum Output {
    Rows(Arc<QueryResult>),
    Affected(u64),
}

#[derive(Clone, Debug)]
pub struct StatementOutcome {
    pub statement: Arc<str>,
    pub span: Range<usize>,
    pub elapsed: Duration,
    pub output: Result<Output, DbError>,
    pub notices: Vec<Notice>,
}

impl StatementOutcome {
    pub fn rows(&self) -> Option<&Arc<QueryResult>> {
        match &self.output {
            Ok(Output::Rows(rows)) => Some(rows),
            _ => None,
        }
    }

    pub fn rows_affected(&self) -> Option<u64> {
        match &self.output {
            Ok(Output::Affected(count)) => Some(*count),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<&DbError> {
        self.output.as_ref().err()
    }

    pub fn is_ok(&self) -> bool {
        self.output.is_ok()
    }
}
