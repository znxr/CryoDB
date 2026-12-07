use std::{
    io::{IsTerminal, Read},
    path::Path,
    time::Duration,
};

use db::{CancelToken, Client, ExecuteOptions, Output, StatementOutcome};
use domain::ResultSet;
use serde_json::{Value as Json, json};

use crate::{
    args::Format,
    commands::{bounded, connect},
    error::{CliError, Kind},
    output::{Grid, Printer, value_json},
    target::Target,
};

pub struct Script {
    pub sql: String,
    pub transaction: bool,
    pub continue_on_error: bool,
}

pub fn read_sql(words: &[String], input: Option<&Path>) -> Result<String, CliError> {
    let sql = if let Some(path) = input {
        std::fs::read_to_string(path).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => {
                CliError::not_found(format!("{} does not exist.", path.display()))
            }
            std::io::ErrorKind::InvalidData => {
                CliError::usage(format!("{} is not UTF-8 text.", path.display()))
            }
            _ => CliError::from(error),
        })?
    } else if !words.is_empty() {
        words.join(" ")
    } else if !std::io::stdin().is_terminal() {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|error| CliError::usage(format!("Could not read stdin: {error}")))?;
        text
    } else {
        String::new()
    };
    if sql.trim().is_empty() {
        return Err(CliError::usage("No SQL to run.")
            .with_hint("Pass it as an argument, with -f FILE, or through stdin."));
    }
    Ok(sql)
}

pub fn run(target: &Target, printer: &Printer, script: Script) -> Result<(), CliError> {
    let client = connect(target)?;
    let options = ExecuteOptions {
        row_limit: printer.max_rows,
        read_only: target.read_only,
        database: target.database.clone(),
        continue_on_error: script.continue_on_error,
        collect_warnings: true,
        single_statement: false,
    };
    let cancel = CancelToken::new();
    let started_at = storage::now_unix();
    let started = std::time::Instant::now();
    let outcomes = execute(&client, &script, options, &cancel, target.timeout);
    crate::commands::release(&client);
    remember(
        target,
        &script.sql,
        &outcomes,
        started_at,
        started.elapsed(),
    );
    let outcomes = outcomes?;
    report(target, printer, &outcomes)
}

fn remember(
    target: &Target,
    sql: &str,
    outcomes: &Result<Vec<StatementOutcome>, CliError>,
    started_at: i64,
    elapsed: Duration,
) {
    let Some(id) = target.connection_id else {
        return;
    };
    let Ok(storage) = storage::Storage::open() else {
        return;
    };
    let result = match outcomes {
        Ok(outcomes) => Ok(outcomes.clone()),
        Err(error) if error.kind == Kind::Timeout => Err(db::DbError::Cancelled),
        Err(error) => Err(db::DbError::Other(error.message.clone())),
    };
    let database = target
        .database
        .clone()
        .or_else(|| target.params.database.clone());
    let entries = engine::history::history_entries(id, sql, &result, database, started_at, elapsed);
    let _ = storage.record_history_batch(entries);
}

fn execute(
    client: &Client,
    script: &Script,
    options: ExecuteOptions,
    cancel: &CancelToken,
    timeout: Option<Duration>,
) -> Result<Vec<StatementOutcome>, CliError> {
    let work = async {
        if !script.transaction {
            return client.execute(&script.sql, options, cancel.clone()).await;
        }
        let session = client.session().await?;
        session.begin().await?;
        let result = session.execute(&script.sql, options, cancel.clone()).await;
        let failed = match &result {
            Ok(outcomes) => outcomes.iter().any(|outcome| !outcome.is_ok()),
            Err(_) => true,
        };
        let ended = if failed {
            session.rollback().await
        } else {
            session.commit().await
        };
        session.release().await;
        let outcomes = result?;
        ended?;
        Ok(outcomes)
    };
    let outcome = bounded(timeout, work);
    if matches!(&outcome, Err(error) if error.kind == Kind::Timeout) {
        cancel.cancel();
    }
    outcome
}

