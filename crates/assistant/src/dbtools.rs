use std::sync::Arc;
use ui::t;

use actions::{
    assistant::ToggleAssistantFullscreen,
    workspace::{ActivateConnection, OpenSql, OpenStructure, OpenTable},
};
use ai::{
    CreateIndexArgs, DatabaseToolCall, ExplainQueryArgs, ListTablesArgs, RunQueryArgs,
    SampleRowsArgs, TableArgs, ToolInvocation, ToolResult, WriteQueryArgs, is_read_only_sql,
};
use domain::{ConnectionId, DriverKind, ResultSet, ToolOutput, Value};
use gpui::{Action, AnyWindowHandle, AppContext, AsyncApp, SharedString};
use serde_json::Value as Json;
use session::{
    Session,
    db::{CancelToken, DbError, ExecuteOptions, QueryResult, StatementOutcome},
    sql_text::{qualified_ident, quote_ident, select_rows},
};

use crate::{
    context::{catalog_tables, describe_text, kind_label},
    filetools,
    tools::{DIAGRAM_OPEN, DISCONNECT, OPEN_IN_EDITOR, OPEN_TABLE, is_diagram_tool, one_line},
};

const UI_ROWS: usize = 200;
const LIST_LIMIT: usize = 500;

#[derive(Clone)]
pub(crate) struct ToolEnv {
    pub connection: Option<ConnectionId>,
    pub cancel: CancelToken,
    pub share_rows: bool,
    pub window: AnyWindowHandle,
    pub workspace: gpui::WeakEntity<workspace::Workspace>,
    pub zoomed: bool,
}

pub(crate) struct ToolRun {
    pub result: ToolResult,
    pub output: Option<ToolOutput>,
}

impl ToolRun {
    pub(crate) fn error(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            output: Some(ToolOutput::Text(Arc::from(message.as_str()))),
            result: ToolResult::error(message),
        }
    }

    pub(crate) fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            output: Some(ToolOutput::Text(Arc::from(text.as_str()))),
            result: ToolResult::text(text),
        }
    }
}

struct Grid {
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
    truncated: bool,
}

impl Grid {
    fn new(columns: &[&str], rows: Vec<Vec<Option<String>>>) -> Self {
        Self {
            columns: columns.iter().map(|column| column.to_string()).collect(),
            rows,
            truncated: false,
        }
    }

    fn from_result(result: &QueryResult) -> Self {
        let columns = result
            .columns()
            .iter()
            .map(|column| column.name.to_string())
            .collect();
        let rows = result
            .rows()
            .iter()
            .map(|row| row.iter().map(value_text).collect())
            .collect();
        Self {
            columns,
            rows,
            truncated: result.is_truncated(),
        }
    }

    fn into_run(self, share_rows: bool) -> ToolRun {
        let output = ToolOutput::Table {
            columns: self
                .columns
                .iter()
                .map(|column| Arc::from(column.as_str()))
                .collect(),
            rows: self
                .rows
                .iter()
                .take(UI_ROWS)
                .map(|row| {
                    row.iter()
                        .map(|cell| Arc::from(cell.as_deref().unwrap_or("NULL")))
                        .collect()
                })
                .collect(),
        };
        let count = self.rows.len();
        let more = if self.truncated { "+" } else { "" };
        let result = if share_rows {
            let mut result = ToolResult::table(self.columns, self.rows, None);
            if self.truncated
                && let ai::ToolContent::Table { total_rows, .. } = &mut result.content
            {
                *total_rows = Some(count as u64 + 1);
            }
            result
        } else {
            ToolResult::text(format!(
                "{count}{more} rows with columns {}. Row values are hidden by the user's Share result rows setting; do not guess them.",
                self.columns.join(", ")
            ))
        };
        ToolRun {
            result,
            output: Some(output),
        }
    }
}

pub(crate) fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(value) => Some(value.to_string()),
        Value::Int(value) => Some(value.to_string()),
        Value::Float(value) => Some(value.to_string()),
        Value::Text(text) => Some(text.to_string()),
    }
}

pub(crate) fn closed() -> String {
    String::from(t("Cryo is closing."))
}

pub(crate) fn session(cx: &AsyncApp) -> Result<gpui::Entity<Session>, String> {
    cx.update(|cx| Session::global(cx)).map_err(|_| closed())
}

pub(crate) fn split_table(schema: Option<&str>, table: &str) -> (Option<String>, String) {
    let schema = schema.map(str::trim).filter(|schema| !schema.is_empty());
    match (schema, table.split_once('.')) {
        (None, Some((schema, table))) if !schema.is_empty() && !table.is_empty() => {
            (Some(schema.to_string()), table.to_string())
        }
        (schema, _) => (schema.map(str::to_string), table.trim().to_string()),
    }
}

pub(crate) struct Target {
    pub id: ConnectionId,
    pub driver: DriverKind,
    pub read_only: bool,
}

pub(crate) fn resolve(
    argument: Option<&str>,
    env: &ToolEnv,
    cx: &AsyncApp,
) -> Result<Target, String> {
    let session = session(cx)?;
    cx.read_entity(&session, |session, _| {
        let id = match argument {
            Some(argument) => {
                let by_id = argument
                    .trim_start_matches('#')
                    .parse::<u32>()
                    .ok()
                    .map(ConnectionId)
                    .filter(|id| session.connection(*id).is_some());
                by_id
                    .or_else(|| {
                        session
                            .connections()
                            .iter()
                            .find(|connection| connection.name.eq_ignore_ascii_case(argument))
                            .map(|connection| connection.id)
                    })
                    .ok_or_else(|| {
                        format!(
                            "Unknown connection `{argument}`. Call list_connections to see the ids."
                        )
                    })?
            }
            None => env.connection.or(session.active_id()).ok_or_else(|| {
                String::from(t(
                    "No connection is active. Ask the user to open or connect to a database first.",
                ))
            })?,
        };
        let connection = session
            .connection(id)
            .ok_or_else(|| String::from(t("That connection no longer exists.")))?;
        Ok(Target {
            id,
            driver: connection.driver,
            read_only: connection.read_only,
        })
    })
    .map_err(|_| closed())?
}

