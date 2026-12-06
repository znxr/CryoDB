pub(crate) mod edit;
mod parse;
mod reply;

use std::{
    collections::{BTreeMap, HashMap},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use domain::{ColumnDefinition, ConnectionId, DriverKind, ObjectKind, TableKind, TableStructure};
use redis::{
    AsyncConnectionConfig, ClientTlsConfig, ConnectionAddr, IntoConnectionInfo,
    RedisConnectionInfo, TlsCertificates, Value as Reply, aio::MultiplexedConnection,
};
use tokio::sync::Mutex;

use self::{
    parse::{Command, NEVER, SESSION_ONLY, is_read_only, parse_script},
    reply::{bytes_text, reply_text, tabulate},
};
use crate::{
    cancel::CancelToken,
    catalog::model::{DatabaseContent, RawDatabase, RawNode},
    error::{DbError, classify_connect_message},
    execute::ScriptRun,
    explain::Plan,
    format::{compact_count, pretty_size},
    native::common::{
        Runner, SAMPLE_LIMIT, Step, cancellable, invalid, not_applicable, read_file, server,
    },
    outcome::{ExecuteOptions, Output},
    params::{ConnectParams, SslMode},
    sql::Statement,
    structure::common::empty_stats,
    version::ServerVersion,
};

const KIND: DriverKind = DriverKind::Redis;
const GROUP_CHILDREN: usize = 200;
const SCRIPT_ELEMENTS: i64 = 200;

pub(crate) struct Driver {
    client: redis::Client,
    config: AsyncConnectionConfig,
    shared: Mutex<HashMap<i64, MultiplexedConnection>>,
    nodes: Mutex<HashMap<String, MultiplexedConnection>>,
    cluster: bool,
    tunneled: bool,
    default_db: i64,
    schema: String,
    closed: AtomicBool,
}

pub(crate) struct Conn {
    conn: MultiplexedConnection,
    db: i64,
    queued: Option<Vec<redis::Cmd>>,
}

pub(crate) fn parse_db(raw: Option<&str>) -> Option<i64> {
    let raw = raw?.trim();
    let digits = raw
        .strip_prefix("db")
        .or_else(|| raw.strip_prefix("DB"))
        .unwrap_or(raw);
    digits.parse::<i64>().ok().filter(|db| *db >= 0)
}

fn db_name(db: i64) -> String {
    format!("db{db}")
}

fn map_error(error: redis::RedisError) -> DbError {
    let code = error.code().map(str::to_owned);
    let message = error
        .detail()
        .map_or_else(|| error.to_string(), str::to_owned);
    if matches!(error.kind(), redis::ErrorKind::AuthenticationFailed)
        || matches!(code.as_deref(), Some("WRONGPASS" | "NOAUTH"))
    {
        return DbError::AuthFailed {
            driver: KIND.name(),
        };
    }
    if code.as_deref() == Some("READONLY") {
        return DbError::ReadOnlyRejected(message);
    }
    if code.as_deref() == Some("NOPERM") {
        return DbError::PermissionDenied {
            driver: KIND.name(),
        };
    }
    if error.is_timeout() {
        return DbError::Timeout {
            operation: "Redis command",
            seconds: 0,
        };
    }
    if error.is_connection_dropped() || error.is_io_error() {
        return DbError::Closed;
    }
    match code {
        Some(code) => server(message, Some(code)),
        None => DbError::Other(error.to_string()),
    }
}

fn connect_error(error: redis::RedisError) -> DbError {
    if matches!(error.kind(), redis::ErrorKind::AuthenticationFailed)
        || matches!(error.code(), Some("WRONGPASS" | "NOAUTH"))
    {
        return DbError::AuthFailed {
            driver: KIND.name(),
        };
    }
    classify_connect_message(KIND, &error.to_string())
}

async fn query(conn: &mut MultiplexedConnection, command: &redis::Cmd) -> Result<Reply, DbError> {
    command.query_async::<Reply>(conn).await.map_err(map_error)
}

fn cmd(name: &str, args: &[&[u8]]) -> redis::Cmd {
    let mut command = redis::cmd(name);
    for arg in args {
        command.arg(*arg);
    }
    command
}

fn quote(raw: &[u8]) -> String {
    let plain = !raw.is_empty()
        && raw
            .iter()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'"' | b'\'' | b'\\'));
    if plain {
        return bytes_text(raw);
    }
    let mut quoted = String::from("\"");
    for byte in raw {
        match byte {
            b'"' => quoted.push_str("\\\""),
            b'\\' => quoted.push_str("\\\\"),
            b'\n' => quoted.push_str("\\n"),
            b'\r' => quoted.push_str("\\r"),
            b'\t' => quoted.push_str("\\t"),
            byte if byte.is_ascii_graphic() || *byte == b' ' => quoted.push(*byte as char),
            byte => quoted.push_str(&format!("\\x{byte:02x}")),
        }
    }
    quoted.push('"');
    quoted
}

fn as_items(reply: Reply) -> Vec<Reply> {
    match reply {
        Reply::Array(items) | Reply::Set(items) => items,
        Reply::Map(pairs) => pairs
            .into_iter()
            .flat_map(|(key, value)| [key, value])
            .collect(),
        _ => Vec::new(),
    }
}

fn as_bytes(reply: &Reply) -> Vec<u8> {
    match reply {
        Reply::BulkString(bytes) => bytes.clone(),
        other => reply_text(other).unwrap_or_default().into_bytes(),
    }
}

fn as_int(reply: &Reply) -> Option<i64> {
    match reply {
        Reply::Int(value) => Some(*value),
        other => reply_text(other)?.parse().ok(),
    }
}

