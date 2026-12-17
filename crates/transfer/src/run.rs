use std::{
    io::Write as _,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use domain::{ConnectionId, ConnectionStatus, DriverKind, ResultSet, TableStructure};
use gpui::{AsyncApp, WeakEntity};
use session::{
    Session,
    db::{CancelToken, ExecuteOptions, StatementOutcome},
    import::{
        ImportTable, create_import_sql, import_batch_rows, import_statements, infer_columns,
        match_columns, read_import,
    },
    paging::{count_statement, page_statement},
    sql_text::select_rows,
    sql_text::{qualified_ident, quote_ident},
    transfer::{TransferColumn, create_table_sql, empty_table_sql, insert_statements},
};
use ui::prelude::*;

use crate::item::{Mode, Phase, TableRow, TableStatus, TransferItem};

const CHUNK_ROWS: usize = 1_000;
const INSERT_BATCH: usize = 200;
const IMPORT_GROUP: usize = 50;

type Result<T> = std::result::Result<T, String>;

fn closed() -> String {
    String::from(t("Cryo closed the transfer"))
}

fn check(outcomes: &[StatementOutcome]) -> Result<()> {
    match outcomes.iter().find_map(|outcome| outcome.error()) {
        Some(error) => Err(error.to_string()),
        None => Ok(()),
    }
}

async fn ensure_connected(id: ConnectionId, cx: &mut AsyncApp) -> Result<()> {
    let task = cx
        .update(|cx| {
            let session = Session::global(cx);
            match session.read(cx).connection(id).map(|c| c.status) {
                None => Some(Err(String::from(t("The connection was removed")))),
                Some(ConnectionStatus::Connected) => None,
                Some(_) => Some(Ok(
                    session.update(cx, |session, cx| session.connect(id, None, cx))
                )),
            }
        })
        .map_err(|_| closed())?;
    match task {
        None => Ok(()),
        Some(Err(error)) => Err(error),
        Some(Ok(task)) => task.await.map_err(|error| error.to_string()),
    }
}

async fn execute(
    id: ConnectionId,
    sql: String,
    limit: Option<usize>,
    cx: &mut AsyncApp,
) -> Result<Vec<StatementOutcome>> {
    cx.update(|cx| {
        Session::global(cx).update(cx, |session, cx| {
            session.execute_untracked(
                id,
                sql,
                ExecuteOptions::default().with_row_limit(limit),
                CancelToken::new(),
                cx,
            )
        })
    })
    .map_err(|_| closed())?
    .await
    .map_err(|error| error.to_string())
}

async fn rows(id: ConnectionId, sql: String, cx: &mut AsyncApp) -> Result<Arc<dyn ResultSet>> {
    let outcomes = execute(id, sql, None, cx).await?;
    check(&outcomes)?;
    outcomes
        .iter()
        .find_map(StatementOutcome::rows)
        .map(|rows| rows.clone() as Arc<dyn ResultSet>)
        .ok_or_else(|| String::from(t("The query returned no rows")))
}

async fn structure(id: ConnectionId, row: &TableRow, cx: &mut AsyncApp) -> Result<TableStructure> {
    let (schema, name) = (row.schema.clone(), row.name.clone());
    cx.update(|cx| {
        Session::global(cx).update(cx, |session, cx| session.structure(id, schema, name, cx))
    })
    .map_err(|_| closed())?
    .await
    .map_err(|error| error.to_string())
}

fn driver_of(id: ConnectionId, cx: &mut AsyncApp) -> Result<DriverKind> {
    cx.update(|cx| {
        Session::global(cx)
            .read(cx)
            .connection(id)
            .map(|connection| connection.driver)
    })
    .map_err(|_| closed())?
    .ok_or_else(|| String::from(t("The connection was removed")))
}

fn base_select(driver: DriverKind, row: &TableRow, structure: &TableStructure) -> String {
    let keys: Vec<String> = structure
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| quote_ident(driver, &column.name))
        .collect();
    let table = qualified_ident(driver, &row.schema, &row.name);
    if keys.is_empty() {
        format!("SELECT * FROM {table}")
    } else {
        format!("SELECT * FROM {table} ORDER BY {}", keys.join(", "))
    }
}

fn set_status(this: &WeakEntity<TransferItem>, ix: usize, status: TableStatus, cx: &mut AsyncApp) {
    this.update(cx, |this, cx| {
        if let Some(row) = this.tables.get_mut(ix) {
            row.status = status;
        }
        cx.notify();
    })
    .ok();
}

