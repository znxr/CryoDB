mod decode;

use std::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Duration,
};

use domain::{
    ColumnDefinition, ConnectionId, DriverKind, IndexDefinition, TableKind, TableStructure,
};
use futures::StreamExt;
use reqwest::{Certificate, Identity, StatusCode};

use self::decode::{Decoder, server_error};
use crate::{
    cancel::CancelToken,
    catalog::model::{
        DatabaseContent, RawColumn, RawDatabase, RawRelation, RawRoutine, RawSchema, RelationKind,
    },
    connect::options::is_setting_name,
    error::{DbError, classify_connect_message},
    execute::ScriptRun,
    explain::Plan,
    format::pretty_size,
    native::common::{
        Runner, Step, Table, cancellable, first_word, invalid, not_applicable, plan_from_text,
        read_file, sql_read_only_check,
    },
    outcome::{ExecuteOptions, Notice, NoticeLevel, Output},
    params::{ConnectParams, SslMode},
    sql,
    structure::common::{NOT_APPLICABLE, empty_stats, names},
    version::{self, ServerVersion},
};

const KIND: DriverKind = DriverKind::ClickHouse;
const FORMAT: &str = "JSONCompactEachRowWithNamesAndTypes";
const ROW_WORDS: &[&str] = &[
    "exists", "check", "describe", "desc", "show", "explain", "with", "select", "values",
];
const READ_ONLY_ROW_WORDS: &[&str] = &["exists", "check", "use"];
const SYSTEM_DATABASES: &[&str] = &["system", "INFORMATION_SCHEMA", "information_schema"];
const METADATA_LIMIT: usize = 200_000;

static SESSIONS: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Driver {
    http: reqwest::Client,
    base: String,
    user: Option<String>,
    password: Option<String>,
    database: String,
    settings: Vec<(String, String)>,
    closed: AtomicBool,
}

pub(crate) struct Conn {
    session_id: String,
}

struct Request<'a> {
    sql: &'a str,
    database: &'a str,
    session: Option<&'a str>,
    read_only: bool,
    row_limit: Option<usize>,
}

fn returns_rows(text: &str) -> bool {
    sql::returns_rows(text) || ROW_WORDS.contains(&first_word(text).as_str())
}

fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn quote(name: &str) -> String {
    format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`"))
}

fn base_url(params: &ConnectParams) -> String {
    let host = params.host_name();
    if host.starts_with("http://") || host.starts_with("https://") {
        return host.trim_end_matches('/').to_owned();
    }
    let secure = match params.ssl_mode {
        SslMode::Disable => false,
        SslMode::Prefer => params.port == Some(8443),
        _ => true,
    };
    let port = params.port.unwrap_or(if secure { 8443 } else { 8123 });
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    format!("{}://{host}:{port}", if secure { "https" } else { "http" })
}

fn transport_error(error: &reqwest::Error) -> DbError {
    if error.is_timeout() {
        return DbError::Timeout {
            operation: "ClickHouse request",
            seconds: 0,
        };
    }
    let mut detail = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(inner) = source {
        detail.push_str(": ");
        detail.push_str(&inner.to_string());
        source = inner.source();
    }
    if error.is_connect() {
        classify_connect_message(KIND, &detail)
    } else {
        DbError::Other(detail)
    }
}

fn summary_written(response: &reqwest::Response) -> Option<u64> {
    let raw = response
        .headers()
        .get("X-ClickHouse-Summary")?
        .to_str()
        .ok()?;
    let summary: serde_json::Value = serde_json::from_str(raw).ok()?;
    let value = summary.get("written_rows")?;
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn as_u64(value: Option<&serde_json::Value>) -> Option<u64> {
    let value = value?;
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn as_text(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn split_key(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut current = String::new();
    for c in raw.chars() {
        match c {
            '(' => {
                depth += 1;
                current.push(c);
            }
            ')' => {
                depth -= 1;
                current.push(c);
            }
            ',' if depth == 0 => {
                parts.push(current.trim().to_owned());
                current.clear();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current.trim().to_owned());
    }
    parts
}

impl Driver {
    pub(crate) async fn connect(params: &ConnectParams) -> Result<Self, DbError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(params.connect_timeout.max(Duration::from_secs(1)))
            .pool_idle_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(4)
            .redirect(reqwest::redirect::Policy::none());
        if let Some(name) = params
            .application_name
            .as_deref()
            .filter(|name| !name.is_empty())
        {
            builder = builder.user_agent(name);
        }
        match params.ssl_mode {
            SslMode::Require | SslMode::Prefer => {
                builder = builder.danger_accept_invalid_certs(true)
            }
            SslMode::VerifyCa | SslMode::VerifyFull | SslMode::Disable => {}
        }
        if params.ssl_mode.verifies_certificate()
            && let Some(ca) = &params.ssl_ca
        {
            let pem = read_file(ca, "CA certificate")?;
            let certificate = Certificate::from_pem(&pem).map_err(|error| DbError::Tls {
                driver: KIND.name(),
                detail: error.to_string(),
            })?;
            builder = builder.add_root_certificate(certificate);
        }
        match (&params.ssl_cert, &params.ssl_key) {
            (Some(cert), Some(key)) => {
                let mut pem = read_file(cert, "client certificate")?;
                pem.push(b'\n');
                pem.extend(read_file(key, "client key")?);
                let identity = Identity::from_pem(&pem).map_err(|error| DbError::Tls {
                    driver: KIND.name(),
                    detail: error.to_string(),
                })?;
                builder = builder.identity(identity);
            }
            (Some(_), None) | (None, Some(_)) => {
                return Err(invalid(
                    "A client certificate needs both the certificate and the key file.",
                ));
            }
            (None, None) => {}
        }
        let mut base = base_url(params);
        if let Some(local) = params.tunnel_port {
            let mut through = params.clone();
            through.port = Some(local);
            base = base_url(&through);
            builder = builder.resolve(
                params.host_name(),
                std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
            );
        }
        let http = builder.build().map_err(|error| DbError::Tls {
            driver: KIND.name(),
            detail: error.to_string(),
        })?;
        let settings = params
            .options
            .iter()
            .filter(|(key, _)| is_setting_name(key))
            .cloned()
            .collect();
        let driver = Self {
            http,
            base,
            user: params.user_name().map(str::to_owned),
            password: params.secret().map(str::to_owned),
            database: params.database_name().unwrap_or("default").to_owned(),
            settings,
            closed: AtomicBool::new(false),
        };
        driver
            .metadata("SELECT 1")
            .await
            .map_err(|error| match error {
                DbError::Server { message, .. } if message.contains("Unknown database") => {
                    DbError::InvalidConfig(message)
                }
                other => other,
            })?;
        Ok(driver)
    }

    fn check(&self) -> Result<(), DbError> {
        if self.closed.load(Ordering::SeqCst) {
            Err(DbError::Closed)
        } else {
            Ok(())
        }
    }

    async fn send(&self, request: &Request<'_>) -> Result<reqwest::Response, DbError> {
        self.check()?;
        let mut query: Vec<(String, String)> = vec![
            (String::from("database"), request.database.to_owned()),
            (String::from("default_format"), String::from(FORMAT)),
            (
                String::from("output_format_json_quote_64bit_integers"),
                String::from("1"),
            ),
            (
                String::from("output_format_json_quote_decimals"),
                String::from("1"),
            ),
            (
                String::from("output_format_decimal_trailing_zeros"),
                String::from("1"),
            ),
            (
                String::from("output_format_json_named_tuples_as_objects"),
                String::from("1"),
            ),
        ];
        query.extend(self.settings.iter().cloned());
        if let Some(limit) = request.row_limit {
            query.push((String::from("max_result_rows"), (limit + 1).to_string()));
            query.push((String::from("result_overflow_mode"), String::from("break")));
        }
        if request.read_only {
            query.push((String::from("readonly"), String::from("2")));
        }
        if let Some(session) = request.session {
            query.push((String::from("session_id"), session.to_owned()));
            query.push((String::from("session_timeout"), String::from("1800")));
        }
        let mut builder = self
            .http
            .post(format!("{}/", self.base))
            .query(&query)
            .body(request.sql.to_owned());
        if let Some(user) = &self.user {
            builder = builder.header("X-ClickHouse-User", user);
        }
        if let Some(password) = &self.password {
            builder = builder.header("X-ClickHouse-Key", password);
        }
        builder
            .send()
            .await
            .map_err(|error| transport_error(&error))
    }

    async fn collect(
        response: reqwest::Response,
        statement: &str,
        base: usize,
        limit: Option<usize>,
    ) -> Result<(Option<Table>, Option<u64>), DbError> {
        let status = response.status();
        if status != StatusCode::OK {
            let body = response.text().await.unwrap_or_default();
            return Err(match status {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN if !body.contains("Code:") => {
                    DbError::AuthFailed {
                        driver: KIND.name(),
                    }
                }
                _ if body.trim().is_empty() => {
                    DbError::Other(format!("ClickHouse answered HTTP {status}."))
                }
                _ => server_error(&body, statement, base),
            });
        }
        let written = summary_written(&response);
        let mut decoder = Decoder::new();
        let mut table: Option<Table> = None;
        let mut pending: Vec<u8> = Vec::new();
        let mut stream = response.bytes_stream();
        let mut stopped = false;
        'read: while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| transport_error(&error))?;
            pending.extend_from_slice(&chunk);
            while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line);
                if !decoder.feed(&line, &mut table, limit)? {
                    stopped = true;
                    break 'read;
                }
            }
        }
        if !stopped && !pending.is_empty() {
            let line = String::from_utf8_lossy(&pending).into_owned();
            stopped = !decoder.feed(&line, &mut table, limit)?;
        }
        let mut table = decoder.into_table(table, limit);
        if stopped && let Some(table) = table.as_mut() {
            table.mark_truncated();
        }
        Ok((table, written))
    }

    async fn metadata(&self, sql: &str) -> Result<Vec<Vec<serde_json::Value>>, DbError> {
        let response = self
            .send(&Request {
                sql: &format!("{sql} FORMAT JSONCompactEachRow"),
                database: &self.database,
                session: None,
                read_only: true,
                row_limit: None,
            })
            .await?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|error| transport_error(&error))?;
        if status != StatusCode::OK {
            return Err(match status {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN if !body.contains("Code:") => {
                    DbError::AuthFailed {
                        driver: KIND.name(),
                    }
                }
                _ => server_error(&body, "", 0),
            });
        }
        let mut rows = Vec::new();
        for line in body
            .lines()
            .filter(|line| !line.trim().is_empty())
            .take(METADATA_LIMIT)
        {
            match decode::classify_line(line) {
                decode::Line::Row(values) => rows.push(values),
                decode::Line::Error(error) => return Err(error),
                decode::Line::Other(_) => {}
            }
        }
        Ok(rows)
    }

    pub(crate) fn default_schema(&self) -> &str {
        &self.database
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    pub(crate) async fn ping(&self) -> Result<(), DbError> {
        self.metadata("SELECT 1").await.map(drop)
    }

    pub(crate) async fn server_version(&self) -> Result<ServerVersion, DbError> {
        let rows = self.metadata("SELECT version()").await?;
        let raw = as_text(rows.first().and_then(|row| row.first()));
        let mut parsed = version::parse(KIND, &raw);
        parsed.raw = format!("ClickHouse {raw}").into();
        Ok(parsed)
    }

    pub(crate) async fn databases(&self) -> Result<Vec<String>, DbError> {
        let mut names: Vec<String> = self
            .metadata("SELECT name FROM system.databases ORDER BY name")
            .await?
            .iter()
            .map(|row| as_text(row.first()))
            .collect();
        names.sort_by_key(|name| (SYSTEM_DATABASES.contains(&name.as_str()), name.clone()));
        Ok(names)
    }

    pub(crate) async fn catalog(
        &self,
        requested: Option<&str>,
    ) -> Result<Vec<RawDatabase>, DbError> {
        let target = requested
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.database)
            .to_owned();
        let mut names = self.databases().await?;
        if !names.contains(&target) {
            names.insert(0, target.clone());
        }
        let filter = literal(&target);
        let tables = self
            .metadata(&format!("SELECT name, engine, total_rows FROM system.tables WHERE database = {filter} AND NOT is_temporary ORDER BY name"))
            .await?;
        let columns = self
            .metadata(&format!("SELECT table, name, type, is_in_primary_key FROM system.columns WHERE database = {filter} ORDER BY table, position"))
            .await
            .unwrap_or_default();
        let functions = self
            .metadata("SELECT name, create_query FROM system.functions WHERE origin = 'SQLUserDefined' ORDER BY name")
            .await
            .unwrap_or_default();
        let mut schema = RawSchema::named(target.clone());
        for row in &tables {
            let name = as_text(row.first());
            let engine = as_text(row.get(1));
            let kind = match engine.as_str() {
                "View" | "LiveView" | "WindowView" => RelationKind::View,
                "MaterializedView" => RelationKind::MaterializedView,
                _ => RelationKind::Table,
            };
            schema.relations.push(RawRelation {
                name,
                kind,
                rows: (kind != RelationKind::View)
                    .then(|| as_u64(row.get(2)))
                    .flatten(),
                columns: Vec::new(),
            });
        }
        for row in &columns {
            let table = as_text(row.first());
            if let Some(relation) = schema
                .relations
                .iter_mut()
                .find(|relation| relation.name == table)
            {
                relation.columns.push(RawColumn {
                    name: as_text(row.get(1)),
                    data_type: as_text(row.get(2)),
                    primary: as_u64(row.get(3)).unwrap_or(0) == 1
                        || row.get(3).and_then(serde_json::Value::as_bool) == Some(true),
                });
            }
        }
        for row in &functions {
            let query = as_text(row.get(1));
            let signature = query
                .split_once(" AS ")
                .map(|(_, rest)| rest.trim())
                .and_then(|rest| rest.strip_prefix('('))
                .and_then(|rest| rest.split_once(')'))
                .map(|(args, _)| args.trim().to_owned())
                .unwrap_or_default();
            schema.routines.push(RawRoutine {
                name: as_text(row.first()),
                signature,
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
        let database = if schema.trim().is_empty() {
            self.database.as_str()
        } else {
            schema.trim()
        };
        let scope = format!(
            "database = {} AND table = {}",
            literal(database),
            literal(table)
        );
        let tables = self
            .metadata(&format!(
                "SELECT engine, total_rows, total_bytes, comment, sorting_key, primary_key, partition_key, sampling_key, create_table_query FROM system.tables WHERE database = {} AND name = {}",
                literal(database),
                literal(table)
            ))
            .await?;
        let info = tables
            .first()
            .ok_or_else(|| DbError::NotFound(format!("Table `{database}.{table}`")))?;
        let engine = as_text(info.first());
        let kind = match engine.as_str() {
            "View" | "LiveView" | "WindowView" => TableKind::View,
            "MaterializedView" => TableKind::MaterializedView,
            _ => TableKind::Table,
        };
        let rows = as_u64(info.get(1)).unwrap_or(0);
        let total_bytes = as_u64(info.get(2));
        let comment = as_text(info.get(3));
        let sorting = split_key(&as_text(info.get(4)));
        let primary = split_key(&as_text(info.get(5)));
        let partition = as_text(info.get(6));
        let column_rows = self
            .metadata(&format!(
                "SELECT name, type, default_kind, default_expression, comment, is_in_primary_key, position, compression_codec FROM system.columns WHERE {scope} ORDER BY position"
            ))
            .await?;
        let columns: Vec<ColumnDefinition> = column_rows
            .iter()
            .map(|row| {
                let data_type = as_text(row.get(1));
                let default_kind = as_text(row.get(2));
                let expression = as_text(row.get(3));
                let default = (!expression.is_empty()).then(|| match default_kind.as_str() {
                    "" | "DEFAULT" => expression.clone(),
                    kind => format!("{kind} {expression}"),
                });
                let in_primary = as_u64(row.get(5)).unwrap_or(0) == 1;
                let codec = as_text(row.get(7));
                let note = as_text(row.get(4));
                let comment = match (note.is_empty(), codec.is_empty()) {
                    (true, true) => None,
                    (false, true) => Some(note),
                    (true, false) => Some(codec),
                    (false, false) => Some(format!("{note} · {codec}")),
                };
                ColumnDefinition {
                    position: u16::try_from(as_u64(row.get(6)).unwrap_or(0)).unwrap_or(u16::MAX),
                    name: as_text(row.first()).into(),
                    nullable: data_type.starts_with("Nullable(")
                        || data_type.starts_with("LowCardinality(Nullable("),
                    data_type: data_type.into(),
                    default: default.map(Into::into),
                    primary_key: in_primary,
                    unique: false,
                    foreign_key: None,
                    comment: comment.map(Into::into),
                }
            })
            .collect();
        let mut indexes = Vec::new();
        if !primary.is_empty() {
            indexes.push(IndexDefinition {
                name: "PRIMARY KEY".into(),
                columns: names(primary.clone()),
                unique: false,
                primary: true,
                method: engine.as_str().into(),
                size: not_applicable(),
                scans: 0,
            });
        }
        if !sorting.is_empty() && sorting != primary {
            indexes.push(IndexDefinition {
                name: "ORDER BY".into(),
                columns: names(sorting),
                unique: false,
                primary: false,
                method: engine.as_str().into(),
                size: not_applicable(),
                scans: 0,
            });
        }
        if !partition.is_empty() {
            indexes.push(IndexDefinition {
                name: "PARTITION BY".into(),
                columns: names(split_key(&partition)),
                unique: false,
                primary: false,
                method: "partition".into(),
                size: not_applicable(),
                scans: 0,
            });
        }
        let skipping = self
            .metadata(&format!("SELECT name, type, expr, data_compressed_bytes FROM system.data_skipping_indices WHERE {scope}"))
            .await
            .unwrap_or_default();
        for row in &skipping {
            indexes.push(IndexDefinition {
                name: as_text(row.first()).into(),
                columns: names(split_key(&as_text(row.get(2)))),
                unique: false,
                primary: false,
                method: as_text(row.get(1)).into(),
                size: as_u64(row.get(3))
                    .map_or_else(not_applicable, |bytes| pretty_size(bytes).into()),
                scans: 0,
            });
        }
        let parts = self
            .metadata(&format!(
                "SELECT sum(bytes_on_disk), sum(data_compressed_bytes), sum(data_uncompressed_bytes), sum(primary_key_bytes_in_memory), count(), max(modification_time) FROM system.parts WHERE active AND {scope}"
            ))
            .await
            .unwrap_or_default();
        let mut stats = empty_stats(rows, NOT_APPLICABLE);
        let part = parts.first();
        let on_disk = part
            .and_then(|row| as_u64(row.first()))
            .filter(|bytes| *bytes > 0)
            .or(total_bytes);
        stats.total_size = on_disk.map_or_else(not_applicable, |bytes| pretty_size(bytes).into());
        stats.table_size = part
            .and_then(|row| as_u64(row.get(1)))
            .filter(|bytes| *bytes > 0)
            .map_or_else(not_applicable, |bytes| pretty_size(bytes).into());
        stats.index_size = part
            .and_then(|row| as_u64(row.get(3)))
            .filter(|bytes| *bytes > 0)
            .map_or_else(not_applicable, |bytes| pretty_size(bytes).into());
        if let Some(modified) = part
            .map(|row| as_text(row.get(5)))
            .filter(|text| !text.is_empty() && !text.starts_with("1970"))
        {
            stats.last_analyze = modified.into();
        }
        let ddl = match self
            .metadata(&format!(
                "SHOW CREATE TABLE {}.{}",
                quote(database),
                quote(table)
            ))
            .await
        {
            Ok(rows) => rows
                .first()
                .map(|row| as_text(row.first()))
                .unwrap_or_default(),
            Err(_) => as_text(info.get(8)),
        };
        let comment = match (engine.is_empty(), comment.is_empty()) {
            (_, false) => Some(format!("{engine} · {comment}")),
            (false, true) => Some(engine.clone()),
            (true, true) => None,
        };
        Ok(TableStructure {
            connection: ConnectionId(0),
            schema: database.into(),
            name: table.into(),
            kind,
            owner: not_applicable(),
            comment: comment.map(Into::into),
            columns,
            indexes,
            foreign_keys: Vec::new(),
            constraints: Vec::new(),
            triggers: Vec::new(),
            stats,
            ddl: ddl.into(),
        })
    }

    pub(crate) async fn completion_columns(
        &self,
        schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<String>, DbError> {
        let database = schema
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.database);
        Ok(self
            .metadata(&format!(
                "SELECT name FROM system.columns WHERE database = {} AND table = {} ORDER BY position",
                literal(database),
                literal(table)
            ))
            .await?
            .iter()
            .map(|row| as_text(row.first()))
            .collect())
    }

    pub(crate) async fn explain(&self, script: &str) -> Result<Plan, DbError> {
        let statement = sql::split_statements_for(KIND, script)
            .into_iter()
            .next()
            .ok_or(DbError::EmptyQuery)?;
        let body = statement.executable();
        let mut last = DbError::EmptyQuery;
        for prefix in ["EXPLAIN indexes = 1", "EXPLAIN"] {
            match self.metadata(&format!("{prefix} {body}")).await {
                Ok(rows) => {
                    let text = rows
                        .iter()
                        .map(|row| as_text(row.first()))
                        .collect::<Vec<_>>()
                        .join("\n");
                    return Ok(plan_from_text(statement.text, text));
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    pub(crate) async fn session(&self) -> Result<Conn, DbError> {
        self.check()?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        Ok(Conn {
            session_id: format!("cryo-{nanos:x}-{}", SESSIONS.fetch_add(1, Ordering::SeqCst)),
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
        let statements = sql::split_statements_for(KIND, script);
        let session_id = session.map(|conn| conn.session_id.clone());
        let mut current = options
            .database
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| self.database.clone());
        let check = sql_read_only_check(READ_ONLY_ROW_WORDS, &[]);
        let read_only = options.read_only;
        let limit = options.row_limit;
        let mut runner = Runner::new(
            &statements,
            options,
            cancel,
            Some(&check as &crate::native::common::ReadOnlyCheck),
        )?;
        while let Some(statement) = runner.next() {
            let started = std::time::Instant::now();
            let finished: Option<Result<Step, DbError>> = cancellable(cancel, async {
                let text = statement.executable();
                if first_word(text) == "use" && session_id.is_none() {
                    let name = text.trim()[3..].trim().trim_matches(['`', '"']).to_owned();
                    if name.is_empty() {
                        return Err(DbError::Syntax {
                            message: String::from("USE needs a database name."),
                            position: Some(statement.span.start),
                        });
                    }
                    current = name;
                    return Ok(Step::one(Output::Affected(0)).with_notices(vec![Notice {
                        level: NoticeLevel::Note,
                        code: None,
                        message: format!("Using database {current} for the rest of this script.")
                            .into(),
                    }]));
                }
                let rows_expected = returns_rows(text);
                let response = self
                    .send(&Request {
                        sql: text,
                        database: &current,
                        session: session_id.as_deref(),
                        read_only,
                        row_limit: if rows_expected { limit } else { None },
                    })
                    .await?;
                let (table, written) =
                    Self::collect(response, text, statement.span.start, limit).await?;
                let output = match table {
                    Some(table) => table.into_output(statement.text, Duration::ZERO),
                    None => Output::Affected(written.unwrap_or(0)),
                };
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

    #[test]
    fn urls_follow_the_tls_mode() {
        let mut params = ConnectParams::new(DriverKind::ClickHouse);
        params.host = String::from("ch.internal");
        params.ssl_mode = SslMode::Disable;
        assert_eq!(base_url(&params), "http://ch.internal:8123");
        params.ssl_mode = SslMode::VerifyFull;
        assert_eq!(base_url(&params), "https://ch.internal:8443");
        params.port = Some(9443);
        assert_eq!(base_url(&params), "https://ch.internal:9443");
        params.host = String::from("https://proxy.example.com/clickhouse/");
        assert_eq!(base_url(&params), "https://proxy.example.com/clickhouse");
        params.host = String::from("::1");
        params.ssl_mode = SslMode::Prefer;
        params.port = None;
        assert_eq!(base_url(&params), "http://[::1]:8123");
    }

    #[test]
    fn keys_split_on_top_level_commas() {
        assert_eq!(
            split_key("id, toDate(ts), cityHash64(a, b)"),
            ["id", "toDate(ts)", "cityHash64(a, b)"]
        );
        assert!(split_key("").is_empty());
        assert_eq!(literal("it's"), "'it\\'s'");
        assert_eq!(quote("we`ird"), "`we\\`ird`");
    }
}
