mod batch;
mod ddl;
mod types;

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use domain::{
    ColumnDefinition, ConnectionId, ConstraintDefinition, ConstraintKind, DriverKind,
    ForeignKeyDefinition, IndexDefinition, TableKind, TableStructure, TriggerDefinition,
    TriggerTiming,
};
use futures::TryStreamExt;
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, QueryItem, SqlBrowser};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use self::{
    batch::{first_write_word, line_offset, split_batches},
    types::{cell, cell_text, column_type, type_label, wire_name},
};
use crate::{
    cancel::CancelToken,
    catalog::model::{
        DatabaseContent, RawColumn, RawDatabase, RawRelation, RawRoutine, RawSchema, RawSequence,
        RelationKind,
    },
    error::{DbError, classify_connect_message},
    execute::ScriptRun,
    explain::Plan,
    format::pretty_size,
    native::{
        common::{
            ReadOnlyCheck, Runner, Step, Table, cancellable, column, flag, invalid, not_applicable,
            opt, plan_from_text,
        },
        pool::Pool,
    },
    outcome::{ExecuteOptions, Notice, NoticeLevel, Output},
    params::{ConnectParams, SslMode},
    sql::{self, Statement},
    structure::common::{
        NOT_APPLICABLE, empty_stats, link_keys, referential_action, unique_constraint,
    },
    version::ServerVersion,
};

const KIND: DriverKind = DriverKind::SqlServer;
const POOL_SIZE: usize = 3;
const DRAIN_ROWS: usize = 200_000;
const PAGE: u64 = 8192;
const READ_ONLY_BLOCKED: &[&str] = &[
    "xp_cmdshell",
    "sp_configure",
    "openrowset",
    "opendatasource",
    "openquery",
];

type Tds = Client<Compat<TcpStream>>;
type IndexColumns = (Vec<String>, Vec<String>, Vec<Option<String>>);

pub(crate) struct Driver {
    config: Config,
    named: bool,
    via: Option<u16>,
    pool: Pool<Tds>,
    database: Option<String>,
}

pub(crate) struct Conn {
    client: Tds,
}

fn bracket(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

fn literal(value: &str) -> String {
    format!("N'{}'", value.replace('\'', "''"))
}

fn query_error(error: tiberius::error::Error, statement: &str, base: usize) -> DbError {
    use tiberius::error::Error;
    match error {
        Error::Server(token) => {
            let message = token.message().to_owned();
            let position = (token.line() > 0 && !statement.is_empty())
                .then(|| base + line_offset(statement, token.line()));
            match token.code() {
                102 | 105 | 156 | 170 | 4145 => DbError::Syntax { message, position },
                18456 => DbError::AuthFailed {
                    driver: KIND.name(),
                },
                229 | 230 | 262 | 297 | 300 | 916 => DbError::PermissionDenied {
                    driver: KIND.name(),
                },
                3906 | 3908 | 3910 | 978 => DbError::ReadOnlyRejected(message),
                3980 | 3617 => DbError::Cancelled,
                code => DbError::Server {
                    code: Some(code.to_string()),
                    message,
                    detail: None,
                    hint: None,
                    position,
                },
            }
        }
        Error::Io { .. } => DbError::Closed,
        Error::Tls(detail) => DbError::Tls {
            driver: KIND.name(),
            detail,
        },
        other => DbError::Other(other.to_string()),
    }
}

fn connect_error(error: tiberius::error::Error) -> DbError {
    use tiberius::error::Error;
    match error {
        Error::Server(token) if token.code() == 18456 => DbError::AuthFailed {
            driver: KIND.name(),
        },
        Error::Server(token) if token.code() == 4060 => {
            DbError::InvalidConfig(token.message().to_owned())
        }
        Error::Tls(detail) => DbError::Tls {
            driver: KIND.name(),
            detail,
        },
        Error::Io { message, .. } => classify_connect_message(KIND, &message),
        other => classify_connect_message(KIND, &other.to_string()),
    }
}

pub(crate) fn build_config(params: &ConnectParams) -> Result<(Config, bool), DbError> {
    let mut config = Config::new();
    let raw_host = params.host_name();
    let (host, instance) = match raw_host.split_once('\\') {
        Some((host, instance)) => (host, Some(instance.to_owned())),
        None => (
            raw_host,
            opt(params, &["instance", "instance_name"]).map(str::to_owned),
        ),
    };
    config.host(host);
    match (params.port, &instance) {
        (Some(port), _) => config.port(port),
        (None, Some(_)) => {}
        (None, None) => config.port(params.effective_port().unwrap_or(1433)),
    }
    if let Some(instance) = &instance {
        config.instance_name(instance);
    }
    if let Some(database) = params.database_name() {
        config.database(database);
    }
    if let Some(name) = params
        .application_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        config.application_name(name);
    }
    match (
        opt(params, &["access_token", "aad_token"]),
        params.user_name(),
    ) {
        (Some(token), _) => config.authentication(AuthMethod::aad_token(token)),
        (None, Some(user)) => config.authentication(AuthMethod::sql_server(
            user,
            params.secret().unwrap_or_default(),
        )),
        (None, None) => {
            return Err(invalid(
                "SQL Server needs a user name (SQL authentication) or an access_token option.",
            ));
        }
    }
    let strict =
        opt(params, &["encrypt"]).is_some_and(|value| value.eq_ignore_ascii_case("strict"));
    let trust = flag(
        params,
        &["trust_server_certificate", "trustservercertificate"],
    );
    let level = match params.ssl_mode {
        _ if strict => EncryptionLevel::Strict,
        SslMode::Disable => EncryptionLevel::NotSupported,
        SslMode::Prefer => EncryptionLevel::Off,
        SslMode::Require | SslMode::VerifyCa | SslMode::VerifyFull => EncryptionLevel::Required,
    };
    config.encryption(level);
    let lenient = matches!(params.ssl_mode, SslMode::Prefer | SslMode::Require);
    match (&params.ssl_ca, trust) {
        (_, Some(true)) => config.trust_cert(),
        (Some(ca), _) if params.ssl_mode.verifies_certificate() => {
            config.trust_cert_ca(ca.display().to_string());
        }
        _ if lenient => config.trust_cert(),
        _ => {}
    }
    if let (Some(cert), Some(key)) = (&params.ssl_cert, &params.ssl_key) {
        config.client_certificate(cert.clone(), key.clone());
    }
    if params.read_only {
        config.readonly(true);
    }
    config.handshake_timeout(Some(params.connect_timeout.max(Duration::from_secs(1))));
    Ok((config, instance.is_some()))
}

