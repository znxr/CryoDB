use std::{
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use domain::{
    ColumnDefinition, ColumnType, ConnectionId, DriverKind, IndexDefinition, TableKind,
    TableStructure,
};
use openssl::ssl::{SslContextBuilder, SslFiletype, SslMethod, SslVerifyMode};
use scylla::{
    client::{session::Session, session_builder::SessionBuilder},
    errors::TranslationError,
    frame::response::result::{CollectionType, ColumnType as CqlType},
    policies::address_translator::{AddressTranslator, UntranslatedPeer},
    response::{PagingState, PagingStateResponse},
    serialize::row::SerializeRow,
    statement::Statement as CqlStatement,
    value::{CqlValue, Row},
};

use crate::{
    cancel::CancelToken,
    catalog::model::{
        DatabaseContent, RawColumn, RawDatabase, RawRelation, RawRoutine, RawSchema, RelationKind,
    },
    error::{DbError, classify_connect_message},
    execute::ScriptRun,
    explain::Plan,
    native::common::{
        ReadOnlyCheck, Runner, Step, Table, cancellable, column, first_word, flag, invalid,
        not_applicable, server, sql_read_only_check, text,
    },
    outcome::{ExecuteOptions, Notice, NoticeLevel, Output},
    params::{ConnectParams, SslMode},
    sql,
    structure::common::{NOT_APPLICABLE, empty_stats},
    version::{self, ServerVersion},
};

const KIND: DriverKind = DriverKind::Cassandra;
const SYSTEM_KEYSPACES: &[&str] = &[
    "system",
    "system_schema",
    "system_auth",
    "system_distributed",
    "system_distributed_everywhere",
    "system_traces",
    "system_views",
    "system_virtual_schema",
    "system_replicated_keys",
];
const MAX_PAGE: usize = 5_000;
const ROW_WORDS: &[&str] = &["use", "list", "describe", "desc"];

struct ContactPoint(std::net::SocketAddr);

impl AddressTranslator for ContactPoint {
    fn translate_address<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _peer: &'life1 UntranslatedPeer,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<std::net::SocketAddr, TranslationError>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        let address = self.0;
        Box::pin(async move { Ok(address) })
    }
}

pub(crate) struct Driver {
    session: Session,
    active: Mutex<Option<String>>,
    keyspace: Option<String>,
    closed: AtomicBool,
}

pub(crate) struct Conn {
    keyspace: Option<String>,
}

pub(crate) fn type_name(ty: &CqlType<'_>) -> String {
    match ty {
        CqlType::Native(native) => format!("{native:?}").to_ascii_lowercase(),
        CqlType::Collection { frozen, typ } => {
            let inner = match typ {
                CollectionType::List(item) => format!("list<{}>", type_name(item)),
                CollectionType::Set(item) => format!("set<{}>", type_name(item)),
                CollectionType::Map(key, value) => {
                    format!("map<{}, {}>", type_name(key), type_name(value))
                }
                _ => String::from("collection"),
            };
            if *frozen {
                format!("frozen<{inner}>")
            } else {
                inner
            }
        }
        CqlType::Vector { typ, dimensions } => format!("vector<{}, {dimensions}>", type_name(typ)),
        CqlType::UserDefinedType { definition, .. } => definition.name.to_string(),
        CqlType::Tuple(items) => format!(
            "tuple<{}>",
            items.iter().map(type_name).collect::<Vec<_>>().join(", ")
        ),
        _ => String::from("custom"),
    }
}

pub(crate) fn column_type(name: &str) -> ColumnType {
    let name = name.trim().to_ascii_lowercase();
    let base = name.strip_prefix("frozen<").unwrap_or(&name);
    let word = base.split('<').next().unwrap_or(base).trim();
    match word {
        "tinyint" | "smallint" | "int" => ColumnType::Integer,
        "bigint" | "counter" => ColumnType::BigInt,
        "varint" | "decimal" | "float" | "double" => ColumnType::Decimal,
        "boolean" => ColumnType::Boolean,
        "uuid" | "timeuuid" => ColumnType::Uuid,
        "timestamp" | "date" | "time" | "duration" => ColumnType::Timestamp,
        "list" | "set" | "map" | "tuple" | "vector" => ColumnType::Json,
        _ => ColumnType::Text,
    }
}