pub(crate) fn group_keys(mut keys: Vec<(String, String)>, partial: bool) -> Vec<RawNode> {
    keys.sort();
    let mut groups: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut singles = Vec::new();
    for (key, kind) in keys {
        match key.split_once(':') {
            Some((prefix, _)) if !prefix.is_empty() => {
                groups
                    .entry(prefix.to_owned())
                    .or_default()
                    .push((key, kind));
            }
            _ => singles.push((key, kind)),
        }
    }
    let mut nodes = Vec::new();
    for (prefix, members) in groups {
        if members.len() < 2 {
            singles.extend(members);
            continue;
        }
        let count = members.len();
        let first_kind = members[0].1.clone();
        let uniform = members.iter().all(|(_, kind)| *kind == first_kind);
        let plus = if partial { "+" } else { "" };
        let detail = if uniform {
            format!("{first_kind} · {}{plus}", compact_count(count as u64))
        } else {
            format!("{}{plus} keys", compact_count(count as u64))
        };
        let children = members
            .into_iter()
            .take(GROUP_CHILDREN)
            .map(|(key, kind)| RawNode::leaf(ObjectKind::Key, key, Some(kind)))
            .collect();
        nodes.push(RawNode {
            kind: ObjectKind::Key,
            name: format!("{prefix}:*"),
            detail: Some(detail),
            children,
        });
    }
    nodes.extend(
        singles
            .into_iter()
            .map(|(key, kind)| RawNode::leaf(ObjectKind::Key, key, Some(kind))),
    );
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    nodes
}

fn parse_keyspace(info: &str) -> Vec<(i64, u64)> {
    info.lines()
        .filter_map(|line| {
            let (name, rest) = line.trim().split_once(':')?;
            let db = parse_db(Some(name))?;
            let keys = rest
                .split(',')
                .find_map(|part| part.strip_prefix("keys="))?
                .parse()
                .ok()?;
            Some((db, keys))
        })
        .collect()
}

fn info_field<'a>(info: &'a str, field: &str) -> Option<&'a str> {
    info.lines()
        .find_map(|line| line.trim().strip_prefix(field)?.strip_prefix(':'))
        .map(str::trim)
}

struct Tunnel(std::net::SocketAddr);

impl redis::io::AsyncDNSResolver for Tunnel {
    fn resolve<'a, 'b: 'a>(
        &'a self,
        _host: &'b str,
        _port: u16,
    ) -> redis::RedisFuture<'a, Box<dyn Iterator<Item = std::net::SocketAddr> + Send + 'a>> {
        let address = self.0;
        Box::pin(async move {
            Ok(Box::new(std::iter::once(address))
                as Box<dyn Iterator<Item = std::net::SocketAddr> + Send>)
        })
    }
}

const REDIRECTS: usize = 4;
const MAX_QUEUED: usize = 10_000;
const MAX_MASTERS: usize = 32;

fn sentinel_master(params: &ConnectParams) -> Option<String> {
    params
        .options
        .iter()
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("sentinel_master"))
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn build_client(
    params: &ConnectParams,
    host: String,
    port: u16,
    db: i64,
    authenticate: bool,
) -> Result<redis::Client, DbError> {
    if params.ssl_mode == SslMode::VerifyCa && params.ssl_ca.is_none() {
        return Err(DbError::InvalidConfig(String::from(
            "verify-ca needs a CA certificate file. Use verify-full to trust the public certificate authorities instead.",
        )));
    }
    let addr = match params.ssl_mode {
        SslMode::Disable | SslMode::Prefer => ConnectionAddr::Tcp(host, port),
        mode => ConnectionAddr::TcpTls {
            host,
            port,
            insecure: !mode.verifies_certificate(),
            tls_params: None,
        },
    };
    let mut addr = addr;
    if params.ssl_mode == SslMode::VerifyCa {
        addr.set_danger_accept_invalid_hostnames(true);
    }
    let mut settings = RedisConnectionInfo::default();
    if authenticate {
        if let Some(user) = params.user_name() {
            settings = settings.set_username(user);
        }
        if let Some(password) = params.secret() {
            settings = settings.set_password(password);
        }
    }
    settings = settings.set_db(db);
    let info = addr
        .into_connection_info()
        .map_err(connect_error)?
        .set_redis_settings(settings);
    let wants_certs = params.ssl_mode != SslMode::Disable
        && params.ssl_mode != SslMode::Prefer
        && (params.ssl_ca.is_some() || params.ssl_cert.is_some());
    if !wants_certs {
        return redis::Client::open(info).map_err(connect_error);
    }
    let root_cert = params
        .ssl_ca
        .as_deref()
        .map(|path| read_file(path, "CA certificate"))
        .transpose()?;
    let client_tls = match (&params.ssl_cert, &params.ssl_key) {
        (Some(cert), Some(key)) => Some(ClientTlsConfig {
            client_cert: read_file(cert, "client certificate")?,
            client_key: read_file(key, "client key")?,
        }),
        (Some(_), None) | (None, Some(_)) => {
            return Err(invalid(
                "A client certificate needs both the certificate and the key file.",
            ));
        }
        (None, None) => None,
    };
    redis::Client::build_with_tls(
        info,
        TlsCertificates {
            client_tls,
            root_cert,
        },
    )
    .and_then(|client| {
        if params.ssl_mode != SslMode::VerifyCa {
            return Ok(client);
        }
        let info = client.get_connection_info().clone();
        let mut addr = info.addr().clone();
        addr.set_danger_accept_invalid_hostnames(true);
        redis::Client::open(info.set_addr(addr))
    })
    .map_err(connect_error)
}

async fn resolve_master(
    params: &ConnectParams,
    host: &str,
    port: u16,
    master: &str,
    config: &AsyncConnectionConfig,
) -> Result<(String, u16), DbError> {
    let mut last = None;
    for authenticate in [true, false] {
        let client = build_client(params, host.to_owned(), port, 0, authenticate)?;
        let mut sentinel = match client
            .get_multiplexed_async_connection_with_config(config)
            .await
        {
            Ok(sentinel) => sentinel,
            Err(error) => {
                last = Some(connect_error(error));
                continue;
            }
        };
        let reply = query(
            &mut sentinel,
            redis::cmd("SENTINEL")
                .arg("get-master-addr-by-name")
                .arg(master),
        )
        .await?;
        let parts = as_items(reply);
        let found = parts.first().and_then(reply_text).zip(
            parts
                .get(1)
                .and_then(reply_text)
                .and_then(|port| port.parse::<u16>().ok()),
        );
        return found.ok_or_else(|| {
            invalid(format!(
                "The sentinel at {host}:{port} doesn't know a master called `{master}`."
            ))
        });
    }
    Err(last.unwrap_or(DbError::Closed))
}

