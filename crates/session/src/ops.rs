use i18n::t;
use std::{
    future::Future,
    path::PathBuf,
    pin::pin,
    sync::Arc,
    time::{Duration, Instant},
};

use db::{
    CancelToken, Client, ConnectParams, DbError, ExecuteOptions, NoticeLevel, Plan, ServerVersion,
    StatementOutcome,
};
use domain::{
    ConnectionId, ConnectionProfile, ConnectionStatus, ConsoleLevel, DriverKind, SchemaObject,
    TableStructure,
};
use futures::{
    channel::oneshot,
    future::{Either, select},
};
use gpui::{AppContext, Context, Task};
use storage::{CryoDbImportReport, CryoDbSource, HistoryStatus, NewHistoryEntry, SecretKey};

use crate::{
    demo,
    error::SessionError,
    mapping::{connect_params, needs_password},
    session::{Attempt, CONSOLE_SOURCE, Session, SessionEvent},
    stores::{HistoryStore, SavedQueryStore, console_log},
    time::now_unix,
};

pub const LOG_STATEMENT_CHARS: usize = 240;

#[derive(Clone, Debug)]
pub struct ConnectionTest {
    pub version: ServerVersion,
    pub latency: Duration,
}

struct Connected {
    client: Client,
    version: ServerVersion,
    objects: Result<Vec<SchemaObject>, DbError>,
    elapsed: Duration,
}

struct ConnectPlan {
    params: ConnectParams,
    wants_password: bool,
    wants_ssh_secret: bool,
    demo_path: Option<PathBuf>,
}

type Executed = (
    Result<Vec<StatementOutcome>, DbError>,
    Vec<storage::HistoryEntry>,
);

fn received<T>(result: Result<Result<T, DbError>, oneshot::Canceled>) -> Result<T, SessionError> {
    match result {
        Ok(result) => result.map_err(SessionError::from),
        Err(_) => Err(SessionError::Cancelled),
    }
}

async fn open_client(params: ConnectParams, cancel: CancelToken) -> Result<Client, DbError> {
    let connect = pin!(Client::connect(params));
    let cancelled = pin!(cancel.cancelled());
    match select(connect, cancelled).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(DbError::Cancelled),
    }
}

async fn establish(
    plan: ConnectPlan,
    storage: storage::Storage,
    id: ConnectionId,
    cancel: CancelToken,
    catalog: Option<Option<String>>,
) -> Result<Connected, DbError> {
    let started = Instant::now();
    let ConnectPlan {
        mut params,
        wants_password,
        wants_ssh_secret,
        demo_path,
    } = plan;
    if wants_ssh_secret
        && let Some(ssh) = params.ssh.as_mut()
        && ssh.secret.is_none()
    {
        ssh.secret = storage.secret(&SecretKey::Ssh(id.0)).ok().flatten();
    }
    if let Some(path) = demo_path {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| DbError::Other(error.to_string()))?;
        }
        demo::ensure_database(&path).await?;
    }
    if wants_password {
        params.password = storage.secret(&SecretKey::Connection(id.0)).ok().flatten();
    }
    let client = open_client(params, cancel).await?;
    let version = match client.server_version().await {
        Ok(version) => version,
        Err(error) => {
            client.close().await;
            return Err(error);
        }
    };
    let objects = match catalog {
        Some(database) => client.catalog(database.as_deref()).await,
        None => Ok(Vec::new()),
    };
    Ok(Connected {
        client,
        version,
        objects,
        elapsed: started.elapsed(),
    })
}

pub(crate) const fn browses_by_database(driver: DriverKind) -> bool {
    matches!(driver, DriverKind::MySql | DriverKind::MariaDb)
}

const fn reconnects_per_database(driver: DriverKind) -> bool {
    matches!(driver, DriverKind::Postgres | DriverKind::CockroachDb)
}

fn one_line(statement: &str) -> String {
    let redacted = crate::sql_text::redact_secrets(statement);
    let flat = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(LOG_STATEMENT_CHARS) {
        Some((index, _)) => format!("{}…", &flat[..index]),
        None => flat,
    }
}

fn outcome_rows(outcome: &StatementOutcome) -> Option<u64> {
    outcome
        .rows()
        .map(|rows| domain::ResultSet::row_count(rows.as_ref()) as u64)
        .or_else(|| outcome.rows_affected())
}

fn history_status(error: Option<&DbError>) -> HistoryStatus {
    match error {
        None => HistoryStatus::Success,
        Some(error) if error.is_cancelled() => HistoryStatus::Cancelled,
        Some(_) => HistoryStatus::Failed,
    }
}