pub(crate) fn cell(value: Option<&CqlValue>) -> domain::Value {
    use domain::Value;
    let Some(value) = value else {
        return Value::Null;
    };
    match value {
        CqlValue::Boolean(flag) => Value::Bool(*flag),
        CqlValue::TinyInt(number) => Value::Int(i64::from(*number)),
        CqlValue::SmallInt(number) => Value::Int(i64::from(*number)),
        CqlValue::Int(number) => Value::Int(i64::from(*number)),
        CqlValue::BigInt(number) => Value::Int(*number),
        CqlValue::Counter(counter) => Value::Int(counter.0),
        CqlValue::Double(number) => Value::Float(*number),
        CqlValue::Float(number) => number
            .to_string()
            .parse::<f64>()
            .map_or(Value::Float(f64::from(*number)), Value::Float),
        CqlValue::Text(value) | CqlValue::Ascii(value) => text(value.as_str()),
        CqlValue::Empty => Value::Null,
        CqlValue::Blob(bytes) => text(crate::format::binary_preview(bytes)),
        other => text(other.to_string().trim_matches('\'').to_owned()),
    }
}

fn value_text(value: Option<&CqlValue>) -> String {
    match value {
        Some(CqlValue::Text(value) | CqlValue::Ascii(value)) => value.clone(),
        Some(CqlValue::List(items) | CqlValue::Set(items)) => items
            .iter()
            .map(|item| value_text(Some(item)))
            .collect::<Vec<_>>()
            .join(", "),
        Some(CqlValue::Int(number)) => number.to_string(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn map_entry(value: Option<&CqlValue>, key: &str) -> Option<String> {
    match value? {
        CqlValue::Map(pairs) => pairs
            .iter()
            .find(|(name, _)| value_text(Some(name)) == key)
            .map(|(_, value)| value_text(Some(value))),
        _ => None,
    }
}

fn query_error(message: String, statement: &str, base: usize) -> DbError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("syntax error")
        || lower.contains("syntaxexception")
        || lower.contains("line 1:") && lower.contains("no viable alternative")
    {
        let position = message
            .split("line ")
            .nth(1)
            .and_then(|rest| rest.split_once(':'))
            .and_then(|(line, rest)| {
                let column: usize = rest
                    .split(|c: char| !c.is_ascii_digit())
                    .next()?
                    .parse()
                    .ok()?;
                let line: usize = line.trim().parse().ok()?;
                let start = statement
                    .split_inclusive('\n')
                    .take(line.saturating_sub(1))
                    .map(str::len)
                    .sum::<usize>();
                Some(base + (start + column).min(statement.len()))
            });
        DbError::Syntax { message, position }
    } else if lower.contains("unauthorized")
        || lower.contains("not authorized")
        || lower.contains("has no") && lower.contains("permission")
    {
        DbError::PermissionDenied {
            driver: KIND.name(),
        }
    } else if lower.contains("connection broken")
        || lower.contains("broken pipe")
        || lower.contains("no connections in the pool")
    {
        DbError::Closed
    } else if lower.contains("timeout") || lower.contains("timed out") {
        DbError::Timeout {
            operation: "CQL request",
            seconds: 0,
        }
    } else {
        server(message, None)
    }
}

fn connect_error(message: &str) -> DbError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("username and/or password are incorrect")
        || lower.contains("bad credentials")
        || lower.contains("authentication") && lower.contains("fail")
    {
        DbError::AuthFailed {
            driver: KIND.name(),
        }
    } else if lower.contains("keyspace")
        && (lower.contains("does not exist") || lower.contains("not found"))
    {
        DbError::InvalidConfig(message.to_owned())
    } else {
        classify_connect_message(KIND, message)
    }
}

fn quote(name: &str) -> String {
    if !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit())
    {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

fn returns_rows(text: &str) -> bool {
    sql::returns_rows(text) || ROW_WORDS.contains(&first_word(text).as_str())
}

fn hosts(params: &ConnectParams) -> Vec<String> {
    let port = params.effective_port().unwrap_or(9042);
    params
        .host_name()
        .split(',')
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .map(|host| {
            let single_port = host.matches(':').count() == 1
                && host
                    .rsplit_once(':')
                    .is_some_and(|(_, port)| port.parse::<u16>().is_ok());
            if host.starts_with('[') {
                if host.contains("]:") {
                    host.to_owned()
                } else {
                    format!("{host}:{port}")
                }
            } else if single_port {
                host.to_owned()
            } else if host.contains(':') {
                format!("[{host}]:{port}")
            } else {
                format!("{host}:{port}")
            }
        })
        .collect()
}

impl Driver {
    pub(crate) async fn connect(params: &ConnectParams) -> Result<Self, DbError> {
        let contact_points = hosts(params);
        let mut builder = SessionBuilder::new()
            .known_nodes(&contact_points)
            .connection_timeout(params.connect_timeout.max(Duration::from_secs(1)));
        if let Some(user) = params.user_name() {
            builder = builder.user(user, params.secret().unwrap_or_default());
        }
        if flag(params, &["single_node", "contact_point_only"]).unwrap_or(false) {
            let [contact] = contact_points.as_slice() else {
                return Err(invalid("single_node needs exactly one contact point."));
            };
            let address = tokio::net::lookup_host(contact.as_str())
                .await
                .map_err(|error| classify_connect_message(KIND, &error.to_string()))?
                .next()
                .ok_or(DbError::HostNotFound {
                    driver: KIND.name(),
                })?;
            builder = builder.address_translator(std::sync::Arc::new(ContactPoint(address)));
        }
        let keyspace = params.database_name().map(str::to_owned);
        if let Some(keyspace) = &keyspace {
            builder =
                builder.use_keyspace(keyspace, keyspace.chars().any(|c| c.is_ascii_uppercase()));
        }
        if !matches!(params.ssl_mode, SslMode::Disable | SslMode::Prefer) {
            let tls_error = |error: openssl::error::ErrorStack| DbError::Tls {
                driver: KIND.name(),
                detail: error.to_string(),
            };
            let mut context = SslContextBuilder::new(SslMethod::tls_client()).map_err(tls_error)?;
            if params.ssl_mode.verifies_certificate() {
                context.set_verify(SslVerifyMode::PEER);
                match &params.ssl_ca {
                    Some(ca) => context.set_ca_file(ca).map_err(tls_error)?,
                    None if cfg!(target_os = "macos") => context
                        .set_ca_file("/etc/ssl/cert.pem")
                        .map_err(tls_error)?,
                    None => context.set_default_verify_paths().map_err(tls_error)?,
                }
            } else {
                context.set_verify(SslVerifyMode::NONE);
            }
            match (&params.ssl_cert, &params.ssl_key) {
                (Some(cert), Some(key)) => {
                    context
                        .set_certificate_file(cert, SslFiletype::PEM)
                        .map_err(tls_error)?;
                    context
                        .set_private_key_file(key, SslFiletype::PEM)
                        .map_err(tls_error)?;
                }
                (Some(_), None) | (None, Some(_)) => {
                    return Err(invalid(
                        "A client certificate needs both the certificate and the key file.",
                    ));
                }
                (None, None) => {}
            }
            builder = builder.tls_context(Some(context.build()));
        }
        let session = builder
            .build()
            .await
            .map_err(|error| connect_error(&error.to_string()))?;
        Ok(Self {
            session,
            active: Mutex::new(keyspace.clone()),
            keyspace,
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
        cql: &str,
        values: impl SerializeRow,
    ) -> Result<Vec<Vec<Option<CqlValue>>>, DbError> {
        self.check()?;
        let result = self
            .session
            .query_unpaged(cql, values)
            .await
            .map_err(|error| query_error(error.to_string(), "", 0))?;
        let Ok(rows) = result.into_rows_result() else {
            return Ok(Vec::new());
        };
        let decoded = rows
            .rows::<Row>()
            .map_err(|error| DbError::Other(error.to_string()))?
            .filter_map(Result::ok)
            .map(|row| row.columns)
            .collect();
        Ok(decoded)
    }

    async fn ensure_keyspace(&self, keyspace: Option<&str>) -> Result<(), DbError> {
        let Some(keyspace) = keyspace.filter(|name| !name.is_empty()) else {
            return Ok(());
        };
        let current = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if current.as_deref() == Some(keyspace) {
            return Ok(());
        }
        self.session
            .use_keyspace(keyspace, keyspace.chars().any(|c| c.is_ascii_uppercase()))
            .await
            .map_err(|error| query_error(error.to_string(), "", 0))?;
        *self.active.lock().unwrap_or_else(PoisonError::into_inner) = Some(keyspace.to_owned());
        Ok(())
    }

    pub(crate) fn default_schema(&self) -> &str {
        self.keyspace.as_deref().unwrap_or("system")
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    pub(crate) async fn ping(&self) -> Result<(), DbError> {
        self.rows("SELECT release_version FROM system.local", ())
            .await
            .map(drop)
    }

    pub(crate) async fn server_version(&self) -> Result<ServerVersion, DbError> {
        let release = self
            .rows("SELECT release_version FROM system.local", ())
            .await?;
        let release = value_text(
            release
                .first()
                .and_then(|row| row.first())
                .and_then(Option::as_ref),
        );
        let scylla = self
            .rows(
                "SELECT version FROM system.versions WHERE key = 'local'",
                (),
            )
            .await
            .ok();
        let scylla = scylla
            .as_ref()
            .and_then(|rows| rows.first())
            .map(|row| value_text(row.first().and_then(Option::as_ref)));
        let (raw, number) = match scylla.filter(|version| !version.is_empty()) {
            Some(version) => (format!("ScyllaDB {version} (CQL {release})"), version),
            None => (format!("Apache Cassandra {release}"), release),
        };
        let mut parsed = version::parse(KIND, &number);
        parsed.raw = raw.into();
        Ok(parsed)
    }

    pub(crate) async fn databases(&self) -> Result<Vec<String>, DbError> {
        let mut names: Vec<String> = self
            .rows("SELECT keyspace_name FROM system_schema.keyspaces", ())
            .await?
            .iter()
            .map(|row| value_text(row.first().and_then(Option::as_ref)))
            .collect();
        names.sort_by_key(|name| (SYSTEM_KEYSPACES.contains(&name.as_str()), name.clone()));
        Ok(names)
    }

    pub(crate) async fn catalog(
        &self,
        requested: Option<&str>,
    ) -> Result<Vec<RawDatabase>, DbError> {
        let names = self.databases().await?;
        let target = requested
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .or_else(|| self.keyspace.clone())
            .or_else(|| {
                names
                    .iter()
                    .find(|name| !SYSTEM_KEYSPACES.contains(&name.as_str()))
                    .cloned()
            });
        let mut content = None;
        if let Some(target) = &target {
            let key = (target.clone(),);
            let tables = self
                .rows(
                    "SELECT table_name FROM system_schema.tables WHERE keyspace_name = ?",
                    key.clone(),
                )
                .await?;
            let views = self
                .rows(
                    "SELECT view_name FROM system_schema.views WHERE keyspace_name = ?",
                    key.clone(),
                )
                .await
                .unwrap_or_default();
            let columns = self
                .rows("SELECT table_name, column_name, type, kind, position FROM system_schema.columns WHERE keyspace_name = ?", key.clone())
                .await
                .unwrap_or_default();
            let functions = self
                .rows("SELECT function_name, argument_types FROM system_schema.functions WHERE keyspace_name = ?", key)
                .await
                .unwrap_or_default();
            let mut schema = RawSchema::named(target.clone());
            for (rows, kind) in [
                (&tables, RelationKind::Table),
                (&views, RelationKind::MaterializedView),
            ] {
                for row in rows {
                    schema.relations.push(RawRelation {
                        name: value_text(row.first().and_then(Option::as_ref)),
                        kind,
                        rows: None,
                        columns: Vec::new(),
                    });
                }
            }
            schema.relations.sort_by(|a, b| a.name.cmp(&b.name));
            let mut ordered: Vec<(String, String, String, String, i64)> = columns
                .iter()
                .map(|row| {
                    let position = match row.get(4).and_then(Option::as_ref) {
                        Some(CqlValue::Int(position)) => i64::from(*position),
                        _ => 0,
                    };
                    let kind = value_text(row.get(3).and_then(Option::as_ref));
                    (
                        value_text(row.first().and_then(Option::as_ref)),
                        value_text(row.get(1).and_then(Option::as_ref)),
                        value_text(row.get(2).and_then(Option::as_ref)),
                        kind,
                        position,
                    )
                })
                .collect();
            ordered.sort_by_key(|(table, name, _, kind, position)| {
                let rank = match kind.as_str() {
                    "partition_key" => 0,
                    "clustering" => 1,
                    "static" => 2,
                    _ => 3,
                };
                (table.clone(), rank, *position, name.clone())
            });
            for (table, name, data_type, kind, _) in ordered {
                if let Some(relation) = schema
                    .relations
                    .iter_mut()
                    .find(|relation| relation.name == table)
                {
                    relation.columns.push(RawColumn {
                        name,
                        data_type,
                        primary: matches!(kind.as_str(), "partition_key" | "clustering"),
                    });
                }
            }
            for row in &functions {
                schema.routines.push(RawRoutine {
                    name: value_text(row.first().and_then(Option::as_ref)),
                    signature: value_text(row.get(1).and_then(Option::as_ref)),
                });
            }
            content = Some((target.clone(), schema));
        }
        let mut names = names;
        if let Some((target, _)) = &content
            && !names.contains(target)
        {
            names.insert(0, target.clone());
        }
        Ok(names
            .into_iter()
            .map(|name| {
                let loaded = match &content {
                    Some((target, _)) if *target == name => content
                        .take()
                        .map(|(_, schema)| DatabaseContent::Flat(schema)),
                    _ => None,
                };
                RawDatabase {
                    name,
                    content: loaded,
                }
            })
            .collect())
    }

    pub(crate) async fn structure(
        &self,
        schema: &str,
        table: &str,
    ) -> Result<TableStructure, DbError> {
        let keyspace = if schema.trim().is_empty() {
            self.default_schema().to_owned()
        } else {
            schema.trim().to_owned()
        };
        let key = (keyspace.clone(), table.to_owned());
        let tables = self
            .rows("SELECT comment, default_time_to_live, compaction FROM system_schema.tables WHERE keyspace_name = ? AND table_name = ?", key.clone())
            .await?;
        let views = if tables.is_empty() {
            self.rows("SELECT comment, base_table_name, where_clause FROM system_schema.views WHERE keyspace_name = ? AND view_name = ?", key.clone()).await?
        } else {
            Vec::new()
        };
        let (kind, info) = match (tables.first(), views.first()) {
            (Some(row), _) => (TableKind::Table, row.clone()),
            (None, Some(row)) => (TableKind::MaterializedView, row.clone()),
            (None, None) => return Err(DbError::NotFound(format!("Table `{keyspace}.{table}`"))),
        };
        let column_rows = self
            .rows("SELECT column_name, type, kind, position, clustering_order FROM system_schema.columns WHERE keyspace_name = ? AND table_name = ?", key.clone())
            .await?;
        let mut entries: Vec<(String, String, String, i64, String)> = column_rows
            .iter()
            .map(|row| {
                let position = match row.get(3).and_then(Option::as_ref) {
                    Some(CqlValue::Int(position)) => i64::from(*position),
                    _ => 0,
                };
                (
                    value_text(row.first().and_then(Option::as_ref)),
                    value_text(row.get(1).and_then(Option::as_ref)),
                    value_text(row.get(2).and_then(Option::as_ref)),
                    position,
                    value_text(row.get(4).and_then(Option::as_ref)),
                )
            })
            .collect();
        entries.sort_by_key(|(name, _, kind, position, _)| {
            let rank = match kind.as_str() {
                "partition_key" => 0,
                "clustering" => 1,
                "static" => 2,
                _ => 3,
            };
            (rank, *position, name.clone())
        });
        let partition: Vec<String> = entries
            .iter()
            .filter(|entry| entry.2 == "partition_key")
            .map(|entry| entry.0.clone())
            .collect();
        let clustering: Vec<(String, String)> = entries
            .iter()
            .filter(|entry| entry.2 == "clustering")
            .map(|entry| (entry.0.clone(), entry.4.clone()))
            .collect();
        let columns: Vec<ColumnDefinition> = entries
            .iter()
            .enumerate()
            .map(
                |(index, (name, data_type, kind, _, order))| ColumnDefinition {
                    position: u16::try_from(index + 1).unwrap_or(u16::MAX),
                    name: name.as_str().into(),
                    data_type: data_type.as_str().into(),
                    nullable: !matches!(kind.as_str(), "partition_key" | "clustering"),
                    default: None,
                    primary_key: matches!(kind.as_str(), "partition_key" | "clustering"),
                    unique: partition.len() == 1
                        && clustering.is_empty()
                        && kind == "partition_key",
                    foreign_key: None,
                    comment: match kind.as_str() {
                        "partition_key" => Some("partition key".into()),
                        "clustering" => {
                            Some(format!("clustering key ({})", order.to_ascii_uppercase()).into())
                        }
                        "static" => Some("static".into()),
                        _ => None,
                    },
                },
            )
            .collect();
        let mut indexes = vec![IndexDefinition {
            name: "PRIMARY KEY".into(),
            columns: partition
                .iter()
                .chain(clustering.iter().map(|(name, _)| name))
                .map(|name| name.as_str().into())
                .collect(),
            unique: true,
            primary: true,
            method: "partition".into(),
            size: not_applicable(),
            scans: 0,
        }];
        let index_rows = self
            .rows("SELECT index_name, kind, options FROM system_schema.indexes WHERE keyspace_name = ? AND table_name = ?", key.clone())
            .await
            .unwrap_or_default();
        let mut index_ddl = Vec::new();
        for row in &index_rows {
            let name = value_text(row.first().and_then(Option::as_ref));
            let target =
                map_entry(row.get(2).and_then(Option::as_ref), "target").unwrap_or_default();
            let class = map_entry(row.get(2).and_then(Option::as_ref), "class_name");
            index_ddl.push(match &class {
                Some(class) => format!(
                    "CREATE CUSTOM INDEX {} ON {}.{} ({target}) USING '{class}';",
                    quote(&name),
                    quote(&keyspace),
                    quote(table)
                ),
                None => format!(
                    "CREATE INDEX {} ON {}.{} ({target});",
                    quote(&name),
                    quote(&keyspace),
                    quote(table)
                ),
            });
            indexes.push(IndexDefinition {
                name: name.into(),
                columns: vec![target.into()],
                unique: false,
                primary: false,
                method: value_text(row.get(1).and_then(Option::as_ref))
                    .to_ascii_lowercase()
                    .into(),
                size: not_applicable(),
                scans: 0,
            });
        }
        let estimates = self
            .rows("SELECT partitions_count, mean_partition_size FROM system.size_estimates WHERE keyspace_name = ? AND table_name = ?", key)
            .await
            .unwrap_or_default();
        let (partitions, bytes) = estimates.iter().fold((0u64, 0u64), |(count, size), row| {
            let number = |index: usize| match row.get(index).and_then(Option::as_ref) {
                Some(CqlValue::BigInt(value)) => u64::try_from(*value).unwrap_or(0),
                _ => 0,
            };
            (count + number(0), size + number(0) * number(1))
        });
        let mut stats = empty_stats(partitions, NOT_APPLICABLE);
        if bytes > 0 {
            stats.total_size = crate::format::pretty_size(bytes).into();
        }
        let comment = value_text(info.first().and_then(Option::as_ref));
        let ddl = match kind {
            TableKind::MaterializedView => format!(
                "CREATE MATERIALIZED VIEW {}.{} AS\n    SELECT * FROM {}.{}\n    WHERE {}\n    PRIMARY KEY ({});",
                quote(&keyspace),
                quote(table),
                quote(&keyspace),
                quote(&value_text(info.get(1).and_then(Option::as_ref))),
                value_text(info.get(2).and_then(Option::as_ref)),
                primary_key(&partition, &clustering)
            ),
            _ => render_table(
                &keyspace,
                table,
                &entries,
                &partition,
                &clustering,
                &comment,
                &index_ddl,
            ),
        };
        Ok(TableStructure {
            connection: ConnectionId(0),
            schema: keyspace.into(),
            name: table.into(),
            kind,
            owner: not_applicable(),
            comment: (!comment.is_empty()).then(|| comment.into()),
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
        let keyspace = schema
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(self.default_schema())
            .to_owned();
        Ok(self
            .rows("SELECT column_name FROM system_schema.columns WHERE keyspace_name = ? AND table_name = ?", (keyspace, table.to_owned()))
            .await?
            .iter()
            .map(|row| value_text(row.first().and_then(Option::as_ref)))
            .collect())
    }

    pub(crate) async fn explain(&self, _cql: &str) -> Result<Plan, DbError> {
        Err(DbError::Other(String::from(
            "CQL has no query plans; use TRACING ON in cqlsh to inspect a request.",
        )))
    }

    pub(crate) async fn session(&self) -> Result<Conn, DbError> {
        self.check()?;
        Ok(Conn {
            keyspace: self.keyspace.clone(),
        })
    }

    async fn run_one(
        &self,
        text: &str,
        base: usize,
        limit: Option<usize>,
    ) -> Result<Output, DbError> {
        let page = limit.map_or(MAX_PAGE, |limit| (limit + 1).min(MAX_PAGE));
        let statement = CqlStatement::new(text).with_page_size(i32::try_from(page).unwrap_or(5000));
        let mut paging = PagingState::start();
        let mut table: Option<Table> = None;
        loop {
            let (result, next) = self
                .session
                .query_single_page(statement.clone(), (), paging)
                .await
                .map_err(|error| query_error(error.to_string(), text, base))?;
            let Ok(rows) = result.into_rows_result() else {
                return Ok(Output::Affected(0));
            };
            let current = table.get_or_insert_with(|| {
                let columns = rows
                    .column_specs()
                    .iter()
                    .map(|spec| {
                        let name = type_name(spec.typ());
                        let ty = column_type(&name);
                        column(spec.name(), name, ty)
                    })
                    .collect();
                Table::new(columns, limit)
            });
            for row in rows
                .rows::<Row>()
                .map_err(|error| DbError::Other(error.to_string()))?
            {
                let row = row.map_err(|error| DbError::Other(error.to_string()))?;
                if !current.push(
                    row.columns
                        .iter()
                        .map(|value| cell(value.as_ref()))
                        .collect(),
                ) {
                    return Ok(table
                        .map(|table| table.into_output(text, Duration::ZERO))
                        .unwrap_or(Output::Affected(0)));
                }
            }
            match next {
                PagingStateResponse::HasMorePages { state } => paging = state,
                _ => break,
            }
        }
        Ok(table.map_or(Output::Affected(0), |table| {
            table.into_output(text, Duration::ZERO)
        }))
    }

    pub(crate) async fn execute(
        &self,
        mut session: Option<&mut Conn>,
        script: &str,
        options: &ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<ScriptRun, DbError> {
        self.check()?;
        let statements = sql::split_statements_for(KIND, script);
        let mut current = options
            .database
            .clone()
            .filter(|name| !name.trim().is_empty())
            .or_else(|| session.as_ref().and_then(|conn| conn.keyspace.clone()))
            .or_else(|| self.keyspace.clone());
        let check = sql_read_only_check(ROW_WORDS, &[]);
        let check: &ReadOnlyCheck = &check;
        let limit = options.row_limit;
        let mut runner = Runner::new(&statements, options, cancel, Some(check))?;
        while let Some(statement) = runner.next() {
            let started = Instant::now();
            let finished: Option<Result<Step, DbError>> = cancellable(cancel, async {
                let text = statement.executable();
                if first_word(text) == "use" {
                    let name = text.trim()[3..].trim().trim_matches('"').to_owned();
                    self.ensure_keyspace(Some(&name)).await?;
                    current = Some(name.clone());
                    if let Some(conn) = session.as_deref_mut() {
                        conn.keyspace = Some(name.clone());
                    }
                    return Ok(Step::one(Output::Affected(0)).with_notices(vec![Notice {
                        level: NoticeLevel::Note,
                        code: None,
                        message: format!("Using keyspace {name}.").into(),
                    }]));
                }
                self.ensure_keyspace(current.as_deref()).await?;
                let output = self
                    .run_one(
                        text,
                        statement.span.start,
                        if returns_rows(text) { limit } else { None },
                    )
                    .await?;
                Ok(Step::one(output))
            })
            .await;
            runner.record(&statement, started.elapsed(), finished);
        }
        Ok(runner.finish())
    }
}

fn primary_key(partition: &[String], clustering: &[(String, String)]) -> String {
    let partition_part = match partition {
        [single] => quote(single),
        many => format!(
            "({})",
            many.iter()
                .map(|name| quote(name))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    std::iter::once(partition_part)
        .chain(clustering.iter().map(|(name, _)| quote(name)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn render_table(
    keyspace: &str,
    table: &str,
    entries: &[(String, String, String, i64, String)],
    partition: &[String],
    clustering: &[(String, String)],
    comment: &str,
    indexes: &[String],
) -> String {
    let mut lines: Vec<String> = entries
        .iter()
        .map(|(name, data_type, kind, _, _)| {
            if kind == "static" {
                format!("    {} {data_type} static", quote(name))
            } else {
                format!("    {} {data_type}", quote(name))
            }
        })
        .collect();
    lines.push(format!(
        "    PRIMARY KEY ({})",
        primary_key(partition, clustering)
    ));
    let mut options = Vec::new();
    if clustering
        .iter()
        .any(|(_, order)| !order.is_empty() && order != "none")
    {
        options.push(format!(
            "CLUSTERING ORDER BY ({})",
            clustering
                .iter()
                .map(|(name, order)| format!("{} {}", quote(name), order.to_ascii_uppercase()))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !comment.is_empty() {
        options.push(format!("comment = '{}'", comment.replace('\'', "''")));
    }
    let mut out = format!(
        "CREATE TABLE {}.{} (\n{}\n)",
        quote(keyspace),
        quote(table),
        lines.join(",\n")
    );
    if !options.is_empty() {
        out.push_str(&format!(" WITH {}", options.join("\n    AND ")));
    }
    out.push(';');
    for index in indexes {
        out.push('\n');
        out.push_str(index);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cql_types_map_to_domain_types() {
        let cases = [
            ("int", ColumnType::Integer),
            ("bigint", ColumnType::BigInt),
            ("counter", ColumnType::BigInt),
            ("decimal", ColumnType::Decimal),
            ("timeuuid", ColumnType::Uuid),
            ("timestamp", ColumnType::Timestamp),
            ("frozen<list<text>>", ColumnType::Json),
            ("map<text, int>", ColumnType::Json),
            ("boolean", ColumnType::Boolean),
            ("text", ColumnType::Text),
            ("inet", ColumnType::Text),
        ];
        for (name, expected) in cases {
            assert_eq!(column_type(name), expected, "{name}");
        }
    }

    #[test]
    fn tables_render_with_compound_keys_and_clustering_order() {
        let entries = vec![
            (
                String::from("tenant"),
                String::from("uuid"),
                String::from("partition_key"),
                0,
                String::from("none"),
            ),
            (
                String::from("day"),
                String::from("date"),
                String::from("partition_key"),
                1,
                String::from("none"),
            ),
            (
                String::from("ts"),
                String::from("timestamp"),
                String::from("clustering"),
                0,
                String::from("desc"),
            ),
            (
                String::from("plan"),
                String::from("text"),
                String::from("static"),
                -1,
                String::from("none"),
            ),
            (
                String::from("Payload"),
                String::from("blob"),
                String::from("regular"),
                -1,
                String::from("none"),
            ),
        ];
        let ddl = render_table(
            "metrics",
            "events",
            &entries,
            &[String::from("tenant"), String::from("day")],
            &[(String::from("ts"), String::from("desc"))],
            "raw events",
            &[String::from(
                "CREATE INDEX events_plan ON metrics.events (plan);",
            )],
        );
        assert_eq!(
            ddl,
            "CREATE TABLE metrics.events (\n    tenant uuid,\n    day date,\n    ts timestamp,\n    plan text static,\n    \"Payload\" blob,\n    PRIMARY KEY ((tenant, day), ts)\n) WITH CLUSTERING ORDER BY (ts DESC)\n    AND comment = 'raw events';\nCREATE INDEX events_plan ON metrics.events (plan);"
        );
    }

    #[test]
    fn contact_points_get_the_default_port() {
        let mut params = ConnectParams::new(DriverKind::Cassandra);
        params.host = String::from("n1, n2:9142,::1");
        assert_eq!(hosts(&params), ["n1:9042", "n2:9142", "[::1]:9042"]);
    }

    #[test]
    fn syntax_errors_point_at_the_reported_column() {
        let error = query_error(
            String::from(
                "Database returned an error: The submitted query has a syntax error, Error message: line 1:7 no viable alternative at input 'FORM'",
            ),
            "SELECT FORM t",
            10,
        );
        assert_eq!(error.position(), Some(17));
        assert!(matches!(
            query_error(
                String::from("Unauthorized: User x has no SELECT permission"),
                "",
                0
            ),
            DbError::PermissionDenied { .. }
        ));
    }
}
