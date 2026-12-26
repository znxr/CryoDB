use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use domain::{ColumnDefinition, ColumnType, ConnectionId, DriverKind, TableKind, TableStructure};
use reqwest::{Certificate, Identity, Method, StatusCode};
use serde_json::{Value as Json, json};

use crate::{
    cancel::CancelToken,
    catalog::model::{
        DatabaseContent, RawColumn, RawDatabase, RawRelation, RawSchema, RelationKind,
    },
    error::{DbError, classify_connect_message},
    execute::ScriptRun,
    explain::Plan,
    native::common::{
        Runner, Step, Table, cancellable, column, first_word, invalid, json_value, not_applicable,
        plan_from_text, read_file, server, sql_read_only_check, text,
    },
    outcome::ExecuteOptions,
    params::{ConnectParams, SslMode},
    sql,
    structure::common::empty_stats,
    version::ServerVersion,
};

const KIND: DriverKind = DriverKind::Elasticsearch;
const PAGE_ROWS: usize = 1_000;
const MAX_FIELDS: usize = 2_000;
const HIT_COLUMNS: usize = 200;
const READ_ONLY_ROW_WORDS: &[&str] = &["show", "describe", "desc"];
const METHODS: [&str; 5] = ["get", "post", "put", "delete", "head"];
const READ_ENDPOINTS: [&str; 10] = [
    "_search",
    "_count",
    "_msearch",
    "_mget",
    "_validate",
    "_field_caps",
    "_analyze",
    "_rank_eval",
    "_knn_search",
    "_search_shards",
];

pub(crate) struct Driver {
    http: reqwest::Client,
    base: String,
    user: Option<String>,
    password: Option<String>,
    opensearch: bool,
    version: String,
    cluster: String,
    closed: AtomicBool,
}

pub(crate) struct Conn;

fn base_url(params: &ConnectParams) -> String {
    let host = params.host_name();
    if host.starts_with("http://") || host.starts_with("https://") {
        return host.trim_end_matches('/').to_owned();
    }
    let secure = !matches!(params.ssl_mode, SslMode::Disable | SslMode::Prefer);
    let port = params.port.unwrap_or(9200);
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
            operation: "Elasticsearch request",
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

fn error_from(status: StatusCode, body: &str) -> DbError {
    if status == StatusCode::UNAUTHORIZED {
        return DbError::AuthFailed {
            driver: KIND.name(),
        };
    }
    if status == StatusCode::FORBIDDEN {
        return DbError::PermissionDenied {
            driver: KIND.name(),
        };
    }
    let parsed: Option<Json> = serde_json::from_str(body).ok();
    let error = parsed.as_ref().and_then(|value| value.get("error"));
    let (kind, reason) = match error {
        Some(Json::Object(error)) => {
            let root = error
                .get("root_cause")
                .and_then(Json::as_array)
                .and_then(|causes| causes.first());
            let pick = |key: &str| {
                root.and_then(|cause| cause.get(key))
                    .or_else(|| error.get(key))
                    .and_then(Json::as_str)
                    .map(str::to_owned)
            };
            (pick("type"), pick("reason").or_else(|| pick("details")))
        }
        Some(Json::String(message)) => (None, Some(message.clone())),
        _ => (None, None),
    };
    let reason = reason.unwrap_or_else(|| {
        let trimmed = body.trim();
        if trimmed.is_empty() {
            format!("The server answered {status}.")
        } else {
            trimmed.chars().take(500).collect()
        }
    });
    server(reason, kind.or_else(|| Some(status.as_u16().to_string())))
}

pub(crate) fn column_type(source: &str) -> ColumnType {
    match source.to_ascii_lowercase().as_str() {
        "integer" | "short" | "byte" | "int" | "smallint" | "tinyint" => ColumnType::Integer,
        "long" | "unsigned_long" | "bigint" => ColumnType::BigInt,
        "double" | "float" | "half_float" | "scaled_float" | "real" => ColumnType::Decimal,
        "boolean" => ColumnType::Boolean,
        "date" | "datetime" | "date_nanos" | "timestamp" | "time" => ColumnType::Timestamp,
        "object" | "nested" | "flattened" | "struct" | "array" | "geo_point" | "geo_shape" => {
            ColumnType::Json
        }
        _ => ColumnType::Text,
    }
}

pub(crate) struct RestCall<'a> {
    pub method: Method,
    pub path: String,
    pub body: Option<&'a str>,
}

