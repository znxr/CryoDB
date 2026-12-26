use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use domain::{
    ColumnDefinition, ColumnType, ConnectionId, ConstraintDefinition, ConstraintKind, DriverKind,
    ForeignKeyDefinition, IndexDefinition, TableKind, TableStructure, TriggerDefinition, Value,
};
use oracle::{Connection, Connector, sql_type::OracleType};

use crate::{
    cancel::CancelToken,
    catalog::model::{
        DatabaseContent, RawColumn, RawDatabase, RawRelation, RawRoutine, RawSchema, RawSequence,
        RelationKind,
    },
    error::{DbError, classify_connect_message},
    execute::ScriptRun,
    explain::Plan,
    native::common::{
        ReadOnlyCheck, Runner, Step, Table, cancellable, column, not_applicable, plan_from_text,
        sql_read_only_check, text,
    },
    outcome::{ExecuteOptions, Output},
    params::{ConnectParams, SslMode},
    sql,
    structure::common::{
        NOT_APPLICABLE, empty_stats, link_keys, referential_action, trigger_timing,
        unique_constraint,
    },
    version::{self, ServerVersion},
};

const KIND: DriverKind = DriverKind::Oracle;
static PLAN_IDS: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Driver {
    conn: Arc<Connection>,
    schema: String,
    closed: AtomicBool,
}

pub(crate) struct Conn {
    conn: Arc<Connection>,
}

pub(crate) fn column_type(name: &str) -> ColumnType {
    let upper = name.trim().to_ascii_uppercase();
    let base = upper.split('(').next().unwrap_or(&upper).trim();
    match base {
        "NUMBER" => {
            let inner = upper
                .split_once('(')
                .and_then(|(_, rest)| rest.strip_suffix(')'))
                .unwrap_or_default();
            let mut parts = inner.split(',').map(|part| part.trim().parse::<i64>().ok());
            match (parts.next().flatten(), parts.next().flatten()) {
                (Some(precision), None | Some(0)) if precision <= 9 => ColumnType::Integer,
                (Some(precision), None | Some(0)) if precision <= 18 => ColumnType::BigInt,
                _ => ColumnType::Decimal,
            }
        }
        "INTEGER" | "SMALLINT" => ColumnType::Integer,
        "FLOAT" | "BINARY_FLOAT" | "BINARY_DOUBLE" | "BINARY FLOAT" | "BINARY DOUBLE" => {
            ColumnType::Decimal
        }
        "BOOLEAN" => ColumnType::Boolean,
        "JSON" => ColumnType::Json,
        "DATE" => ColumnType::Timestamp,
        other if other.starts_with("TIMESTAMP") || other.starts_with("INTERVAL") => {
            ColumnType::Timestamp
        }
        _ => ColumnType::Text,
    }
}

fn map_error(error: &oracle::Error, statement: &str, base: usize) -> DbError {
    let Some(db) = error.db_error() else {
        let message = error.to_string();
        if message.contains("DPI-1047") {
            return DbError::InvalidConfig(String::from(
                "Oracle Instant Client libraries were not found. Install Oracle Instant Client and make it visible through LD_LIBRARY_PATH (Linux), DYLD_LIBRARY_PATH (macOS) or PATH (Windows).",
            ));
        }
        return DbError::Other(message);
    };
    let message = db.message().to_owned();
    let position = (!statement.is_empty() && db.offset() > 0)
        .then(|| base + (db.offset() as usize).min(statement.len()));
    match db.code() {
        900 | 905 | 906 | 907 | 909 | 911 | 917 | 920 | 923 | 933 | 936 | 6550 => {
            DbError::Syntax { message, position }
        }
        1017 | 1005 => DbError::AuthFailed {
            driver: KIND.name(),
        },
        1031 | 1045 => DbError::PermissionDenied {
            driver: KIND.name(),
        },
        1013 => DbError::Cancelled,
        1456 | 16000 => DbError::ReadOnlyRejected(message),
        3113 | 3114 | 3135 => DbError::Closed,
        code => DbError::Server {
            code: Some(format!("ORA-{code:05}")),
            message,
            detail: None,
            hint: None,
            position,
        },
    }
}

