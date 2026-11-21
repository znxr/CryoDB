use std::{collections::HashSet, io::Write, path::Path};

use db::{CancelToken, Client, ExecuteOptions, Output};
use domain::{DriverKind, QueryLanguage, TableStructure};
use engine::{
    dump::{dump_statements, next_batch},
    sql_text::{qualified_ident, quote_ident},
    transfer::insert_statements,
};
use serde_json::json;

use crate::{
    commands::{
        catalog::{structures, view_structures},
        connect, limited,
    },
    error::{CliError, Kind},
    output::{Printer, write_error},
    target::Target,
};

const PAGE: usize = 5_000;
const INSERT_BATCH: usize = 200;
const RESTORE_GROUP: usize = 50;

pub struct DumpOptions<'a> {
    pub schema: bool,
    pub data: bool,
    pub table: Option<&'a str>,
    pub out: Option<&'a Path>,
}

fn sql_driver(target: &Target) -> Result<DriverKind, CliError> {
    let driver = target.driver();
    if driver.info().language != QueryLanguage::Sql {
        return Err(CliError::usage(format!(
            "`dump` and `restore` work with SQL databases; {} is not one.",
            driver.name()
        )));
    }
    Ok(driver)
}

fn ordered(tables: Vec<TableStructure>) -> Vec<TableStructure> {
    let names: HashSet<String> = tables.iter().map(|table| table.name.to_string()).collect();
    let mut pending: Vec<TableStructure> = tables;
    let mut done: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(pending.len());
    while !pending.is_empty() {
        let (ready, waiting): (Vec<_>, Vec<_>) = pending.into_iter().partition(|table| {
            table.foreign_keys.iter().all(|key| {
                let target = key
                    .references_table
                    .rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                target == table.name.as_ref() || !names.contains(&target) || done.contains(&target)
            })
        });
        pending = waiting;
        if ready.is_empty() {
            out.append(&mut pending);
            break;
        }
        for table in ready {
            done.insert(table.name.to_string());
            out.push(table);
        }
    }
    out
}

async fn page(
    client: &Client,
    target: &Target,
    driver: DriverKind,
    table: &TableStructure,
    offset: usize,
) -> Result<Option<std::sync::Arc<db::QueryResult>>, CliError> {
    let name = qualified_ident(driver, &table.schema, &table.name);
    let keys: Vec<String> = table
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| quote_ident(driver, &column.name))
        .collect();
    let order = if keys.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {}", keys.join(", "))
    };
    let sql = match driver {
        DriverKind::SqlServer => format!(
            "SELECT * FROM {name}{} OFFSET {offset} ROWS FETCH NEXT {PAGE} ROWS ONLY",
            if order.is_empty() {
                " ORDER BY (SELECT NULL)"
            } else {
                &order
            }
        ),
        DriverKind::Oracle => {
            format!("SELECT * FROM {name}{order} OFFSET {offset} ROWS FETCH NEXT {PAGE} ROWS ONLY")
        }
        _ => format!("SELECT * FROM {name}{order} LIMIT {PAGE} OFFSET {offset}"),
    };
    let options = ExecuteOptions {
        row_limit: None,
        read_only: true,
        database: target.database.clone(),
        continue_on_error: false,
        collect_warnings: false,
        single_statement: true,
    };
    let outcomes = limited(
        target.timeout,
        client.execute(&sql, options, CancelToken::new()),
    )
    .await?;
    match outcomes.into_iter().next().map(|outcome| outcome.output) {
        Some(Ok(Output::Rows(rows))) => Ok(Some(rows)),
        Some(Err(error)) => Err(CliError::query(&error)),
        _ => Ok(None),
    }
}