fn report(
    target: &Target,
    printer: &Printer,
    outcomes: &[StatementOutcome],
) -> Result<(), CliError> {
    let failure = outcomes
        .iter()
        .find_map(StatementOutcome::error)
        .map(CliError::query);
    match printer.format {
        Format::Json => {
            let results: Vec<Json> = outcomes.iter().map(outcome_json).collect();
            let mut body = json!({
                "ok": failure.is_none(),
                "connection": target.label,
                "results": results,
            });
            if let Some(error) = &failure {
                body["error"] = error.json();
            }
            printer.json(&body)?;
        }
        Format::Ndjson => {
            for outcome in outcomes {
                match &outcome.output {
                    Ok(Output::Rows(rows)) => printer.grid(&grid(rows.as_ref()))?,
                    _ => printer.json(&outcome_json(outcome))?,
                }
            }
        }
        _ => {
            let several = outcomes.len() > 1;
            for (ix, outcome) in outcomes.iter().enumerate() {
                if several && printer.format == Format::Table {
                    if ix > 0 {
                        printer.line("")?;
                    }
                    printer.styled(&printer.dim(&format!("» {}", one_line(&outcome.statement))))?;
                }
                print_outcome(printer, outcome)?;
            }
        }
    }
    match failure {
        Some(error) if !printer.is_structured() => Err(error),
        Some(error) => Err(CliError::shown(error.kind)),
        None => Ok(()),
    }
}

fn print_outcome(printer: &Printer, outcome: &StatementOutcome) -> Result<(), CliError> {
    let elapsed = millis(outcome.elapsed);
    match &outcome.output {
        Ok(Output::Rows(rows)) => {
            let grid = grid(rows.as_ref());
            if printer.format == Format::Table && grid.columns.is_empty() {
                printer.note(&format!("Done · {elapsed} ms"));
                return Ok(());
            }
            printer.grid(&grid)?;
            let count = grid.rows.len();
            let more = if rows.is_truncated() {
                " (more rows left out; raise --max-rows or use 0 for all)"
            } else {
                ""
            };
            printer.note(&format!(
                "{count} {}{more} · {elapsed} ms",
                if count == 1 { "row" } else { "rows" }
            ));
        }
        Ok(Output::Affected(count)) => printer.note(&format!(
            "{count} {} affected · {elapsed} ms",
            if *count == 1 { "row" } else { "rows" }
        )),
        Err(_) => {}
    }
    for notice in &outcome.notices {
        printer.note(&format!("notice: {}", notice.message));
    }
    Ok(())
}

pub fn grid(rows: &dyn ResultSet) -> Grid {
    let columns = rows
        .columns()
        .iter()
        .map(|column| column.name.to_string())
        .collect();
    let width = rows.columns().len();
    let rows = (0..rows.row_count())
        .map(|row| (0..width).map(|column| rows.value(row, column)).collect())
        .collect();
    Grid {
        columns,
        rows,
        blank_nulls: false,
    }
}

fn outcome_json(outcome: &StatementOutcome) -> Json {
    let mut body = json!({
        "statement": outcome.statement.as_ref(),
        "elapsed_ms": millis(outcome.elapsed),
    });
    match &outcome.output {
        Ok(Output::Rows(result)) => {
            let types = result.source_types();
            let columns: Vec<Json> = result
                .columns()
                .iter()
                .enumerate()
                .map(|(ix, column)| {
                    json!({
                        "name": column.name.as_ref(),
                        "type": types
                            .get(ix)
                            .map(|ty| ty.as_ref())
                            .or(column.source_type.as_deref())
                            .unwrap_or_default(),
                    })
                })
                .collect();
            let rows: Vec<Json> = result
                .rows()
                .iter()
                .map(|row| Json::Array(row.iter().map(value_json).collect()))
                .collect();
            body["columns"] = Json::Array(columns);
            body["row_count"] = Json::from(rows.len());
            body["rows"] = Json::Array(rows);
            body["truncated"] = Json::Bool(result.is_truncated());
        }
        Ok(Output::Affected(count)) => body["affected"] = Json::from(*count),
        Err(error) => body["error"] = CliError::query(error).json(),
    }
    if !outcome.notices.is_empty() {
        body["notices"] = Json::Array(
            outcome
                .notices
                .iter()
                .map(|notice| Json::from(notice.message.as_ref()))
                .collect(),
        );
    }
    body
}

fn millis(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

fn one_line(statement: &str) -> String {
    let flat = statement.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(100) {
        Some((cut, _)) => format!("{}…", &flat[..cut]),
        None => flat,
    }
}

pub fn explain(target: &Target, printer: &Printer, sql: &str) -> Result<(), CliError> {
    let client = connect(target)?;
    let plan = bounded(target.timeout, client.explain(sql));
    crate::commands::release(&client);
    let plan = plan?;
    if printer.is_json() {
        return printer.ok(json!({
            "connection": target.label,
            "plan": plan.text.as_ref(),
            "rows": grid(plan.rows.as_ref()).objects(),
        }));
    }
    if printer.format == Format::Table {
        printer.line(plan.text.trim_end())
    } else {
        printer.grid(&grid(plan.rows.as_ref()))
    }
}