fn node_address(address: &str, current: &ConnectionAddr) -> Option<(String, u16)> {
    let address = address.split('@').next().unwrap_or(address);
    let (host, port) = address.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let host = if host.is_empty() {
        match current {
            ConnectionAddr::Tcp(host, _) | ConnectionAddr::TcpTls { host, .. } => host.clone(),
            _ => return None,
        }
    } else {
        host.to_string()
    };
    Some((host, port))
}

pub(crate) fn master_addresses(nodes: &str) -> Vec<(String, bool)> {
    nodes
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let _id = fields.next()?;
            let address = fields.next()?;
            let flags = fields.next()?;
            let flag = |name: &str| flags.split(',').any(|flag| flag == name);
            (flag("master") && !flag("fail") && !flag("noaddr")).then(|| {
                (
                    address.split('@').next().unwrap_or(address).to_string(),
                    flag("myself"),
                )
            })
        })
        .collect()
}

impl Driver {
    pub(crate) async fn connect(params: &ConnectParams) -> Result<Self, DbError> {
        let default_db = match params.database_name() {
            None => 0,
            Some(raw) => parse_db(Some(raw))
                .ok_or_else(|| invalid(format!("Redis database must be a number, not `{raw}`.")))?,
        };
        let mut config = AsyncConnectionConfig::new()
            .set_connection_timeout(Some(params.connect_timeout.max(Duration::from_secs(1))))
            .set_response_timeout(None);
        if let Some(local) = params.tunnel_port {
            config = config
                .set_dns_resolver(Tunnel(std::net::SocketAddr::from(([127, 0, 0, 1], local))));
        }
        let mut host = params.host_name().to_owned();
        let mut port = params.effective_port().unwrap_or(6379);
        if let Some(master) = sentinel_master(params) {
            if params.tunneled {
                return Err(invalid(
                    "Redis Sentinel can't be used through an SSH tunnel: the master it names is not reachable from the tunnel.",
                ));
            }
            (host, port) = resolve_master(params, &host, port, &master, &config).await?;
        }
        let client = build_client(params, host, port, default_db, true)?;
        let mut conn = client
            .get_multiplexed_async_connection_with_config(&config)
            .await
            .map_err(connect_error)?;
        query(&mut conn, &redis::cmd("PING"))
            .await
            .map_err(|error| match error {
                DbError::Closed => DbError::HandshakeClosed {
                    driver: KIND.name(),
                },
                other => other,
            })?;
        let cluster = query(&mut conn, redis::cmd("INFO").arg("cluster"))
            .await
            .ok()
            .as_ref()
            .and_then(reply_text)
            .is_some_and(|info| info_field(&info, "cluster_enabled") == Some("1"));
        Ok(Self {
            client,
            config,
            shared: Mutex::new(HashMap::from([(default_db, conn)])),
            nodes: Mutex::new(HashMap::new()),
            cluster,
            tunneled: params.tunneled,
            default_db,
            schema: db_name(default_db),
            closed: AtomicBool::new(false),
        })
    }