fn cell(value: &oracle::SqlValue<'_>) -> Value {
    if value.is_null().unwrap_or(true) {
        return Value::Null;
    }
    match value.oracle_type() {
        Ok(OracleType::Int64) => value.get::<i64>().map_or(Value::Null, Value::Int),
        Ok(OracleType::BinaryDouble | OracleType::BinaryFloat) => {
            value.get::<f64>().map_or(Value::Null, Value::Float)
        }
        Ok(OracleType::Boolean) => value.get::<bool>().map_or(Value::Null, Value::Bool),
        Ok(OracleType::Number(precision, scale))
            if *scale == 0 && *precision > 0 && *precision <= 18 =>
        {
            value
                .get::<i64>()
                .map_or_else(|_| text(value.to_string()), Value::Int)
        }
        _ => value
            .get::<String>()
            .map_or_else(|_| text(value.to_string()), text),
    }
}

fn run_sync(
    conn: &Connection,
    sql: &str,
    base: usize,
    limit: Option<usize>,
) -> Result<Output, DbError> {
    let mut statement = conn
        .statement(sql)
        .build()
        .map_err(|error| map_error(&error, sql, base))?;
    if !statement.is_query() {
        statement
            .execute(&[])
            .map_err(|error| map_error(&error, sql, base))?;
        return Ok(Output::Affected(statement.row_count().unwrap_or(0)));
    }
    let rows = statement
        .query(&[])
        .map_err(|error| map_error(&error, sql, base))?;
    let columns = rows
        .column_info()
        .iter()
        .map(|info| {
            let source = info.oracle_type().to_string();
            let ty = column_type(&source);
            column(info.name(), source, ty)
        })
        .collect();
    let mut table = Table::new(columns, limit);
    for row in rows {
        let row = row.map_err(|error| map_error(&error, sql, base))?;
        if !table.push(row.sql_values().iter().map(cell).collect()) {
            break;
        }
    }
    Ok(table.into_output(sql, Duration::ZERO))
}

fn strings(
    conn: &Connection,
    sql: &str,
    params: &[&dyn oracle::sql_type::ToSql],
) -> Result<Vec<Vec<Option<String>>>, DbError> {
    let rows = conn
        .query(sql, params)
        .map_err(|error| map_error(&error, "", 0))?;
    let mut out = Vec::new();
    for row in rows {
        let row = row.map_err(|error| map_error(&error, "", 0))?;
        out.push(
            row.sql_values()
                .iter()
                .map(|value| {
                    if value.is_null().unwrap_or(true) {
                        None
                    } else {
                        value
                            .get::<String>()
                            .ok()
                            .or_else(|| Some(value.to_string()))
                    }
                })
                .collect(),
        );
    }
    Ok(out)
}

fn field(row: &[Option<String>], index: usize) -> String {
    row.get(index).cloned().flatten().unwrap_or_default()
}

async fn blocking<T, F>(conn: &Arc<Connection>, work: F) -> Result<T, DbError>
where
    T: Send + 'static,
    F: FnOnce(&Connection) -> Result<T, DbError> + Send + 'static,
{
    struct Break(Arc<Connection>, bool);
    impl Drop for Break {
        fn drop(&mut self) {
            if self.1 {
                let _ = self.0.break_execution();
            }
        }
    }
    let mut guard = Break(conn.clone(), true);
    let shared = conn.clone();
    let result = tokio::task::spawn_blocking(move || work(&shared))
        .await
        .map_err(|error| DbError::Other(format!("Oracle worker failed: {error}")));
    guard.1 = false;
    result?
}

fn wallet_value(path: &std::path::Path) -> Result<String, DbError> {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let text = dir.to_string_lossy();
    if text.contains(['"', '\0', '\n', '\r']) {
        return Err(DbError::InvalidConfig(String::from(
            "the Oracle wallet folder name contains characters Oracle cannot read",
        )));
    }
    Ok(format!("\"{text}\""))
}

fn connect_target(params: &ConnectParams, service: &str) -> Result<String, DbError> {
    let host = params.host_name();
    let tls = matches!(
        params.ssl_mode,
        SslMode::Require | SslMode::VerifyCa | SslMode::VerifyFull
    );
    if host.contains('/') || host.contains('(') {
        if tls && !host.to_ascii_lowercase().contains("tcps") {
            return Err(DbError::InvalidConfig(String::from(
                "TCPS is turned on, but the Oracle connect descriptor does not use TCPS",
            )));
        }
        return Ok(host.to_owned());
    }
    if !tls {
        return Ok(format!(
            "//{host}:{}/{service}",
            params.port.unwrap_or(1521)
        ));
    }
    let mut query = Vec::new();
    if params.ssl_mode == SslMode::VerifyFull {
        query.push(String::from("ssl_server_dn_match=true"));
    }
    if let Some(ca) = params
        .ssl_ca
        .as_deref()
        .filter(|ca| !ca.as_os_str().is_empty())
    {
        query.push(format!("wallet_location={}", wallet_value(ca)?));
    }
    let mut target = format!("tcps://{host}:{}/{service}", params.port.unwrap_or(2484));
    if !query.is_empty() {
        target.push('?');
        target.push_str(&query.join("&"));
    }
    Ok(target)
}