pub(crate) fn parse_rest(statement: &str) -> Option<Result<RestCall<'_>, DbError>> {
    let trimmed = statement.trim();
    let (word, rest) = trimmed.split_once(char::is_whitespace)?;
    if !METHODS.contains(&word.to_ascii_lowercase().as_str()) {
        return None;
    }
    let rest = rest.trim_start();
    let (target, body) = match rest.find(char::is_whitespace) {
        Some(end) => (&rest[..end], rest[end..].trim()),
        None => (rest, ""),
    };
    let odd = target
        .split('?')
        .next()
        .unwrap_or_default()
        .split('/')
        .any(|segment| segment == "." || segment == "..");
    if target.is_empty()
        || odd
        || target.contains("://")
        || target.contains(['#', '%', '\\'])
        || target.chars().any(char::is_control)
    {
        return Some(Err(invalid(
            "Write the request as METHOD /path, for example GET /my-index/_search.",
        )));
    }
    let method = match word.to_ascii_lowercase().as_str() {
        "get" => Method::GET,
        "post" => Method::POST,
        "put" => Method::PUT,
        "delete" => Method::DELETE,
        _ => Method::HEAD,
    };
    let mut path = format!("/{}", target.trim_start_matches('/'));
    if path.starts_with("/_cat") && !path.contains("format=") {
        path.push(if path.contains('?') { '&' } else { '?' });
        path.push_str("format=json");
    }
    Some(Ok(RestCall {
        method,
        path,
        body: (!body.is_empty()).then_some(body),
    }))
}

pub(crate) fn rest_is_read(call: &RestCall<'_>) -> bool {
    if call.method == Method::GET || call.method == Method::HEAD {
        return true;
    }
    if call.method != Method::POST {
        return false;
    }
    let path = call.path.split('?').next().unwrap_or_default();
    let segments: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let endpoint = |name: &str| READ_ENDPOINTS.contains(&name);
    let index = |name: &str| !name.starts_with('_');
    match segments.as_slice() {
        ["_sql"] | ["_sql", "translate"] => true,
        [name] => endpoint(name),
        [first, name] if index(first) => endpoint(name),
        [name, "query" | "template"] => matches!(*name, "_validate" | "_search"),
        [first, name, "query" | "template"] if index(first) => {
            matches!(*name, "_validate" | "_search")
        }
        _ => false,
    }
}

fn flatten_fields(prefix: &str, properties: &Json, out: &mut Vec<(String, String)>) {
    let Some(properties) = properties.as_object() else {
        return;
    };
    for (name, definition) in properties {
        if out.len() >= MAX_FIELDS {
            return;
        }
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        let nested = definition.get("properties");
        let kind = definition
            .get("type")
            .and_then(Json::as_str)
            .unwrap_or(if nested.is_some() {
                "object"
            } else {
                "unknown"
            });
        if nested.is_some() && kind != "nested" {
            flatten_fields(&path, nested.unwrap_or(&Json::Null), out);
        } else {
            out.push((path, kind.to_string()));
        }
    }
}

pub(crate) fn mapping_fields(mapping: &Json, index: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let entry = mapping
        .get(index)
        .or_else(|| mapping.as_object().and_then(|all| all.values().next()));
    if let Some(properties) = entry
        .and_then(|entry| entry.get("mappings"))
        .and_then(|mappings| mappings.get("properties"))
    {
        flatten_fields("", properties, &mut fields);
    }
    fields.sort();
    fields
}

