mod decode;

use std::{
    collections::HashMap,
    ffi::CString,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use domain::{
    ColumnDefinition, ConnectionId, ConstraintDefinition, ConstraintKind, DriverKind,
    ForeignKeyDefinition, IndexDefinition, ReferentialAction, TableKind, TableStructure,
};
use duckdb::{AccessMode, Config, Connection, InterruptHandle, arrow::array::Array, ffi};

use self::decode::{Collected, column_info};
use crate::{
    cancel::CancelToken,
    catalog::model::{
        DatabaseContent, RawColumn, RawDatabase, RawRelation, RawRoutine, RawSchema, RawSequence,
        RelationKind,
    },
    error::DbError,
    execute::ScriptRun,
    explain::Plan,
    native::common::{
        Runner, Step, Table, cancellable, first_word, not_applicable, plan_from_text, server,
        sql_read_only_check,
    },
    outcome::{ExecuteOptions, Output},
    params::ConnectParams,
    sql,
    structure::common::{NOT_APPLICABLE, empty_stats, link_keys, names},
    version::{self, ServerVersion},
};

const KIND: DriverKind = DriverKind::DuckDb;
const ROW_WORDS: &[&str] = &[
    "from",
    "summarize",
    "describe",
    "show",
    "pivot",
    "unpivot",
    "call",
    "values",
    "table",
    "pragma",
    "explain",
];
const READ_ONLY_ROW_WORDS: &[&str] = &[
    "from",
    "summarize",
    "describe",
    "show",
    "pivot",
    "unpivot",
    "values",
    "table",
    "explain",
];
const READ_ONLY_BLOCKED: &[&str] = &[
    "copy ",
    "export database",
    "attach ",
    "detach ",
    "install ",
    "load ",
    "checkpoint",
    "set ",
    "pragma ",
];

type Shared = Arc<Mutex<Connection>>;

struct Parser(ffi::duckdb_connection);

unsafe impl Send for Parser {}

fn parsed_statements(text: &str) -> Option<u64> {
    static PARSER: OnceLock<Option<Mutex<Parser>>> = OnceLock::new();
    let text = CString::new(text).ok()?;
    let parser = PARSER
        .get_or_init(|| unsafe {
            let mut database = std::ptr::null_mut();
            let mut connection = std::ptr::null_mut();
            (ffi::duckdb_open(std::ptr::null(), &mut database) == ffi::DuckDBSuccess
                && ffi::duckdb_connect(database, &mut connection) == ffi::DuckDBSuccess)
                .then(|| Mutex::new(Parser(connection)))
        })
        .as_ref()?;
    let parser = parser.lock().unwrap_or_else(PoisonError::into_inner);
    let mut extracted = std::ptr::null_mut();
    unsafe {
        let count = ffi::duckdb_extract_statements(parser.0, text.as_ptr(), &mut extracted);
        ffi::duckdb_destroy_extracted(&mut extracted);
        Some(count)
    }
}

fn read_only_check(text: &str) -> Option<DbError> {
    if let Some(error) = sql_read_only_check(READ_ONLY_ROW_WORDS, READ_ONLY_BLOCKED)(text) {
        return Some(error);
    }
    let explained = explained(text);
    let reads = returns_rows(explained)
        && READ_ONLY_ROW_WORDS
            .iter()
            .chain(&["select", "with"])
            .any(|word| first_word(explained) == *word);
    if !reads
        || sql::has_nested_comment(KIND, text)
        || (text.contains(';') && parsed_statements(text).is_none_or(|count| count > 1))
    {
        return Some(DbError::ReadOnlyStatement);
    }
    None
}

fn explained(text: &str) -> &str {
    let mut rest = sql::strip_leading_comments(text);
    let mut explain = false;
    loop {
        let word = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .map_or(rest, |end| &rest[..end]);
        if word.eq_ignore_ascii_case("explain") || explain && word.eq_ignore_ascii_case("analyze") {
            explain = true;
            rest = sql::strip_leading_comments(&rest[word.len()..]);
        } else if explain
            && let Some(options) = rest.strip_prefix('(')
            && !matches!(
                first_word(options).as_str(),
                "select" | "with" | "from" | "values"
            )
            && let Some(end) = options.find(')')
            && options[..end]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c.is_whitespace() || matches!(c, '_' | ','))
        {
            rest = sql::strip_leading_comments(&options[end + 1..]);
        } else {
            return rest;
        }
    }
}

