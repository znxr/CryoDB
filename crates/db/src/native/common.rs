use std::{borrow::Cow, ops::Range, pin::pin, sync::Arc, time::Duration};

use domain::{ColumnType, Value};
use futures::future::{Either, select};

use crate::{
    cancel::CancelToken,
    error::DbError,
    execute::ScriptRun,
    explain::Plan,
    outcome::{ExecuteOptions, Notice, Output, StatementOutcome},
    result::{ColumnInfo, QueryResult},
    sql::Statement,
};

pub(crate) type ReadOnlyCheck = dyn Fn(&str) -> Option<DbError> + Send + Sync;

pub(crate) const SAMPLE_LIMIT: usize = 2_000;

pub(crate) fn text(value: impl Into<String>) -> Value {
    Value::Text(Cow::Owned(value.into()))
}

pub(crate) fn column(
    name: impl Into<Arc<str>>,
    source: impl Into<Arc<str>>,
    ty: ColumnType,
) -> ColumnInfo {
    ColumnInfo {
        name: name.into(),
        source_type: source.into(),
        ty,
    }
}

pub(crate) fn unsigned(value: u64) -> Value {
    i64::try_from(value).map_or_else(|_| text(value.to_string()), Value::Int)
}

pub(crate) fn json_value(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(flag) => Value::Bool(*flag),
        serde_json::Value::Number(number) => number
            .as_i64()
            .map(Value::Int)
            .or_else(|| number.as_f64().map(Value::Float))
            .unwrap_or_else(|| text(number.to_string())),
        serde_json::Value::String(value) => text(value.as_str()),
        other => text(other.to_string()),
    }
}

pub(crate) struct Table {
    columns: Vec<ColumnInfo>,
    rows: Vec<Box<[Value]>>,
    limit: Option<usize>,
    truncated: bool,
}

impl Table {
    pub(crate) fn new(columns: Vec<ColumnInfo>, limit: Option<usize>) -> Self {
        Self {
            columns,
            rows: Vec::new(),
            limit,
            truncated: false,
        }
    }

    pub(crate) fn is_full(&self) -> bool {
        self.limit.is_some_and(|limit| self.rows.len() >= limit)
    }

    pub(crate) fn push(&mut self, row: Vec<Value>) -> bool {
        if self.is_full() {
            self.truncated = true;
            return false;
        }
        self.rows.push(row.into_boxed_slice());
        true
    }

    pub(crate) fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn into_result(self, statement: &str, elapsed: Duration) -> Arc<QueryResult> {
        Arc::new(QueryResult::new(
            statement.into(),
            self.columns,
            self.rows,
            elapsed,
            self.truncated,
        ))
    }

    pub(crate) fn into_output(self, statement: &str, elapsed: Duration) -> Output {
        Output::Rows(self.into_result(statement, elapsed))
    }
}

pub(crate) fn text_table(header: &str, lines: impl IntoIterator<Item = String>) -> Table {
    let mut table = Table::new(vec![column(header, "text", ColumnType::Text)], None);
    for line in lines {
        table.push(vec![text(line)]);
    }
    table
}

pub(crate) fn plan_from_text(statement: &str, plan: String) -> Plan {
    let rows = text_table("QUERY PLAN", plan.lines().map(str::to_owned))
        .into_result(statement, Duration::ZERO);
    Plan {
        text: plan.into(),
        rows,
    }
}

#[derive(Default)]
pub(crate) struct Step {
    pub(crate) outputs: Vec<Output>,
    pub(crate) notices: Vec<Notice>,
    pub(crate) poisoned: bool,
}

impl Step {
    pub(crate) fn one(output: Output) -> Self {
        Self {
            outputs: vec![output],
            ..Self::default()
        }
    }

    pub(crate) fn with_notices(mut self, notices: Vec<Notice>) -> Self {
        self.notices = notices;
        self
    }
}

fn outcome(
    text: &str,
    span: Range<usize>,
    elapsed: Duration,
    output: Result<Output, DbError>,
    notices: Vec<Notice>,
) -> StatementOutcome {
    StatementOutcome {
        statement: text.into(),
        span,
        elapsed,
        output,
        notices,
    }
}

pub(crate) async fn cancellable<F: std::future::Future>(
    cancel: &CancelToken,
    work: F,
) -> Option<F::Output> {
    match select(pin!(work), pin!(cancel.cancelled())).await {
        Either::Left((result, _)) => Some(result),
        Either::Right(_) => None,
    }
}

pub(crate) struct Runner<'s, 'a> {
    statements: &'s [Statement<'a>],
    index: usize,
    options: &'s ExecuteOptions,
    cancel: &'s CancelToken,
    read_only: Option<&'s ReadOnlyCheck>,
    script: ScriptRun,
    stopped: bool,
}