impl Driver {
    pub(crate) async fn connect(params: &ConnectParams) -> Result<Self, DbError> {
        let user = params.user_name().unwrap_or_default().to_owned();
        let password = params.secret().unwrap_or_default().to_owned();
        let service = params
            .database_name()
            .unwrap_or(KIND.info().default_database)
            .to_owned();
        let target = connect_target(params, &service)?;
        let connection = tokio::task::spawn_blocking(move || {
            let mut connector = Connector::new(user, password, target);
            connector.driver_name("Cryo");
            connector.connect()
        })
        .await
        .map_err(|error| DbError::Other(format!("Oracle worker failed: {error}")))?;
        let mut connection = connection.map_err(|error| match map_error(&error, "", 0) {
            DbError::Other(message) => classify_connect_message(KIND, &message),
            other => other,
        })?;
        connection.set_autocommit(true);
        let schema = connection.current_schema().unwrap_or_default();
        Ok(Self {
            conn: Arc::new(connection),
            schema,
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

    async fn rows(
        &self,
        sql: String,
        binds: Vec<String>,
    ) -> Result<Vec<Vec<Option<String>>>, DbError> {
        self.check()?;
        blocking(&self.conn, move |conn| {
            let params: Vec<&dyn oracle::sql_type::ToSql> = binds
                .iter()
                .map(|bind| bind as &dyn oracle::sql_type::ToSql)
                .collect();
            strings(conn, &sql, &params)
        })
        .await
    }

    pub(crate) fn default_schema(&self) -> &str {
        &self.schema
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) async fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let conn = self.conn.clone();
            let _ = tokio::task::spawn_blocking(move || conn.close()).await;
        }
    }

    pub(crate) async fn ping(&self) -> Result<(), DbError> {
        self.check()?;
        blocking(&self.conn, |conn| {
            conn.ping().map_err(|error| map_error(&error, "", 0))
        })
        .await
    }

    pub(crate) async fn server_version(&self) -> Result<ServerVersion, DbError> {
        self.check()?;
        let (number, banner) = blocking(&self.conn, |conn| {
            conn.server_version()
                .map(|(version, banner)| (version.to_string(), banner))
                .map_err(|error| map_error(&error, "", 0))
        })
        .await?;
        let mut parsed = version::parse(KIND, &number);
        parsed.raw = banner.lines().next().unwrap_or_default().into();
        Ok(parsed)
    }

    pub(crate) async fn databases(&self) -> Result<Vec<String>, DbError> {
        let rows = match self
            .rows(String::from("SELECT username FROM all_users ORDER BY CASE WHEN oracle_maintained = 'Y' THEN 1 ELSE 0 END, username"), Vec::new())
            .await
        {
            Ok(rows) => rows,
            Err(_) => self.rows(String::from("SELECT username FROM all_users ORDER BY username"), Vec::new()).await?,
        };
        Ok(rows.iter().map(|row| field(row, 0)).collect())
    }

    pub(crate) async fn catalog(
        &self,
        requested: Option<&str>,
    ) -> Result<Vec<RawDatabase>, DbError> {
        let target = requested
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.schema)
            .to_owned();
        let mut names = self.databases().await.unwrap_or_default();
        if !names.contains(&target) {
            names.insert(0, target.clone());
        }
        let owner = vec![target.clone()];
        let mut schema = RawSchema::named(target.clone());
        let tables = self.rows(String::from("SELECT table_name, num_rows FROM all_tables WHERE owner = :1 AND nested = 'NO' ORDER BY table_name"), owner.clone()).await?;
        let views = self
            .rows(
                String::from("SELECT view_name FROM all_views WHERE owner = :1 ORDER BY view_name"),
                owner.clone(),
            )
            .await
            .unwrap_or_default();
        let mviews = self
            .rows(
                String::from(
                    "SELECT mview_name FROM all_mviews WHERE owner = :1 ORDER BY mview_name",
                ),
                owner.clone(),
            )
            .await
            .unwrap_or_default();
        let materialized: Vec<String> = mviews.iter().map(|row| field(row, 0)).collect();
        for row in &tables {
            let name = field(row, 0);
            if materialized.contains(&name) {
                continue;
            }
            schema.relations.push(RawRelation {
                rows: row
                    .get(1)
                    .cloned()
                    .flatten()
                    .and_then(|rows| rows.parse().ok()),
                name,
                kind: RelationKind::Table,
                columns: Vec::new(),
            });
        }
        for row in &views {
            schema.relations.push(RawRelation {
                name: field(row, 0),
                kind: RelationKind::View,
                rows: None,
                columns: Vec::new(),
            });
        }
        for name in materialized {
            schema.relations.push(RawRelation {
                name,
                kind: RelationKind::MaterializedView,
                rows: None,
                columns: Vec::new(),
            });
        }
        let columns = self
            .rows(String::from(
                "SELECT c.table_name, c.column_name, c.data_type || CASE WHEN c.data_type IN ('VARCHAR2', 'NVARCHAR2', 'CHAR', 'NCHAR', 'RAW') THEN '(' || c.char_length || ')' \
                 WHEN c.data_type = 'NUMBER' AND c.data_precision IS NOT NULL THEN '(' || c.data_precision || ',' || c.data_scale || ')' ELSE '' END, \
                 CASE WHEN EXISTS (SELECT 1 FROM all_constraints k JOIN all_cons_columns kc ON kc.owner = k.owner AND kc.constraint_name = k.constraint_name \
                 WHERE k.owner = c.owner AND k.table_name = c.table_name AND k.constraint_type = 'P' AND kc.column_name = c.column_name) THEN 1 ELSE 0 END \
                 FROM all_tab_columns c WHERE c.owner = :1 ORDER BY c.table_name, c.column_id",
            ), owner.clone())
            .await
            .unwrap_or_default();
        for row in &columns {
            let table = field(row, 0);
            if let Some(relation) = schema
                .relations
                .iter_mut()
                .find(|relation| relation.name == table)
            {
                relation.columns.push(RawColumn {
                    name: field(row, 1),
                    data_type: field(row, 2),
                    primary: field(row, 3) == "1",
                });
            }
        }
        let routines = self
            .rows(String::from("SELECT object_name, object_type FROM all_objects WHERE owner = :1 AND object_type IN ('FUNCTION', 'PROCEDURE', 'PACKAGE') ORDER BY object_name"), owner.clone())
            .await
            .unwrap_or_default();
        for row in &routines {
            schema.routines.push(RawRoutine {
                name: field(row, 0),
                signature: field(row, 1).to_ascii_lowercase(),
            });
        }
        let sequences = self.rows(String::from("SELECT sequence_name FROM all_sequences WHERE sequence_owner = :1 ORDER BY sequence_name"), owner).await.unwrap_or_default();
        for row in &sequences {
            schema.sequences.push(RawSequence {
                name: field(row, 0),
                data_type: String::from("NUMBER"),
            });
        }
        let mut schema = Some(schema);
        Ok(names
            .into_iter()
            .map(|name| {
                let content = (name == target)
                    .then(|| schema.take().map(DatabaseContent::Flat))
                    .flatten();
                RawDatabase { name, content }
            })
            .collect())
    }