pub fn dump(target: &Target, printer: &Printer, options: DumpOptions<'_>) -> Result<(), CliError> {
    let driver = sql_driver(target)?;
    let mut sink: Box<dyn Write> = match options.out {
        Some(path) => Box::new(std::io::BufWriter::new(
            crate::output::create_private(path).map_err(|error| {
                CliError::general(format!("Could not create {}: {error}", path.display()))
            })?,
        )),
        None => Box::new(std::io::BufWriter::new(std::io::stdout().lock())),
    };
    let client = connect(target)?;
    let result = (|| {
        let tables = ordered(structures(&client, target, options.table)?);
        let views = if options.schema && options.table.is_none() {
            view_structures(&client, target)?
        } else {
            Vec::new()
        };
        writeln!(sink, "-- Cryo dump of {} ({})", target.label, driver.name())
            .map_err(write_error)?;
        if options.schema {
            for table in &tables {
                let ddl = table.ddl.trim();
                if ddl.is_empty() {
                    continue;
                }
                writeln!(sink, "\n{ddl}{}", if ddl.ends_with(';') { "" } else { ";" })
                    .map_err(write_error)?;
            }
        }
        let mut rows = 0usize;
        if options.data {
            for table in &tables {
                let mut offset = 0;
                while let Some(result) =
                    runtime::block_on(page(&client, target, driver, table, offset))?
                {
                    let count = domain::ResultSet::row_count(result.as_ref());
                    if count == 0 {
                        break;
                    }
                    if offset == 0 {
                        writeln!(sink).map_err(write_error)?;
                    }
                    let schema = if engine::edits::browses_by_database(driver) {
                        ""
                    } else {
                        table.schema.as_ref()
                    };
                    for statement in insert_statements(
                        driver,
                        schema,
                        &table.name,
                        result.as_ref(),
                        INSERT_BATCH,
                    ) {
                        writeln!(sink, "{statement}").map_err(write_error)?;
                    }
                    rows += count;
                    offset += count;
                    if count < PAGE {
                        break;
                    }
                }
            }
        }
        for view in &views {
            let ddl = view.ddl.trim();
            if !ddl.is_empty() {
                writeln!(sink, "\n{ddl}{}", if ddl.ends_with(';') { "" } else { ";" })
                    .map_err(write_error)?;
            }
        }
        sink.flush().map_err(write_error)?;
        Ok::<_, CliError>((tables.len(), rows))
    })();
    crate::commands::release(&client);
    let (tables, rows) = result?;
    if options.out.is_some() {
        if printer.is_json() {
            return printer.ok(json!({ "tables": tables, "rows": rows }));
        }
        printer.note(&format!("{tables} tables, {rows} rows"));
    }
    Ok(())
}

pub struct RestoreOptions {
    pub transaction: bool,
    pub continue_on_error: bool,
    pub dry_run: bool,
}