pub(crate) struct Driver {
    primary: Shared,
    closed: AtomicBool,
}

pub(crate) struct Conn {
    conn: Shared,
}

fn lock(conn: &Shared) -> std::sync::MutexGuard<'_, Connection> {
    conn.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn map_error(error: duckdb::Error) -> DbError {
    let message = error.to_string();
    let lower = message.to_ascii_lowercase();
    if lower.contains("interrupt") {
        DbError::Cancelled
    } else if lower.starts_with("parser error") || lower.contains("syntax error") {
        DbError::Syntax {
            message,
            position: None,
        }
    } else if lower.contains("read-only") || lower.contains("read only") {
        DbError::ReadOnlyRejected(message)
    } else if lower.contains("permission denied") {
        DbError::PermissionDenied {
            driver: KIND.name(),
        }
    } else {
        let code = message
            .split_once(" Error:")
            .map(|(kind, _)| kind.trim().to_owned())
            .filter(|kind| !kind.is_empty() && kind.len() < 40 && !kind.contains('\n'));
        server(message, code)
    }
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn returns_rows(text: &str) -> bool {
    sql::returns_rows(text) || ROW_WORDS.contains(&first_word(text).as_str())
}

fn rows_of(conn: &Connection, sql: &str) -> Result<Vec<Vec<Option<String>>>, DbError> {
    let mut statement = conn.prepare(sql).map_err(map_error)?;
    let mut rows = statement.query([]).map_err(map_error)?;
    let width = rows
        .as_ref()
        .map_or(0, |statement| statement.column_count());
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(map_error)? {
        out.push(
            (0..width)
                .map(|index| row.get::<_, Option<String>>(index).ok().flatten())
                .collect(),
        );
    }
    Ok(out)
}

fn run_one(conn: &Connection, text: &str, limit: Option<usize>) -> Result<Collected, DbError> {
    if !returns_rows(text) {
        let affected = conn.execute(text, []).map_err(map_error)?;
        return Ok(Collected::Affected(affected as u64));
    }
    let mut statement = conn.prepare(text).map_err(map_error)?;
    {
        let stream = statement.stream_arrow([]).map_err(map_error)?;
        drop(stream);
    }
    let columns: Vec<_> = (0..statement.column_count())
        .map(|index| {
            let name = statement
                .column_name(index)
                .map(String::as_str)
                .unwrap_or("?")
                .to_owned();
            column_info(
                &name,
                &statement.column_logical_type(index),
                &statement.column_type(index),
            )
        })
        .collect();
    let mut table = Table::new(columns, limit);
    'chunks: while let Some(chunk) = statement.step().map_err(map_error)? {
        let arrays = chunk.columns().to_vec();
        let formatters = decode::formatters(&arrays);
        for row in 0..chunk.len() {
            if table.is_full() {
                table.mark_truncated();
                break 'chunks;
            }
            table.push(decode::row(&arrays, &formatters, row));
        }
    }
    Ok(Collected::Rows(table))
}

struct Interrupt {
    handle: Arc<InterruptHandle>,
    armed: bool,
}

impl Drop for Interrupt {
    fn drop(&mut self) {
        if self.armed {
            self.handle.interrupt();
        }
    }
}

async fn blocking<T, F>(conn: &Shared, work: F) -> Result<T, DbError>
where
    T: Send + 'static,
    F: FnOnce(&Connection) -> Result<T, DbError> + Send + 'static,
{
    let handle = lock(conn).interrupt_handle();
    let mut guard = Interrupt {
        handle,
        armed: true,
    };
    let conn = conn.clone();
    let result = tokio::task::spawn_blocking(move || work(&lock(&conn)))
        .await
        .map_err(|error| DbError::Other(format!("DuckDB worker failed: {error}")));
    guard.armed = false;
    result?
}

fn split_schema(schema: &str) -> (Option<&str>, &str) {
    match schema.split_once('.') {
        Some((database, schema)) if !database.is_empty() => (Some(database), schema),
        _ => (None, schema),
    }
}