    pub(crate) async fn structure(
        &self,
        schema: &str,
        table: &str,
    ) -> Result<TableStructure, DbError> {
        let owner = if schema.trim().is_empty() {
            self.schema.clone()
        } else {
            schema.trim().to_owned()
        };
        let key = vec![owner.clone(), table.to_owned()];
        let kind_rows = self.rows(String::from("SELECT object_type FROM all_objects WHERE owner = :1 AND object_name = :2 AND object_type IN ('TABLE', 'VIEW', 'MATERIALIZED VIEW') ORDER BY object_type DESC"), key.clone()).await?;
        let kind = match kind_rows.first().map(|row| field(row, 0)) {
            None => return Err(DbError::NotFound(format!("Table `{owner}.{table}`"))),
            Some(kind) if kind == "VIEW" => TableKind::View,
            Some(kind) if kind == "MATERIALIZED VIEW" => TableKind::MaterializedView,
            Some(_) => TableKind::Table,
        };
        let column_rows = self
            .rows(String::from(
                "SELECT c.column_id, c.column_name, c.data_type || CASE WHEN c.data_type IN ('VARCHAR2', 'NVARCHAR2', 'CHAR', 'NCHAR', 'RAW') THEN '(' || c.char_length || ')' \
                 WHEN c.data_type = 'NUMBER' AND c.data_precision IS NOT NULL THEN '(' || c.data_precision || ',' || c.data_scale || ')' ELSE '' END, \
                 c.nullable, c.data_default, m.comments FROM all_tab_columns c \
                 LEFT JOIN all_col_comments m ON m.owner = c.owner AND m.table_name = c.table_name AND m.column_name = c.column_name \
                 WHERE c.owner = :1 AND c.table_name = :2 ORDER BY c.column_id",
            ), key.clone())
            .await?;
        let mut columns: Vec<ColumnDefinition> = column_rows
            .iter()
            .map(|row| ColumnDefinition {
                position: field(row, 0).parse().unwrap_or(0),
                name: field(row, 1).into(),
                data_type: field(row, 2).into(),
                nullable: field(row, 3) == "Y",
                default: row
                    .get(4)
                    .cloned()
                    .flatten()
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
                    .map(Into::into),
                primary_key: false,
                unique: false,
                foreign_key: None,
                comment: row.get(5).cloned().flatten().map(Into::into),
            })
            .collect();
        let constraint_rows = self
            .rows(String::from(
                "SELECT k.constraint_name, k.constraint_type, kc.column_name, k.search_condition_vc, r.table_name, rc.column_name, k.delete_rule, r.owner \
                 FROM all_constraints k LEFT JOIN all_cons_columns kc ON kc.owner = k.owner AND kc.constraint_name = k.constraint_name \
                 LEFT JOIN all_constraints r ON r.owner = k.r_owner AND r.constraint_name = k.r_constraint_name \
                 LEFT JOIN all_cons_columns rc ON rc.owner = r.owner AND rc.constraint_name = r.constraint_name AND rc.position = kc.position \
                 WHERE k.owner = :1 AND k.table_name = :2 ORDER BY k.constraint_name, kc.position",
            ), key.clone())
            .await
            .unwrap_or_default();
        let mut grouped: BTreeMap<String, Vec<&Vec<Option<String>>>> = BTreeMap::new();
        for row in &constraint_rows {
            grouped.entry(field(row, 0)).or_default().push(row);
        }
        let mut indexes = Vec::new();
        let mut foreign_keys = Vec::new();
        let mut constraints = Vec::new();
        for (name, rows) in &grouped {
            let first = rows[0];
            let names: Vec<Arc<str>> = rows.iter().map(|row| Arc::from(field(row, 2))).collect();
            match field(first, 1).as_str() {
                "P" => indexes.push(IndexDefinition {
                    name: name.as_str().into(),
                    columns: names,
                    unique: true,
                    primary: true,
                    method: "btree".into(),
                    size: not_applicable(),
                    scans: 0,
                }),
                "U" => constraints.push(unique_constraint(name, &names)),
                "R" => foreign_keys.push(ForeignKeyDefinition {
                    name: name.as_str().into(),
                    columns: names,
                    references_table: format!("{}.{}", field(first, 7), field(first, 4)).into(),
                    references_columns: rows.iter().map(|row| Arc::from(field(row, 5))).collect(),
                    on_delete: referential_action(&field(first, 6)),
                    on_update: referential_action("NO ACTION"),
                }),
                "C" if !field(first, 3).ends_with("IS NOT NULL") => {
                    constraints.push(ConstraintDefinition {
                        name: name.as_str().into(),
                        kind: ConstraintKind::Check,
                        definition: format!("CHECK ({})", field(first, 3)).into(),
                    })
                }
                _ => {}
            }
        }
        let index_rows = self
            .rows(String::from(
                "SELECT i.index_name, i.uniqueness, i.index_type, ic.column_name FROM all_indexes i \
                 JOIN all_ind_columns ic ON ic.index_owner = i.owner AND ic.index_name = i.index_name \
                 WHERE i.table_owner = :1 AND i.table_name = :2 ORDER BY i.index_name, ic.column_position",
            ), key.clone())
            .await
            .unwrap_or_default();
        let mut index_groups: BTreeMap<String, (bool, String, Vec<Arc<str>>)> = BTreeMap::new();
        for row in &index_rows {
            let entry = index_groups.entry(field(row, 0)).or_insert_with(|| {
                (
                    field(row, 1) == "UNIQUE",
                    field(row, 2).to_ascii_lowercase(),
                    Vec::new(),
                )
            });
            entry.2.push(field(row, 3).into());
        }
        for (name, (unique, method, keys)) in index_groups {
            if indexes
                .iter()
                .any(|index: &IndexDefinition| *index.name == *name)
            {
                continue;
            }
            indexes.push(IndexDefinition {
                name: name.into(),
                columns: keys,
                unique,
                primary: false,
                method: method.into(),
                size: not_applicable(),
                scans: 0,
            });
        }
        let trigger_rows = self
            .rows(String::from("SELECT trigger_name, trigger_type, triggering_event, status FROM all_triggers WHERE table_owner = :1 AND table_name = :2 ORDER BY trigger_name"), key.clone())
            .await
            .unwrap_or_default();
        let triggers = trigger_rows
            .iter()
            .map(|row| TriggerDefinition {
                name: field(row, 0).into(),
                timing: trigger_timing(field(row, 1).split_whitespace().next().unwrap_or("BEFORE")),
                events: field(row, 2)
                    .split(" OR ")
                    .map(|event| Arc::from(event.trim()))
                    .collect(),
                function: "PL/SQL".into(),
                enabled: field(row, 3) == "ENABLED",
            })
            .collect();
        link_keys(&mut columns, &indexes, &foreign_keys, &owner);
        let info = self.rows(String::from("SELECT t.num_rows, TO_CHAR(t.last_analyzed, 'YYYY-MM-DD HH24:MI:SS'), c.comments FROM all_tab_comments c LEFT JOIN all_tables t ON t.owner = c.owner AND t.table_name = c.table_name WHERE c.owner = :1 AND c.table_name = :2"), key.clone()).await.unwrap_or_default();
        let info = info.first().cloned().unwrap_or_default();
        let mut stats = empty_stats(field(&info, 0).parse().unwrap_or(0), NOT_APPLICABLE);
        if let Some(analyzed) = info.get(1).cloned().flatten() {
            stats.last_analyze = analyzed.into();
        }
        let object_type = match kind {
            TableKind::View => "VIEW",
            TableKind::MaterializedView => "MATERIALIZED_VIEW",
            TableKind::Table => "TABLE",
        };
        let ddl = self
            .rows(
                format!("SELECT DBMS_METADATA.GET_DDL('{object_type}', :2, :1) FROM dual"),
                key,
            )
            .await
            .ok()
            .and_then(|rows| rows.first().map(|row| field(row, 0).trim().to_owned()))
            .unwrap_or_default();
        Ok(TableStructure {
            connection: ConnectionId(0),
            schema: owner.into(),
            name: table.into(),
            kind,
            owner: not_applicable(),
            comment: info.get(2).cloned().flatten().map(Into::into),
            columns,
            indexes,
            foreign_keys,
            constraints,
            triggers,
            stats,
            ddl: ddl.into(),
        })
    }