pub fn restore(
    target: &Target,
    printer: &Printer,
    sql: &str,
    options: RestoreOptions,
) -> Result<(), CliError> {
    let driver = sql_driver(target)?;
    let script = dump_statements(driver, sql);
    let total = script.statements.len();
    if options.dry_run {
        if printer.is_json() {
            return printer.ok(json!({ "statements": total, "skipped": script.skipped }));
        }
        printer.line(&format!("{total} statements would run."))?;
        for skipped in &script.skipped {
            printer.note(&format!("left out: {skipped}"));
        }
        return Ok(());
    }
    let client = connect(target)?;
    let result = runtime::block_on(async {
        let session = client
            .session()
            .await
            .map_err(|error| CliError::query(&error))?;
        if options.transaction {
            session
                .begin()
                .await
                .map_err(|error| CliError::query(&error))?;
        }
        let run = async |sql: String, single: bool| {
            let mut execute = ExecuteOptions::default().with_row_limit(Some(1));
            execute.database = target.database.clone();
            if single {
                execute = execute.single_statement();
            }
            limited(
                target.timeout,
                session.execute(&sql, execute, CancelToken::new()),
            )
            .await
        };
        let mut done = 0;
        let mut failed = 0;
        let mut errors: Vec<String> = Vec::new();
        let mut stopped: Option<CliError> = None;
        while done < total {
            let Some(batch) = next_batch(&script.statements[done..], RESTORE_GROUP) else {
                break;
            };
            let chunk = &script.statements[done..done + batch.count];
            let outcomes = match run(batch.sql, batch.single).await {
                Ok(outcomes) => outcomes,
                Err(error) => {
                    stopped = Some(error);
                    break;
                }
            };
            if let Some(position) = outcomes
                .iter()
                .position(|outcome| outcome.error().is_some())
            {
                let message = outcomes[position]
                    .error()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let at = done + position + 1;
                if !options.continue_on_error || options.transaction {
                    stopped = Some(CliError::new(
                        Kind::Query,
                        format!("Statement {at} failed: {message}"),
                    ));
                    break;
                }
                failed += 1;
                errors.push(format!("Statement {at}: {message}"));
                for statement in chunk.iter().skip(position + 1) {
                    match run(format!("{statement};"), false).await {
                        Ok(outcomes) if outcomes.iter().all(|outcome| outcome.is_ok()) => {}
                        _ => failed += 1,
                    }
                }
            }
            done += batch.count;
        }
        if options.transaction {
            let ended = if stopped.is_some() {
                session.rollback().await
            } else {
                session.commit().await
            };
            if let (Err(error), None) = (ended, &stopped) {
                stopped = Some(CliError::query(&error));
            }
        }
        session.release().await;
        match stopped {
            Some(error) => Err(error),
            None => Ok((done, failed, errors)),
        }
    });
    crate::commands::release(&client);
    let (done, failed, errors) = result?;
    if printer.is_json() {
        return printer.ok(json!({
            "statements": done,
            "failed": failed,
            "errors": errors,
            "skipped": script.skipped,
        }));
    }
    printer.note(&format!("{done} statements run, {failed} failed"));
    for error in errors.iter().take(20) {
        printer.note(error);
    }
    for skipped in &script.skipped {
        printer.note(&format!("left out: {skipped}"));
    }
    if failed > 0 {
        Err(CliError::shown(Kind::Query))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use domain::{ConnectionId, ForeignKeyDefinition, ReferentialAction, TableKind, TableStats};

    use super::*;

    fn table(name: &str, references: &[&str]) -> TableStructure {
        TableStructure {
            connection: ConnectionId(0),
            schema: Arc::from("public"),
            name: Arc::from(name),
            kind: TableKind::Table,
            owner: Arc::from(""),
            comment: None,
            columns: Vec::new(),
            indexes: Vec::new(),
            foreign_keys: references
                .iter()
                .map(|target| ForeignKeyDefinition {
                    name: Arc::from("fk"),
                    columns: Vec::new(),
                    references_table: Arc::from(*target),
                    references_columns: Vec::new(),
                    on_delete: ReferentialAction::NoAction,
                    on_update: ReferentialAction::NoAction,
                })
                .collect(),
            constraints: Vec::new(),
            triggers: Vec::new(),
            stats: TableStats {
                rows_estimate: 0,
                total_size: Arc::from(""),
                table_size: Arc::from(""),
                index_size: Arc::from(""),
                toast_size: Arc::from(""),
                seq_scans: 0,
                index_scans: 0,
                live_tuples: 0,
                dead_tuples: 0,
                last_vacuum: Arc::from(""),
                last_analyze: Arc::from(""),
            },
            ddl: Arc::from(""),
        }
    }

    #[test]
    fn referenced_tables_come_first() {
        let tables = vec![
            table("items", &["orders"]),
            table("orders", &["public.users"]),
            table("users", &[]),
        ];
        let names: Vec<_> = ordered(tables)
            .iter()
            .map(|table| table.name.to_string())
            .collect();
        assert_eq!(names, ["users", "orders", "items"]);
    }

    #[test]
    fn cycles_still_dump_every_table() {
        let tables = vec![table("a", &["b"]), table("b", &["a"]), table("c", &[])];
        assert_eq!(ordered(tables).len(), 3);
    }
}