    async fn node_dedicated(&self, address: &str) -> Result<MultiplexedConnection, DbError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DbError::Closed);
        }
        if self.tunneled {
            return Err(invalid(
                "This is a Redis Cluster and the key lives on another node, which an SSH tunnel to one node can't reach.",
            ));
        }
        let (host, port) = node_address(address, self.client.get_connection_info().addr())
            .ok_or_else(|| {
                invalid(format!(
                    "Redis Cluster sent an address Cryo can't read: {address}"
                ))
            })?;
        let info = self.client.get_connection_info().clone();
        let addr = match info.addr().clone() {
            ConnectionAddr::TcpTls {
                insecure,
                tls_params,
                ..
            } => ConnectionAddr::TcpTls {
                host,
                port,
                insecure,
                tls_params,
            },
            _ => ConnectionAddr::Tcp(host, port),
        };
        let client = redis::Client::open(info.set_addr(addr)).map_err(connect_error)?;
        client
            .get_multiplexed_async_connection_with_config(&self.config)
            .await
            .map_err(connect_error)
    }

    async fn node(&self, address: &str) -> Result<MultiplexedConnection, DbError> {
        if let Some(conn) = self.nodes.lock().await.get(address) {
            return Ok(conn.clone());
        }
        let conn = self.node_dedicated(address).await?;
        let mut nodes = self.nodes.lock().await;
        if nodes.len() >= 64 {
            nodes.clear();
        }
        nodes.insert(address.to_string(), conn.clone());
        Ok(conn)
    }

    async fn follow(
        &self,
        mut result: redis::RedisResult<Reply>,
        command: &redis::Cmd,
    ) -> Result<redis::RedisResult<Reply>, DbError> {
        for _ in 0..REDIRECTS {
            let Err(error) = &result else {
                break;
            };
            let Some((address, _)) = error.redirect_node() else {
                break;
            };
            let asking = matches!(
                error.kind(),
                redis::ErrorKind::Server(redis::ServerErrorKind::Ask)
            );
            let address = address.to_string();
            let mut node = self.node(&address).await?;
            result = if asking {
                let mut pipe = redis::pipe();
                pipe.cmd("ASKING").ignore().add_command(command.clone());
                pipe.query_async::<(Reply,)>(&mut node)
                    .await
                    .map(|(reply,)| reply)
            } else {
                command.query_async::<Reply>(&mut node).await
            };
            if result
                .as_ref()
                .is_err_and(|error| error.is_connection_dropped() || error.is_io_error())
            {
                self.nodes.lock().await.remove(&address);
            }
        }
        Ok(result)
    }

    async fn transaction_node(
        &self,
        conn: &mut MultiplexedConnection,
        commands: &[redis::Cmd],
    ) -> Result<Option<MultiplexedConnection>, DbError> {
        for command in commands {
            let mut lookup = redis::cmd("COMMAND");
            lookup.arg("GETKEYS");
            for arg in command.args_iter() {
                if let redis::Arg::Simple(bytes) = arg {
                    lookup.arg(bytes);
                }
            }
            let Ok(found) = lookup.query_async::<Reply>(conn).await else {
                continue;
            };
            let Some(key) = as_items(found).first().map(as_bytes) else {
                continue;
            };
            return match cmd("TYPE", &[&key]).query_async::<Reply>(conn).await {
                Ok(_) => Ok(None),
                Err(error) => match error.redirect_node() {
                    Some((address, _)) => {
                        let address = address.to_string();
                        self.node(&address).await.map(Some)
                    }
                    None => Err(map_error(error)),
                },
            };
        }
        Ok(None)
    }

    async fn session_step(
        &self,
        conn: &mut Conn,
        name: &str,
        command: &redis::Cmd,
    ) -> Result<Reply, DbError> {
        if !self.cluster {
            return query(&mut conn.conn, command).await;
        }
        let refuse = |message: &str| {
            Err(DbError::Server {
                code: Some(String::from("ERR")),
                message: message.to_owned(),
                detail: None,
                hint: None,
                position: None,
            })
        };
        match name {
            "MULTI" => {
                if conn.queued.is_some() {
                    return refuse("MULTI calls can not be nested");
                }
                conn.queued = Some(Vec::new());
                Ok(Reply::Okay)
            }
            "DISCARD" => match conn.queued.take() {
                Some(_) => Ok(Reply::Okay),
                None => refuse("DISCARD without MULTI"),
            },
            "EXEC" => {
                let Some(commands) = conn.queued.take() else {
                    return refuse("EXEC without MULTI");
                };
                if commands.is_empty() {
                    return Ok(Reply::Array(Vec::new()));
                }
                let mut target = match self.transaction_node(&mut conn.conn, &commands).await? {
                    Some(node) => node,
                    None => conn.conn.clone(),
                };
                let mut pipe = redis::pipe();
                pipe.atomic();
                for command in commands {
                    pipe.add_command(command);
                }
                pipe.query_async::<Reply>(&mut target)
                    .await
                    .map_err(map_error)
            }
            _ if conn.queued.is_some() => {
                if let Some(queued) = conn.queued.as_mut() {
                    if queued.len() >= MAX_QUEUED {
                        return refuse("Too many commands queued in this transaction");
                    }
                    queued.push(command.clone());
                }
                Ok(Reply::SimpleString(String::from("QUEUED")))
            }
            _ => {
                let result = command.query_async::<Reply>(&mut conn.conn).await;
                self.follow(result, command).await?.map_err(map_error)
            }
        }
    }

    pub(crate) async fn apply_edits(
        &self,
        statements: &[String],
        database: Option<&str>,
    ) -> Result<(), DbError> {
        let mut commands = Vec::new();
        for statement in statements {
            let parsed = parse_script(statement).map_err(|message| DbError::Syntax {
                message,
                position: None,
            })?;
            commands.extend(parsed);
        }
        let Some(key) = commands
            .first()
            .and_then(|command| command.args.get(1).cloned())
        else {
            return Err(DbError::EmptyQuery);
        };
        let mut rules = Vec::with_capacity(commands.len());
        for command in &commands {
            if command.args.get(1) != Some(&key) {
                return Err(invalid("Grid changes must all belong to one key."));
            }
            rules.push(edit::write_rule(&command.name(), &command.args).map_err(invalid)?);
        }
        let db = match database.map(str::trim).filter(|db| !db.is_empty()) {
            Some(raw) => parse_db(Some(raw)).unwrap_or(self.default_db),
            None => self.default_db,
        };
        let label = bytes_text(&key);
        let mut conn = self.dedicated(db).await?;
        let kind = match cmd("TYPE", &[&key]).query_async::<Reply>(&mut conn).await {
            Ok(reply) => reply,
            Err(error) => match error.redirect_node() {
                Some((address, _)) => {
                    let address = address.to_string();
                    conn = self.node_dedicated(&address).await?;
                    query(&mut conn, &cmd("TYPE", &[&key])).await?
                }
                None => return Err(map_error(error)),
            },
        };
        query(&mut conn, &cmd("WATCH", &[&key])).await?;
        let kind = match reply_text(&query(&mut conn, &cmd("TYPE", &[&key])).await?) {
            Some(found) => found,
            None => reply_text(&kind).unwrap_or_default(),
        };
        let gone = || {
            invalid(format!(
                "Key `{label}` no longer exists in {}. Nothing was saved; reload and try again.",
                db_name(db)
            ))
        };
        if kind == "none" {
            return Err(gone());
        }
        let mut length = None;
        for rule in &rules {
            if let Some(expected) = rule.kind
                && expected != kind
            {
                return Err(invalid(format!(
                    "Key `{label}` is now a {kind}, not a {expected}. Nothing was saved; reload and try again."
                )));
            }
            if let Some(check) = &rule.check {
                let reply = query(&mut conn, &cmd(check.command, &[&key, &check.arg])).await?;
                let present = match &reply {
                    Reply::Nil => false,
                    Reply::Int(value) => *value != 0,
                    Reply::Boolean(value) => *value,
                    _ => true,
                };
                if present != check.present {
                    let item = bytes_text(&check.arg);
                    return Err(invalid(if check.present {
                        format!(
                            "`{item}` is no longer in `{label}`. Nothing was saved; reload and try again."
                        )
                    } else {
                        format!("`{item}` already exists in `{label}`. Nothing was saved.")
                    }));
                }
            }
            if let Some(index) = rule.index {
                let size = match length {
                    Some(size) => size,
                    None => {
                        let size =
                            as_int(&query(&mut conn, &cmd("LLEN", &[&key])).await?).unwrap_or(0);
                        length = Some(size);
                        size
                    }
                };
                if index >= size {
                    return Err(invalid(format!(
                        "`{label}` has fewer items than when it was read. Nothing was saved; reload and try again."
                    )));
                }
            }
        }
        let mut pipe = redis::pipe();
        pipe.atomic();
        for command in &commands {
            let mut redis_command = redis::Cmd::new();
            for arg in &command.args {
                redis_command.arg(arg.as_slice());
            }
            pipe.add_command(redis_command);
        }
        let reply = pipe
            .query_async::<Reply>(&mut conn)
            .await
            .map_err(map_error)?;
        match reply {
            Reply::Nil => Err(invalid(format!(
                "Key `{label}` changed while saving. Nothing was saved; reload and try again."
            ))),
            Reply::Array(items) => {
                match items.iter().find_map(|item| match item {
                    Reply::ServerError(error) => {
                        Some(error.details().unwrap_or_else(|| error.code()).to_owned())
                    }
                    _ => None,
                }) {
                    Some(message) => Err(DbError::Server {
                        code: None,
                        message,
                        detail: None,
                        hint: None,
                        position: None,
                    }),
                    None => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    async fn call(&self, db: i64, command: &redis::Cmd) -> Result<Reply, DbError> {
        let mut conn = self.shared(db).await?;
        let result = command.query_async::<Reply>(&mut conn).await;
        let result = self.follow(result, command).await?;
        if result
            .as_ref()
            .is_err_and(|error| error.is_connection_dropped() || error.is_io_error())
        {
            self.forget(db).await;
        }
        result.map_err(map_error)
    }

    async fn conn_for_key(&self, db: i64, key: &[u8]) -> Result<MultiplexedConnection, DbError> {
        let mut conn = self.shared(db).await?;
        if !self.cluster {
            return Ok(conn);
        }
        match cmd("TYPE", &[key]).query_async::<Reply>(&mut conn).await {
            Ok(_) => Ok(conn),
            Err(error) => match error.redirect_node() {
                Some((address, _)) => {
                    let address = address.to_string();
                    self.node(&address).await
                }
                None => Err(map_error(error)),
            },
        }
    }

    async fn masters(&self) -> Result<Vec<MultiplexedConnection>, DbError> {
        let first = self.shared(self.default_db).await?;
        if !self.cluster {
            return Ok(vec![first]);
        }
        let mut conn = first.clone();
        let nodes = query(&mut conn, redis::cmd("CLUSTER").arg("NODES"))
            .await
            .ok()
            .as_ref()
            .and_then(reply_text)
            .unwrap_or_default();
        let mut masters = Vec::new();
        for (address, myself) in master_addresses(&nodes) {
            if myself {
                masters.push(first.clone());
            } else if let Ok(node) = self.node(&address).await {
                masters.push(node);
            }
            if masters.len() >= MAX_MASTERS {
                break;
            }
        }
        if masters.is_empty() {
            masters.push(first);
        }
        Ok(masters)
    }

    async fn dedicated(&self, db: i64) -> Result<MultiplexedConnection, DbError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DbError::Closed);
        }
        let mut conn = self
            .client
            .get_multiplexed_async_connection_with_config(&self.config)
            .await
            .map_err(connect_error)?;
        if db != self.default_db {
            query(&mut conn, redis::cmd("SELECT").arg(db)).await?;
        }
        Ok(conn)
    }

    async fn shared(&self, db: i64) -> Result<MultiplexedConnection, DbError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DbError::Closed);
        }
        if let Some(conn) = self.shared.lock().await.get(&db) {
            return Ok(conn.clone());
        }
        let conn = self.dedicated(db).await?;
        let mut shared = self.shared.lock().await;
        if shared.len() >= 16 {
            let default_db = self.default_db;
            shared.retain(|key, _| *key == default_db);
        }
        shared.insert(db, conn.clone());
        Ok(conn)
    }

    async fn forget(&self, db: i64) {
        self.shared.lock().await.remove(&db);
    }

    pub(crate) fn default_schema(&self) -> &str {
        &self.schema
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.shared.lock().await.clear();
        self.nodes.lock().await.clear();
    }

    pub(crate) async fn ping(&self) -> Result<(), DbError> {
        let mut conn = self.shared(self.default_db).await?;
        let result = query(&mut conn, &redis::cmd("PING")).await;
        if matches!(result, Err(DbError::Closed)) {
            self.forget(self.default_db).await;
        }
        result.map(drop)
    }

    async fn info(&self, section: &str) -> Result<String, DbError> {
        let mut conn = self.shared(self.default_db).await?;
        let reply = query(&mut conn, redis::cmd("INFO").arg(section)).await?;
        Ok(reply_text(&reply).unwrap_or_default())
    }

    pub(crate) async fn server_version(&self) -> Result<ServerVersion, DbError> {
        let info = self.info("server").await?;
        let (product, version) = match info_field(&info, "valkey_version") {
            Some(version) => ("Valkey", version),
            None => (
                "Redis",
                info_field(&info, "redis_version").unwrap_or("unknown"),
            ),
        };
        let mode = info_field(&info, "redis_mode").unwrap_or("standalone");
        Ok(ServerVersion {
            product: KIND,
            version: version.into(),
            raw: format!("{product} {version} ({mode})").into(),
        })
    }

    async fn database_count(&self) -> i64 {
        let Ok(mut conn) = self.shared(self.default_db).await else {
            return 16;
        };
        let reply = query(&mut conn, redis::cmd("CONFIG").arg("GET").arg("databases")).await;
        reply
            .ok()
            .map(as_items)
            .and_then(|items| items.get(1).and_then(as_int))
            .unwrap_or(16)
            .clamp(1, 256)
    }

    pub(crate) async fn databases(&self) -> Result<Vec<String>, DbError> {
        let count = self.database_count().await;
        Ok((0..count).map(db_name).collect())
    }

    async fn sample_keys(&self, db: i64) -> Result<(Vec<(String, String)>, bool), DbError> {
        let nodes = if self.cluster {
            self.masters().await?
        } else {
            vec![self.shared(db).await?]
        };
        let share = (SAMPLE_LIMIT / nodes.len().max(1)).max(50);
        let mut found: Vec<(String, String)> = Vec::new();
        let mut partial = false;
        for mut conn in nodes {
            let mut cursor = String::from("0");
            let mut keys: Vec<Vec<u8>> = Vec::new();
            loop {
                let reply = query(
                    &mut conn,
                    redis::cmd("SCAN").arg(&cursor).arg("COUNT").arg(500),
                )
                .await?;
                let mut parts = as_items(reply).into_iter();
                cursor = parts
                    .next()
                    .as_ref()
                    .and_then(reply_text)
                    .unwrap_or_default();
                keys.extend(
                    parts
                        .next()
                        .map(as_items)
                        .unwrap_or_default()
                        .iter()
                        .map(as_bytes),
                );
                if cursor == "0" || cursor.is_empty() || keys.len() >= share {
                    break;
                }
            }
            partial |= cursor != "0" && !cursor.is_empty();
            keys.sort();
            keys.dedup();
            keys.truncate(share);
            let mut kinds = Vec::with_capacity(keys.len());
            for chunk in keys.chunks(500) {
                let mut pipe = redis::pipe();
                for key in chunk {
                    pipe.cmd("TYPE").arg(key.as_slice());
                }
                let replies: Vec<Reply> = pipe.query_async(&mut conn).await.map_err(map_error)?;
                kinds.extend(
                    replies
                        .iter()
                        .map(|reply| reply_text(reply).unwrap_or_default()),
                );
            }
            found.extend(
                keys.iter()
                    .map(|key| bytes_text(key))
                    .zip(kinds)
                    .filter(|(_, kind)| kind != "none"),
            );
        }
        found.sort();
        found.dedup();
        found.truncate(SAMPLE_LIMIT);
        Ok((found, partial))
    }

    pub(crate) async fn catalog(
        &self,
        requested: Option<&str>,
    ) -> Result<Vec<RawDatabase>, DbError> {
        let target = parse_db(requested).unwrap_or(self.default_db);
        let mut dbs: Vec<i64> = parse_keyspace(&self.info("keyspace").await.unwrap_or_default())
            .into_iter()
            .map(|(db, _)| db)
            .collect();
        dbs.extend([self.default_db, target]);
        dbs.sort_unstable();
        dbs.dedup();
        let mut databases = Vec::with_capacity(dbs.len());
        for db in dbs {
            let content = if db == target {
                let (keys, partial) = self.sample_keys(db).await?;
                Some(DatabaseContent::Nodes(group_keys(keys, partial)))
            } else {
                None
            };
            databases.push(RawDatabase {
                name: db_name(db),
                content,
            });
        }
        Ok(databases)
    }

    pub(crate) async fn structure(
        &self,
        schema: &str,
        key: &str,
    ) -> Result<TableStructure, DbError> {
        let db = parse_db(Some(schema)).unwrap_or(self.default_db);
        let raw = key.as_bytes();
        let mut conn = self.conn_for_key(db, raw).await?;
        let kind = reply_text(&query(&mut conn, &cmd("TYPE", &[raw])).await?).unwrap_or_default();
        if kind == "none" {
            return Err(DbError::NotFound(format!("Key `{key}` in {}", db_name(db))));
        }
        let ttl = query(&mut conn, &cmd("PTTL", &[raw]))
            .await
            .ok()
            .as_ref()
            .and_then(as_int)
            .unwrap_or(-1);
        let encoding = query(&mut conn, &cmd("OBJECT", &[b"ENCODING", raw]))
            .await
            .ok()
            .as_ref()
            .and_then(reply_text)
            .unwrap_or_else(|| String::from("unknown"));
        let memory = query(&mut conn, &cmd("MEMORY", &[b"USAGE", raw]))
            .await
            .ok()
            .as_ref()
            .and_then(as_int);
        let size_command = match kind.as_str() {
            "string" => Some("STRLEN"),
            "list" => Some("LLEN"),
            "set" => Some("SCARD"),
            "zset" => Some("ZCARD"),
            "hash" => Some("HLEN"),
            "stream" => Some("XLEN"),
            _ => None,
        };
        let size = match size_command {
            Some(name) => query(&mut conn, &cmd(name, &[raw]))
                .await
                .ok()
                .as_ref()
                .and_then(as_int)
                .unwrap_or(0),
            None => 0,
        };
        let fields = self.field_names(&mut conn, &kind, raw).await;
        let column =
            |position: usize, name: &str, data_type: &str, primary: bool| ColumnDefinition {
                position: u16::try_from(position + 1).unwrap_or(u16::MAX),
                name: name.into(),
                data_type: data_type.into(),
                nullable: !primary,
                default: None,
                primary_key: primary,
                unique: primary,
                foreign_key: None,
                comment: None,
            };
        let columns: Vec<ColumnDefinition> = match kind.as_str() {
            "hash" => fields
                .iter()
                .enumerate()
                .map(|(index, field)| column(index, field, "string", false))
                .collect(),
            "zset" => vec![
                column(0, "member", "string", true),
                column(1, "score", "double", false),
            ],
            "list" => vec![
                column(0, "index", "integer", true),
                column(1, "value", "string", false),
            ],
            "set" => vec![column(0, "member", "string", true)],
            "stream" => std::iter::once(String::from("id"))
                .chain(fields.iter().cloned())
                .enumerate()
                .map(|(index, field)| {
                    column(
                        index,
                        &field,
                        if index == 0 { "stream id" } else { "string" },
                        index == 0,
                    )
                })
                .collect(),
            other => vec![column(0, "value", other, false)],
        };
        let ttl_text = match ttl {
            value if value < 0 => String::from("none"),
            value => format!("{:.1}s", value as f64 / 1000.0),
        };
        let ddl = self.script(&mut conn, &kind, key, size, ttl).await;
        let mut stats = empty_stats(
            u64::try_from(size).unwrap_or(0),
            crate::structure::common::NOT_APPLICABLE,
        );
        if let Some(bytes) = memory.and_then(|bytes| u64::try_from(bytes).ok()) {
            stats.total_size = pretty_size(bytes).into();
            stats.table_size = stats.total_size.clone();
        }
        Ok(TableStructure {
            connection: ConnectionId(0),
            schema: db_name(db).into(),
            name: key.into(),
            kind: TableKind::Table,
            owner: not_applicable(),
            comment: Some(format!("{kind} · encoding {encoding} · TTL {ttl_text}").into()),
            columns,
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            constraints: Vec::new(),
            triggers: Vec::new(),
            stats,
            ddl: ddl.into(),
        })
    }

    async fn field_names(
        &self,
        conn: &mut MultiplexedConnection,
        kind: &str,
        raw: &[u8],
    ) -> Vec<String> {
        match kind {
            "hash" => query(conn, &cmd("HSCAN", &[raw, b"0", b"COUNT", b"200"]))
                .await
                .ok()
                .map(as_items)
                .and_then(|parts| parts.into_iter().nth(1))
                .map(as_items)
                .unwrap_or_default()
                .chunks(2)
                .filter_map(|pair| pair.first().and_then(reply_text))
                .take(200)
                .collect(),
            "stream" => query(conn, &cmd("XRANGE", &[raw, b"-", b"+", b"COUNT", b"1"]))
                .await
                .ok()
                .map(as_items)
                .and_then(|entries| entries.into_iter().next())
                .map(as_items)
                .and_then(|entry| entry.into_iter().nth(1))
                .map(as_items)
                .unwrap_or_default()
                .chunks(2)
                .filter_map(|pair| pair.first().and_then(reply_text))
                .collect(),
            _ => Vec::new(),
        }
    }

    async fn script(
        &self,
        conn: &mut MultiplexedConnection,
        kind: &str,
        key: &str,
        size: i64,
        ttl: i64,
    ) -> String {
        let raw = key.as_bytes();
        let name = quote(raw);
        let too_large = match kind {
            "string" => size > 64 * 1024,
            _ => size > SCRIPT_ELEMENTS,
        };
        let mut lines = vec![format!(
            "# {kind} with {} element(s)",
            compact_count(u64::try_from(size).unwrap_or(0))
        )];
        if too_large {
            lines.push(String::from(
                "# Too large to reproduce as commands; use DUMP/RESTORE instead.",
            ));
        } else {
            let fetched = match kind {
                "string" => query(conn, &cmd("GET", &[raw]))
                    .await
                    .ok()
                    .map(|reply| format!("SET {name} {}", quote(&as_bytes(&reply)))),
                "hash" => query(conn, &cmd("HGETALL", &[raw]))
                    .await
                    .ok()
                    .map(|reply| {
                        let items: Vec<String> = as_items(reply)
                            .iter()
                            .map(|item| quote(&as_bytes(item)))
                            .collect();
                        format!("HSET {name} {}", items.join(" "))
                    }),
                "list" => query(conn, &cmd("LRANGE", &[raw, b"0", b"-1"]))
                    .await
                    .ok()
                    .map(|reply| {
                        let items: Vec<String> = as_items(reply)
                            .iter()
                            .map(|item| quote(&as_bytes(item)))
                            .collect();
                        format!("RPUSH {name} {}", items.join(" "))
                    }),
                "set" => query(conn, &cmd("SMEMBERS", &[raw]))
                    .await
                    .ok()
                    .map(|reply| {
                        let items: Vec<String> = as_items(reply)
                            .iter()
                            .map(|item| quote(&as_bytes(item)))
                            .collect();
                        format!("SADD {name} {}", items.join(" "))
                    }),
                "zset" => query(conn, &cmd("ZRANGE", &[raw, b"0", b"-1", b"WITHSCORES"]))
                    .await
                    .ok()
                    .map(|reply| {
                        let items = as_items(reply);
                        let pairs: Vec<String> = items
                            .chunks(2)
                            .filter(|pair| pair.len() == 2)
                            .map(|pair| {
                                format!(
                                    "{} {}",
                                    reply_text(&pair[1]).unwrap_or_default(),
                                    quote(&as_bytes(&pair[0]))
                                )
                            })
                            .collect();
                        format!("ZADD {name} {}", pairs.join(" "))
                    }),
                "stream" => query(conn, &cmd("XRANGE", &[raw, b"-", b"+"]))
                    .await
                    .ok()
                    .map(|reply| {
                        as_items(reply)
                            .into_iter()
                            .map(|entry| {
                                let mut parts = as_items(entry).into_iter();
                                let id = parts
                                    .next()
                                    .as_ref()
                                    .and_then(reply_text)
                                    .unwrap_or_default();
                                let fields: Vec<String> = parts
                                    .next()
                                    .map(as_items)
                                    .unwrap_or_default()
                                    .iter()
                                    .map(|item| quote(&as_bytes(item)))
                                    .collect();
                                format!("XADD {name} {id} {}", fields.join(" "))
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    }),
                _ => None,
            };
            match fetched {
                Some(text) if !text.trim().is_empty() => lines.push(text),
                _ => lines.push(format!(
                    "# {kind} values cannot be scripted; use DUMP/RESTORE instead."
                )),
            }
        }
        if ttl > 0 {
            lines.push(format!("PEXPIRE {name} {ttl}"));
        }
        lines.join("\n")
    }

    pub(crate) async fn completion_columns(
        &self,
        schema: Option<&str>,
        key: &str,
    ) -> Result<Vec<String>, DbError> {
        let db = parse_db(schema).unwrap_or(self.default_db);
        let raw = key.as_bytes();
        let mut conn = self.conn_for_key(db, raw).await?;
        let kind = reply_text(&query(&mut conn, &cmd("TYPE", &[raw])).await?).unwrap_or_default();
        Ok(self.field_names(&mut conn, &kind, raw).await)
    }

    pub(crate) async fn explain(&self, _sql: &str) -> Result<Plan, DbError> {
        Err(DbError::Other(String::from(
            "Redis commands have no query plan.",
        )))
    }

    pub(crate) async fn session(&self) -> Result<Conn, DbError> {
        Ok(Conn {
            conn: self.dedicated(self.default_db).await?,
            db: self.default_db,
            queued: None,
        })
    }

    pub(crate) async fn execute(
        &self,
        mut session: Option<&mut Conn>,
        script: &str,
        options: &ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<ScriptRun, DbError> {
        let commands = parse_script(script).map_err(|message| DbError::Syntax {
            message,
            position: None,
        })?;
        let statements: Vec<Statement<'_>> = commands
            .iter()
            .map(|command| Statement {
                text: &script[command.span.clone()],
                span: command.span.clone(),
            })
            .collect();
        let by_start: HashMap<usize, &Command> = commands
            .iter()
            .map(|command| (command.span.start, command))
            .collect();
        let requested = match options
            .database
            .as_deref()
            .map(str::trim)
            .filter(|db| !db.is_empty())
        {
            None => None,
            Some(raw) => Some(parse_db(Some(raw)).ok_or_else(|| {
                invalid(format!("Redis database must be a number, not `{raw}`."))
            })?),
        };
        let mut current = requested
            .or_else(|| session.as_ref().map(|conn| conn.db))
            .unwrap_or(self.default_db);
        if let Some(conn) = session.as_deref_mut()
            && conn.db != current
        {
            query(&mut conn.conn, redis::cmd("SELECT").arg(current)).await?;
            conn.db = current;
        }
        let read_only = |text: &str| {
            let parsed = parse_script(text).ok()?;
            let command = parsed.first()?;
            (!is_read_only(command)).then_some(DbError::ReadOnlyStatement)
        };
        let limit = options.row_limit;
        let in_session = session.is_some();
        let mut runner = Runner::new(
            &statements,
            options,
            cancel,
            Some(&read_only as &crate::native::common::ReadOnlyCheck),
        )?;
        while let Some(statement) = runner.next() {
            let started = std::time::Instant::now();
            let finished: Option<Result<Step, DbError>> = cancellable(cancel, async {
                let command = by_start
                    .get(&statement.span.start)
                    .copied()
                    .ok_or(DbError::EmptyQuery)?;
                let name = command.name();
                if NEVER.contains(&name.as_str()) {
                    return Err(DbError::Other(format!(
                        "{name} is not available in the query editor; use redis-cli for streaming or connection-level commands."
                    )));
                }
                let switch = if name == "SELECT" {
                    Some(parse_db(command.arg_text(1).as_deref()).ok_or_else(|| {
                        invalid("SELECT needs a database number.")
                    })?)
                } else {
                    None
                };
                if !in_session && SESSION_ONLY.contains(&name.as_str()) && switch.is_none() {
                    return Err(DbError::Other(format!(
                        "{name} needs a dedicated session; run it from a query tab with its own session."
                    )));
                }
                let mut redis_command = redis::Cmd::new();
                for arg in &command.args {
                    redis_command.arg(arg.as_slice());
                }
                let reply = match session.as_deref_mut() {
                    Some(conn) => {
                        let reply = self.session_step(conn, &name, &redis_command).await?;
                        if let Some(db) = switch {
                            conn.db = db;
                        }
                        reply
                    }
                    None if switch.is_some() => {
                        let db = switch.unwrap_or(current);
                        self.shared(db).await?;
                        current = db;
                        Reply::Okay
                    }
                    None => {
                        self.call(current, &redis_command).await?
                    }
                };
                let (table, notices) = tabulate(command, reply, limit)?;
                let output: Output = table.into_output(statement.text, Duration::ZERO);
                Ok(Step::one(output).with_notices(notices))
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
    fn verify_ca_without_a_ca_file_is_refused() {
        let mut params = ConnectParams::new(DriverKind::Redis);
        params.host = String::from("cache.internal");
        params.ssl_mode = SslMode::VerifyCa;
        let refused = build_client(&params, String::from("cache.internal"), 6379, 0, false);
        assert!(matches!(refused, Err(DbError::InvalidConfig(_))));
        params.ssl_mode = SslMode::VerifyFull;
        assert!(build_client(&params, String::from("cache.internal"), 6379, 0, false).is_ok());
    }

    #[test]
    fn database_names_accept_both_spellings() {
        assert_eq!(parse_db(Some("3")), Some(3));
        assert_eq!(parse_db(Some("db12")), Some(12));
        assert_eq!(parse_db(Some("x")), None);
        assert_eq!(parse_db(Some("-1")), None);
    }

    #[test]
    fn keys_group_by_their_first_segment() {
        let keys = vec![
            (String::from("session:b"), String::from("hash")),
            (String::from("session:a"), String::from("hash")),
            (String::from("queue:emails"), String::from("list")),
            (String::from("feature_flags"), String::from("set")),
            (String::from("rate:1"), String::from("string")),
            (String::from("rate:2"), String::from("hash")),
        ];
        let nodes = group_keys(keys, false);
        let names: Vec<&str> = nodes.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(
            names,
            ["feature_flags", "queue:emails", "rate:*", "session:*"]
        );
        assert_eq!(nodes[2].detail.as_deref(), Some("2 keys"));
        assert_eq!(nodes[3].detail.as_deref(), Some("hash · 2"));
        assert_eq!(nodes[3].children[0].name, "session:a");
        assert!(
            group_keys(
                vec![
                    (String::from("a:1"), String::from("set")),
                    (String::from("a:2"), String::from("set"))
                ],
                true
            )[0]
            .detail
            .as_deref()
            .is_some_and(|detail| detail.ends_with('+'))
        );
    }

    #[test]
    fn keyspace_info_lists_used_databases() {
        let info =
            "# Keyspace\r\ndb0:keys=12,expires=0,avg_ttl=0\r\ndb3:keys=1,expires=1,avg_ttl=5\r\n";
        assert_eq!(parse_keyspace(info), [(0, 12), (3, 1)]);
        assert_eq!(
            info_field("redis_version:7.2.4\r\n", "redis_version"),
            Some("7.2.4")
        );
    }

    #[test]
    fn values_are_quoted_for_scripts_only_when_needed() {
        assert_eq!(quote(b"plain"), "plain");
        assert_eq!(quote(b"two words"), "\"two words\"");
        assert_eq!(quote(b"a\"b\n"), "\"a\\\"b\\n\"");
        assert_eq!(quote(&[0, 255]), "\"\\x00\\xff\"");
        assert_eq!(quote(b""), "\"\"");
    }

    #[test]
    fn cluster_nodes_list_reachable_masters() {
        let nodes = "a1 172.17.0.2:6379@16379,node-a myself,master - 0 0 1 connected 0-5460\nb2 172.17.0.3:6379@16379 master - 0 1 2 connected 5461-10922\nc3 172.17.0.4:6379@16379 slave b2 0 1 2 connected\nd4 172.17.0.5:6379@16379 master,fail - 0 1 3 connected\ne5 :0@0 master,noaddr - 0 1 4 disconnected";
        assert_eq!(
            master_addresses(nodes),
            vec![
                (String::from("172.17.0.2:6379"), true),
                (String::from("172.17.0.3:6379"), false),
            ]
        );
        let current = ConnectionAddr::Tcp(String::from("redis.internal"), 6379);
        assert_eq!(
            node_address("10.0.0.5:7001", &current),
            Some((String::from("10.0.0.5"), 7001))
        );
        assert_eq!(
            node_address(":7002", &current),
            Some((String::from("redis.internal"), 7002))
        );
        assert_eq!(
            node_address("[::1]:7003@17003", &current),
            Some((String::from("::1"), 7003))
        );
        assert_eq!(node_address("nonsense", &current), None);
    }

    #[test]
    fn the_sentinel_master_comes_from_the_connection_options() {
        let mut params = ConnectParams::new(KIND);
        assert_eq!(sentinel_master(&params), None);
        params.options = vec![(String::from("Sentinel_Master"), String::from(" mymaster "))];
        assert_eq!(sentinel_master(&params).as_deref(), Some("mymaster"));
        params.options = vec![(String::from("sentinel_master"), String::from("  "))];
        assert_eq!(sentinel_master(&params), None);
    }
}