impl Driver {
    pub(crate) async fn connect(params: &ConnectParams) -> Result<Self, DbError> {
        let file: Option<PathBuf> = params
            .file
            .clone()
            .filter(|path| !path.as_os_str().is_empty() && path.as_os_str() != ":memory:");
        let read_only = params.read_only;
        let options = params.options.clone();
        let opened = tokio::task::spawn_blocking(move || {
            let mut config = Config::default();
            if read_only && file.is_some() {
                config = config.access_mode(AccessMode::ReadOnly)?;
            }
            for (key, value) in &options {
                config = config.with(key, value)?;
            }
            match &file {
                Some(path) => Connection::open_with_flags(path, config),
                None => Connection::open_in_memory_with_flags(config),
            }
        })
        .await
        .map_err(|error| DbError::Other(format!("DuckDB worker failed: {error}")))?;
        let conn = opened.map_err(|error| {
            let message = error.to_string();
            if message.to_ascii_lowercase().contains("lock") {
                DbError::Other(format!("The DuckDB file is locked by another process. Close it there or open it read-only. ({message})"))
            } else {
                DbError::InvalidConfig(message)
            }
        })?;
        Ok(Self {
            primary: Arc::new(Mutex::new(conn)),
            closed: AtomicBool::new(false),
        })
    }

    fn check(&self) -> Result<(), DbError> {
        if self.closed.load(Ordering::SeqCst) {
            Err(DbError::Closed)
        } else {
            Ok(())
        }
    }

    fn fresh(&self) -> Result<Shared, DbError> {
        self.check()?;
        let conn = lock(&self.primary).try_clone().map_err(map_error)?;
        Ok(Arc::new(Mutex::new(conn)))
    }

    async fn rows(&self, sql: String) -> Result<Vec<Vec<Option<String>>>, DbError> {
        let conn = self.fresh()?;
        blocking(&conn, move |conn| rows_of(conn, &sql)).await
    }

    pub(crate) fn default_schema(&self) -> &str {
        "main"
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    pub(crate) async fn ping(&self) -> Result<(), DbError> {
        self.rows(String::from("SELECT 1")).await.map(drop)
    }

    pub(crate) async fn server_version(&self) -> Result<ServerVersion, DbError> {
        let rows = self.rows(String::from("SELECT version()")).await?;
        let raw = rows
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next().flatten())
            .unwrap_or_default();
        let mut parsed = version::parse(KIND, &raw);
        parsed.raw = format!("DuckDB {raw}").into();
        Ok(parsed)
    }

    pub(crate) async fn databases(&self) -> Result<Vec<String>, DbError> {
        Ok(self
            .rows(String::from("SELECT database_name FROM duckdb_databases() WHERE NOT internal ORDER BY database_name = current_database() DESC, database_name"))
            .await?
            .into_iter()
            .filter_map(|row| row.into_iter().next().flatten())
            .collect())
    }