fn history_entries(
    id: ConnectionId,
    sql: &str,
    result: &Result<Vec<StatementOutcome>, DbError>,
    database: Option<String>,
    started_at: i64,
    elapsed: Duration,
) -> Vec<NewHistoryEntry> {
    let millis = |duration: Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    match result {
        Ok(outcomes) => {
            let mut offset = Duration::ZERO;
            outcomes
                .iter()
                .map(|outcome| {
                    let entry = NewHistoryEntry {
                        connection_id: id.0,
                        database: database.clone(),
                        statement: outcome.statement.to_string(),
                        started_at: started_at + i64::try_from(offset.as_secs()).unwrap_or(0),
                        duration_ms: millis(outcome.elapsed),
                        rows: outcome_rows(outcome),
                        status: history_status(outcome.error()),
                        error: outcome.error().map(ToString::to_string),
                    };
                    offset += outcome.elapsed;
                    entry
                })
                .collect()
        }
        Err(DbError::EmptyQuery) => Vec::new(),
        Err(error) => vec![NewHistoryEntry {
            connection_id: id.0,
            database,
            statement: sql.trim().to_string(),
            started_at,
            duration_ms: millis(elapsed),
            rows: None,
            status: history_status(Some(error)),
            error: Some(error.to_string()),
        }],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SameEndpoint {
    database: bool,
    ssh: bool,
}

fn same_endpoint(saved: &ConnectionProfile, edited: &ConnectionProfile) -> SameEndpoint {
    let same_text = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let ssh = saved.ssh.enabled == edited.ssh.enabled
        && same_text(&saved.ssh.host, &edited.ssh.host)
        && saved.ssh.port == edited.ssh.port
        && saved.ssh.user.trim() == edited.ssh.user.trim()
        && saved.ssh.auth == edited.ssh.auth
        && saved.ssh.key_path.trim() == edited.ssh.key_path.trim()
        && saved.ssh.jump_host.as_deref().map(str::trim)
            == edited.ssh.jump_host.as_deref().map(str::trim);
    let database = saved.driver == edited.driver
        && same_text(&saved.host, &edited.host)
        && saved.port == edited.port
        && saved.user.trim() == edited.user.trim()
        && saved.socket.trim() == edited.socket.trim()
        && saved.url.trim() == edited.url.trim()
        && saved.auth == edited.auth
        && ssh;
    SameEndpoint { database, ssh }
}

impl Session {
    pub(crate) fn log(
        &self,
        id: Option<ConnectionId>,
        level: ConsoleLevel,
        message: impl Into<Arc<str>>,
        duration: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        let source: Arc<str> = id
            .and_then(|id| self.connection(id))
            .map(|connection| connection.name.clone())
            .unwrap_or_else(|| Arc::from(CONSOLE_SOURCE));
        console_log(cx, level, source, message, duration);
    }

    pub(crate) fn client_for(&self, id: ConnectionId) -> Result<Client, SessionError> {
        if self.connection(id).is_none() {
            return Err(SessionError::UnknownConnection(id));
        }
        self.clients
            .get(&id)
            .cloned()
            .ok_or(SessionError::NotConnected(id))
    }

    fn run<T, Fut>(
        &self,
        id: ConnectionId,
        cx: &mut Context<Self>,
        op: impl FnOnce(Client) -> Fut,
    ) -> Task<Result<T, SessionError>>
    where
        T: Send + 'static,
        Fut: Future<Output = Result<T, DbError>> + Send + 'static,
    {
        let client = match self.client_for(id) {
            Ok(client) => client,
            Err(error) => return Task::ready(Err(error)),
        };
        let receiver = runtime::spawn_result(op(client));
        cx.spawn(async move |_, _| received(receiver.await))
    }

    fn plan(
        &self,
        profile: &ConnectionProfile,
        read_only: bool,
        demo: bool,
        cx: &Context<Self>,
    ) -> Result<ConnectPlan, SessionError> {
        let mut params = connect_params(profile, read_only, Self::default_connect_timeout(cx))?;
        if let Some(ssh) = params.ssh.as_mut() {
            ssh.use_agent = cx
                .try_global::<settings::Settings>()
                .is_none_or(|settings| settings.connections.use_ssh_agent);
        }
        Ok(ConnectPlan {
            wants_ssh_secret: !demo && params.ssh.is_some(),
            wants_password: !demo && needs_password(profile) && params.password.is_none(),
            demo_path: demo.then(|| PathBuf::from(profile.file.trim())),
            params,
        })
    }

    pub fn test_connection(
        &self,
        profile: ConnectionProfile,
        password: Option<String>,
        ssh_secret: Option<String>,
        saved: Option<ConnectionId>,
        cx: &mut Context<Self>,
    ) -> Task<Result<ConnectionTest, SessionError>> {
        let demo = profile.is_file_based()
            && std::path::Path::new(profile.file.trim()) == self.demo_database_path();
        let mut plan = match self.plan(&profile, profile.read_only, demo, cx) {
            Ok(plan) => plan,
            Err(error) => return Task::ready(Err(error)),
        };
        let saved = saved.and_then(|id| {
            let stored = self.connection(id).filter(|_| !demo::is_demo_id(id))?;
            Some((id, same_endpoint(&stored.profile, &profile)))
        });
        let reuse_password = saved.is_some_and(|(_, same)| same.database);
        let reuse_ssh = saved.is_some_and(|(_, same)| same.ssh);
        let saved = saved.map(|(id, _)| id);
        match password.filter(|password| !password.is_empty()) {
            Some(password) => {
                plan.params.password = Some(password);
                plan.wants_password = false;
            }
            None => plan.wants_password &= reuse_password,
        }
        match (
            plan.params.ssh.as_mut(),
            ssh_secret.filter(|secret| !secret.is_empty()),
        ) {
            (Some(ssh), Some(secret)) => {
                ssh.secret = Some(secret);
                plan.wants_ssh_secret = false;
            }
            _ => plan.wants_ssh_secret &= reuse_ssh,
        }
        let storage = self.storage.clone();
        let receiver = runtime::spawn_result(async move {
            let connected = establish(
                plan,
                storage,
                saved.unwrap_or(ConnectionId(0)),
                CancelToken::new(),
                None,
            )
            .await?;
            let latency = connected.client.ping().await;
            connected.client.close().await;
            Ok(ConnectionTest {
                version: connected.version,
                latency: latency.unwrap_or(connected.elapsed),
            })
        });
        cx.spawn(async move |_, _| received(receiver.await))
    }

    pub fn run_tool(
        &self,
        id: ConnectionId,
        build: impl FnOnce(&db::tools::ToolTarget) -> Result<db::tools::ToolSpec, DbError>
        + Send
        + 'static,
        cancel: CancelToken,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, SessionError>> {
        let Some(connection) = self.connection(id) else {
            return Task::ready(Err(SessionError::UnknownConnection(id)));
        };
        if connection.demo || connection.profile.is_file_based() {
            return Task::ready(Err(SessionError::Unsupported(String::from(
                "This connection is a file, so there is no server to back up with a tool.",
            ))));
        }
        let profile = connection.profile.clone();
        let mut plan = match self.plan(&profile, profile.read_only, false, cx) {
            Ok(plan) => plan,
            Err(error) => return Task::ready(Err(error)),
        };
        let (password, ssh_secret) = self.transient_secrets.get(&id).cloned().unwrap_or_default();
        if let Some(password) = password.filter(|password| !password.is_empty()) {
            plan.params.password = Some(password);
            plan.wants_password = false;
        }
        if let (Some(ssh), Some(secret)) = (
            plan.params.ssh.as_mut(),
            ssh_secret.filter(|secret| !secret.is_empty()),
        ) {
            ssh.secret = Some(secret);
        }
        let storage = self.storage.clone();
        let receiver = runtime::spawn_result(async move {
            let ConnectPlan {
                mut params,
                wants_password,
                wants_ssh_secret,
                ..
            } = plan;
            if wants_ssh_secret
                && let Some(ssh) = params.ssh.as_mut()
                && ssh.secret.is_none()
            {
                ssh.secret = storage.secret(&SecretKey::Ssh(id.0)).ok().flatten();
            }
            if wants_password {
                params.password = storage.secret(&SecretKey::Connection(id.0)).ok().flatten();
            }
            let target = {
                let prepare = pin!(db::tools::tool_target(params));
                let cancelled = pin!(cancel.cancelled());
                match select(prepare, cancelled).await {
                    Either::Left((target, _)) => target?,
                    Either::Right(_) => return Err(DbError::Cancelled),
                }
            };
            let spec = build(&target)?;
            let log = db::tools::run_tool(spec, cancel).await;
            drop(target);
            log
        });
        cx.spawn(async move |_, _| received(receiver.await))
    }

    pub fn connect(
        &mut self,
        id: ConnectionId,
        read_only_override: Option<bool>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SessionError>> {
        let (password, ssh_secret) = self.transient_secrets.get(&id).cloned().unwrap_or_default();
        self.connect_with_secrets(id, read_only_override, password, ssh_secret, cx)
    }

    pub fn connect_with_password(
        &mut self,
        id: ConnectionId,
        read_only_override: Option<bool>,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SessionError>> {
        self.connect_with_secrets(id, read_only_override, password, None, cx)
    }

    pub fn connect_with_secrets(
        &mut self,
        id: ConnectionId,
        read_only_override: Option<bool>,
        password: Option<String>,
        ssh_secret: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SessionError>> {
        let password = password.filter(|secret| !secret.is_empty());
        let ssh_secret = ssh_secret.filter(|secret| !secret.is_empty());
        if password.is_some() || ssh_secret.is_some() {
            let entry = self.transient_secrets.entry(id).or_default();
            if password.is_some() {
                entry.0 = password.clone();
            }
            if ssh_secret.is_some() {
                entry.1 = ssh_secret.clone();
            }
        }
        let Some(connection) = self.connection(id) else {
            return Task::ready(Err(SessionError::UnknownConnection(id)));
        };
        if connection.is_connected() && self.clients.contains_key(&id) {
            return Task::ready(Ok(()));
        }
        let profile = connection.profile.clone();
        let read_only = read_only_override.unwrap_or(profile.read_only);
        let plan = self
            .plan(&profile, read_only, connection.demo, cx)
            .map(|mut plan| {
                if let Some(password) = password.filter(|password| !password.is_empty()) {
                    plan.params.password = Some(password);
                    plan.wants_password = false;
                }
                if let (Some(ssh), Some(secret)) = (
                    plan.params.ssh.as_mut(),
                    ssh_secret.filter(|secret| !secret.is_empty()),
                ) {
                    ssh.secret = Some(secret);
                }
                plan
            });
        let catalog_database = browses_by_database(profile.driver)
            .then(|| profile.database_name().map(str::to_string))
            .flatten();
        self.start_connect(id, plan, read_only, catalog_database, cx)
    }

    fn start_connect(
        &mut self,
        id: ConnectionId,
        plan: Result<ConnectPlan, SessionError>,
        read_only: bool,
        catalog_database: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SessionError>> {
        if let Some(previous) = self.attempts.remove(&id) {
            previous.cancel.cancel();
        }
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                self.set_status(id, ConnectionStatus::Failed, Some(error.to_string()), cx);
                self.log(
                    Some(id),
                    ConsoleLevel::Error,
                    format!("Could not connect: {error}"),
                    None,
                    cx,
                );
                return Task::ready(Err(error));
            }
        };
        let attempt = self.next_attempt;
        self.next_attempt += 1;
        let cancel = CancelToken::new();
        self.attempts.insert(
            id,
            Attempt {
                id: attempt,
                cancel: cancel.clone(),
            },
        );
        let endpoint = plan.params.endpoint();
        if let Some(connection) = self.connection_mut(id) {
            connection.read_only = read_only;
        }
        self.set_status(id, ConnectionStatus::Connecting, None, cx);
        self.log(
            Some(id),
            ConsoleLevel::Info,
            format!("Connecting to {endpoint}…"),
            None,
            cx,
        );
        let storage = self.storage.clone();
        let receiver =
            runtime::spawn_result(establish(plan, storage, id, cancel, Some(catalog_database)));
        let (sender, outcome) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = received(receiver.await);
            let finished = this
                .update(cx, |this, cx| this.finish_connect(id, attempt, result, cx))
                .unwrap_or(Err(SessionError::Closed));
            let _ = sender.send(finished);
        })
        .detach();
        cx.spawn(async move |_, _| outcome.await.unwrap_or(Err(SessionError::Closed)))
    }

    fn finish_connect(
        &mut self,
        id: ConnectionId,
        attempt: u64,
        result: Result<Connected, SessionError>,
        cx: &mut Context<Self>,
    ) -> Result<(), SessionError> {
        let current = self
            .attempts
            .get(&id)
            .is_some_and(|pending| pending.id == attempt);
        if !current || self.connection(id).is_none() {
            if let Ok(connected) = result {
                runtime::spawn(async move { connected.client.close().await });
            }
            return Err(SessionError::Cancelled);
        }
        self.attempts.remove(&id);
        match result {
            Ok(connected) => {
                let Connected {
                    client,
                    version,
                    objects,
                    elapsed,
                } = connected;
                let (objects, catalog_error) = match objects {
                    Ok(objects) => (objects, None),
                    Err(error) => (Vec::new(), Some(error)),
                };
                let read_only = client.is_read_only();
                let tunnel_warning = client.tunnel_warning().map(str::to_string);
                let database = client.default_database().map(Arc::from);
                let endpoint = client.endpoint().to_string();
                if let Some(previous) = self.clients.insert(id, client) {
                    runtime::spawn(async move { previous.close().await });
                }
                if let Some(connection) = self.connection_mut(id) {
                    connection.server_version = version.to_string().into();
                    connection.objects = objects;
                    connection.status = ConnectionStatus::Connected;
                    connection.error = None;
                    connection.read_only = read_only;
                    if database.is_some() {
                        connection.database = database;
                    }
                }
                cx.emit(SessionEvent::StatusChanged(id));
                cx.emit(SessionEvent::CatalogLoaded(id));
                self.touch_last_used(id, cx);
                let mode = if read_only { " (read-only)" } else { "" };
                self.log(
                    Some(id),
                    ConsoleLevel::Info,
                    format!("Connected to {endpoint} · {version}{mode}"),
                    Some(elapsed),
                    cx,
                );
                if let Some(warning) = tunnel_warning {
                    self.log(Some(id), ConsoleLevel::Warning, warning, None, cx);
                }
                if let Some(error) = catalog_error {
                    self.log(
                        Some(id),
                        ConsoleLevel::Warning,
                        format!("Connected, but the schema could not be loaded: {error}"),
                        None,
                        cx,
                    );
                }
                cx.notify();
                Ok(())
            }
            Err(SessionError::Cancelled) => {
                self.set_status(id, ConnectionStatus::Disconnected, None, cx);
                self.log(
                    Some(id),
                    ConsoleLevel::Info,
                    t("Connection cancelled"),
                    None,
                    cx,
                );
                Err(SessionError::Cancelled)
            }
            Err(error) => {
                self.set_status(id, ConnectionStatus::Failed, Some(error.to_string()), cx);
                self.log(
                    Some(id),
                    ConsoleLevel::Error,
                    format!("Could not connect: {error}"),
                    None,
                    cx,
                );
                Err(error)
            }
        }
    }

    pub fn cancel_connect(&mut self, id: ConnectionId, cx: &mut Context<Self>) -> bool {
        let Some(attempt) = self.attempts.remove(&id) else {
            return false;
        };
        attempt.cancel.cancel();
        let status = if self.clients.contains_key(&id) {
            ConnectionStatus::Connected
        } else {
            ConnectionStatus::Disconnected
        };
        self.set_status(id, status, None, cx);
        self.log(
            Some(id),
            ConsoleLevel::Info,
            t("Connection cancelled"),
            None,
            cx,
        );
        true
    }

    pub fn disconnect(&mut self, id: ConnectionId, cx: &mut Context<Self>) -> Task<()> {
        if let Some(attempt) = self.attempts.remove(&id) {
            attempt.cancel.cancel();
        }
        let client = self.clients.remove(&id);
        let Some(connection) = self.connection_mut(id) else {
            return Task::ready(());
        };
        let was_open = client.is_some() || connection.status != ConnectionStatus::Disconnected;
        connection.status = ConnectionStatus::Disconnected;
        connection.error = None;
        connection.objects.clear();
        connection.read_only = connection.profile.read_only;
        connection.database = connection.profile.database_name().map(Arc::from);
        cx.emit(SessionEvent::StatusChanged(id));
        cx.emit(SessionEvent::CatalogLoaded(id));
        cx.notify();
        if was_open {
            self.log(Some(id), ConsoleLevel::Info, t("Disconnected"), None, cx);
        }
        match client {
            Some(client) => {
                let (sender, closed) = oneshot::channel();
                runtime::spawn(async move {
                    client.close().await;
                    let _ = sender.send(());
                });
                cx.spawn(async move |_, _| {
                    let _ = closed.await;
                })
            }
            None => Task::ready(()),
        }
    }

    pub fn disconnect_all(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let ids: Vec<ConnectionId> = self
            .connections
            .iter()
            .filter(|connection| {
                self.clients.contains_key(&connection.id)
                    || self.attempts.contains_key(&connection.id)
            })
            .map(|connection| connection.id)
            .collect();
        let tasks: Vec<Task<()>> = ids.into_iter().map(|id| self.disconnect(id, cx)).collect();
        cx.spawn(async move |_, _| {
            futures::future::join_all(tasks).await;
        })
    }

    pub fn refresh_catalog(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SessionError>> {
        let database = self
            .connection(id)
            .filter(|connection| browses_by_database(connection.driver))
            .and_then(|connection| connection.database.as_deref().map(str::to_string));
        let started = Instant::now();
        let load = self.run(id, cx, |client| async move {
            client.catalog(database.as_deref()).await
        });
        let (sender, outcome) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = load.await;
            let finished = this.update(cx, |this, cx| match result {
                Ok(objects) => {
                    if let Some(connection) = this.connection_mut(id) {
                        connection.objects = objects;
                    }
                    this.changed(SessionEvent::CatalogLoaded(id), cx);
                    this.log(
                        Some(id),
                        ConsoleLevel::Debug,
                        t("Schema refreshed"),
                        Some(started.elapsed()),
                        cx,
                    );
                    Ok(())
                }
                Err(error) => {
                    this.log(
                        Some(id),
                        ConsoleLevel::Error,
                        format!("Could not refresh the schema: {error}"),
                        None,
                        cx,
                    );
                    Err(error)
                }
            });
            let _ = sender.send(finished.unwrap_or(Err(SessionError::Closed)));
        })
        .detach();
        cx.spawn(async move |_, _| outcome.await.unwrap_or(Err(SessionError::Closed)))
    }

    pub fn structure(
        &mut self,
        id: ConnectionId,
        schema: impl Into<String>,
        table: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<TableStructure, SessionError>> {
        let (schema, table) = (schema.into(), table.into());
        self.run(id, cx, move |client| async move {
            let mut structure = client.structure(&schema, &table).await?;
            structure.connection = id;
            Ok(structure)
        })
    }

    pub fn explain(
        &mut self,
        id: ConnectionId,
        sql: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Plan, SessionError>> {
        let sql = sql.into();
        self.run(
            id,
            cx,
            move |client| async move { client.explain(&sql).await },
        )
    }

    pub fn completion_columns(
        &mut self,
        id: ConnectionId,
        schema: Option<String>,
        table: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<Arc<str>>, SessionError>> {
        let table = table.into();
        self.run(id, cx, move |client| async move {
            client.completion_columns(schema.as_deref(), &table).await
        })
    }

    pub fn databases(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<Arc<str>>, SessionError>> {
        self.run(id, cx, |client| async move { client.databases().await })
    }

    pub fn open_db_session(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Task<Result<db::Session, SessionError>> {
        self.run(id, cx, |client| async move { client.session().await })
    }

    pub fn supports_database_switch(&self, id: ConnectionId) -> bool {
        self.connection(id).is_some_and(|connection| {
            browses_by_database(connection.driver) || reconnects_per_database(connection.driver)
        })
    }

    pub fn switch_database(
        &mut self,
        id: ConnectionId,
        database: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SessionError>> {
        let database = database.into();
        let Some(connection) = self.connection(id) else {
            return Task::ready(Err(SessionError::UnknownConnection(id)));
        };
        if connection.database.as_deref() == Some(database.as_str()) && connection.is_connected() {
            return Task::ready(Ok(()));
        }
        let driver = connection.driver;
        if browses_by_database(driver) {
            if !self.clients.contains_key(&id) {
                return Task::ready(Err(SessionError::NotConnected(id)));
            }
            if let Some(connection) = self.connection_mut(id) {
                connection.database = Some(database.as_str().into());
            }
            self.changed(SessionEvent::ConnectionUpdated(id), cx);
            return self.refresh_catalog(id, cx);
        }
        if !reconnects_per_database(driver) {
            return Task::ready(Err(SessionError::Unsupported(format!(
                "{} connections cannot switch databases.",
                driver.name()
            ))));
        }
        let profile = connection.profile.clone();
        let read_only = connection.read_only;
        let demo = connection.demo;
        let plan = self.plan(&profile, read_only, demo, cx).map(|mut plan| {
            plan.params.database = Some(database);
            plan
        });
        if let Some(client) = self.clients.remove(&id) {
            runtime::spawn(async move { client.close().await });
        }
        self.start_connect(id, plan, read_only, None, cx)
    }

    pub fn execute(
        &mut self,
        id: ConnectionId,
        sql: impl Into<String>,
        options: ExecuteOptions,
        cancel: CancelToken,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<StatementOutcome>, SessionError>> {
        self.execute_with(id, None, sql.into(), options, cancel, true, cx)
    }

    pub fn execute_untracked(
        &mut self,
        id: ConnectionId,
        sql: impl Into<String>,
        options: ExecuteOptions,
        cancel: CancelToken,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<StatementOutcome>, SessionError>> {
        self.execute_with(id, None, sql.into(), options, cancel, false, cx)
    }

    pub fn execute_in(
        &mut self,
        id: ConnectionId,
        db_session: db::Session,
        sql: impl Into<String>,
        options: ExecuteOptions,
        cancel: CancelToken,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<StatementOutcome>, SessionError>> {
        self.execute_with(id, Some(db_session), sql.into(), options, cancel, true, cx)
    }

    pub fn execute_in_untracked(
        &mut self,
        id: ConnectionId,
        db_session: db::Session,
        sql: impl Into<String>,
        options: ExecuteOptions,
        cancel: CancelToken,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<StatementOutcome>, SessionError>> {
        self.execute_with(id, Some(db_session), sql.into(), options, cancel, false, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_with(
        &mut self,
        id: ConnectionId,
        db_session: Option<db::Session>,
        sql: String,
        mut options: ExecuteOptions,
        cancel: CancelToken,
        track: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<StatementOutcome>, SessionError>> {
        let client = match self.client_for(id) {
            Ok(client) => client,
            Err(error) => return Task::ready(Err(error)),
        };
        let Some(connection) = self.connection(id) else {
            return Task::ready(Err(SessionError::UnknownConnection(id)));
        };
        if connection.read_only {
            options.read_only = true;
        }
        if options.database.is_none() && browses_by_database(connection.driver) {
            options.database = connection.database.as_deref().map(str::to_string);
        }
        let history_database = options
            .database
            .clone()
            .or_else(|| connection.database.as_deref().map(str::to_string));
        let timeout = connection
            .profile
            .options
            .query_timeout_secs
            .filter(|secs| *secs > 0);
        let timed_out = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watchdog = timeout.map(|secs| {
            let cancel = cancel.clone();
            let timed_out = timed_out.clone();
            runtime::spawn(async move {
                runtime::sleep(Duration::from_secs(u64::from(secs))).await;
                timed_out.store(true, std::sync::atomic::Ordering::SeqCst);
                cancel.cancel();
            })
        });
        let storage = self.storage.clone();
        let script = sql.clone();
        let receiver = runtime::spawn_result(async move {
            let started_at = now_unix();
            let started = Instant::now();
            let result = match db_session {
                Some(db_session) => db_session.execute(&script, options, cancel).await,
                None => client.execute(&script, options, cancel).await,
            };
            if let Some(watchdog) = watchdog {
                watchdog.abort();
            }
            let recorded = if track {
                let entries = history_entries(
                    id,
                    &script,
                    &result,
                    history_database,
                    started_at,
                    started.elapsed(),
                );
                storage
                    .record_history_batch(entries)
                    .unwrap_or_else(|error| {
                        eprintln!("cryo: failed to save the query history: {error}");
                        Vec::new()
                    })
            } else {
                Vec::new()
            };
            (result, recorded)
        });
        cx.spawn(async move |this, cx| {
            let Ok(executed) = receiver.await else {
                return Err(SessionError::Cancelled);
            };
            this.update(cx, |this, cx| {
                let finished = this.finish_execute(id, &sql, executed, cx);
                if timed_out.load(std::sync::atomic::Ordering::SeqCst)
                    && let Some(secs) = timeout
                {
                    this.log(
                        Some(id),
                        ConsoleLevel::Warning,
                        format!("Stopped after the {secs} s query timeout set on this connection"),
                        None,
                        cx,
                    );
                }
                finished
            })
            .map_err(|_| SessionError::Closed)?
        })
    }

    fn finish_execute(
        &mut self,
        id: ConnectionId,
        sql: &str,
        (result, recorded): Executed,
        cx: &mut Context<Self>,
    ) -> Result<Vec<StatementOutcome>, SessionError> {
        if let Some(history) = HistoryStore::try_global(cx) {
            history.update(cx, |history, cx| history.insert_recorded(recorded, cx));
        }
        match result {
            Ok(outcomes) => {
                let mut schema_changed = false;
                for outcome in &outcomes {
                    self.log(
                        Some(id),
                        ConsoleLevel::Query,
                        one_line(&outcome.statement),
                        Some(outcome.elapsed),
                        cx,
                    );
                    for notice in &outcome.notices {
                        let level = match notice.level {
                            NoticeLevel::Note => ConsoleLevel::Notice,
                            NoticeLevel::Warning => ConsoleLevel::Warning,
                            NoticeLevel::Error => ConsoleLevel::Error,
                        };
                        self.log(Some(id), level, notice.message.clone(), None, cx);
                    }
                    match outcome.error() {
                        Some(error) if error.is_cancelled() => self.log(
                            Some(id),
                            ConsoleLevel::Warning,
                            t("Query cancelled"),
                            None,
                            cx,
                        ),
                        Some(error) => {
                            self.log(Some(id), ConsoleLevel::Error, error.to_string(), None, cx)
                        }
                        None => {
                            schema_changed |= db::sql::schema_change(&outcome.statement).any();
                            let summary = match (outcome.rows(), outcome.rows_affected()) {
                                (Some(rows), _) => {
                                    let count = domain::ResultSet::row_count(rows.as_ref());
                                    let more = if rows.is_truncated() { "+" } else { "" };
                                    format!("{count}{more} rows")
                                }
                                (None, Some(affected)) => format!("{affected} rows affected"),
                                (None, None) => String::from("OK"),
                            };
                            self.log(Some(id), ConsoleLevel::Debug, summary, None, cx);
                        }
                    }
                }
                if schema_changed {
                    self.refresh_catalog(id, cx).detach();
                }
                Ok(outcomes)
            }
            Err(error) => {
                if !matches!(error, DbError::EmptyQuery) {
                    self.log(Some(id), ConsoleLevel::Query, one_line(sql), None, cx);
                }
                if error.is_cancelled() {
                    self.log(
                        Some(id),
                        ConsoleLevel::Warning,
                        t("Query cancelled"),
                        None,
                        cx,
                    );
                } else {
                    self.log(Some(id), ConsoleLevel::Error, error.to_string(), None, cx);
                }
                if error.is_connection_problem() {
                    if let Some(client) = self.clients.remove(&id) {
                        runtime::spawn(async move { client.close().await });
                    }
                    self.set_status(id, ConnectionStatus::Failed, Some(error.to_string()), cx);
                }
                Err(error.into())
            }
        }
    }

    pub fn import_external_connections(
        &mut self,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(String, storage::ExternalImportReport), SessionError>> {
        let storage = self.storage.clone();
        let import = cx.background_spawn(async move {
            let paths = match path {
                Some(path) => vec![path],
                None => std::env::var_os("HOME")
                    .map(|home| storage::external_locations(std::path::Path::new(&home)))
                    .unwrap_or_default(),
            };
            if paths.is_empty() {
                return Err(SessionError::Unsupported(String::from(t(
                    "No DBeaver, DataGrip or TablePlus connections were found on this computer. Pick their connections file instead.",
                ))));
            }
            let mut apps: Vec<&'static str> = Vec::new();
            let mut total = storage::ExternalImportReport::default();
            for path in paths {
                let found = storage::read_external(&path).map_err(SessionError::Unsupported)?;
                let report = storage.import_external(&found)?;
                if !apps.contains(&found.app.name()) {
                    apps.push(found.app.name());
                }
                total.added += report.added;
                total.existing += report.existing;
                total.skipped.extend(report.skipped);
            }
            Ok((apps.join(", "), total))
        });
        cx.spawn(async move |this, cx| {
            let (apps, report) = import.await?;
            this.update(cx, |this, cx| {
                this.reload_connections(cx);
                this.log(
                    None,
                    ConsoleLevel::Info,
                    format!(
                        "Imported from {apps}: {} connections added, {} already there, {} skipped",
                        report.added,
                        report.existing,
                        report.skipped.len()
                    ),
                    None,
                    cx,
                );
            })
            .map_err(|_| SessionError::Closed)?;
            Ok((apps, report))
        })
    }

    pub fn cryodb_source() -> Option<CryoDbSource> {
        CryoDbSource::locate()
    }

    pub fn import_from_cryodb(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Task<Result<CryoDbImportReport, SessionError>> {
        let Some(source) = Self::cryodb_source() else {
            return Task::ready(Err(SessionError::Unsupported(String::from(t(
                "No CryoDB configuration was found on this computer.",
            )))));
        };
        let storage = self.storage.clone();
        let import = cx.background_spawn(async move {
            let snapshot = storage.read_cryodb(&source);
            storage.import_cryodb(&snapshot)
        });
        cx.spawn(async move |this, cx| {
            let report = import.await?;
            this.update(cx, |this, cx| {
                this.reload_connections(cx);
                if let Some(history) = HistoryStore::try_global(cx) {
                    history.update(cx, |history, cx| history.reload(cx));
                }
                if let Some(saved) = SavedQueryStore::try_global(cx) {
                    saved.update(cx, |saved, cx| saved.reload(cx));
                }
                this.log(
                    None,
                    ConsoleLevel::Info,
                    format!(
                        "Imported from CryoDB: {} connections, {} saved queries, {} history entries",
                        report.connections_added, report.saved_queries_added, report.history_added
                    ),
                    None,
                    cx,
                );
                for issue in &report.issues {
                    this.log(None, ConsoleLevel::Warning, issue.clone(), None, cx);
                }
            })
            .map_err(|_| SessionError::Closed)?;
            Ok(report)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_secrets_only_follow_the_same_endpoint() {
        let mut saved = ConnectionProfile::new("db", DriverKind::Postgres);
        saved.host = String::from("db.internal");
        saved.user = String::from("app");
        let same = saved.clone();
        assert_eq!(
            same_endpoint(&saved, &same),
            SameEndpoint {
                database: true,
                ssh: true
            }
        );
        let mut moved = saved.clone();
        moved.host = String::from("attacker.example");
        assert!(!same_endpoint(&saved, &moved).database);
        let mut tunneled = saved.clone();
        tunneled.ssh.enabled = true;
        tunneled.ssh.host = String::from("bastion.example");
        let result = same_endpoint(&saved, &tunneled);
        assert!(!result.database && !result.ssh);
    }

    #[test]
    fn statements_are_flattened_for_the_console() {
        assert_eq!(one_line("SELECT *\n  FROM users\n"), "SELECT * FROM users");
        let long = "x ".repeat(400);
        assert!(one_line(&long).ends_with('…'));
        assert_eq!(one_line(&long).chars().count(), LOG_STATEMENT_CHARS + 1);
    }

    #[test]
    fn whole_script_failures_become_one_history_entry() {
        let result: Result<Vec<StatementOutcome>, DbError> = Err(DbError::Closed);
        let entries = history_entries(
            ConnectionId(3),
            " SELECT 1 ",
            &result,
            Some("main".into()),
            100,
            Duration::from_millis(12),
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].statement, "SELECT 1");
        assert_eq!(entries[0].status, HistoryStatus::Failed);
        assert_eq!(entries[0].duration_ms, 12);
        let empty: Result<Vec<StatementOutcome>, DbError> = Err(DbError::EmptyQuery);
        assert!(history_entries(ConnectionId(3), "", &empty, None, 0, Duration::ZERO).is_empty());
        let cancelled: Result<Vec<StatementOutcome>, DbError> = Err(DbError::Cancelled);
        assert_eq!(
            history_entries(ConnectionId(3), "x", &cancelled, None, 0, Duration::ZERO)[0].status,
            HistoryStatus::Cancelled
        );
    }
}