pub(crate) async fn connected(
    argument: Option<&str>,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<Target, String> {
    let target = resolve(argument, env, cx)?;
    let session = session(cx)?;
    let (ready, name) = cx
        .read_entity(&session, |session, _| {
            (
                session.client(target.id).is_some(),
                session
                    .connection(target.id)
                    .map(|connection| connection.name.to_string())
                    .unwrap_or_default(),
            )
        })
        .map_err(|_| closed())?;
    if ready {
        return Ok(target);
    }
    let connect = session
        .update(cx, |session, cx| session.connect(target.id, None, cx))
        .map_err(|_| closed())?;
    connect
        .await
        .map_err(|error| format!("Could not connect to {name}: {error}"))?;
    resolve(argument, env, cx)
}

const OUTSIDE: &str = "This statement reads a file, a URL or another server. Cryo AI doesn't run those by itself; put it in the editor with open_in_editor and let the user run it.";

fn reaches_outside(driver: DriverKind, sql: &str) -> bool {
    match driver {
        DriverKind::DuckDb => duck_reaches_outside(sql),
        DriverKind::ClickHouse => clickhouse_reaches_outside(sql),
        _ => false,
    }
}

pub(crate) async fn execute(
    target: &Target,
    sql: String,
    read_only: bool,
    limit: usize,
    track: bool,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<Vec<StatementOutcome>, String> {
    if read_only && reaches_outside(target.driver, &sql) {
        return Err(String::from(OUTSIDE));
    }
    let session = session(cx)?;
    let options = ExecuteOptions {
        read_only,
        row_limit: Some(limit),
        ..ExecuteOptions::default()
    };
    let cancel = env.cancel.clone();
    let id = target.id;
    let task = session
        .update(cx, |session, cx| {
            if track {
                session.execute(id, sql, options, cancel, cx)
            } else {
                session.execute_untracked(id, sql, options, cancel, cx)
            }
        })
        .map_err(|_| closed())?;
    task.await.map_err(|error| error.to_string())
}

#[derive(Debug, PartialEq)]
enum SqlToken {
    Word(String),
    Single(String),
    Double(String),
    Dollar,
    Punct(char),
}

fn sql_tokens(sql: &str) -> Vec<SqlToken> {
    let chars: Vec<char> = sql.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    let quoted = |at: &mut usize, quote: char| {
        let mut text = String::new();
        *at += 1;
        while *at < chars.len() {
            if chars[*at] == quote {
                if chars.get(*at + 1) == Some(&quote) {
                    text.push(quote);
                    *at += 2;
                    continue;
                }
                *at += 1;
                break;
            }
            text.push(chars[*at]);
            *at += 1;
        }
        text
    };
    while at < chars.len() {
        let ch = chars[at];
        if ch.is_whitespace() {
            at += 1;
        } else if ch == '-' && chars.get(at + 1) == Some(&'-') {
            while at < chars.len() && chars[at] != '\n' {
                at += 1;
            }
        } else if ch == '/' && chars.get(at + 1) == Some(&'*') {
            at += 2;
            while at < chars.len() && !(chars[at] == '*' && chars.get(at + 1) == Some(&'/')) {
                at += 1;
            }
            at += 2;
        } else if ch == '\'' {
            tokens.push(SqlToken::Single(quoted(&mut at, '\'')));
        } else if ch == '"' || ch == '`' {
            tokens.push(SqlToken::Double(quoted(&mut at, ch)));
        } else if ch == '$' {
            tokens.push(SqlToken::Dollar);
            at += 1;
        } else if ch.is_alphanumeric() || ch == '_' {
            let mut word = String::new();
            while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_') {
                word.push(chars[at].to_ascii_lowercase());
                at += 1;
            }
            if word == "e" && chars.get(at) == Some(&'\'') {
                continue;
            }
            tokens.push(SqlToken::Word(word));
        } else {
            tokens.push(SqlToken::Punct(ch));
            at += 1;
        }
    }
    tokens
}

fn glued_lowercase(tokens: &[SqlToken]) -> String {
    let mut text = String::new();
    for token in tokens {
        match token {
            SqlToken::Word(word) => text.push_str(word),
            SqlToken::Single(value) => {
                text.push('\'');
                text.push_str(&value.to_ascii_lowercase());
                text.push('\'');
            }
            SqlToken::Double(value) => text.push_str(&value.to_ascii_lowercase()),
            SqlToken::Dollar => text.push('$'),
            SqlToken::Punct(ch) => text.push(*ch),
        }
    }
    text
}

pub(crate) fn clickhouse_reaches_outside(sql: &str) -> bool {
    const CALLS: [&str; 21] = [
        "url",
        "urlcluster",
        "remote",
        "remotesecure",
        "cluster",
        "clusterallreplicas",
        "gcs",
        "mysql",
        "postgresql",
        "mongodb",
        "redis",
        "sqlite",
        "jdbc",
        "odbc",
        "executable",
        "arrowflight",
        "ytsaurus",
        "bigquery",
        "elasticsearch",
        "oss",
        "cosn",
    ];
    const FAMILIES: [&str; 9] = [
        "file",
        "s3",
        "hdfs",
        "azure",
        "iceberg",
        "deltalake",
        "hudi",
        "paimon",
        "hive",
    ];
    let tokens = sql_tokens(sql);
    let lower = glued_lowercase(&tokens);
    if ["\\'", "\\\"", "\\`", "‘", "’", "“", "”"]
        .iter()
        .any(|mark| sql.contains(mark))
        || tokens
            .iter()
            .any(|token| matches!(token, SqlToken::Dollar | SqlToken::Punct('#')))
    {
        return true;
    }
    if lower.contains("outfile") || lower.contains("infile") {
        return true;
    }
    tokens.windows(2).any(|pair| {
        let name = match &pair[0] {
            SqlToken::Word(word) => word.clone(),
            SqlToken::Double(name) => name.to_ascii_lowercase(),
            _ => return false,
        };
        pair[1] == SqlToken::Punct('(')
            && (CALLS.contains(&name.as_str())
                || FAMILIES.iter().any(|family| name.starts_with(family)))
    })
}

pub(crate) fn duck_reaches_outside(sql: &str) -> bool {
    const CALLS: [&str; 17] = [
        "read_",
        "glob(",
        "sniff_csv",
        "parquet_",
        "iceberg_",
        "delta_scan",
        "sqlite_scan",
        "sqlite_attach",
        "postgres_",
        "mysql_",
        "getenv",
        "httpfs",
        "query(",
        "query_table(",
        "st_read",
        "json_execute_serialized_sql",
        "from_substrait",
    ];
    const PATHS: [&str; 10] = [
        "'/", "'~", "'./", "'../", "'http", "'s3:", "'gs:", "'az:", "'file:", "'hf:",
    ];
    const BEFORE_TABLE: [&str; 10] = [
        "from",
        "join",
        "lateral",
        "pivot",
        "unpivot",
        "describe",
        "desc",
        "summarize",
        "table",
        "show",
    ];
    const ENDS_FROM: [&str; 16] = [
        "where",
        "group",
        "order",
        "having",
        "limit",
        "offset",
        "qualify",
        "window",
        "union",
        "except",
        "intersect",
        "select",
        "on",
        "using",
        "returning",
        "values",
    ];
    let tokens = sql_tokens(sql);
    let glued = glued_lowercase(&tokens);
    if CALLS.iter().chain(&PATHS).any(|mark| glued.contains(mark))
        || tokens.contains(&SqlToken::Dollar)
        || tokens.contains(&SqlToken::Word(String::from("copy")))
    {
        return true;
    }
    let path_like = |name: &str| name.contains(['/', '\\', '~', ':', '.', '*', '?', '[', '{']);
    let mut in_from = vec![false];
    let mut previous: Option<&SqlToken> = None;
    for token in &tokens {
        let table_position = match previous {
            Some(SqlToken::Word(word)) => BEFORE_TABLE.contains(&word.as_str()),
            Some(SqlToken::Punct(',')) => in_from.last().copied().unwrap_or(false),
            _ => false,
        };
        match token {
            SqlToken::Single(_) if table_position => return true,
            SqlToken::Double(name) if table_position && path_like(name) => return true,
            SqlToken::Word(word) => {
                if let Some(state) = in_from.last_mut() {
                    if BEFORE_TABLE.contains(&word.as_str()) {
                        *state = true;
                    } else if ENDS_FROM.contains(&word.as_str()) {
                        *state = false;
                    }
                }
            }
            SqlToken::Punct('(') => in_from.push(false),
            SqlToken::Punct(')') if in_from.len() > 1 => {
                in_from.pop();
            }
            _ => {}
        }
        previous = Some(token);
    }
    false
}

fn redact_quoted(text: &str, quotes: &[char]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut open: Option<char> = None;
    for ch in text.chars() {
        match open {
            Some(quote) if ch == quote => {
                out.push('…');
                out.push(ch);
                open = None;
            }
            Some(_) => {}
            None => {
                out.push(ch);
                if quotes.contains(&ch) {
                    open = Some(ch);
                }
            }
        }
    }
    if open.is_some() {
        out.push('…');
    }
    out
}

const NAMED_OBJECTS: [&str; 18] = [
    "column",
    "relation",
    "table",
    "schema",
    "function",
    "type",
    "constraint",
    "index",
    "role",
    "database",
    "operator",
    "view",
    "sequence",
    "trigger",
    "extension",
    "language",
    "cursor",
    "alias",
];

fn redact_values(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(start) = rest.find('"') {
        let before = &rest[..start];
        let Some(length) = rest[start + 1..].find('"') else {
            out.push_str(before);
            out.push_str("\"…");
            rest = "";
            break;
        };
        let end = start + 1 + length;
        let word = before
            .trim_end()
            .rsplit(|ch: char| !ch.is_ascii_alphabetic())
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        out.push_str(before);
        if NAMED_OBJECTS.contains(&word.as_str()) {
            out.push_str(&rest[start..=end]);
        } else {
            out.push_str("\"…\"");
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    let mut text = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(start) = rest.find("=(") {
        text.push_str(&rest[..start]);
        text.push_str("=(…)");
        rest = match rest[start..].find(')') {
            Some(end) => &rest[start + end + 1..],
            None => "",
        };
    }
    text.push_str(rest);
    text
}

pub(crate) fn shared_error(error: &DbError, share_rows: bool) -> String {
    if share_rows {
        return error.to_string();
    }
    match error {
        DbError::Server { code, message, .. } => {
            let message = redact_values(&redact_quoted(message, &['\'']));
            match code {
                Some(code) => format!("[{code}] {message}"),
                None => message,
            }
        }
        DbError::Other(message) | DbError::ReadOnlyRejected(message) => {
            redact_quoted(message, &['\'', '"'])
        }
        other => other.to_string(),
    }
}

fn outcome_run(outcomes: Vec<StatementOutcome>, share_rows: bool) -> ToolRun {
    let total = outcomes.len();
    if let Some((index, outcome)) = outcomes
        .iter()
        .enumerate()
        .find(|(_, outcome)| outcome.error().is_some())
    {
        let error = outcome
            .error()
            .map(|error| shared_error(error, share_rows))
            .unwrap_or_default();
        let prefix = if total > 1 {
            format!("Statement {} of {total} failed: ", index + 1)
        } else {
            String::new()
        };
        return ToolRun::error(format!(
            "{prefix}{error}\nStatement: {}",
            one_line(&outcome.statement, 400)
        ));
    }
    if let Some(rows) = outcomes.iter().rev().find_map(StatementOutcome::rows) {
        return Grid::from_result(rows).into_run(share_rows);
    }
    let affected: u64 = outcomes
        .iter()
        .filter_map(StatementOutcome::rows_affected)
        .sum();
    if outcomes
        .iter()
        .any(|outcome| outcome.rows_affected().is_some())
    {
        let noun = if affected == 1 { "row" } else { "rows" };
        return ToolRun::text(format!("{affected} {noun} affected."));
    }
    ToolRun::text(if total == 0 {
        t("Nothing to run.")
    } else {
        t("Done.")
    })
}

pub(crate) async fn run_tool(call: ToolInvocation, env: ToolEnv, cx: &mut AsyncApp) -> ToolRun {
    if call.name == OPEN_IN_EDITOR {
        return open_in_editor(&call.arguments, &env, cx);
    }
    if call.name == OPEN_TABLE {
        return open_table(&call.arguments, &env, cx)
            .await
            .unwrap_or_else(ToolRun::error);
    }
    if call.name == crate::tools::OPEN_TOOL {
        return crate::apptools::open_tool(&call.arguments, &env, cx)
            .unwrap_or_else(ToolRun::error);
    }
    if call.name == crate::tools::SAVE_QUERY {
        return crate::apptools::save_query(&call.arguments, &env, cx)
            .unwrap_or_else(ToolRun::error);
    }
    if call.name == crate::tools::SEARCH_HISTORY {
        return crate::apptools::search_history(&call.arguments, &env, cx)
            .unwrap_or_else(ToolRun::error);
    }
    if call.name == DISCONNECT {
        return disconnect(&call.arguments, &env, cx)
            .await
            .unwrap_or_else(ToolRun::error);
    }
    if is_diagram_tool(&call.name) {
        return diagram_tool(call, &env, cx)
            .await
            .map_or_else(ToolRun::error, ToolRun::text);
    }
    let parsed = match DatabaseToolCall::parse(&call.name, &call.arguments) {
        Ok(parsed) => parsed,
        Err(message) => return ToolRun::error(message),
    };
    let outcome = match parsed {
        DatabaseToolCall::ListConnections => list_connections(cx),
        DatabaseToolCall::ListDatabases(args) => list_databases(args.connection, &env, cx).await,
        DatabaseToolCall::UseDatabase(args) => use_database(args, &env, cx).await,
        DatabaseToolCall::ListTables(args) => list_tables(args, &env, cx).await,
        DatabaseToolCall::DescribeTable(args) => describe_table(args, &env, cx).await,
        DatabaseToolCall::SampleRows(args) => sample_rows(args, &env, cx).await,
        DatabaseToolCall::RunQuery(args) => run_query(args, &env, cx).await,
        DatabaseToolCall::ExplainQuery(args) => explain_query(args, &env, cx).await,
        DatabaseToolCall::WriteQuery(args) => write_query(args, &env, cx).await,
        DatabaseToolCall::CreateIndex(args) => create_index(args, &env, cx).await,
        DatabaseToolCall::ExportResults(args) => filetools::export_results(args, &env, cx).await,
        DatabaseToolCall::ImportFile(args) => filetools::import_file(args, &env, cx).await,
        DatabaseToolCall::ShowChart(args) => filetools::show_chart(args, &env, cx).await,
        DatabaseToolCall::SearchDocs(_) => Err(format!(
            "`{}` is not available in this version of Cryo.",
            call.name
        )),
    };
    outcome.unwrap_or_else(ToolRun::error)
}

fn text_argument<'a>(arguments: &'a Json, key: &str) -> Option<&'a str> {
    arguments
        .get(key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

async fn open_table(arguments: &Json, env: &ToolEnv, cx: &mut AsyncApp) -> Result<ToolRun, String> {
    let table = text_argument(arguments, "table")
        .ok_or_else(|| String::from("open_table needs a table name."))?;
    if table.chars().any(char::is_control) {
        return Err(String::from(
            "Table names with control characters can't be opened.",
        ));
    }
    let target = connected(text_argument(arguments, "connection"), env, cx).await?;
    let (schema, table) = split_table(text_argument(arguments, "schema"), table);
    let name = match &schema {
        Some(schema) => format!("{schema}.{table}"),
        None => table.clone(),
    };
    let structure = text_argument(arguments, "view") == Some("structure");
    let zoomed = env.zoomed;
    let connection = target.id;
    let label = SharedString::from(name.clone());
    cx.update_window(env.window, |_, window, cx| {
        if zoomed {
            window.dispatch_action(ToggleAssistantFullscreen.boxed_clone(), cx);
        }
        if structure {
            window.dispatch_action(
                Box::new(OpenStructure {
                    connection,
                    name: label,
                }),
                cx,
            );
        } else {
            window.dispatch_action(
                Box::new(OpenTable {
                    connection,
                    name: label,
                    kind: domain::ObjectKind::Table,
                }),
                cx,
            );
        }
    })
    .map_err(|_| String::from(t("The Cryo window is not available.")))?;
    Ok(ToolRun::text(if structure {
        format!("Opened the structure of `{name}` in a new tab.")
    } else {
        format!("Opened `{name}` in a new tab; its first rows are loading there.")
    }))
}

async fn diagram_tool(
    call: ToolInvocation,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<String, String> {
    let handler = cx
        .update(|cx| workspace::diagram_tools(cx))
        .map_err(|_| closed())?
        .ok_or_else(|| String::from("The schema diagram isn't available."))?;
    let (connection, schema) = if call.name == DIAGRAM_OPEN {
        let target = resolve(text_argument(&call.arguments, "connection"), env, cx)?;
        (
            Some(target.id),
            text_argument(&call.arguments, "schema").map(str::to_string),
        )
    } else {
        let active = cx
            .update(|cx| Session::global(cx).read(cx).active_id())
            .map_err(|_| closed())?;
        (env.connection.or(active), None)
    };
    if let Some(id) = connection {
        let language = cx
            .update(|cx| {
                Session::global(cx)
                    .read(cx)
                    .connection(id)
                    .map(|connection| connection.driver.full_sql())
            })
            .map_err(|_| closed())?;
        if language == Some(false) {
            return Err(String::from(
                "Schema diagrams are only available for SQL databases.",
            ));
        }
    }
    let workspace = env.workspace.clone();
    let zoomed = env.zoomed;
    let request = workspace::DiagramToolCall {
        name: call.name,
        arguments: call.arguments,
        connection,
        schema,
    };
    let task = cx
        .update_window(env.window, |_, window, cx| {
            if zoomed {
                window.dispatch_action(ToggleAssistantFullscreen.boxed_clone(), cx);
            }
            workspace
                .update(cx, |workspace, cx| handler(workspace, request, window, cx))
                .ok()
        })
        .map_err(|_| String::from(t("The Cryo window is not available.")))?
        .ok_or_else(|| String::from(t("The Cryo window is not available.")))?;
    task.await
}

async fn disconnect(arguments: &Json, env: &ToolEnv, cx: &mut AsyncApp) -> Result<ToolRun, String> {
    let target = resolve(text_argument(arguments, "connection"), env, cx)?;
    let session = session(cx)?;
    let (connected, name) = cx
        .read_entity(&session, |session, _| {
            (
                session.client(target.id).is_some(),
                session
                    .connection(target.id)
                    .map(|connection| connection.name.to_string())
                    .unwrap_or_default(),
            )
        })
        .map_err(|_| closed())?;
    if !connected {
        return Ok(ToolRun::text(format!("{name} is already disconnected.")));
    }
    session
        .update(cx, |session, cx| session.disconnect(target.id, cx))
        .map_err(|_| closed())?
        .await;
    Ok(ToolRun::text(format!("Disconnected from {name}.")))
}

fn open_in_editor(arguments: &Json, env: &ToolEnv, cx: &mut AsyncApp) -> ToolRun {
    let Some(sql) = arguments
        .get("sql")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|sql| !sql.is_empty())
    else {
        return ToolRun::error(t("The sql argument is empty."));
    };
    let title = arguments
        .get("title")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(t("Cryo AI query"))
        .to_string();
    let action = OpenSql {
        connection: env.connection,
        title: SharedString::from(title),
        sql: SharedString::from(sql.to_string()),
    };
    let zoomed = env.zoomed;
    let opened = cx.update_window(env.window, |_, window, cx| {
        if zoomed {
            window.dispatch_action(ToggleAssistantFullscreen.boxed_clone(), cx);
        }
        window.dispatch_action(Box::new(action), cx);
    });
    match opened {
        Ok(()) => ToolRun {
            result: ToolResult::text(
                "Opened in a new editor tab. The user can review, edit and run it there.",
            ),
            output: Some(ToolOutput::Sql(Arc::from(sql))),
        },
        Err(_) => ToolRun::error(t("The Cryo window is not available.")),
    }
}

fn list_connections(cx: &AsyncApp) -> Result<ToolRun, String> {
    let session = session(cx)?;
    let rows = cx
        .read_entity(&session, |session, _| {
            let active = session.active_id();
            session
                .connections()
                .iter()
                .map(|connection| {
                    let mut name = connection.name.to_string();
                    if Some(connection.id) == active {
                        name.push_str(" (active)");
                    }
                    vec![
                        Some(connection.id.0.to_string()),
                        Some(name),
                        Some(connection.driver.name().to_string()),
                        Some(connection.environment.name().to_string()),
                        Some(connection.status.label().to_string()),
                        Some(String::from(if connection.read_only {
                            "read-only"
                        } else {
                            "read-write"
                        })),
                        connection.database.as_deref().map(str::to_string),
                    ]
                })
                .collect::<Vec<_>>()
        })
        .map_err(|_| closed())?;
    Ok(Grid::new(
        &[
            "id",
            "name",
            "driver",
            "environment",
            "status",
            "access",
            "database",
        ],
        rows,
    )
    .into_run(true))
}

async fn list_databases(
    connection: Option<String>,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(connection.as_deref(), env, cx).await?;
    let session = session(cx)?;
    let current = cx
        .read_entity(&session, |session, _| {
            session
                .connection(target.id)
                .and_then(|connection| connection.database.as_deref().map(str::to_string))
        })
        .map_err(|_| closed())?;
    let task = session
        .update(cx, |session, cx| session.databases(target.id, cx))
        .map_err(|_| closed())?;
    let databases = task.await.map_err(|error| error.to_string())?;
    let rows = databases
        .iter()
        .map(|database| {
            let current = current.as_deref() == Some(database.as_ref());
            vec![
                Some(database.to_string()),
                Some(String::from(if current { "yes" } else { "" })),
            ]
        })
        .collect();
    Ok(Grid::new(&["database", "current"], rows).into_run(true))
}

async fn use_database(
    args: ai::UseDatabaseArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    let database = args.database.trim().to_string();
    let session = session(cx)?;
    let (supported, name) = cx
        .read_entity(&session, |session, _| {
            (
                session.supports_database_switch(target.id),
                session
                    .connection(target.id)
                    .map(|connection| connection.name.to_string())
                    .unwrap_or_default(),
            )
        })
        .map_err(|_| closed())?;
    if !supported {
        return Err(format!(
            "{name} cannot switch databases. Pass the database or schema in each call instead."
        ));
    }
    let databases = session
        .update(cx, |session, cx| session.databases(target.id, cx))
        .map_err(|_| closed())?
        .await
        .map_err(|error| error.to_string())?;
    let Some(found) = databases
        .iter()
        .find(|candidate| candidate.as_ref() == database)
        .or_else(|| {
            databases
                .iter()
                .find(|candidate| candidate.eq_ignore_ascii_case(&database))
        })
        .map(|found| found.to_string())
    else {
        return Err(format!(
            "{name} has no database `{database}`. Call list_databases to see the names."
        ));
    };
    let switch = session
        .update(cx, |session, cx| {
            session.activate(target.id, cx);
            session.switch_database(target.id, found.clone(), cx)
        })
        .map_err(|_| closed())?;
    switch
        .await
        .map_err(|error| format!("Could not open `{found}` on {name}: {error}"))?;
    let target = connected(Some(&target.id.0.to_string()), env, cx).await?;
    let connection = target.id;
    let zoomed = env.zoomed;
    cx.update_window(env.window, |_, window, cx| {
        if zoomed {
            window.dispatch_action(ToggleAssistantFullscreen.boxed_clone(), cx);
        }
        window.dispatch_action(Box::new(ActivateConnection { connection }), cx);
    })
    .ok();
    Ok(ToolRun::text(format!(
        "{name} (connection {}) is connected and `{found}` is now its active database. Pass connection \"{}\" in later calls.",
        target.id.0, target.id.0
    )))
}

async fn catalog_fallback(
    target: &Target,
    schema: &str,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<Option<ToolRun>, String> {
    if !matches!(
        target.driver,
        DriverKind::MySql
            | DriverKind::MariaDb
            | DriverKind::Postgres
            | DriverKind::CockroachDb
            | DriverKind::SqlServer
    ) {
        return Ok(None);
    }
    let literal = session::string_literal(target.driver, schema);
    let sql = format!(
        "SELECT table_name AS name, table_type AS kind FROM information_schema.tables WHERE table_schema = {literal} ORDER BY table_name"
    );
    let outcomes = execute(target, sql, true, LIST_LIMIT, false, env, cx).await?;
    let has_rows = outcomes
        .iter()
        .find_map(StatementOutcome::rows)
        .is_some_and(|rows| domain::ResultSet::row_count(rows.as_ref()) > 0);
    if !has_rows {
        return Ok(Some(ToolRun::text(format!(
            "`{schema}` has no tables or views the connection's user can see. Check the name with list_databases, or the user's privileges with SHOW GRANTS."
        ))));
    }
    Ok(Some(outcome_run(outcomes, true)))
}

async fn list_tables(
    args: ListTablesArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    let session = session(cx)?;
    let empty = cx
        .read_entity(&session, |session, _| {
            session
                .connection(target.id)
                .is_none_or(|connection| connection.objects.is_empty())
        })
        .map_err(|_| closed())?;
    if empty {
        let refresh = session
            .update(cx, |session, cx| session.refresh_catalog(target.id, cx))
            .map_err(|_| closed())?;
        refresh.await.map_err(|error| error.to_string())?;
    }
    let schema = args
        .schema
        .as_deref()
        .map(str::trim)
        .filter(|schema| !schema.is_empty());
    let (rows, total, schemas) = cx
        .read_entity(&session, |session, _| {
            let Some(connection) = session.connection(target.id) else {
                return (Vec::new(), 0, Vec::new());
            };
            let tables = catalog_tables(connection);
            let mut schemas: Vec<String> = tables
                .iter()
                .filter_map(|table| table.schema.map(str::to_string))
                .collect();
            schemas.dedup();
            let matching: Vec<_> = tables
                .iter()
                .filter(|table| {
                    schema.is_none_or(|schema| {
                        table
                            .schema
                            .is_some_and(|found| found.eq_ignore_ascii_case(schema))
                    })
                })
                .collect();
            let total = matching.len();
            let rows = matching
                .into_iter()
                .take(LIST_LIMIT)
                .map(|table| {
                    vec![
                        table.schema.map(str::to_string),
                        Some(table.object.name.to_string()),
                        Some(kind_label(table.object.kind).to_string()),
                        table.object.detail.as_deref().map(str::to_string),
                    ]
                })
                .collect::<Vec<_>>();
            (rows, total, schemas)
        })
        .map_err(|_| closed())?;
    if let Some(schema) = schema
        && !schemas
            .iter()
            .any(|found| found.eq_ignore_ascii_case(schema))
        && let Some(run) = catalog_fallback(&target, schema, env, cx).await?
    {
        return Ok(run);
    }
    if rows.is_empty() {
        return Ok(ToolRun::text(match schema {
            Some(schema) if !schemas.is_empty() => format!(
                "No tables in schema `{schema}`. Schemas with tables: {}.",
                schemas.join(", ")
            ),
            _ => String::from(t("The connection has no tables or views.")),
        }));
    }
    let mut run = Grid::new(&["schema", "name", "kind", "rows"], rows).into_run(true);
    if total > LIST_LIMIT
        && let ai::ToolContent::Table { total_rows, .. } = &mut run.result.content
    {
        *total_rows = Some(total as u64);
    }
    Ok(run)
}

async fn describe_table(
    args: TableArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    let (schema, table) = split_table(args.schema.as_deref(), &args.table);
    let session = session(cx)?;
    let task = session
        .update(cx, |session, cx| {
            session.structure(
                target.id,
                schema.clone().unwrap_or_default(),
                table.clone(),
                cx,
            )
        })
        .map_err(|_| closed())?;
    let structure = task.await.map_err(|error| {
        format!(
            "Could not describe `{table}`: {error}. Call list_tables to check the name and schema."
        )
    })?;
    let rows = structure
        .columns
        .iter()
        .map(|column| {
            let key = if column.primary_key {
                "PK"
            } else if column.foreign_key.is_some() {
                "FK"
            } else if column.unique {
                "UQ"
            } else {
                ""
            };
            vec![
                Some(column.name.to_string()),
                Some(column.data_type.to_string()),
                Some(String::from(if column.nullable { "yes" } else { "no" })),
                Some(key.to_string()),
                column.default.as_deref().map(str::to_string),
            ]
        })
        .collect();
    let mut run = Grid::new(&["column", "type", "nullable", "key", "default"], rows).into_run(true);
    run.result = ToolResult::text(describe_text(&structure));
    Ok(run)
}

async fn sample_rows(
    args: SampleRowsArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    let (schema, table) = split_table(args.schema.as_deref(), &args.table);
    let limit = args.limit();
    let sql = select_rows(
        target.driver,
        schema.as_deref().unwrap_or_default(),
        &table,
        limit as usize,
    );
    let outcomes = execute(&target, sql, true, limit as usize, false, env, cx).await?;
    Ok(outcome_run(outcomes, env.share_rows))
}

async fn run_query(
    args: RunQueryArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    let read_only = args.read_only || target.read_only;
    let outcomes = execute(
        &target,
        args.sql.clone(),
        read_only,
        args.limit() as usize,
        !read_only,
        env,
        cx,
    )
    .await?;
    Ok(outcome_run(outcomes, env.share_rows))
}

fn analyze_sql(driver: DriverKind, sql: &str) -> Option<String> {
    match driver {
        DriverKind::Postgres
        | DriverKind::CockroachDb
        | DriverKind::MySql
        | DriverKind::MariaDb => Some(format!(
            "EXPLAIN ANALYZE {}",
            sql.trim().trim_end_matches(';')
        )),
        _ => None,
    }
}

async fn explain_query(
    args: ExplainQueryArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    if reaches_outside(target.driver, &args.sql) {
        return Err(String::from(OUTSIDE));
    }
    if args.analyze
        && let Some(sql) = analyze_sql(target.driver, &args.sql)
    {
        let read_only = target.read_only || is_read_only_sql(&args.sql);
        let outcomes = execute(&target, sql, read_only, 2_000, false, env, cx).await?;
        if let Some(error) = outcomes.iter().find_map(StatementOutcome::error) {
            return Err(shared_error(error, env.share_rows));
        }
        let text = outcomes
            .iter()
            .rev()
            .find_map(StatementOutcome::rows)
            .map(|rows| {
                rows.rows()
                    .iter()
                    .map(|row| {
                        row.iter()
                            .filter_map(value_text)
                            .collect::<Vec<_>>()
                            .join(" | ")
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        return Ok(ToolRun::text(text));
    }
    let session = session(cx)?;
    let sql = args.sql.clone();
    let task = session
        .update(cx, |session, cx| session.explain(target.id, sql, cx))
        .map_err(|_| closed())?;
    let plan = task.await.map_err(|error| error.to_string())?;
    let mut text = plan.text.to_string();
    if args.analyze {
        text.insert_str(
            0,
            &format!(
                "(EXPLAIN ANALYZE is not supported for {}, so this is the estimated plan.)\n",
                target.driver.name()
            ),
        );
    }
    Ok(ToolRun::text(text))
}

async fn write_query(
    args: WriteQueryArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    if target.read_only {
        return Err(String::from(t(
            "This connection is read-only, so the statement was not run.",
        )));
    }
    let outcomes = execute(&target, args.sql.clone(), false, 100, true, env, cx).await?;
    Ok(outcome_run(outcomes, env.share_rows))
}

fn index_sql(driver: DriverKind, args: &CreateIndexArgs) -> String {
    let (schema, table) = split_table(args.schema.as_deref(), &args.table);
    let columns = args
        .columns
        .iter()
        .map(|column| column.trim())
        .filter(|column| !column.is_empty())
        .map(|column| quote_ident(driver, column))
        .collect::<Vec<_>>()
        .join(", ");
    let unique = if args.unique { "UNIQUE " } else { "" };
    format!(
        "CREATE {unique}INDEX {} ON {} ({columns})",
        quote_ident(driver, &args.index_name()),
        qualified_ident(driver, schema.as_deref().unwrap_or_default(), &table)
    )
}

async fn create_index(
    args: CreateIndexArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    if target.read_only {
        return Err(String::from(t(
            "This connection is read-only, so the index was not created.",
        )));
    }
    let sql = index_sql(target.driver, &args);
    let outcomes = execute(&target, sql.clone(), false, 1, true, env, cx).await?;
    if let Some(error) = outcomes.iter().find_map(StatementOutcome::error) {
        return Err(format!("{error}\nStatement: {sql}"));
    }
    Ok(ToolRun {
        result: ToolResult::text(format!("Created index {}.\n{sql}", args.index_name())),
        output: Some(ToolOutput::Sql(Arc::from(sql))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_hide_values_when_rows_are_private() {
        let unique = DbError::Server {
            code: Some(String::from("23000")),
            message: String::from("Duplicate entry 'bob@example.com' for key 'users.email'"),
            detail: Some(String::from(
                "Key (email)=(bob@example.com) already exists.",
            )),
            hint: None,
            position: None,
        };
        let shared = shared_error(&unique, false);
        assert!(!shared.contains("bob@example.com"), "{shared}");
        assert!(shared.starts_with("[23000] Duplicate entry"), "{shared}");
        assert!(shared_error(&unique, true).contains("bob@example.com"));
        let native = DbError::Other(String::from("E11000 dup key: { email: \"eve@x.io\" }"));
        assert!(!shared_error(&native, false).contains("eve@x.io"));
        assert_eq!(redact_quoted("a 'open", &['\'']), "a '…");
    }

    #[test]
    fn qualified_table_arguments_are_split() {
        assert_eq!(
            split_table(None, "public.orders"),
            (Some(String::from("public")), String::from("orders"))
        );
        assert_eq!(
            split_table(Some("sales"), "orders"),
            (Some(String::from("sales")), String::from("orders"))
        );
        assert_eq!(
            split_table(Some(" "), "orders"),
            (None, String::from("orders"))
        );
    }

    #[test]
    fn index_statements_are_built_from_arguments() {
        let args = CreateIndexArgs {
            table: String::from("orders"),
            columns: vec![String::from("user_id"), String::from("created_at")],
            unique: true,
            ..CreateIndexArgs::default()
        };
        assert_eq!(
            index_sql(DriverKind::Postgres, &args),
            "CREATE UNIQUE INDEX \"orders_user_id_created_at_idx\" ON \"orders\" (\"user_id\", \"created_at\")"
        );
    }

    #[test]
    fn hidden_rows_stay_out_of_error_text_and_duckdb_files_are_refused() {
        assert_eq!(
            redact_values("invalid input syntax for type integer: \"bob@example.com\""),
            "invalid input syntax for type integer: \"…\""
        );
        assert_eq!(
            redact_values("column \"emial\" does not exist"),
            "column \"emial\" does not exist"
        );
        assert_eq!(
            redact_values("Key (email)=(bob@example.com) already exists."),
            "Key (email)=(…) already exists."
        );
        assert!(duck_reaches_outside(
            "SELECT * FROM read_text('/home/a/.ssh/id_rsa')"
        ));
        assert!(duck_reaches_outside("select * from\n 'data.csv'"));
        assert!(duck_reaches_outside(
            "SELECT * FROM t JOIN 'x.parquet' USING (id)"
        ));
        assert!(duck_reaches_outside(
            "SELECT 'https://evil/?d=' || secret FROM t"
        ));
        assert!(!duck_reaches_outside(
            "SELECT name, total FROM orders WHERE note = 'ok'"
        ));
        for sql in [
            "SELECT * FROM/**/'.docker/config.json'",
            "SELECT * FROM (SELECT 1) a, '.aws/x.json'",
            "SELECT * FROM t, \"/home/u/.docker/config.json\"",
            "SELECT * FROM (SELECT 1) t, \"~/.docker/config.json\"",
            "SELECT * FROM/**/\"~/.config/gcloud/application_default_credentials.json\"",
            "SELECT * FROM t JOIN \"/home/u/x.csv\" ON true",
            "SELECT * FROM t -- note\n JOIN \"x.csv\" ON true",
            "SELECT * FROM t, LATERAL \"x.parquet\"",
            "DESCRIBE 'x.csv'",
            "SUMMARIZE \"data.json\"",
            "FROM 'x.csv'",
            "SELECT * FROM glob ('*')",
            "SELECT * FROM read_csv /**/ ('x')",
            "SELECT * FROM $$x.csv$$",
            "SELECT * FROM e'x.csv'",
            "COPY t TO 'x.csv'",
        ] {
            assert!(duck_reaches_outside(sql), "{sql}");
        }
        for sql in [
            "SELECT * FROM \"My Table\" t, orders o WHERE t.id = o.id",
            "SELECT a, 'b/c' FROM t",
            "SELECT * FROM t WHERE x IN (SELECT y FROM u) AND z = 'a.b'",
            "SELECT \"col.with.dots\" FROM t",
            "SELECT copy_count, attachments, load_date FROM t",
        ] {
            assert!(!duck_reaches_outside(sql), "{sql}");
        }
    }

    #[test]
    fn duckdb_functions_that_run_text_are_refused() {
        for sql in [
            r#"SELECT * FROM query('FROM "/home/u/.docker/config.json"')"#,
            "SELECT * FROM query_table (['a'])",
            "SELECT * FROM \"query\"('SELECT 1')",
        ] {
            assert!(duck_reaches_outside(sql), "{sql}");
        }
    }

    #[test]
    fn clickhouse_table_functions_that_leave_the_server_are_refused() {
        assert!(clickhouse_reaches_outside(
            "SELECT * FROM url('http://x/', CSV)"
        ));
        assert!(clickhouse_reaches_outside(
            "SELECT * FROM file ('/etc/passwd', 'LineAsString')"
        ));
        assert!(clickhouse_reaches_outside("SELECT 1 INTO OUTFILE 'x'"));
        assert!(clickhouse_reaches_outside(
            "SELECT * FROM remote('h', db.t)"
        ));
        assert!(!clickhouse_reaches_outside(
            "SELECT profile(url), count() FROM hits GROUP BY 1"
        ));
        assert!(clickhouse_reaches_outside(
            "SELECT * FROM url/**/('http://x/', CSV)"
        ));
        assert!(clickhouse_reaches_outside(
            "SELECT * FROM `url`('http://x/', CSV)"
        ));
        assert!(clickhouse_reaches_outside(
            "SELECT * FROM \"file\"('/etc/passwd')"
        ));
        assert!(!clickhouse_reaches_outside(
            "SELECT domain(page_url) FROM hits"
        ));
        for sql in [
            "SELECT * FROM urlCluster('default', 'http://x/', CSV)",
            "SELECT * FROM fileCluster('default', '/etc/passwd')",
            "SELECT * FROM icebergS3('http://x/t/', NOSIGN)",
            "SELECT * FROM deltaLakeAzure('http://x/', 'c', 'p')",
            "SELECT * FROM hdfsCluster('c', 'hdfs://x/f', 'TSV')",
            "SELECT * FROM azureBlobStorageCluster('c', 'http://x', 'b', 'p')",
            "SELECT * FROM paimonS3('http://x/')",
            "SELECT * FROM arrowFlight('x:9000', 'd')",
            "SELECT 1 AS `\"`, * FROM url('http://x', CSV, 'a String')",
            r#"SELECT 1 AS "\"", * FROM url('http://x', CSV, 'a String')"#,
            "SELECT 1 # '\n, * FROM url('http://x', CSV, 'a String') --'",
            "SELECT $a$'$a$, * FROM url('http://x', CSV, 'a String') --'",
        ] {
            assert!(clickhouse_reaches_outside(sql), "{sql}");
        }
        assert!(!clickhouse_reaches_outside(
            "SELECT URLHierarchy(page) FROM hits"
        ));
    }
}