async fn open(config: &Config, named: bool, via: Option<u16>) -> Result<Tds, DbError> {
    let mut config = config.clone();
    let mut named = named;
    let mut via = via;
    for _ in 0..2 {
        let tcp = if let Some(port) = via.take() {
            TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
                .await
                .map_err(|error| classify_connect_message(KIND, &error.to_string()))?
        } else if named {
            TcpStream::connect_named(&config)
                .await
                .map_err(connect_error)?
        } else {
            TcpStream::connect(config.get_addr())
                .await
                .map_err(|error| classify_connect_message(KIND, &error.to_string()))?
        };
        let _ = tcp.set_nodelay(true);
        match Client::connect(config.clone(), tcp.compat_write()).await {
            Ok(client) => return Ok(client),
            Err(tiberius::error::Error::Routing { host, port }) => {
                named = false;
                config.host(&host);
                config.port(port);
            }
            Err(error) => return Err(connect_error(error)),
        }
    }
    Err(DbError::Other(String::from(
        "SQL Server redirected the connection too many times.",
    )))
}

fn columns_of(columns: &[tiberius::Column]) -> Vec<crate::result::ColumnInfo> {
    columns
        .iter()
        .map(|item| {
            let name = wire_name(item.column_type());
            column(item.name(), name, column_type(name))
        })
        .collect()
}

pub(crate) struct BatchOutput {
    tables: Vec<Table>,
    broken: bool,
}

async fn run_batch(
    client: &mut Tds,
    sql: &str,
    base: usize,
    limit: Option<usize>,
) -> Result<BatchOutput, DbError> {
    let mut tables: Vec<Table> = Vec::new();
    let mut drained = 0usize;
    let mut abandoned = false;
    {
        let mut stream = client
            .simple_query(sql)
            .await
            .map_err(|error| query_error(error, sql, base))?;
        while let Some(item) = stream
            .try_next()
            .await
            .map_err(|error| query_error(error, sql, base))?
        {
            match item {
                QueryItem::Metadata(meta) => {
                    tables.push(Table::new(columns_of(meta.columns()), limit))
                }
                QueryItem::Row(row) => {
                    if tables.is_empty() {
                        tables.push(Table::new(columns_of(row.columns()), limit));
                    }
                    let Some(table) = tables.last_mut() else {
                        continue;
                    };
                    if table.is_full() {
                        table.mark_truncated();
                        drained += 1;
                        if drained > DRAIN_ROWS {
                            abandoned = true;
                            break;
                        }
                        continue;
                    }
                    table.push(row.cells().map(|(_, data)| cell(data)).collect());
                }
            }
        }
    }
    let broken = abandoned && client.cancel_query().await.is_err();
    Ok(BatchOutput { tables, broken })
}

async fn scalar_rows(client: &mut Tds, sql: &str) -> Result<Vec<Vec<Option<String>>>, DbError> {
    let mut rows = Vec::new();
    let mut stream = client
        .simple_query(sql)
        .await
        .map_err(|error| query_error(error, "", 0))?;
    while let Some(item) = stream
        .try_next()
        .await
        .map_err(|error| query_error(error, "", 0))?
    {
        if let QueryItem::Row(row) = item {
            rows.push(row.cells().map(|(_, data)| cell_text(data)).collect());
        }
    }
    Ok(rows)
}

fn text(row: &[Option<String>], index: usize) -> String {
    row.get(index).cloned().flatten().unwrap_or_default()
}