pub(crate) fn response_table(body: &Json, limit: Option<usize>) -> Table {
    let hits = body
        .get("hits")
        .and_then(|hits| hits.get("hits"))
        .and_then(Json::as_array);
    let rows: Option<Vec<BTreeMap<String, Json>>> = match (hits, body.as_array()) {
        (Some(hits), _) => Some(
            hits.iter()
                .map(|hit| {
                    let mut row = BTreeMap::new();
                    for key in ["_index", "_id", "_score"] {
                        if let Some(value) = hit.get(key) {
                            row.insert(key.to_string(), value.clone());
                        }
                    }
                    if let Some(source) = hit.get("_source").and_then(Json::as_object) {
                        for (key, value) in source {
                            row.insert(key.clone(), value.clone());
                        }
                    }
                    row
                })
                .collect(),
        ),
        (None, Some(items)) if items.iter().all(Json::is_object) && !items.is_empty() => Some(
            items
                .iter()
                .filter_map(Json::as_object)
                .map(|item| item.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .collect(),
        ),
        _ => None,
    };
    let Some(rows) = rows else {
        let pretty = serde_json::to_string_pretty(body).unwrap_or_default();
        let mut table = Table::new(vec![column("response", "json", ColumnType::Json)], limit);
        table.push(vec![text(pretty)]);
        return table;
    };
    let mut names: Vec<String> = Vec::new();
    for row in &rows {
        for key in row.keys() {
            if !names.contains(key) && names.len() < HIT_COLUMNS {
                names.push(key.clone());
            }
        }
    }
    names.sort_by_key(|name| !name.starts_with('_'));
    let columns = names
        .iter()
        .map(|name| {
            let ty = rows
                .iter()
                .filter_map(|row| row.get(name))
                .find(|value| !value.is_null())
                .map_or(ColumnType::Text, |value| match value {
                    Json::Bool(_) => ColumnType::Boolean,
                    Json::Number(number) if number.is_f64() => ColumnType::Decimal,
                    Json::Number(_) => ColumnType::BigInt,
                    Json::Object(_) | Json::Array(_) => ColumnType::Json,
                    _ => ColumnType::Text,
                });
            column(name.as_str(), "", ty)
        })
        .collect();
    let mut table = Table::new(columns, limit);
    for row in &rows {
        let values = names
            .iter()
            .map(|name| row.get(name).map_or(domain::Value::Null, json_value))
            .collect();
        if !table.push(values) {
            table.mark_truncated();
            break;
        }
    }
    table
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
        if matches!(params.ssl_mode, SslMode::Require | SslMode::Prefer) {
            builder = builder.danger_accept_invalid_certs(true);
        }
        if params.ssl_mode == SslMode::VerifyCa {
            if params.ssl_ca.is_none() {
                return Err(invalid(
                    "verify-ca needs a CA certificate file. Use verify-full to trust the public certificate authorities instead.",
                ));
            }
            builder = builder
                .tls_built_in_root_certs(false)
                .danger_accept_invalid_hostnames(true);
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
        let mut driver = Self {
            http,
            base,
            user: params.user_name().map(str::to_owned),
            password: params.secret().map(str::to_owned),
            opensearch: false,
            version: String::new(),
            cluster: String::from("cluster"),
            closed: AtomicBool::new(false),
        };
        let info = driver.call(Method::GET, "/", None).await?;
        let version = info.get("version");
        driver.opensearch = version
            .and_then(|version| version.get("distribution"))
            .and_then(Json::as_str)
            == Some("opensearch");
        driver.version = version
            .and_then(|version| version.get("number"))
            .and_then(Json::as_str)
            .unwrap_or("unknown")
            .to_owned();
        if let Some(cluster) = info.get("cluster_name").and_then(Json::as_str) {
            driver.cluster = cluster.to_owned();
        }
        Ok(driver)
    }

    fn check(&self) -> Result<(), DbError> {
        if self.closed.load(Ordering::SeqCst) {
            Err(DbError::Closed)
        } else {
            Ok(())
        }
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<String, DbError> {
        self.check()?;
        let mut builder = self.http.request(method, format!("{}{path}", self.base));
        builder = match (&self.user, &self.password) {
            (Some(user), password) => builder.basic_auth(user, password.as_deref()),
            (None, Some(key)) => builder.header("Authorization", format!("ApiKey {key}")),
            (None, None) => builder,
        };
        if let Some(body) = body {
            builder = builder
                .header("Content-Type", "application/json")
                .body(body);
        }
        let response = builder
            .send()
            .await
            .map_err(|error| transport_error(&error))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| transport_error(&error))?;
        if status.is_success() {
            Ok(text)
        } else {
            Err(error_from(status, &text))
        }
    }

    async fn call(&self, method: Method, path: &str, body: Option<Json>) -> Result<Json, DbError> {
        let text = self
            .request(method, path, body.map(|body| body.to_string()))
            .await?;
        if text.trim().is_empty() {
            return Ok(Json::Null);
        }
        serde_json::from_str(&text).map_err(|error| {
            DbError::Other(format!(
                "The server sent an answer Cryo can't read: {error}"
            ))
        })
    }

    fn index_path(index: &str, suffix: &str) -> Result<String, DbError> {
        let plain = !index.is_empty()
            && !index.starts_with(['_', '-', '+'])
            && index != "."
            && index != ".."
            && index.chars().all(|ch| {
                !ch.is_control()
                    && !ch.is_whitespace()
                    && !matches!(
                        ch,
                        '/' | '\\' | '?' | '#' | '%' | '"' | '<' | '>' | '|' | ',' | '*'
                    )
            });
        if !plain {
            return Err(invalid(format!("`{index}` is not a valid index name.")));
        }
        Ok(format!("/{index}{suffix}"))
    }

    fn sql_path(&self) -> &'static str {
        if self.opensearch {
            "/_plugins/_sql"
        } else {
            "/_sql?format=json"
        }
    }

    async fn sql(&self, statement: &str, limit: Option<usize>) -> Result<Table, DbError> {
        let wanted = limit.map_or(PAGE_ROWS, |limit| (limit + 1).min(PAGE_ROWS));
        let mut page = self
            .call(
                Method::POST,
                self.sql_path(),
                Some(json!({"query": statement, "fetch_size": wanted})),
            )
            .await?;
        let columns = page
            .get("columns")
            .or_else(|| page.get("schema"))
            .and_then(Json::as_array)
            .map(|columns| {
                columns
                    .iter()
                    .map(|definition| {
                        let name = definition
                            .get("alias")
                            .or_else(|| definition.get("name"))
                            .and_then(Json::as_str)
                            .unwrap_or_default();
                        let source = definition
                            .get("type")
                            .and_then(Json::as_str)
                            .unwrap_or_default();
                        column(name, source, column_type(source))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut table = Table::new(columns, limit);
        loop {
            let rows = page
                .get("rows")
                .or_else(|| page.get("datarows"))
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default();
            let mut full = false;
            for row in &rows {
                let values = row
                    .as_array()
                    .map(|cells| cells.iter().map(json_value).collect())
                    .unwrap_or_default();
                if !table.push(values) {
                    table.mark_truncated();
                    full = true;
                    break;
                }
            }
            let cursor = page
                .get("cursor")
                .and_then(Json::as_str)
                .filter(|cursor| !cursor.is_empty())
                .map(str::to_owned);
            let Some(cursor) = cursor else {
                break;
            };
            if full || rows.is_empty() {
                let close = if self.opensearch {
                    "/_plugins/_sql/close"
                } else {
                    "/_sql/close"
                };
                let _ = self
                    .call(Method::POST, close, Some(json!({"cursor": cursor})))
                    .await;
                break;
            }
            page = self
                .call(
                    Method::POST,
                    self.sql_path(),
                    Some(json!({"cursor": cursor})),
                )
                .await?;
        }
        Ok(table)
    }

    pub(crate) fn default_schema(&self) -> &str {
        ""
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    pub(crate) async fn ping(&self) -> Result<(), DbError> {
        self.call(Method::GET, "/", None).await.map(drop)
    }

    pub(crate) async fn server_version(&self) -> Result<ServerVersion, DbError> {
        let product = if self.opensearch {
            "OpenSearch"
        } else {
            "Elasticsearch"
        };
        Ok(ServerVersion {
            product: KIND,
            version: self.version.as_str().into(),
            raw: format!("{product} {}", self.version).into(),
        })
    }

    pub(crate) async fn databases(&self) -> Result<Vec<String>, DbError> {
        Ok(vec![self.cluster.clone()])
    }

    pub(crate) async fn catalog(
        &self,
        _requested: Option<&str>,
    ) -> Result<Vec<RawDatabase>, DbError> {
        let indices = self
            .call(
                Method::GET,
                "/_cat/indices?format=json&h=index,docs.count&expand_wildcards=open",
                None,
            )
            .await?;
        let mappings = self
            .call(Method::GET, "/_mapping?expand_wildcards=open", None)
            .await
            .unwrap_or(Json::Null);
        let mut schema = RawSchema::named(self.cluster.clone());
        for entry in indices.as_array().into_iter().flatten() {
            let name = entry
                .get("index")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if name.is_empty() || name.starts_with('.') {
                continue;
            }
            let rows = entry
                .get("docs.count")
                .and_then(Json::as_str)
                .and_then(|count| count.parse().ok());
            let columns = mapping_fields(&mappings, name)
                .into_iter()
                .map(|(name, data_type)| RawColumn {
                    name,
                    data_type,
                    primary: false,
                })
                .collect();
            schema.relations.push(RawRelation {
                name: name.to_owned(),
                kind: RelationKind::Table,
                rows,
                columns,
            });
        }
        let aliases = self
            .call(Method::GET, "/_cat/aliases?format=json&h=alias", None)
            .await
            .unwrap_or(Json::Null);
        for entry in aliases.as_array().into_iter().flatten() {
            let name = entry
                .get("alias")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if name.is_empty()
                || name.starts_with('.')
                || schema
                    .relations
                    .iter()
                    .any(|relation| relation.name == name)
            {
                continue;
            }
            schema.relations.push(RawRelation {
                name: name.to_owned(),
                kind: RelationKind::View,
                rows: None,
                columns: Vec::new(),
            });
        }
        schema.relations.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(vec![RawDatabase {
            name: self.cluster.clone(),
            content: Some(DatabaseContent::Flat(schema)),
        }])
    }

    pub(crate) async fn structure(
        &self,
        _schema: &str,
        table: &str,
    ) -> Result<TableStructure, DbError> {
        let mapping = self
            .call(Method::GET, &Self::index_path(table, "/_mapping")?, None)
            .await?;
        let columns: Vec<ColumnDefinition> = mapping_fields(&mapping, table)
            .into_iter()
            .enumerate()
            .map(|(position, (name, data_type))| ColumnDefinition {
                position: u16::try_from(position + 1).unwrap_or(u16::MAX),
                name: name.into(),
                data_type: data_type.into(),
                nullable: true,
                default: None,
                primary_key: false,
                unique: false,
                foreign_key: None,
                comment: None,
            })
            .collect();
        let info = self
            .call(
                Method::GET,
                &Self::index_path(table, "?format=json&h=docs.count,store.size,health,pri,rep")
                    .map(|path| format!("/_cat/indices{path}"))?,
                None,
            )
            .await
            .unwrap_or(Json::Null);
        let info = info.as_array().and_then(|rows| rows.first()).cloned();
        let field = |key: &str| {
            info.as_ref()
                .and_then(|info| info.get(key))
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let mut stats = empty_stats(field("docs.count").parse().unwrap_or(0), "n/a");
        if !field("store.size").is_empty() {
            stats.total_size = field("store.size").into();
        }
        let comment = (!field("health").is_empty()).then(|| {
            format!(
                "{} · {} primary, {} replica shards",
                field("health"),
                field("pri"),
                field("rep")
            )
        });
        Ok(TableStructure {
            connection: ConnectionId(0),
            schema: "".into(),
            name: table.into(),
            kind: TableKind::Table,
            owner: not_applicable(),
            comment: comment.map(Into::into),
            columns,
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            constraints: Vec::new(),
            triggers: Vec::new(),
            stats,
            ddl: serde_json::to_string_pretty(&mapping)
                .unwrap_or_default()
                .into(),
        })
    }

    pub(crate) async fn completion_columns(
        &self,
        _schema: Option<&str>,
        table: &str,
    ) -> Result<Vec<String>, DbError> {
        let mapping = self
            .call(Method::GET, &Self::index_path(table, "/_mapping")?, None)
            .await?;
        Ok(mapping_fields(&mapping, table)
            .into_iter()
            .map(|(name, _)| name)
            .collect())
    }

    pub(crate) async fn explain(&self, script: &str) -> Result<Plan, DbError> {
        let statement = sql::split_statements_for(KIND, script)
            .into_iter()
            .next()
            .ok_or(DbError::EmptyQuery)?;
        let body = statement.executable();
        if parse_rest(body).is_some() {
            return Err(invalid(
                "Explain works with SQL statements; REST requests have no plan.",
            ));
        }
        let path = if self.opensearch {
            "/_plugins/_sql/_explain"
        } else {
            "/_sql/translate"
        };
        let translated = self
            .call(Method::POST, path, Some(json!({"query": body})))
            .await?;
        Ok(plan_from_text(
            body,
            serde_json::to_string_pretty(&translated).unwrap_or_default(),
        ))
    }

    pub(crate) async fn session(&self) -> Result<Conn, DbError> {
        self.check()?;
        Ok(Conn)
    }

    pub(crate) async fn execute(
        &self,
        _session: Option<&mut Conn>,
        script: &str,
        options: &ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<ScriptRun, DbError> {
        self.check()?;
        let statements = sql::split_statements_for(KIND, script);
        let sql_check = sql_read_only_check(READ_ONLY_ROW_WORDS, &[]);
        let check = move |statement: &str| match parse_rest(statement) {
            Some(Ok(call)) => (!rest_is_read(&call)).then_some(DbError::ReadOnlyStatement),
            Some(Err(_)) => None,
            None => sql_check(statement),
        };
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
                let table = match parse_rest(text) {
                    Some(call) => {
                        let call = call?;
                        if let Some(body) = call.body
                            && serde_json::from_str::<Json>(body).is_err()
                            && !call.path.contains("_bulk")
                            && !call.path.contains("_msearch")
                        {
                            return Err(DbError::Syntax {
                                message: String::from("The request body is not valid JSON."),
                                position: Some(statement.span.start),
                            });
                        }
                        let answer = self
                            .request(call.method, &call.path, call.body.map(str::to_owned))
                            .await?;
                        let body: Json = serde_json::from_str(&answer)
                            .unwrap_or_else(|_| Json::String(answer.trim().to_owned()));
                        response_table(&body, limit)
                    }
                    None if first_word(text).is_empty() => return Err(DbError::EmptyQuery),
                    None => self.sql(text, limit).await?,
                };
                Ok(Step::one(table.into_output(statement.text, Duration::ZERO)))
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
    fn rest_requests_are_recognised_and_classified() {
        let search = parse_rest("POST /logs/_search {\"size\": 1}")
            .unwrap()
            .unwrap();
        assert_eq!(search.method, Method::POST);
        assert_eq!(search.path, "/logs/_search");
        assert_eq!(search.body, Some("{\"size\": 1}"));
        assert!(rest_is_read(&search));
        let cat = parse_rest("get _cat/indices").unwrap().unwrap();
        assert_eq!(cat.path, "/_cat/indices?format=json");
        assert!(rest_is_read(&cat));
        for hidden in [
            "POST /logs/_doc#/_search {}",
            "POST /_bulk#/_search {}",
            "POST /logs/_doc/%5fsearch {}",
            "POST /logs/../_search {}",
        ] {
            assert!(parse_rest(hidden).unwrap().is_err(), "{hidden}");
        }
        for write in [
            "POST /logs/_doc/_search {\"a\": 1}",
            "POST /logs/_update/_count {}",
            "POST /_plugins/_sql {}",
            "POST /a/b/_search {}",
            "POST /_search/scroll {}",
            "DELETE /logs",
            "PUT /logs/_doc/1 {\"a\": 1}",
            "POST /logs/_doc {\"a\": 1}",
            "POST /_bulk {}",
            "POST /logs/_delete_by_query {}",
            "POST /logs/_update/1 {}",
        ] {
            assert!(
                !rest_is_read(&parse_rest(write).unwrap().unwrap()),
                "{write}"
            );
        }
        assert!(rest_is_read(
            &parse_rest("POST /logs/_validate/query {}")
                .unwrap()
                .unwrap()
        ));
        assert!(parse_rest("SELECT * FROM logs").is_none());
        assert!(parse_rest("GET").is_none());
        assert!(parse_rest("GET http://evil.example/x").unwrap().is_err());
    }

    #[test]
    fn mappings_flatten_and_hits_become_rows() {
        let mapping = json!({"logs": {"mappings": {"properties": {
            "message": {"type": "text"},
            "user": {"properties": {"id": {"type": "long"}, "name": {"type": "keyword"}}},
            "tags": {"type": "nested", "properties": {"k": {"type": "keyword"}}}
        }}}});
        assert_eq!(
            mapping_fields(&mapping, "logs"),
            vec![
                (String::from("message"), String::from("text")),
                (String::from("tags"), String::from("nested")),
                (String::from("user.id"), String::from("long")),
                (String::from("user.name"), String::from("keyword")),
            ]
        );
        let body = json!({"hits": {"hits": [
            {"_index": "logs", "_id": "1", "_score": 1.0, "_source": {"message": "a", "n": 2}},
            {"_index": "logs", "_id": "2", "_score": 0.5, "_source": {"message": "b", "ok": true}}
        ]}});
        let result = response_table(&body, None).into_result("x", Duration::ZERO);
        let names: Vec<&str> = domain::ResultSet::columns(result.as_ref())
            .iter()
            .map(|column| &*column.name)
            .collect();
        assert_eq!(names, ["_id", "_index", "_score", "message", "n", "ok"]);
        assert_eq!(domain::ResultSet::row_count(result.as_ref()), 2);
        let other =
            response_table(&json!({"acknowledged": true}), None).into_result("x", Duration::ZERO);
        assert_eq!(domain::ResultSet::row_count(other.as_ref()), 1);
        assert_eq!(column_type("LONG"), ColumnType::BigInt);
        assert_eq!(column_type("keyword"), ColumnType::Text);
        assert!(Driver::index_path("logs-2026", "/_mapping").is_ok());
        for bad in ["", "a/b", "_all", "a?b", "..", "a b", "a,b", "a*"] {
            assert!(Driver::index_path(bad, "").is_err(), "{bad}");
        }
    }
}