    pub(crate) async fn completion_columns(
        &self,
        schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<String>, DbError> {
        let owner = schema
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.schema)
            .to_owned();
        Ok(self
            .rows(String::from("SELECT column_name FROM all_tab_columns WHERE owner = :1 AND table_name = :2 ORDER BY column_id"), vec![owner, table.to_owned()])
            .await?
            .iter()
            .map(|row| field(row, 0))
            .collect())
    }

    pub(crate) async fn explain(&self, script: &str) -> Result<Plan, DbError> {
        let statement = sql::split_statements_for(KIND, script)
            .into_iter()
            .next()
            .ok_or(DbError::EmptyQuery)?;
        let body = statement.executable().to_owned();
        let id = format!("cryo_{}", PLAN_IDS.fetch_add(1, Ordering::SeqCst));
        let explain = format!("EXPLAIN PLAN SET STATEMENT_ID = '{id}' FOR {body}");
        let shown = statement.text.to_owned();
        let lines = blocking(&self.conn, move |conn| {
            conn.execute(&explain, &[]).map_err(|error| map_error(&error, "", 0))?;
            let rows = strings(conn, &format!("SELECT plan_table_output FROM TABLE(DBMS_XPLAN.DISPLAY('PLAN_TABLE', '{id}', 'TYPICAL'))"), &[])?;
            let _ = conn.execute(&format!("DELETE FROM plan_table WHERE statement_id = '{id}'"), &[]);
            Ok(rows.iter().map(|row| field(row, 0)).collect::<Vec<_>>())
        })
        .await?;
        Ok(plan_from_text(&shown, lines.join("\n")))
    }

