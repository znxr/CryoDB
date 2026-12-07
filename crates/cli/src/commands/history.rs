use domain::Value;
use engine::sql_text::redact_secrets;
use serde_json::json;
use storage::{HistoryFilter, HistoryStatus, Storage};

use crate::{
    args::{HistoryArgs, TargetArgs},
    error::CliError,
    output::{Grid, Printer, optional, text},
    target::{find_connection, saved_connections},
};

pub fn run(
    args: &HistoryArgs,
    target: &TargetArgs,
    storage: &Storage,
    printer: &Printer,
) -> Result<(), CliError> {
    let connections = saved_connections(storage)?;
    let connection_id = match target.connection.clone() {
        Some(name) => Some(find_connection(&connections, &name)?.id),
        None => None,
    };
    let filter = HistoryFilter {
        connection_id,
        status: args.failed.then_some(HistoryStatus::Failed),
        text: args.search.clone().filter(|text| !text.trim().is_empty()),
        before_id: None,
        limit: args.limit.max(args.run.unwrap_or(0)).clamp(1, 10_000),
    };
    if args.clear {
        let removed = storage
            .clear_history(connection_id)
            .map_err(|error| CliError::general(format!("Could not clear the history: {error}")))?;
        if printer.is_json() {
            return printer.ok(json!({ "removed": removed }));
        }
        return printer.line(&format!("Removed {removed} entries."));
    }
    let entries = storage
        .read_history(&filter)
        .map_err(|error| CliError::general(format!("Could not read the history: {error}")))?;
    if let Some(index) = args.run {
        let entry = index
            .checked_sub(1)
            .and_then(|ix| entries.get(ix))
            .ok_or_else(|| CliError::not_found(format!("History entry {index} was not found.")))?;
        if entry.statement.chars().count() >= storage::MAX_STATEMENT_CHARS {
            return Err(CliError::usage(
                "That statement was too long to keep whole in the history, so it can't be run again from here.",
            ));
        }
        let mut target_args = target.clone();
        target_args.connection = Some(entry.connection_id.to_string());
        target_args.url = None;
        target_args.file = None;
        if target_args.database.is_none() {
            target_args.database = entry.database.clone();
        }
        let resolved = crate::target::resolve(&target_args, storage)?;
        return crate::commands::query::run(
            &resolved,
            printer,
            crate::commands::query::Script {
                sql: entry.statement.clone(),
                transaction: false,
                continue_on_error: false,
            },
        );
    }
    let entries: Vec<_> = entries
        .into_iter()
        .map(|mut entry| {
            entry.statement = redact_secrets(&entry.statement);
            entry.error = entry.error.as_deref().map(redact_secrets);
            entry
        })
        .filter(|entry| {
            filter.text.as_deref().is_none_or(|text| {
                let needle = text.trim().to_lowercase();
                entry.statement.to_lowercase().contains(&needle)
                    || entry
                        .error
                        .as_deref()
                        .is_some_and(|error| error.to_lowercase().contains(&needle))
            })
        })
        .collect();
    let connection_name = |id: u32| {
        connections
            .iter()
            .find(|connection| connection.id == id)
            .map(|connection| connection.name.clone())
    };
    if printer.is_json() {
        let all: Vec<_> = entries
            .iter()
            .map(|entry| {
                json!({
                    "id": entry.id,
                    "connection": connection_name(entry.connection_id),
                    "connection_id": entry.connection_id,
                    "database": entry.database,
                    "statement": entry.statement,
                    "started_at": entry.started_at,
                    "duration_ms": entry.duration_ms,
                    "rows": entry.rows,
                    "status": status(entry.status),
                    "error": entry.error,
                })
            })
            .collect();
        return printer.ok(json!({ "history": all }));
    }
    let mut grid = Grid::new(&["when", "connection", "status", "ms", "statement"]);
    for entry in &entries {
        grid.push(vec![
            text(when(entry.started_at)),
            optional(connection_name(entry.connection_id)),
            text(status(entry.status)),
            Value::Int(i64::try_from(entry.duration_ms).unwrap_or(i64::MAX)),
            text(entry.statement.as_str()),
        ]);
    }
    printer.grid(&grid)
}

const fn status(status: HistoryStatus) -> &'static str {
    match status {
        HistoryStatus::Success => "ok",
        HistoryStatus::Failed => "failed",
        HistoryStatus::Cancelled => "cancelled",
    }
}

fn when(started_at: i64) -> String {
    chrono::DateTime::from_timestamp(started_at, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