fn set_phase(this: &WeakEntity<TransferItem>, phase: Phase, cx: &mut AsyncApp) {
    this.update(cx, |this, cx| {
        this.phase = phase;
        cx.emit(workspace::ItemEvent::UpdateTab);
        cx.notify();
    })
    .ok();
}

async fn count(id: ConnectionId, driver: DriverKind, base: &str, cx: &mut AsyncApp) -> Option<u64> {
    let rows = rows(id, count_statement(driver, base), cx).await.ok()?;
    match rows.value(0, 0) {
        domain::Value::Int(count) => u64::try_from(count).ok(),
        domain::Value::Text(text) => text.trim().parse().ok(),
        domain::Value::Float(count) => Some(count as u64),
        _ => None,
    }
}

fn transfer_columns(structure: &TableStructure, rows: &dyn ResultSet) -> Vec<TransferColumn> {
    rows.columns()
        .iter()
        .map(|column| {
            let definition = structure
                .columns
                .iter()
                .find(|definition| definition.name.eq_ignore_ascii_case(&column.name));
            TransferColumn {
                name: column.name.to_string(),
                source_type: definition
                    .map(|definition| definition.data_type.to_string())
                    .or_else(|| column.source_type.as_ref().map(|ty| ty.to_string()))
                    .unwrap_or_default(),
                ty: column.ty,
                nullable: definition.is_none_or(|definition| definition.nullable),
                primary_key: definition.is_some_and(|definition| definition.primary_key),
            }
        })
        .collect()
}

pub(crate) struct CopyPlan {
    pub source: ConnectionId,
    pub target: ConnectionId,
    pub target_schema: Option<String>,
    pub create: bool,
    pub empty_first: bool,
    pub tables: Vec<(usize, TableRow)>,
}

async fn copy_table(
    this: &WeakEntity<TransferItem>,
    plan: &CopyPlan,
    (ix, row): &(usize, TableRow),
    cancel: &AtomicBool,
    cx: &mut AsyncApp,
) -> Result<usize> {
    let source_driver = driver_of(plan.source, cx)?;
    let target_driver = driver_of(plan.target, cx)?;
    let structure = structure(plan.source, row, cx).await?;
    let base = base_select(source_driver, row, &structure);
    let total = count(plan.source, source_driver, &base, cx).await;
    set_status(this, *ix, TableStatus::Running { done: 0, total }, cx);
    let target_schema = plan.target_schema.clone().unwrap_or_else(|| {
        if source_driver == target_driver {
            row.schema.clone()
        } else {
            String::new()
        }
    });
    let exists = cx
        .update(|cx| {
            Session::global(cx)
                .read(cx)
                .catalog_tables(plan.target)
                .iter()
                .any(|(schema, name)| {
                    name.eq_ignore_ascii_case(&row.name)
                        && (target_schema.is_empty() || schema.eq_ignore_ascii_case(&target_schema))
                })
        })
        .map_err(|_| closed())?;
    let mut done = 0;
    let mut offset = 0;
    let mut prepared = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(t("Cancelled").into());
        }
        let chunk = rows(
            plan.source,
            page_statement(source_driver, &base, CHUNK_ROWS, offset),
            cx,
        )
        .await?;
        if !prepared {
            prepared = true;
            if !exists {
                if !plan.create {
                    return Err(ui::tf("{} doesn't exist on the target", &[&row.name]));
                }
                let sql = create_table_sql(
                    source_driver,
                    target_driver,
                    &target_schema,
                    &row.name,
                    &transfer_columns(&structure, chunk.as_ref()),
                );
                check(&execute(plan.target, sql, None, cx).await?)?;
            } else if plan.empty_first {
                let sql = empty_table_sql(target_driver, &target_schema, &row.name);
                check(&execute(plan.target, sql, None, cx).await?)?;
            }
        }
        let fetched = chunk.row_count();
        if fetched > 0 {
            let sql = insert_statements(
                target_driver,
                &target_schema,
                &row.name,
                chunk.as_ref(),
                INSERT_BATCH,
            )
            .join("\n");
            check(&execute(plan.target, sql, None, cx).await?)?;
        }
        done += fetched;
        offset += fetched;
        set_status(this, *ix, TableStatus::Running { done, total }, cx);
        if fetched < CHUNK_ROWS {
            return Ok(done);
        }
    }
}