    pub(crate) async fn session(&self) -> Result<Conn, DbError> {
        self.check()?;
        Ok(Conn {
            conn: self.conn.clone(),
        })
    }

    pub(crate) async fn execute(
        &self,
        session: Option<&mut Conn>,
        script: &str,
        options: &ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<ScriptRun, DbError> {
        self.check()?;
        let conn = session.map_or_else(|| self.conn.clone(), |session| session.conn.clone());
        if let Some(schema) = options
            .database
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let statement = format!(
                "ALTER SESSION SET CURRENT_SCHEMA = \"{}\"",
                schema.replace('"', "")
            );
            blocking(&conn, move |conn| {
                conn.execute(&statement, &[])
                    .map(drop)
                    .map_err(|error| map_error(&error, "", 0))
            })
            .await?;
        }
        let statements = sql::split_statements_for(KIND, script);
        let check = sql_read_only_check(
            &[],
            &[
                "dbms_",
                "utl_",
                "with function",
                "with procedure",
                "autonomous_transaction",
                "execute immediate",
                "\\'",
            ],
        );
        let check: &ReadOnlyCheck = &check;
        let read_only = options.read_only;
        let limit = options.row_limit;
        let mut runner = Runner::new(&statements, options, cancel, Some(check))?;
        while let Some(statement) = runner.next() {
            let started = Instant::now();
            let sql = statement.executable().to_owned();
            let base = statement.span.start;
            let finished: Option<Result<Step, DbError>> = cancellable(cancel, async {
                let output = blocking(&conn, move |conn| {
                    if read_only {
                        conn.execute("SET TRANSACTION READ ONLY", &[])
                            .map_err(|error| map_error(&error, "", 0))?;
                        let result = run_sync(conn, &sql, base, limit);
                        let _ = conn.rollback();
                        result
                    } else {
                        run_sync(conn, &sql, base, limit)
                    }
                })
                .await?;
                Ok(Step::one(output))
            })
            .await;
            runner.record(&statement, started.elapsed(), finished);
        }
        Ok(runner.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oracle(host: &str, mode: SslMode) -> ConnectParams {
        let mut params = ConnectParams::new(DriverKind::Oracle);
        params.host = host.to_owned();
        params.ssl_mode = mode;
        params
    }

    #[test]
    fn tcps_settings_reach_the_connect_string() {
        assert_eq!(
            connect_target(&oracle("db", SslMode::Disable), "FREEPDB1").unwrap(),
            "//db:1521/FREEPDB1"
        );
        assert_eq!(
            connect_target(&oracle("db", SslMode::Require), "FREEPDB1").unwrap(),
            "tcps://db:2484/FREEPDB1"
        );
        let mut verify = oracle("db", SslMode::VerifyFull);
        verify.port = Some(1522);
        verify.ssl_ca = Some(std::path::PathBuf::from("/etc/oracle/wallet/ewallet.pem"));
        assert_eq!(
            connect_target(&verify, "FREEPDB1").unwrap(),
            "tcps://db:1522/FREEPDB1?ssl_server_dn_match=true&wallet_location=\"/etc/oracle/wallet\""
        );
        assert!(
            connect_target(&oracle("//db:1521/FREEPDB1", SslMode::Require), "FREEPDB1").is_err()
        );
        assert!(
            connect_target(&oracle("tcps://db:2484/FREEPDB1", SslMode::VerifyFull), "x").is_ok()
        );
    }

    #[test]
    fn oracle_types_map_to_domain_types() {
        let cases = [
            ("NUMBER(10,0)", ColumnType::BigInt),
            ("NUMBER(5)", ColumnType::Integer),
            ("NUMBER(12,2)", ColumnType::Decimal),
            ("NUMBER", ColumnType::Decimal),
            ("BINARY_DOUBLE", ColumnType::Decimal),
            ("VARCHAR2(20)", ColumnType::Text),
            ("DATE", ColumnType::Timestamp),
            ("TIMESTAMP(6) WITH TIME ZONE", ColumnType::Timestamp),
            ("JSON", ColumnType::Json),
            ("CLOB", ColumnType::Text),
        ];
        for (name, expected) in cases {
            assert_eq!(column_type(name), expected, "{name}");
        }
    }
}