    pub(crate) async fn catalog(
        &self,
        _requested: Option<&str>,
    ) -> Result<Vec<RawDatabase>, DbError> {
        let databases = self.databases().await?;
        let schemas = self.rows(String::from("SELECT database_name, schema_name FROM duckdb_schemas() WHERE NOT internal ORDER BY database_name, schema_name <> 'main', schema_name")).await?;
        let tables = self.rows(String::from("SELECT database_name, schema_name, table_name, estimated_size::VARCHAR FROM duckdb_tables() WHERE NOT internal ORDER BY ALL")).await?;
        let views = self.rows(String::from("SELECT database_name, schema_name, view_name FROM duckdb_views() WHERE NOT internal ORDER BY ALL")).await?;
        let columns = self.rows(String::from("SELECT database_name, schema_name, table_name, column_name, data_type FROM duckdb_columns() WHERE NOT internal ORDER BY database_name, schema_name, table_name, column_index")).await?;
        let keys = self.rows(String::from("SELECT database_name, schema_name, table_name, unnest(constraint_column_names) FROM duckdb_constraints() WHERE constraint_type = 'PRIMARY KEY'")).await.unwrap_or_default();
        let macros = self.rows(String::from("SELECT database_name, schema_name, function_name, array_to_string(parameters, ', ') FROM duckdb_functions() WHERE NOT internal AND function_type IN ('macro', 'table_macro') ORDER BY ALL")).await.unwrap_or_default();
        let sequences = self.rows(String::from("SELECT database_name, schema_name, sequence_name FROM duckdb_sequences() ORDER BY ALL")).await.unwrap_or_default();
        let text = |row: &[Option<String>], index: usize| {
            row.get(index).cloned().flatten().unwrap_or_default()
        };
        let mut tree: Vec<(String, Vec<RawSchema>)> = databases
            .into_iter()
            .map(|name| (name, Vec::new()))
            .collect();
        let mut slots: HashMap<(String, String), (usize, usize)> = HashMap::new();
        let mut slot = |tree: &mut Vec<(String, Vec<RawSchema>)>,
                        database: &str,
                        schema: &str|
         -> (usize, usize) {
            *slots
                .entry((database.to_owned(), schema.to_owned()))
                .or_insert_with(|| {
                    let db = match tree.iter().position(|(name, _)| name == database) {
                        Some(index) => index,
                        None => {
                            tree.push((database.to_owned(), Vec::new()));
                            tree.len() - 1
                        }
                    };
                    tree[db].1.push(RawSchema::named(schema));
                    (db, tree[db].1.len() - 1)
                })
        };
        for row in &schemas {
            slot(&mut tree, &text(row, 0), &text(row, 1));
        }
        let mut relations: HashMap<(String, String, String), (usize, usize, usize)> =
            HashMap::new();
        for (rows, kind) in [(&tables, RelationKind::Table), (&views, RelationKind::View)] {
            for row in rows.iter() {
                let (db, schema) = slot(&mut tree, &text(row, 0), &text(row, 1));
                let list = &mut tree[db].1[schema].relations;
                relations.insert(
                    (text(row, 0), text(row, 1), text(row, 2)),
                    (db, schema, list.len()),
                );
                list.push(RawRelation {
                    name: text(row, 2),
                    kind,
                    rows: (kind == RelationKind::Table)
                        .then(|| text(row, 3).parse().ok())
                        .flatten(),
                    columns: Vec::new(),
                });
            }
        }
        let primary: std::collections::HashSet<(String, String, String, String)> = keys
            .iter()
            .map(|row| (text(row, 0), text(row, 1), text(row, 2), text(row, 3)))
            .collect();
        for row in &columns {
            let key = (text(row, 0), text(row, 1), text(row, 2));
            if let Some((db, schema, index)) = relations.get(&key) {
                let is_primary =
                    primary.contains(&(key.0.clone(), key.1.clone(), key.2.clone(), text(row, 3)));
                tree[*db].1[*schema].relations[*index]
                    .columns
                    .push(RawColumn {
                        name: text(row, 3),
                        data_type: text(row, 4),
                        primary: is_primary,
                    });
            }
        }
        for row in &macros {
            let (db, schema) = slot(&mut tree, &text(row, 0), &text(row, 1));
            tree[db].1[schema].routines.push(RawRoutine {
                name: text(row, 2),
                signature: text(row, 3),
            });
        }
        for row in &sequences {
            let (db, schema) = slot(&mut tree, &text(row, 0), &text(row, 1));
            tree[db].1[schema].sequences.push(RawSequence {
                name: text(row, 2),
                data_type: String::from("BIGINT"),
            });
        }
        Ok(tree
            .into_iter()
            .map(|(name, schemas)| RawDatabase {
                name,
                content: Some(DatabaseContent::Schemas(schemas)),
            })
            .collect())
    }