pub(crate) async fn run_copy(
    this: WeakEntity<TransferItem>,
    plan: CopyPlan,
    cancel: Arc<AtomicBool>,
    cx: &mut AsyncApp,
) {
    let prepared = async {
        ensure_connected(plan.source, cx).await?;
        ensure_connected(plan.target, cx).await
    }
    .await;
    if let Err(error) = prepared {
        set_phase(&this, Phase::Failed(error.into()), cx);
        return;
    }
    let mut copied = 0;
    let mut failed = 0;
    for table in &plan.tables {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        set_phase(
            &this,
            Phase::Running(ui::tf("Copying {}…", &[&table.1.name]).into()),
            cx,
        );
        match copy_table(&this, &plan, table, &cancel, cx).await {
            Ok(rows) => {
                copied += rows;
                set_status(&this, table.0, TableStatus::Done { rows }, cx);
            }
            Err(error) => {
                failed += 1;
                set_status(&this, table.0, TableStatus::Failed(error.into()), cx);
            }
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    cx.update(|cx| {
        Session::global(cx).update(cx, |session, cx| session.refresh_catalog(plan.target, cx))
    })
    .ok();
    let summary = ui::tf("{} rows copied", &[&copied]);
    set_phase(
        &this,
        if failed == 0 {
            Phase::Done(summary.into())
        } else {
            Phase::Failed(format!("{summary}{}", ui::tf(" · {} failed", &[&failed])).into())
        },
        cx,
    );
}

pub(crate) struct ExportPlan {
    pub source: ConnectionId,
    pub path: PathBuf,
    pub schema: bool,
    pub rows: bool,
    pub tables: Vec<(usize, TableRow)>,
}

pub(crate) async fn run_export(
    this: WeakEntity<TransferItem>,
    plan: ExportPlan,
    cancel: Arc<AtomicBool>,
    cx: &mut AsyncApp,
) {
    let result = async {
        ensure_connected(plan.source, cx).await?;
        let driver = driver_of(plan.source, cx)?;
        let mut file = std::fs::File::create(&plan.path).map_err(|error| error.to_string())?;
        let mut total = 0;
        for (ix, row) in &plan.tables {
            if cancel.load(Ordering::Relaxed) {
                return Err(String::from(t("Cancelled")));
            }
            set_phase(
                &this,
                Phase::Running(ui::tf("Exporting {}…", &[&row.name]).into()),
                cx,
            );
            let structure = match structure(plan.source, row, cx).await {
                Ok(structure) => structure,
                Err(error) => {
                    set_status(&this, *ix, TableStatus::Failed(error.into()), cx);
                    continue;
                }
            };
            if plan.schema && !structure.ddl.trim().is_empty() {
                let ddl = structure.ddl.trim().trim_end_matches(';');
                writeln!(file, "{ddl};\n").map_err(|error| error.to_string())?;
            }
            let mut done = 0;
            if plan.rows {
                let base = base_select(driver, row, &structure);
                let count = count(plan.source, driver, &base, cx).await;
                let mut offset = 0;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(String::from(t("Cancelled")));
                    }
                    set_status(&this, *ix, TableStatus::Running { done, total: count }, cx);
                    let chunk = rows(
                        plan.source,
                        page_statement(driver, &base, CHUNK_ROWS, offset),
                        cx,
                    )
                    .await?;
                    let fetched = chunk.row_count();
                    if fetched > 0 {
                        let text = cx
                            .background_executor()
                            .spawn({
                                let chunk = chunk.clone();
                                let (schema, name) = (row.schema.clone(), row.name.clone());
                                async move {
                                    insert_statements(
                                        driver,
                                        &schema,
                                        &name,
                                        chunk.as_ref(),
                                        INSERT_BATCH,
                                    )
                                    .join("\n")
                                }
                            })
                            .await;
                        writeln!(file, "{text}").map_err(|error| error.to_string())?;
                    }
                    done += fetched;
                    offset += fetched;
                    if fetched < CHUNK_ROWS {
                        break;
                    }
                }
                writeln!(file).map_err(|error| error.to_string())?;
            }
            total += done;
            set_status(&this, *ix, TableStatus::Done { rows: done }, cx);
        }
        file.flush().map_err(|error| error.to_string())?;
        Ok(total)
    }
    .await;
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let path = plan.path.display().to_string();
    set_phase(
        &this,
        match result {
            Ok(rows) => Phase::Done(ui::tf("{} rows written to {}", &[&rows, &path]).into()),
            Err(error) => Phase::Failed(error.into()),
        },
        cx,
    );
}