fn number(row: &[Option<String>], index: usize) -> i64 {
    row.get(index)
        .cloned()
        .flatten()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn flag_at(row: &[Option<String>], index: usize) -> bool {
    matches!(
        row.get(index).cloned().flatten().as_deref(),
        Some("1" | "true")
    )
}

const READ_ONLY_STARTS: &[&str] = &["select", "with", "declare", "set", "print", "use"];
const READ_ONLY_CALLS: &[&str] = &["sp_executesql", "xp_", "exec", "execute"];

fn read_only_check(statement: &str) -> Option<DbError> {
    let lower = statement.to_ascii_lowercase();
    let bare: String = lower
        .chars()
        .filter(|ch| !matches!(ch, '[' | ']' | '"'))
        .collect();
    if let Some(term) = READ_ONLY_BLOCKED
        .iter()
        .copied()
        .find(|term| lower.contains(term) || bare.contains(term))
    {
        return Some(DbError::ReadOnlyBlocked { term });
    }
    let words: Vec<&str> = sql::strip_leading_comments(&bare)
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    let starts = words
        .first()
        .is_some_and(|first| READ_ONLY_STARTS.contains(first));
    let calls = words.iter().any(|word| {
        READ_ONLY_CALLS
            .iter()
            .any(|call| word == call || (call.ends_with('_') && word.starts_with(call)))
    });
    if !starts || calls {
        return Some(DbError::ReadOnlyStatement);
    }
    if let Some(term) = sql::read_only_blocked_term(statement) {
        return Some(DbError::ReadOnlyBlocked { term });
    }
    first_write_word(statement).map(|_| DbError::ReadOnlyStatement)
}

impl Driver {
    pub(crate) async fn connect(params: &ConnectParams) -> Result<Self, DbError> {
        let (config, named) = build_config(params)?;
        let via = params.tunnel_port;
        let first = open(&config, named, via).await?;
        let pool = Pool::new(POOL_SIZE);
        pool.seed(first);
        Ok(Self {
            config,
            named,
            via,
            pool,
            database: params.database_name().map(str::to_owned),
        })
    }

    async fn lease(&self) -> Result<crate::native::pool::Lease<'_, Tds>, DbError> {
        self.pool
            .acquire(|| open(&self.config, self.named, self.via))
            .await
    }

    async fn rows(&self, sql: &str) -> Result<Vec<Vec<Option<String>>>, DbError> {
        let mut lease = self.lease().await?;
        let result = scalar_rows(&mut lease, sql).await;
        lease.settle(matches!(result, Err(DbError::Closed)));
        result
    }

    pub(crate) fn default_schema(&self) -> &str {
        "dbo"
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.pool.is_closed()
    }

    pub(crate) async fn close(&self) {
        for client in self.pool.close() {
            let _ = tokio::time::timeout(Duration::from_secs(2), client.close()).await;
        }
    }

    pub(crate) async fn ping(&self) -> Result<(), DbError> {
        self.rows("SELECT 1").await.map(drop)
    }

    pub(crate) async fn server_version(&self) -> Result<ServerVersion, DbError> {
        let rows = self
            .rows("SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)), @@VERSION, CAST(SERVERPROPERTY('Edition') AS nvarchar(128))")
            .await?;
        let row = rows.first().cloned().unwrap_or_default();
        let raw = text(&row, 1);
        let first_line = raw.lines().next().unwrap_or_default().trim().to_owned();
        let edition = text(&row, 2);
        Ok(ServerVersion {
            product: KIND,
            version: text(&row, 0).into(),
            raw: if edition.is_empty() {
                first_line
            } else {
                format!("{first_line} · {edition}")
            }
            .into(),
        })
    }

    async fn current_database(&self) -> Result<String, DbError> {
        Ok(self
            .rows("SELECT DB_NAME()")
            .await?
            .first()
            .map(|row| text(row, 0))
            .unwrap_or_default())
    }

    pub(crate) async fn databases(&self) -> Result<Vec<String>, DbError> {
        Ok(self
            .rows("SELECT name FROM sys.databases WHERE HAS_DBACCESS(name) = 1 ORDER BY CASE WHEN database_id <= 4 THEN 1 ELSE 0 END, name")
            .await?
            .iter()
            .map(|row| text(row, 0))
            .collect())
    }

    async fn load_database(&self, database: &str) -> Result<Vec<RawSchema>, DbError> {
        let db = bracket(database);
        let schemas = self
            .rows(&format!(
                "SELECT s.name FROM {db}.sys.schemas s WHERE s.schema_id < 16384 AND s.name NOT IN ('sys', 'INFORMATION_SCHEMA', 'guest') ORDER BY CASE WHEN s.name = 'dbo' THEN 0 ELSE 1 END, s.name"
            ))
            .await?;
        let mut tree: Vec<RawSchema> = schemas
            .iter()
            .map(|row| RawSchema::named(text(row, 0)))
            .collect();
        let slot = |tree: &mut Vec<RawSchema>, name: &str| -> usize {
            match tree.iter().position(|schema| schema.name == name) {
                Some(index) => index,
                None => {
                    tree.push(RawSchema::named(name));
                    tree.len() - 1
                }
            }
        };
        let relations = self
            .rows(&format!(
                "SELECT s.name, o.name, o.type, CAST(p.row_count AS bigint) FROM {db}.sys.objects o \
                 JOIN {db}.sys.schemas s ON s.schema_id = o.schema_id \
                 LEFT JOIN (SELECT object_id, SUM(rows) AS row_count FROM {db}.sys.partitions WHERE index_id IN (0, 1) GROUP BY object_id) p ON p.object_id = o.object_id \
                 WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0 ORDER BY s.name, o.name"
            ))
            .await?;
        let mut index: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
        for row in &relations {
            let schema = slot(&mut tree, &text(row, 0));
            let kind = if text(row, 2).trim() == "V" {
                RelationKind::View
            } else {
                RelationKind::Table
            };
            index.insert(
                (text(row, 0), text(row, 1)),
                (schema, tree[schema].relations.len()),
            );
            tree[schema].relations.push(RawRelation {
                name: text(row, 1),
                kind,
                rows: (kind == RelationKind::Table)
                    .then(|| u64::try_from(number(row, 3)).ok())
                    .flatten(),
                columns: Vec::new(),
            });
        }
        let columns = self
            .rows(&format!(
                "SELECT s.name, o.name, c.name, t.name, CAST(c.max_length AS int), CAST(c.precision AS int), CAST(c.scale AS int), \
                 CASE WHEN ic.column_id IS NULL THEN 0 ELSE 1 END \
                 FROM {db}.sys.columns c JOIN {db}.sys.objects o ON o.object_id = c.object_id \
                 JOIN {db}.sys.schemas s ON s.schema_id = o.schema_id \
                 JOIN {db}.sys.types t ON t.user_type_id = c.user_type_id \
                 LEFT JOIN {db}.sys.indexes i ON i.object_id = o.object_id AND i.is_primary_key = 1 \
                 LEFT JOIN {db}.sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id AND ic.column_id = c.column_id \
                 WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0 ORDER BY s.name, o.name, c.column_id"
            ))
            .await
            .unwrap_or_default();
        for row in &columns {
            if let Some((schema, relation)) = index.get(&(text(row, 0), text(row, 1))) {
                tree[*schema].relations[*relation].columns.push(RawColumn {
                    name: text(row, 2),
                    data_type: type_label(
                        &text(row, 3),
                        number(row, 4),
                        number(row, 5),
                        number(row, 6),
                    ),
                    primary: flag_at(row, 7),
                });
            }
        }
        let routines = self
            .rows(&format!(
                "SELECT s.name, o.name, o.object_id FROM {db}.sys.objects o JOIN {db}.sys.schemas s ON s.schema_id = o.schema_id \
                 WHERE o.type IN ('P', 'PC', 'FN', 'IF', 'TF', 'FS', 'FT', 'X') AND o.is_ms_shipped = 0 ORDER BY s.name, o.name"
            ))
            .await
            .unwrap_or_default();
        let parameters = self
            .rows(&format!(
                "SELECT p.object_id, p.name, t.name, CAST(p.max_length AS int), CAST(p.precision AS int), CAST(p.scale AS int) \
                 FROM {db}.sys.parameters p JOIN {db}.sys.types t ON t.user_type_id = p.user_type_id \
                 WHERE p.parameter_id > 0 ORDER BY p.object_id, p.parameter_id"
            ))
            .await
            .unwrap_or_default();
        let mut signatures: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in &parameters {
            signatures.entry(text(row, 0)).or_default().push(format!(
                "{} {}",
                text(row, 1),
                type_label(
                    &text(row, 2),
                    number(row, 3),
                    number(row, 4),
                    number(row, 5)
                )
            ));
        }
        for row in &routines {
            let schema = slot(&mut tree, &text(row, 0));
            tree[schema].routines.push(RawRoutine {
                name: text(row, 1),
                signature: signatures
                    .get(&text(row, 2))
                    .map(|parts| parts.join(", "))
                    .unwrap_or_default(),
            });
        }
        let sequences = self
            .rows(&format!(
                "SELECT s.name, q.name, t.name FROM {db}.sys.sequences q JOIN {db}.sys.schemas s ON s.schema_id = q.schema_id \
                 JOIN {db}.sys.types t ON t.user_type_id = q.user_type_id ORDER BY s.name, q.name"
            ))
            .await
            .unwrap_or_default();
        for row in &sequences {
            let schema = slot(&mut tree, &text(row, 0));
            tree[schema].sequences.push(RawSequence {
                name: text(row, 1),
                data_type: text(row, 2),
            });
        }
        Ok(tree)
    }

    pub(crate) async fn catalog(
        &self,
        requested: Option<&str>,
    ) -> Result<Vec<RawDatabase>, DbError> {
        let current = self.current_database().await?;
        let target = requested
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or(current);
        let mut names = self.databases().await.unwrap_or_default();
        if !names.contains(&target) {
            names.insert(0, target.clone());
        }
        let mut schemas = Some(self.load_database(&target).await?);
        Ok(names
            .into_iter()
            .map(|name| {
                let content = (name == target)
                    .then(|| schemas.take().map(DatabaseContent::Schemas))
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
        let (database, schema) = match schema.split_once('.') {
            Some((database, schema)) if !database.is_empty() => (Some(database), schema),
            _ => (None, schema),
        };
        let schema = if schema.trim().is_empty() {
            "dbo"
        } else {
            schema.trim()
        };
        let prefix = database
            .map(|name| format!("{}.", bracket(name)))
            .unwrap_or_default();
        let found = self
            .rows(&format!(
                "SELECT o.object_id, o.type, m.definition, ISNULL(USER_NAME(OBJECTPROPERTY(o.object_id, 'OwnerId')), ''), CAST(ep.value AS nvarchar(4000)) \
                 FROM {prefix}sys.objects o JOIN {prefix}sys.schemas s ON s.schema_id = o.schema_id \
                 LEFT JOIN {prefix}sys.sql_modules m ON m.object_id = o.object_id \
                 LEFT JOIN {prefix}sys.extended_properties ep ON ep.major_id = o.object_id AND ep.minor_id = 0 AND ep.class = 1 AND ep.name = 'MS_Description' \
                 WHERE s.name = {} AND o.name = {} AND o.type IN ('U', 'V')",
                literal(schema),
                literal(table)
            ))
            .await?;
        let row = found
            .first()
            .ok_or_else(|| DbError::NotFound(format!("Table `{schema}.{table}`")))?;
        let id = text(row, 0);
        let kind = if text(row, 1).trim() == "V" {
            TableKind::View
        } else {
            TableKind::Table
        };
        let definition = text(row, 2);
        let owner = text(row, 3);
        let comment = row.get(4).cloned().flatten();
        let column_rows = self
            .rows(&format!(
                "SELECT c.column_id, c.name, t.name, CAST(c.max_length AS int), CAST(c.precision AS int), CAST(c.scale AS int), c.is_nullable, dc.definition, \
                 c.is_identity, CAST(idc.seed_value AS nvarchar(64)), CAST(idc.increment_value AS nvarchar(64)), cc.definition, CAST(ep.value AS nvarchar(4000)) \
                 FROM {prefix}sys.columns c JOIN {prefix}sys.types t ON t.user_type_id = c.user_type_id \
                 LEFT JOIN {prefix}sys.default_constraints dc ON dc.parent_object_id = c.object_id AND dc.parent_column_id = c.column_id \
                 LEFT JOIN {prefix}sys.identity_columns idc ON idc.object_id = c.object_id AND idc.column_id = c.column_id \
                 LEFT JOIN {prefix}sys.computed_columns cc ON cc.object_id = c.object_id AND cc.column_id = c.column_id \
                 LEFT JOIN {prefix}sys.extended_properties ep ON ep.major_id = c.object_id AND ep.minor_id = c.column_id AND ep.class = 1 AND ep.name = 'MS_Description' \
                 WHERE c.object_id = {id} ORDER BY c.column_id"
            ))
            .await?;
        let mut ddl_columns = Vec::new();
        let mut columns: Vec<ColumnDefinition> = column_rows
            .iter()
            .map(|row| {
                let data_type = type_label(
                    &text(row, 2),
                    number(row, 3),
                    number(row, 4),
                    number(row, 5),
                );
                let identity = flag_at(row, 8).then(|| (text(row, 9), text(row, 10)));
                let computed = row.get(11).cloned().flatten();
                let default = row.get(7).cloned().flatten();
                ddl_columns.push(ddl::Column {
                    name: text(row, 1),
                    data_type: data_type.clone(),
                    nullable: flag_at(row, 6),
                    default: default.clone(),
                    identity: identity.clone(),
                    computed: computed.clone(),
                });
                ColumnDefinition {
                    position: u16::try_from(number(row, 0)).unwrap_or(0),
                    name: text(row, 1).into(),
                    data_type: data_type.into(),
                    nullable: flag_at(row, 6),
                    default: default
                        .or_else(|| identity.map(|(seed, step)| format!("IDENTITY({seed},{step})")))
                        .or_else(|| computed.map(|expression| format!("AS {expression}")))
                        .map(Into::into),
                    primary_key: false,
                    unique: false,
                    foreign_key: None,
                    comment: row.get(12).cloned().flatten().map(Into::into),
                }
            })
            .collect();
        let index_rows = self
            .rows(&format!(
                "SELECT i.index_id, i.name, i.is_unique, i.is_primary_key, i.is_unique_constraint, i.type_desc, c.name, ic.is_included_column, i.filter_definition \
                 FROM {prefix}sys.indexes i JOIN {prefix}sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
                 JOIN {prefix}sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
                 WHERE i.object_id = {id} AND i.name IS NOT NULL ORDER BY i.index_id, ic.is_included_column, ic.key_ordinal, ic.index_column_id"
            ))
            .await
            .unwrap_or_default();
        let sizes = self
            .rows(&format!(
                "SELECT p.index_id, SUM(a.total_pages), SUM(a.used_pages), SUM(a.data_pages) FROM {prefix}sys.partitions p \
                 JOIN {prefix}sys.allocation_units a ON a.container_id = p.partition_id WHERE p.object_id = {id} GROUP BY p.index_id"
            ))
            .await
            .unwrap_or_default();
        let usage = self
            .rows(&format!(
                "SELECT index_id, user_seeks + user_scans + user_lookups FROM sys.dm_db_index_usage_stats WHERE database_id = DB_ID({}) AND object_id = {id}",
                database.map_or_else(|| String::from("DB_NAME()"), literal)
            ))
            .await
            .unwrap_or_default();
        let mut grouped: BTreeMap<i64, IndexColumns> = BTreeMap::new();
        for row in &index_rows {
            let entry = grouped
                .entry(number(row, 0))
                .or_insert_with(|| (Vec::new(), Vec::new(), row.clone()));
            if flag_at(row, 7) {
                entry.1.push(text(row, 6));
            } else {
                entry.0.push(text(row, 6));
            }
        }
        let mut indexes = Vec::new();
        let mut constraints = Vec::new();
        let mut ddl_indexes = Vec::new();
        for (index_id, (keys, included, row)) in &grouped {
            let pages = sizes
                .iter()
                .find(|size| number(size, 0) == *index_id)
                .map(|size| u64::try_from(number(size, 2)).unwrap_or(0) * PAGE);
            let name = text(row, 1);
            let definition = IndexDefinition {
                name: name.as_str().into(),
                columns: keys.iter().map(|key| Arc::from(key.as_str())).collect(),
                unique: flag_at(row, 2),
                primary: flag_at(row, 3),
                method: text(row, 5).to_ascii_lowercase().into(),
                size: pages.map_or_else(not_applicable, |bytes| pretty_size(bytes).into()),
                scans: usage
                    .iter()
                    .find(|stat| number(stat, 0) == *index_id)
                    .map_or(0, |stat| u64::try_from(number(stat, 1)).unwrap_or(0)),
            };
            if flag_at(row, 4) {
                constraints.push(unique_constraint(&name, &definition.columns));
            }
            ddl_indexes.push(ddl::Index {
                name,
                columns: keys.clone(),
                included: included.clone(),
                unique: flag_at(row, 2),
                primary: flag_at(row, 3),
                constraint: flag_at(row, 4),
                kind: text(row, 5),
                filter: row.get(8).cloned().flatten(),
            });
            indexes.push(definition);
        }
        let fk_rows = self
            .rows(&format!(
                "SELECT fk.name, pc.name, rs.name, rt.name, rc.name, fk.delete_referential_action_desc, fk.update_referential_action_desc \
                 FROM {prefix}sys.foreign_keys fk JOIN {prefix}sys.foreign_key_columns fkc ON fkc.constraint_object_id = fk.object_id \
                 JOIN {prefix}sys.columns pc ON pc.object_id = fkc.parent_object_id AND pc.column_id = fkc.parent_column_id \
                 JOIN {prefix}sys.objects rt ON rt.object_id = fkc.referenced_object_id JOIN {prefix}sys.schemas rs ON rs.schema_id = rt.schema_id \
                 JOIN {prefix}sys.columns rc ON rc.object_id = fkc.referenced_object_id AND rc.column_id = fkc.referenced_column_id \
                 WHERE fk.parent_object_id = {id} ORDER BY fk.name, fkc.constraint_column_id"
            ))
            .await
            .unwrap_or_default();
        let mut foreign_keys: Vec<ForeignKeyDefinition> = Vec::new();
        for row in &fk_rows {
            let name = text(row, 0);
            let action = |raw: String| referential_action(&raw.replace('_', " "));
            match foreign_keys.iter_mut().find(|key| *key.name == *name) {
                Some(key) => {
                    key.columns.push(text(row, 1).into());
                    key.references_columns.push(text(row, 4).into());
                }
                None => foreign_keys.push(ForeignKeyDefinition {
                    name: name.into(),
                    columns: vec![text(row, 1).into()],
                    references_table: format!("{}.{}", text(row, 2), text(row, 3)).into(),
                    references_columns: vec![text(row, 4).into()],
                    on_delete: action(text(row, 5)),
                    on_update: action(text(row, 6)),
                }),
            }
        }
        let checks = self
            .rows(&format!("SELECT name, definition FROM {prefix}sys.check_constraints WHERE parent_object_id = {id} ORDER BY name"))
            .await
            .unwrap_or_default();
        for row in &checks {
            constraints.push(ConstraintDefinition {
                name: text(row, 0).into(),
                kind: ConstraintKind::Check,
                definition: format!("CHECK {}", text(row, 1)).into(),
            });
        }
        let trigger_rows = self
            .rows(&format!(
                "SELECT t.name, t.is_instead_of_trigger, t.is_disabled, te.type_desc FROM {prefix}sys.triggers t \
                 JOIN {prefix}sys.trigger_events te ON te.object_id = t.object_id WHERE t.parent_id = {id} ORDER BY t.name"
            ))
            .await
            .unwrap_or_default();
        let mut triggers: Vec<TriggerDefinition> = Vec::new();
        for row in &trigger_rows {
            let name = text(row, 0);
            match triggers.iter_mut().find(|trigger| *trigger.name == *name) {
                Some(trigger) => trigger.events.push(text(row, 3).into()),
                None => triggers.push(TriggerDefinition {
                    name: name.into(),
                    timing: if flag_at(row, 1) {
                        TriggerTiming::InsteadOf
                    } else {
                        TriggerTiming::After
                    },
                    events: vec![text(row, 3).into()],
                    function: "T-SQL".into(),
                    enabled: !flag_at(row, 2),
                }),
            }
        }
        link_keys(&mut columns, &indexes, &foreign_keys, schema);
        let rows = self
            .rows(&format!("SELECT SUM(rows) FROM {prefix}sys.partitions WHERE object_id = {id} AND index_id IN (0, 1)"))
            .await
            .ok()
            .and_then(|rows| rows.first().map(|row| number(row, 0)))
            .unwrap_or(0);
        let mut stats = empty_stats(u64::try_from(rows).unwrap_or(0), NOT_APPLICABLE);
        let page_sum = |column: usize, filter: &dyn Fn(i64) -> bool| -> u64 {
            sizes
                .iter()
                .filter(|size| filter(number(size, 0)))
                .map(|size| u64::try_from(number(size, column)).unwrap_or(0))
                .sum::<u64>()
                * PAGE
        };
        if !sizes.is_empty() {
            stats.total_size = pretty_size(page_sum(1, &|_| true)).into();
            stats.table_size = pretty_size(page_sum(2, &|index| index <= 1)).into();
            stats.index_size = pretty_size(page_sum(2, &|index| index > 1)).into();
        }
        if let Some(updated) = self
            .rows(&format!("SELECT CONVERT(nvarchar(32), MAX(STATS_DATE(object_id, stats_id)), 120) FROM {prefix}sys.stats WHERE object_id = {id}"))
            .await
            .ok()
            .and_then(|rows| rows.first().and_then(|row| row.first().cloned().flatten()))
        {
            stats.last_analyze = updated.into();
        }
        let ddl = match kind {
            TableKind::View => definition,
            _ => ddl::render(&ddl::Table {
                schema: schema.to_owned(),
                name: table.to_owned(),
                columns: ddl_columns,
                indexes: ddl_indexes,
                foreign_keys: foreign_keys.clone(),
                checks: checks
                    .iter()
                    .map(|row| (text(row, 0), text(row, 1)))
                    .collect(),
            }),
        };
        Ok(TableStructure {
            connection: ConnectionId(0),
            schema: schema.into(),
            name: table.into(),
            kind,
            owner: if owner.is_empty() {
                not_applicable()
            } else {
                owner.into()
            },
            comment: comment.map(Into::into),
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
        let schema = schema
            .map(str::trim)
            .filter(|schema| !schema.is_empty())
            .unwrap_or("dbo");
        let name = format!("{}.{}", bracket(schema), bracket(table));
        Ok(self
            .rows(&format!(
                "SELECT name FROM sys.columns WHERE object_id = OBJECT_ID({}) ORDER BY column_id",
                literal(&name)
            ))
            .await?
            .iter()
            .map(|row| text(row, 0))
            .collect())
    }

    pub(crate) async fn explain(&self, script: &str) -> Result<Plan, DbError> {
        let batch = split_batches(script)
            .into_iter()
            .next()
            .ok_or(DbError::EmptyQuery)?;
        let body = &script[batch.span];
        if let Some(error) = read_only_check(body) {
            return Err(error);
        }
        let mut lease = self.lease().await?;
        let enabled = scalar_rows(&mut lease, "SET SHOWPLAN_TEXT ON").await;
        if let Err(error) = enabled {
            lease.settle(true);
            return Err(error);
        }
        let plan = scalar_rows(&mut lease, body).await;
        let disabled = scalar_rows(&mut lease, "SET SHOWPLAN_TEXT OFF").await;
        lease.settle(disabled.is_err());
        let rows = plan?;
        let text = rows
            .iter()
            .filter_map(|row| row.first().cloned().flatten())
            .collect::<Vec<_>>()
            .join("\n");
        Ok(plan_from_text(body, text))
    }

    pub(crate) async fn session(&self) -> Result<Conn, DbError> {
        if self.pool.is_closed() {
            return Err(DbError::Closed);
        }
        Ok(Conn {
            client: open(&self.config, self.named, self.via).await?,
        })
    }

    async fn run_on(
        client: &mut Tds,
        script: &str,
        options: &ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<ScriptRun, DbError> {
        let batches = split_batches(script);
        let statements: Vec<Statement<'_>> = batches
            .iter()
            .map(|batch| Statement {
                text: &script[batch.span.clone()],
                span: batch.span.clone(),
            })
            .collect();
        if let Some(database) = options
            .database
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            scalar_rows(client, &format!("USE {}", bracket(database))).await?;
        }
        let check: &ReadOnlyCheck = &read_only_check;
        let read_only = options.read_only;
        let limit = options.row_limit;
        let mut runner = Runner::new(&statements, options, cancel, Some(check))?;
        while let Some(statement) = runner.next() {
            let repeat = batches
                .iter()
                .find(|batch| batch.span == statement.span)
                .map_or(1, |batch| batch.repeat.clamp(1, 1000));
            let started = std::time::Instant::now();
            let finished: Option<Result<Step, DbError>> = cancellable(cancel, async {
                let mut step = Step::default();
                for _ in 0..repeat {
                    if read_only {
                        scalar_rows(client, "SET XACT_ABORT ON; BEGIN TRANSACTION").await?;
                    }
                    let output =
                        run_batch(client, statement.text, statement.span.start, limit).await;
                    if read_only {
                        let rollback =
                            scalar_rows(client, "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await;
                        step.poisoned |= rollback.is_err();
                    }
                    let output = output?;
                    if output.broken {
                        step.poisoned = true;
                        step.notices.push(Notice {
                            level: NoticeLevel::Warning,
                            code: None,
                            message: "The result was cut at the row limit and the connection had to be reset; later batches were not run.".into(),
                        });
                    }
                    if output.tables.is_empty() {
                        let affected = scalar_rows(client, "SELECT CAST(@@ROWCOUNT AS bigint)")
                            .await
                            .ok()
                            .and_then(|rows| rows.first().map(|row| number(row, 0)))
                            .unwrap_or(0);
                        step.outputs
                            .push(Output::Affected(u64::try_from(affected).unwrap_or(0)));
                    } else {
                        step.outputs.extend(
                            output
                                .tables
                                .into_iter()
                                .map(|table| table.into_output(statement.text, Duration::ZERO)),
                        );
                    }
                    if step.poisoned {
                        break;
                    }
                }
                Ok(step)
            })
            .await;
            runner.record(&statement, started.elapsed(), finished);
        }
        Ok(runner.finish())
    }

    pub(crate) async fn execute(
        &self,
        session: Option<&mut Conn>,
        script: &str,
        options: &ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<ScriptRun, DbError> {
        match session {
            Some(conn) => Self::run_on(&mut conn.client, script, options, cancel).await,
            None => {
                let mut lease = self.lease().await?;
                let run = Self::run_on(&mut lease, script, options, cancel).await;
                let discard = match &run {
                    Ok(run) => run.poisoned,
                    Err(_) => true,
                };
                let discard = discard
                    || options.database.as_deref().is_some_and(|name| {
                        !name.trim().is_empty() && Some(name.trim()) != self.database.as_deref()
                    });
                lease.settle(discard);
                run
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_modes_and_instances_build_the_config() {
        let mut params = ConnectParams::new(DriverKind::SqlServer);
        params.host = String::from("db.internal\\SQLEXPRESS");
        params.user = Some(String::from("sa"));
        params.password = Some(String::from("pw"));
        let (_, named) = build_config(&params).expect("config");
        assert!(named);
        params.host = String::from("db.internal");
        params.ssl_mode = SslMode::VerifyFull;
        assert!(build_config(&params).is_ok());
        params.user = None;
        assert!(matches!(
            build_config(&params),
            Err(DbError::InvalidConfig(_))
        ));
        params
            .options
            .push((String::from("access_token"), String::from("tok")));
        assert!(build_config(&params).is_ok());
    }

    #[test]
    fn read_only_checks_scan_every_statement_in_the_batch() {
        assert_eq!(read_only_check("SELECT * FROM t"), None);
        assert_eq!(
            read_only_check("SELECT 1; DELETE FROM t"),
            Some(DbError::ReadOnlyStatement)
        );
        assert_eq!(
            read_only_check("SELECT * FROM OPENROWSET('x')"),
            Some(DbError::ReadOnlyBlocked { term: "openrowset" })
        );
        assert_eq!(bracket("we]ird"), "[we]]ird]");
        assert_eq!(literal("it's"), "N'it''s'");
    }

    #[test]
    fn read_only_batches_must_start_with_a_read_and_call_nothing() {
        for blocked in [
            "[sp_executesql] N'COMMIT; DELETE FROM t; BEGIN TRAN'",
            "sp_who",
            "my_proc 1, 2",
            "SELECT 1; EXEC my_proc",
            "/* x */ \"sp_executesql\" N'x'",
            "SELECT * FROM [OPENROWSET]('a','b','c')",
            "DELETE FROM t",
        ] {
            assert!(read_only_check(blocked).is_some(), "{blocked}");
        }
        for allowed in [
            "SELECT sp_rate, [exec_count] FROM t",
            "WITH c AS (SELECT 1 AS n) SELECT n FROM c",
            "-- note\nSELECT 1",
        ] {
            assert!(read_only_check(allowed).is_none(), "{allowed}");
        }
    }
}