    pub(crate) async fn structure(
        &self,
        schema: &str,
        table: &str,
    ) -> Result<TableStructure, DbError> {
        let (database, schema) = split_schema(schema);
        let schema = if schema.is_empty() { "main" } else { schema };
        let database_filter = database.map_or_else(
            || String::from("database_name = current_database()"),
            |name| format!("database_name = {}", literal(name)),
        );
        let scope = format!(
            "{database_filter} AND schema_name = {} AND table_name = {}",
            literal(schema),
            literal(table)
        );
        let text = |row: &[Option<String>], index: usize| {
            row.get(index).cloned().flatten().unwrap_or_default()
        };
        let found = self
            .rows(format!(
                "SELECT sql, comment, estimated_size::VARCHAR FROM duckdb_tables() WHERE {scope}"
            ))
            .await?;
        let (kind, ddl, comment, rows) = match found.first() {
            Some(row) => (
                TableKind::Table,
                text(row, 0),
                row.get(1).cloned().flatten(),
                text(row, 2).parse::<u64>().unwrap_or(0),
            ),
            None => {
                let views = self
                    .rows(format!("SELECT sql, comment FROM duckdb_views() WHERE {database_filter} AND schema_name = {} AND view_name = {}", literal(schema), literal(table)))
                    .await?;
                let row = views
                    .first()
                    .ok_or_else(|| DbError::NotFound(format!("Table `{schema}.{table}`")))?;
                (
                    TableKind::View,
                    text(row, 0),
                    row.get(1).cloned().flatten(),
                    0,
                )
            }
        };
        let column_rows = self
            .rows(format!("SELECT column_name, column_index::VARCHAR, data_type, is_nullable::VARCHAR, column_default, comment FROM duckdb_columns() WHERE {scope} ORDER BY column_index"))
            .await?;
        let mut columns: Vec<ColumnDefinition> = column_rows
            .iter()
            .map(|row| ColumnDefinition {
                position: text(row, 1).parse().unwrap_or(0),
                name: text(row, 0).into(),
                data_type: text(row, 2).into(),
                nullable: text(row, 3) == "true",
                default: row.get(4).cloned().flatten().map(Into::into),
                primary_key: false,
                unique: false,
                foreign_key: None,
                comment: row
                    .get(5)
                    .cloned()
                    .flatten()
                    .filter(|comment| !comment.is_empty())
                    .map(Into::into),
            })
            .collect();
        let constraint_rows = self
            .rows(format!("SELECT constraint_type, constraint_text, array_to_string(constraint_column_names, '\u{1f}'), constraint_name, referenced_table, array_to_string(referenced_column_names, '\u{1f}') FROM duckdb_constraints() WHERE {scope} ORDER BY constraint_index"))
            .await
            .or_else(|_| {
                Ok::<_, DbError>(Vec::new())
            })?;
        let split = |raw: String| -> Vec<Arc<str>> {
            raw.split('\u{1f}')
                .filter(|part| !part.is_empty())
                .map(Arc::from)
                .collect()
        };
        let mut indexes = Vec::new();
        let mut foreign_keys = Vec::new();
        let mut constraints = Vec::new();
        for row in &constraint_rows {
            let columns_of = split(text(row, 2));
            let name = row.get(3).cloned().flatten().unwrap_or_else(|| {
                format!(
                    "{table}_{}",
                    text(row, 0).to_ascii_lowercase().replace(' ', "_")
                )
            });
            match text(row, 0).as_str() {
                "PRIMARY KEY" | "UNIQUE" => indexes.push(IndexDefinition {
                    primary: text(row, 0) == "PRIMARY KEY",
                    unique: true,
                    columns: columns_of,
                    method: "ART".into(),
                    size: not_applicable(),
                    scans: 0,
                    name: name.into(),
                }),
                "FOREIGN KEY" => foreign_keys.push(ForeignKeyDefinition {
                    name: name.into(),
                    columns: columns_of,
                    references_table: text(row, 4).into(),
                    references_columns: split(text(row, 5)),
                    on_delete: ReferentialAction::NoAction,
                    on_update: ReferentialAction::NoAction,
                }),
                "CHECK" => constraints.push(ConstraintDefinition {
                    name: name.into(),
                    kind: ConstraintKind::Check,
                    definition: text(row, 1).into(),
                }),
                _ => {}
            }
        }
        let index_rows = self
            .rows(format!("SELECT index_name, is_unique::VARCHAR, is_primary::VARCHAR, expressions, sql FROM duckdb_indexes() WHERE {scope}"))
            .await
            .unwrap_or_default();
        let mut index_sql = Vec::new();
        for row in &index_rows {
            let expressions = text(row, 3);
            indexes.push(IndexDefinition {
                name: text(row, 0).into(),
                columns: names(
                    expressions
                        .trim_matches(['[', ']'])
                        .split(',')
                        .map(|part| part.trim().trim_matches(['\'', '"']).to_owned())
                        .filter(|part| !part.is_empty()),
                ),
                unique: text(row, 1) == "true",
                primary: text(row, 2) == "true",
                method: "ART".into(),
                size: not_applicable(),
                scans: 0,
            });
            if let Some(sql) = row.get(4).cloned().flatten() {
                index_sql.push(sql);
            }
        }
        link_keys(&mut columns, &indexes, &foreign_keys, schema);
        let mut ddl = ddl;
        for sql in index_sql {
            ddl.push('\n');
            ddl.push_str(&sql);
            if !sql.trim_end().ends_with(';') {
                ddl.push(';');
            }
        }
        Ok(TableStructure {
            connection: ConnectionId(0),
            schema: schema.into(),
            name: table.into(),
            kind,
            owner: not_applicable(),
            comment: comment
                .filter(|comment| !comment.is_empty())
                .map(Into::into),
            columns,
            indexes,
            foreign_keys,
            constraints,
            triggers: Vec::new(),
            stats: empty_stats(rows, NOT_APPLICABLE),
            ddl: ddl.into(),
        })
    }