pub(crate) struct ImportPlan {
    pub target: ConnectionId,
    pub path: PathBuf,
    pub continue_on_error: bool,
}

pub(crate) async fn run_import(
    this: WeakEntity<TransferItem>,
    plan: ImportPlan,
    cancel: Arc<AtomicBool>,
    cx: &mut AsyncApp,
) {
    let result: Result<(usize, usize, Option<String>, Vec<String>)> = async {
        ensure_connected(plan.target, cx).await?;
        let path = plan.path.clone();
        let text = cx
            .background_executor()
            .spawn(async move { std::fs::read(path) })
            .await
            .map_err(|error| error.to_string())?;
        let text = String::from_utf8(text).map_err(|_| {
            String::from(t(
                "The file is not UTF-8 text. Dump MySQL or MariaDB binary columns with --hex-blob.",
            ))
        })?;
        let driver = driver_of(plan.target, cx)?;
        let script = cx
            .background_executor()
            .spawn(async move { session::dump::dump_statements(driver, &text) })
            .await;
        let skipped = script.skipped;
        let statements = script.statements;
        let total = statements.len();
        let mut failed = 0;
        let mut first_error = None;
        let db_session = cx
            .update(|cx| {
                Session::global(cx)
                    .update(cx, |session, cx| session.open_db_session(plan.target, cx))
            })
            .map_err(|_| closed())?
            .await
            .map_err(|error| error.to_string())?;
        let run = async |sql: String, single: bool, cx: &mut AsyncApp| {
            let options = ExecuteOptions::default().with_row_limit(Some(1));
            let options = if single {
                options.single_statement()
            } else {
                options
            };
            cx.update(|cx| {
                Session::global(cx).update(cx, |session, cx| {
                    session.execute_in_untracked(
                        plan.target,
                        db_session.clone(),
                        sql,
                        options,
                        CancelToken::new(),
                        cx,
                    )
                })
            })
            .map_err(|_| closed())?
            .await
            .map_err(|error| error.to_string())
        };
        let mut done = 0;
        let mut outcome: Result<()> = Ok(());
        while done < total {
            if cancel.load(Ordering::Relaxed) {
                outcome = Err(String::from(t("Cancelled")));
                break;
            }
            let Some(batch) = session::dump::next_batch(&statements[done..], IMPORT_GROUP) else {
                break;
            };
            let size = batch.count;
            let chunk = &statements[done..done + size];
            let progress = this.update(cx, |this, cx| {
                this.import_progress = Some((done, total, failed));
                this.phase = Phase::Running(
                    ui::tf("Running statement {} of {}…", &[&(done + 1), &total]).into(),
                );
                cx.notify();
            });
            if progress.is_err() {
                outcome = Err(closed());
                break;
            }
            let outcomes = match run(batch.sql, batch.single, cx).await {
                Ok(outcomes) => outcomes,
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            };
            if let Some(position) = outcomes
                .iter()
                .position(|outcome| outcome.error().is_some())
            {
                let error = outcomes[position]
                    .error()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let at = done + position + 1;
                if !plan.continue_on_error {
                    outcome = Err(ui::tf("Statement {} failed: {}", &[&at, &error]));
                    break;
                }
                failed += 1;
                first_error.get_or_insert(ui::tf("Statement {}: {}", &[&at, &error]));
                for statement in chunk.iter().skip(position + 1) {
                    match run(format!("{statement};"), false, cx).await {
                        Ok(outcomes) if outcomes.iter().all(|outcome| outcome.is_ok()) => {}
                        _ => failed += 1,
                    }
                }
            }
            done += size;
        }
        cx.update(|cx| {
            Session::global(cx)
                .read(cx)
                .release_db_session(db_session.clone());
        })
        .ok();
        outcome?;
        this.update(cx, |this, cx| {
            this.import_progress = Some((total, total, failed));
            cx.notify();
        })
        .ok();
        Ok((total, failed, first_error, skipped))
    }
    .await;
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    cx.update(|cx| {
        Session::global(cx).update(cx, |session, cx| session.refresh_catalog(plan.target, cx))
    })
    .ok();
    set_phase(
        &this,
        match result {
            Ok((total, 0, _, skipped)) if skipped.is_empty() => {
                Phase::Done(ui::tf("{} statements ran", &[&total]).into())
            }
            Ok((total, 0, _, skipped)) => Phase::Done(
                format!(
                    "{} · {}",
                    ui::tf("{} statements ran", &[&total]),
                    ui::tf("client commands left out: {}", &[&skipped.join(" ")])
                )
                .into(),
            ),
            Ok((total, failed, first, _)) => Phase::Failed(
                ui::tf(
                    "{} of {} statements ran · {} failed · {}",
                    &[
                        &(total - failed),
                        &total,
                        &failed,
                        &first.unwrap_or_default(),
                    ],
                )
                .into(),
            ),
            Err(error) => Phase::Failed(error.into()),
        },
        cx,
    );
}