impl<'s, 'a> Runner<'s, 'a> {
    pub(crate) fn new(
        statements: &'s [Statement<'a>],
        options: &'s ExecuteOptions,
        cancel: &'s CancelToken,
        read_only: Option<&'s ReadOnlyCheck>,
    ) -> Result<Self, DbError> {
        if statements.is_empty() {
            return Err(DbError::EmptyQuery);
        }
        Ok(Self {
            statements,
            index: 0,
            options,
            cancel,
            read_only: if options.read_only { read_only } else { None },
            script: ScriptRun {
                outcomes: Vec::with_capacity(statements.len()),
                poisoned: false,
            },
            stopped: false,
        })
    }

    pub(crate) fn next(&mut self) -> Option<Statement<'a>> {
        while !self.stopped {
            let statement = self.statements.get(self.index)?.clone();
            self.index += 1;
            if self.cancel.is_cancelled() {
                self.fail(&statement, Duration::ZERO, DbError::Cancelled);
                self.stopped = true;
                return None;
            }
            if let Some(error) = self
                .read_only
                .and_then(|check| check(statement.executable()))
            {
                self.fail(&statement, Duration::ZERO, error);
                if !self.options.continue_on_error {
                    self.stopped = true;
                }
                continue;
            }
            return Some(statement);
        }
        None
    }

    fn fail(&mut self, statement: &Statement<'_>, elapsed: Duration, error: DbError) {
        self.script.outcomes.push(outcome(
            statement.text,
            statement.span.clone(),
            elapsed,
            Err(error),
            Vec::new(),
        ));
    }

    pub(crate) fn record(
        &mut self,
        statement: &Statement<'_>,
        elapsed: Duration,
        finished: Option<Result<Step, DbError>>,
    ) {
        match finished {
            None => {
                self.script.poisoned = true;
                self.stopped = true;
                self.fail(statement, elapsed, DbError::Cancelled);
            }
            Some(Err(error)) => {
                self.script.poisoned |= matches!(error, DbError::Closed);
                if !self.options.continue_on_error || self.script.poisoned {
                    self.stopped = true;
                }
                self.fail(statement, elapsed, error);
            }
            Some(Ok(step)) => {
                self.script.poisoned |= step.poisoned;
                let mut notices = Some(step.notices);
                let outputs = if step.outputs.is_empty() {
                    vec![Output::Affected(0)]
                } else {
                    step.outputs
                };
                for mut output in outputs {
                    if let Output::Rows(rows) = &mut output
                        && let Some(result) = Arc::get_mut(rows)
                    {
                        result.set_elapsed(elapsed);
                    }
                    self.script.outcomes.push(outcome(
                        statement.text,
                        statement.span.clone(),
                        elapsed,
                        Ok(output),
                        notices.take().unwrap_or_default(),
                    ));
                }
                if self.script.poisoned {
                    self.stopped = true;
                }
            }
        }
    }

    pub(crate) fn finish(self) -> ScriptRun {
        self.script
    }
}

pub(crate) fn first_word(text: &str) -> String {
    crate::sql::strip_leading_comments(text)
        .trim_start_matches('(')
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub(crate) fn sql_read_only_check(
    extra_row_words: &'static [&'static str],
    blocked: &'static [&'static str],
) -> impl Fn(&str) -> Option<DbError> + Send + Sync {
    move |statement: &str| {
        if let Some(term) = crate::sql::read_only_blocked_term(statement) {
            return Some(DbError::ReadOnlyBlocked { term });
        }
        let lower = statement.to_ascii_lowercase();
        if let Some(term) = blocked.iter().copied().find(|term| lower.contains(term)) {
            return Some(DbError::ReadOnlyBlocked { term });
        }
        if crate::sql::returns_rows(statement)
            || extra_row_words.contains(&first_word(statement).as_str())
        {
            None
        } else {
            Some(DbError::ReadOnlyStatement)
        }
    }
}

pub(crate) fn invalid(message: impl Into<String>) -> DbError {
    DbError::InvalidConfig(message.into())
}

pub(crate) fn server(message: impl Into<String>, code: Option<String>) -> DbError {
    DbError::Server {
        code,
        message: message.into(),
        detail: None,
        hint: None,
        position: None,
    }
}

pub(crate) fn read_file(path: &std::path::Path, what: &str) -> Result<Vec<u8>, DbError> {
    std::fs::read(path).map_err(|error| {
        invalid(format!(
            "Could not read the {what} at {}: {error}",
            path.display()
        ))
    })
}

pub(crate) fn opt<'a>(params: &'a crate::params::ConnectParams, keys: &[&str]) -> Option<&'a str> {
    params
        .options
        .iter()
        .find(|(key, _)| keys.iter().any(|wanted| key.eq_ignore_ascii_case(wanted)))
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
}

pub(crate) fn flag(params: &crate::params::ConnectParams, keys: &[&str]) -> Option<bool> {
    opt(params, keys).map(|value| {
        matches!(
            value.to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

pub(crate) fn not_applicable() -> Arc<str> {
    crate::structure::common::NOT_APPLICABLE.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_stop_at_the_limit_and_remember_it() {
        let mut table = Table::new(vec![column("n", "int", ColumnType::Integer)], Some(2));
        assert!(table.push(vec![Value::Int(1)]));
        assert!(table.push(vec![Value::Int(2)]));
        assert!(!table.push(vec![Value::Int(3)]));
        let result = table.into_result("q", Duration::ZERO);
        assert!(result.is_truncated());
        assert_eq!(result.rows().len(), 2);
    }

    #[test]
    fn json_scalars_keep_their_types() {
        assert_eq!(json_value(&serde_json::json!(5)), Value::Int(5));
        assert_eq!(json_value(&serde_json::json!(1.5)), Value::Float(1.5));
        assert_eq!(json_value(&serde_json::json!(null)), Value::Null);
        assert_eq!(json_value(&serde_json::json!([1])), text("[1]"));
        assert_eq!(unsigned(u64::MAX), text(u64::MAX.to_string()));
    }

    #[test]
    fn sql_read_only_checks_allow_driver_keywords() {
        let check = sql_read_only_check(&["from", "summarize"], &["xp_cmdshell"]);
        assert!(check("FROM t LIMIT 1").is_none());
        assert!(check("SELECT 1").is_none());
        assert_eq!(check("DROP TABLE t"), Some(DbError::ReadOnlyStatement));
        assert_eq!(
            check("select * from openrowset('x') ; exec xp_cmdshell 'dir'"),
            Some(DbError::ReadOnlyBlocked {
                term: "xp_cmdshell"
            })
        );
    }
}