    pub(crate) async fn completion_columns(
        &self,
        schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<String>, DbError> {
        let schema_filter = match schema.map(split_schema) {
            Some((Some(database), schema)) => format!(
                "database_name = {} AND schema_name = {}",
                literal(database),
                literal(schema)
            ),
            Some((None, schema)) => format!(
                "database_name = current_database() AND schema_name = {}",
                literal(schema)
            ),
            None => String::from(
                "database_name = current_database() AND schema_name = current_schema()",
            ),
        };
        Ok(self
            .rows(format!("SELECT column_name FROM duckdb_columns() WHERE {schema_filter} AND table_name = {} ORDER BY column_index", literal(table)))
            .await?
            .into_iter()
            .filter_map(|row| row.into_iter().next().flatten())
            .collect())
    }

    pub(crate) async fn explain(&self, script: &str) -> Result<Plan, DbError> {
        let statement = sql::split_statements_for(KIND, script)
            .into_iter()
            .next()
            .ok_or(DbError::EmptyQuery)?;
        let body = statement.executable().to_owned();
        if let Some(error) = read_only_check(&body) {
            return Err(error);
        }
        let rows = self.rows(format!("EXPLAIN {body}")).await?;
        let text = rows
            .into_iter()
            .filter_map(|row| row.into_iter().last().flatten())
            .collect::<Vec<_>>()
            .join("\n");
        Ok(plan_from_text(statement.text, text))
    }

    pub(crate) async fn session(&self) -> Result<Conn, DbError> {
        Ok(Conn {
            conn: self.fresh()?,
        })
    }

    pub(crate) async fn execute(
        &self,
        session: Option<&mut Conn>,
        script: &str,
        options: &ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<ScriptRun, DbError> {
        let conn = match session {
            Some(conn) => conn.conn.clone(),
            None => self.fresh()?,
        };
        self.check()?;
        if let Some(database) = options
            .database
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let statement = format!("USE {}", quote(database));
            blocking(&conn, move |conn| {
                conn.execute_batch(&statement).map_err(map_error)
            })
            .await?;
        }
        let statements = sql::split_statements_for(KIND, script);
        let read_only = options.read_only;
        let limit = options.row_limit;
        let mut runner = Runner::new(
            &statements,
            options,
            cancel,
            Some(&read_only_check as &crate::native::common::ReadOnlyCheck),
        )?;
        while let Some(statement) = runner.next() {
            let started = std::time::Instant::now();
            let finished: Option<Result<Step, DbError>> = cancellable(cancel, async {
                let text = statement.executable().to_owned();
                let shown = statement.text.to_owned();
                let collected = blocking(&conn, move |conn| {
                    if read_only {
                        conn.execute_batch("BEGIN TRANSACTION READ ONLY")
                            .or_else(|_| conn.execute_batch("BEGIN TRANSACTION"))
                            .map_err(map_error)?;
                        let result = run_one(conn, &text, limit);
                        let _ = conn.execute_batch("ROLLBACK");
                        result
                    } else {
                        run_one(conn, &text, limit)
                    }
                })
                .await?;
                Ok(Step::one(match collected {
                    Collected::Affected(count) => Output::Affected(count),
                    Collected::Rows(table) => table.into_output(&shown, Duration::ZERO),
                }))
            })
            .await;
            runner.record(&statement, started.elapsed(), finished);
        }
        Ok(runner.finish())
    }
}