pub(crate) struct LoadPlan {
    pub target: ConnectionId,
    pub schema: String,
    pub table: String,
    pub data: Arc<ImportTable>,
    pub create: bool,
    pub empty_first: bool,
}

pub(crate) fn table_name_for(path: &std::path::Path) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut name = String::new();
    for ch in stem.chars() {
        if ch.is_alphanumeric() {
            name.extend(ch.to_lowercase());
        } else if !name.ends_with('_') && !name.is_empty() {
            name.push('_');
        }
    }
    let name = name.trim_end_matches('_');
    match name.chars().next() {
        None => String::from("imported"),
        Some(first) if first.is_numeric() => format!("t_{name}"),
        Some(_) => name.to_string(),
    }
}

pub(crate) fn split_target(raw: &str) -> Option<(String, String)> {
    let raw = raw.trim();
    let (schema, table) = match raw.split_once('.') {
        Some((schema, table)) => (schema.trim(), table.trim()),
        None => ("", raw),
    };
    let plain = |text: &str| !text.chars().any(char::is_control);
    (!table.is_empty() && plain(table) && plain(schema))
        .then(|| (schema.to_string(), table.to_string()))
}

async fn load_rows(
    this: &WeakEntity<TransferItem>,
    plan: &LoadPlan,
    cancel: &AtomicBool,
    cx: &mut AsyncApp,
) -> Result<(usize, Vec<String>)> {
    ensure_connected(plan.target, cx).await?;
    let driver = driver_of(plan.target, cx)?;
    let read_only = cx
        .update(|cx| {
            Session::global(cx)
                .read(cx)
                .connection(plan.target)
                .is_some_and(|connection| connection.read_only)
        })
        .map_err(|_| closed())?;
    if read_only {
        return Err(String::from(t(
            "This connection is read-only, so nothing was imported.",
        )));
    }
    let label = if plan.schema.is_empty() {
        plan.table.clone()
    } else {
        format!("{}.{}", plan.schema, plan.table)
    };
    let probe = select_rows(driver, &plan.schema, &plan.table, 0);
    let existing = execute(plan.target, probe, Some(1), cx)
        .await
        .ok()
        .and_then(|outcomes| {
            outcomes.iter().find_map(|outcome| {
                outcome.rows().map(|rows| {
                    rows.columns()
                        .iter()
                        .map(|column| column.name.clone())
                        .collect::<Vec<_>>()
                })
            })
        });
    let (targets, ignored) = match existing {
        Some(columns) => {
            let (matched, ignored) = match_columns(&plan.data.columns, &columns);
            if matched.is_empty() {
                return Err(ui::tf("None of the file's columns exist in {}", &[&label]));
            }
            if plan.empty_first {
                let sql = empty_table_sql(driver, &plan.schema, &plan.table);
                check(&execute(plan.target, sql, None, cx).await?)?;
            }
            (matched, ignored)
        }
        None if !plan.create => {
            return Err(ui::tf("{} doesn't exist on the target", &[&label]));
        }
        None => {
            let inferred = infer_columns(&plan.data, driver);
            let sql = create_import_sql(driver, &plan.schema, &plan.table, &inferred);
            check(&execute(plan.target, sql, None, cx).await?)?;
            let targets = inferred
                .into_iter()
                .enumerate()
                .map(|(index, column)| (index, column.name, Some(column.ty)))
                .collect();
            (targets, Vec::new())
        }
    };
    let total = plan.data.rows.len();
    let per_statement = import_batch_rows(driver);
    let statements = import_statements(driver, &plan.schema, &plan.table, &plan.data, &targets);
    let mut done = 0;
    for statement in statements {
        if cancel.load(Ordering::Relaxed) {
            return Err(String::from(t("Cancelled")));
        }
        this.update(cx, |this, cx| {
            this.load_progress = Some((done, total));
            this.phase = Phase::Running(ui::tf("Importing into {}…", &[&label]).into());
            cx.notify();
        })
        .map_err(|_| closed())?;
        let outcomes = execute(plan.target, statement, Some(1), cx).await?;
        if let Some(error) = outcomes.iter().find_map(|outcome| outcome.error()) {
            return Err(ui::tf(
                "Stopped after {} of {} rows: {}",
                &[&done, &total, &error],
            ));
        }
        done = (done + per_statement).min(total);
    }
    this.update(cx, |this, cx| {
        this.load_progress = Some((total, total));
        cx.notify();
    })
    .ok();
    Ok((total, ignored))
}

pub(crate) async fn run_load(
    this: WeakEntity<TransferItem>,
    plan: LoadPlan,
    cancel: Arc<AtomicBool>,
    cx: &mut AsyncApp,
) {
    let result = load_rows(&this, &plan, &cancel, cx).await;
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    cx.update(|cx| {
        Session::global(cx).update(cx, |session, cx| session.refresh_catalog(plan.target, cx))
    })
    .ok();
    set_phase(
        &this,
        match result {
            Ok((rows, ignored)) if ignored.is_empty() => {
                Phase::Done(ui::tf("{} rows imported into {}", &[&rows, &plan.table]).into())
            }
            Ok((rows, ignored)) => Phase::Done(
                format!(
                    "{} · {}",
                    ui::tf("{} rows imported into {}", &[&rows, &plan.table]),
                    ui::tf(
                        "skipped columns the table doesn't have: {}",
                        &[&ignored.join(", ")]
                    )
                )
                .into(),
            ),
            Err(error) => Phase::Failed(error.into()),
        },
        cx,
    );
}

impl TransferItem {
    pub(crate) fn pick_load_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(SharedString::from(t("Import"))),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                this.load_file = Some(path.clone());
                this.load_data = None;
                this.load_progress = None;
                this.load_reading = true;
                this.phase = Phase::Idle;
                cx.notify();
            })
            .ok();
            let source = path.clone();
            let read = cx
                .background_executor()
                .spawn(async move { read_import(&source) })
                .await;
            this.update(cx, |this, cx| {
                if this.load_file.as_ref() != Some(&path) {
                    return;
                }
                this.load_reading = false;
                match read {
                    Ok(data) => {
                        if this.load_table.read(cx).text().trim().is_empty() {
                            let name = table_name_for(&path);
                            this.load_table
                                .update(cx, |input, cx| input.set_text(name, cx));
                        }
                        this.load_data = Some(Arc::new(data));
                    }
                    Err(error) => this.phase = Phase::Failed(error.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_load(&mut self, cx: &mut Context<Self>) {
        let fail = |this: &mut Self, message: &'static str, cx: &mut Context<Self>| {
            this.phase = Phase::Failed(message.into());
            cx.notify();
        };
        let Some(target) = self.target else {
            return fail(self, t("Choose the target connection"), cx);
        };
        let Some(data) = self.load_data.clone() else {
            return fail(self, t("Choose a CSV, JSON or Excel file"), cx);
        };
        if data.rows.is_empty() {
            return fail(self, t("The file has column names but no rows"), cx);
        }
        let Some((schema, table)) = split_target(self.load_table.read(cx).text()) else {
            return fail(self, t("Write the name of the table to fill"), cx);
        };
        let plan = LoadPlan {
            target,
            schema,
            table,
            data,
            create: self.create_tables,
            empty_first: self.empty_first,
        };
        let cancel = self.fresh_cancel();
        self.load_progress = None;
        self.phase = Phase::Running(t("Connecting…").into());
        cx.emit(workspace::ItemEvent::UpdateTab);
        cx.notify();
        self.task = Some(cx.spawn(async move |this, cx| run_load(this, plan, cancel, cx).await));
    }

    pub(crate) fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        match self.mode {
            Mode::Copy => self.start_copy(cx),
            Mode::Export => self.start_export(window, cx),
            Mode::Import => self.start_import(cx),
            Mode::Load => self.start_load(cx),
        }
    }

    fn selected_tables(&mut self) -> Vec<(usize, TableRow)> {
        for row in &mut self.tables {
            row.status = if row.selected {
                TableStatus::Waiting
            } else {
                TableStatus::Idle
            };
        }
        self.tables
            .iter()
            .enumerate()
            .filter(|(_, row)| row.selected)
            .map(|(ix, row)| (ix, row.clone()))
            .collect()
    }

    fn start_copy(&mut self, cx: &mut Context<Self>) {
        let (Some(source), Some(target)) = (self.source, self.target) else {
            self.phase = Phase::Failed(t("Choose the source and target connections").into());
            cx.notify();
            return;
        };
        if self.selected_count() == 0 {
            self.phase = Phase::Failed(t("Select at least one table").into());
            cx.notify();
            return;
        }
        let schema = self.target_schema.read(cx).text().trim().to_string();
        let plan = CopyPlan {
            source,
            target,
            target_schema: (!schema.is_empty()).then_some(schema),
            create: self.create_tables,
            empty_first: self.empty_first,
            tables: self.selected_tables(),
        };
        let cancel = self.fresh_cancel();
        self.phase = Phase::Running(t("Connecting…").into());
        cx.emit(workspace::ItemEvent::UpdateTab);
        cx.notify();
        self.task = Some(cx.spawn(async move |this, cx| run_copy(this, plan, cancel, cx).await));
    }

    fn start_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.source else {
            self.phase = Phase::Failed(t("Choose the source connection").into());
            cx.notify();
            return;
        };
        if self.selected_count() == 0 || !(self.include_schema || self.include_rows) {
            self.phase = Phase::Failed(t("Select tables and what to include").into());
            cx.notify();
            return;
        }
        let name = Self::connection_label(Some(source), cx)
            .map(|name| format!("{}.sql", name.replace([' ', '/'], "-").to_lowercase()))
            .unwrap_or_else(|| String::from("export.sql"));
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let downloads = home.join("Downloads");
        let dir = if downloads.is_dir() { downloads } else { home };
        let picked = cx.prompt_for_new_path(&dir, Some(&name));
        let (schema, rows) = (self.include_schema, self.include_rows);
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let Ok((plan, cancel)) = this.update(cx, |this, cx| {
                let plan = ExportPlan {
                    source,
                    path,
                    schema,
                    rows,
                    tables: this.selected_tables(),
                };
                let cancel = this.fresh_cancel();
                this.phase = Phase::Running(t("Exporting…").into());
                cx.notify();
                (plan, cancel)
            }) else {
                return;
            };
            run_export(this, plan, cancel, cx).await;
        }));
    }

    pub(crate) fn pick_import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                this.import_file = Some(path);
                this.import_progress = None;
                this.phase = Phase::Idle;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_import(&mut self, cx: &mut Context<Self>) {
        let (Some(target), Some(path)) = (self.target, self.import_file.clone()) else {
            self.phase = Phase::Failed(t("Choose the target connection and a .sql file").into());
            cx.notify();
            return;
        };
        let plan = ImportPlan {
            target,
            path,
            continue_on_error: self.continue_on_error,
        };
        let cancel = self.fresh_cancel();
        self.import_progress = None;
        self.phase = Phase::Running(t("Reading the file…").into());
        cx.emit(workspace::ItemEvent::UpdateTab);
        cx.notify();
        self.task = Some(cx.spawn(async move |this, cx| run_import(this, plan, cancel, cx).await));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_names_come_from_the_file_name() {
        let name = |file: &str| table_name_for(std::path::Path::new(file));
        assert_eq!(name("/tmp/Sales Report (2026).xlsx"), "sales_report_2026");
        assert_eq!(name("2026-orders.csv"), "t_2026_orders");
        assert_eq!(name("---.csv"), "imported");
        assert_eq!(name("clientes.json"), "clientes");
    }

    #[test]
    fn targets_split_into_schema_and_table() {
        assert_eq!(
            split_target(" public.orders "),
            Some((String::from("public"), String::from("orders")))
        );
        assert_eq!(
            split_target("orders"),
            Some((String::new(), String::from("orders")))
        );
        assert_eq!(split_target("  "), None);
        assert_eq!(split_target("public."), None);
        assert_eq!(split_target("a\nb"), None);
    }
}
