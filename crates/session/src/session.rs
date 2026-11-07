use std::{collections::HashMap, future::Future, path::PathBuf, time::Duration};

use db::{CancelToken, Client};
use domain::{
    Connection, ConnectionId, ConnectionProfile, ConnectionStatus, ConsoleLevel, Environment,
};
use gpui::{App, Context, Entity, EventEmitter, Global, Subscription};
use storage::{SecretKey, SecretLocation, Storage, StoredConnection, WorkspaceState};

use crate::{
    demo,
    error::SessionError,
    mapping::{profile_from_stored, stored_from_profile},
    stores::console_log,
    time::now_unix,
    workspace_state::{self, OpenTab},
};

pub const CONSOLE_SOURCE: &str = "Cryo";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SessionEvent {
    ActiveConnectionChanged(ConnectionId),
    ConnectionAdded(ConnectionId),
    ConnectionUpdated(ConnectionId),
    ConnectionRemoved(ConnectionId),
    StatusChanged(ConnectionId),
    CatalogLoaded(ConnectionId),
}

pub(crate) struct Attempt {
    pub(crate) id: u64,
    pub(crate) cancel: CancelToken,
}

pub struct Session {
    pub(crate) storage: Storage,
    pub(crate) connections: Vec<Connection>,
    active: Option<ConnectionId>,
    pub(crate) clients: HashMap<ConnectionId, Client>,
    pub(crate) attempts: HashMap<ConnectionId, Attempt>,
    pub(crate) next_attempt: u64,
    workspace: WorkspaceState,
    issues: Vec<String>,
    pub(crate) keepalive: crate::keepalive::Keepalive,
    pub(crate) transient_secrets: HashMap<ConnectionId, (Option<String>, Option<String>)>,
    _keepalive: gpui::Task<()>,
    _quit: Subscription,
}

struct GlobalSession(Entity<Session>);

impl Global for GlobalSession {}

impl EventEmitter<SessionEvent> for Session {}

fn load_connections(storage: &Storage, issues: &mut Vec<String>) -> Vec<Connection> {
    let loaded = storage.load_connections();
    if let Some(issue) = loaded.issue {
        issues.push(issue.to_string());
    }
    loaded
        .value
        .connections()
        .iter()
        .filter_map(|stored| match profile_from_stored(stored) {
            Some(profile) => Some(Connection::from_profile(ConnectionId(stored.id), profile)),
            None => {
                issues.push(format!(
                    "Skipped the connection “{}” because Cryo does not know the driver “{}”.",
                    stored.display_label(),
                    stored.driver
                ));
                None
            }
        })
        .collect()
}

impl Session {
    pub fn new(storage: Storage, cx: &mut Context<Self>) -> Self {
        let mut issues = Vec::new();
        let connections = load_connections(&storage, &mut issues);
        let loaded = storage.load_workspace();
        if let Some(issue) = loaded.issue {
            issues.push(issue.to_string());
        }
        let workspace = loaded.value;
        let active = workspace
            .active_connection
            .map(ConnectionId)
            .filter(|id| connections.iter().any(|connection| connection.id == *id))
            .or_else(|| connections.first().map(|connection| connection.id));
        let quit = cx.on_app_quit(|this: &mut Self, _| this.shutdown());
        let keepalive = Self::start_keepalive(cx);
        Self {
            storage,
            connections,
            active,
            clients: HashMap::new(),
            attempts: HashMap::new(),
            next_attempt: 1,
            workspace,
            issues,
            keepalive: Default::default(),
            transient_secrets: HashMap::new(),
            _keepalive: keepalive,
            _quit: quit,
        }
    }

    pub fn global(cx: &App) -> Entity<Session> {
        cx.global::<GlobalSession>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<Session>> {
        cx.try_global::<GlobalSession>()
            .map(|global| global.0.clone())
    }

    pub fn set_global(session: Entity<Session>, cx: &mut App) {
        cx.set_global(GlobalSession(session));
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    pub fn take_load_issues(&mut self) -> Vec<String> {
        std::mem::take(&mut self.issues)
    }

    pub fn connections(&self) -> &[Connection] {
        &self.connections
    }

    pub fn connection(&self, id: ConnectionId) -> Option<&Connection> {
        self.connections
            .iter()
            .find(|connection| connection.id == id)
    }

    pub(crate) fn connection_mut(&mut self, id: ConnectionId) -> Option<&mut Connection> {
        self.connections
            .iter_mut()
            .find(|connection| connection.id == id)
    }

    pub fn client(&self, id: ConnectionId) -> Option<&Client> {
        self.clients.get(&id)
    }

    pub fn is_connecting(&self, id: ConnectionId) -> bool {
        self.attempts.contains_key(&id)
    }

    pub fn active_id(&self) -> Option<ConnectionId> {
        self.active
    }

    pub fn active(&self) -> Option<&Connection> {
        self.active.and_then(|id| self.connection(id))
    }

    pub fn activate(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        if self.active == Some(id) || self.connection(id).is_none() {
            return;
        }
        self.active = Some(id);
        if !demo::is_demo_id(id) {
            self.workspace.active_connection = Some(id.0);
            self.persist_workspace();
        }
        cx.emit(SessionEvent::ActiveConnectionChanged(id));
        cx.notify();
    }

    pub(crate) fn changed(&mut self, event: SessionEvent, cx: &mut Context<Self>) {
        cx.emit(event);
        cx.notify();
    }

    pub(crate) fn default_connect_timeout(cx: &App) -> Duration {
        let secs = cx
            .try_global::<settings::Settings>()
            .map(|settings| settings.connections.connect_timeout_secs)
            .filter(|secs| *secs > 0)
            .unwrap_or(10);
        Duration::from_secs(u64::from(secs))
    }

    fn persist_book(&self, edit: impl FnOnce(&mut storage::ConnectionBook)) -> bool {
        match self.storage.update_connections(edit) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("cryo: failed to save connections: {error}");
                false
            }
        }
    }

    fn persist_workspace(&self) {
        if let Err(error) = self.storage.save_workspace_later(&self.workspace) {
            eprintln!("cryo: failed to save the workspace: {error}");
        }
    }

    fn store_password(
        &self,
        id: ConnectionId,
        password: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<(), SessionError> {
        let secret = password.filter(|password| !password.is_empty());
        match self
            .storage
            .set_secret(&SecretKey::Connection(id.0), secret)?
        {
            Some(SecretLocation::Session { reason }) => {
                console_log(
                    cx,
                    ConsoleLevel::Warning,
                    CONSOLE_SOURCE,
                    format!(
                        "The system keyring is unavailable, so the password is only kept until Cryo quits: {reason}"
                    ),
                    None,
                );
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub fn store_ssh_secret(&self, id: ConnectionId, secret: Option<&str>) {
        if demo::is_demo_id(id) {
            return;
        }
        let secret = secret.filter(|secret| !secret.is_empty());
        if let Err(error) = self.storage.set_secret(&SecretKey::Ssh(id.0), secret) {
            eprintln!("cryo: failed to save the SSH secret: {error}");
        }
    }

    pub fn has_saved_password(&self, id: ConnectionId) -> bool {
        !demo::is_demo_id(id)
            && self
                .storage
                .secret(&SecretKey::Connection(id.0))
                .ok()
                .flatten()
                .is_some()
    }

    pub fn save_connection(
        &mut self,
        id: Option<ConnectionId>,
        profile: ConnectionProfile,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<ConnectionId, SessionError> {
        let existing = id.filter(|id| self.connection(*id).is_some());
        let id = match existing {
            Some(id) if demo::is_demo_id(id) => id,
            Some(id) => {
                let stored = stored_from_profile(id, &profile);
                let saved = ConnectionId(
                    self.storage
                        .update_connections(|book| book.upsert(stored))?,
                );
                if saved != id
                    && let Some(connection) = self.connection_mut(id)
                {
                    connection.id = saved;
                    if self.active == Some(id) {
                        self.active = Some(saved);
                    }
                }
                saved
            }
            None => {
                let stored = stored_from_profile(ConnectionId(0), &profile);
                ConnectionId(
                    self.storage
                        .update_connections(|book| book.insert(stored))?,
                )
            }
        };
        self.transient_secrets.remove(&id);
        if !demo::is_demo_id(id)
            && let Some(password) = password.as_deref()
        {
            self.store_password(id, Some(password), cx)?;
        }
        match self.connection_mut(id) {
            Some(connection) => {
                connection.set_profile(profile);
                self.changed(SessionEvent::ConnectionUpdated(id), cx);
            }
            None => {
                self.connections.push(Connection::from_profile(id, profile));
                if self.active.is_none() {
                    self.active = Some(id);
                    cx.emit(SessionEvent::ActiveConnectionChanged(id));
                }
                self.changed(SessionEvent::ConnectionAdded(id), cx);
            }
        }
        Ok(id)
    }

    pub fn duplicate_connection(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Option<ConnectionId> {
        let source = self.connection(id)?;
        let mut profile = (*source.profile).clone();
        profile.name = format!("{} (copy)", source.name);
        profile.favorite = false;
        profile.last_used = None;
        let password = (!demo::is_demo_id(id))
            .then(|| {
                self.storage
                    .secret(&SecretKey::Connection(id.0))
                    .ok()
                    .flatten()
            })
            .flatten();
        match self.save_connection(None, profile, password, cx) {
            Ok(new_id) => Some(new_id),
            Err(error) => {
                console_log(
                    cx,
                    ConsoleLevel::Error,
                    CONSOLE_SOURCE,
                    format!("Could not duplicate the connection: {error}"),
                    None,
                );
                None
            }
        }
    }

    pub fn remove_connection(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Option<Connection> {
        self.transient_secrets.remove(&id);
        let ix = self
            .connections
            .iter()
            .position(|connection| connection.id == id)?;
        if !demo::is_demo_id(id) {
            if let Err(error) = self.storage.delete_connection(id.0) {
                eprintln!("cryo: failed to delete the connection: {error}");
                return None;
            }
            self.workspace.forget_connection(id.0);
            self.persist_workspace();
        }
        self.drop_client(id);
        let removed = self.connections.remove(ix);
        if self.active == Some(id) {
            self.active = self.connections.first().map(|connection| connection.id);
            if let Some(active) = self.active {
                cx.emit(SessionEvent::ActiveConnectionChanged(active));
            }
        }
        self.changed(SessionEvent::ConnectionRemoved(id), cx);
        Some(removed)
    }

    fn edit_profile(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut ConnectionProfile),
        stored_edit: impl FnOnce(&mut StoredConnection),
    ) -> bool {
        let Some(connection) = self.connection_mut(id) else {
            return false;
        };
        let mut profile = (*connection.profile).clone();
        edit(&mut profile);
        connection.set_profile(profile);
        if !demo::is_demo_id(id) {
            self.persist_book(|book| {
                if let Some(stored) = book.get_mut(id.0) {
                    stored_edit(stored);
                }
            });
        }
        self.changed(SessionEvent::ConnectionUpdated(id), cx);
        true
    }

    pub fn set_environment(
        &mut self,
        id: ConnectionId,
        environment: Environment,
        cx: &mut Context<Self>,
    ) -> bool {
        self.edit_profile(
            id,
            cx,
            |profile| profile.environment = environment,
            |stored| stored.environment = environment.slug().to_string(),
        )
    }

    pub fn set_favorite(
        &mut self,
        id: ConnectionId,
        favorite: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.edit_profile(
            id,
            cx,
            |profile| profile.favorite = favorite,
            |stored| stored.favorite = favorite,
        )
    }

    pub fn toggle_favorite(&mut self, id: ConnectionId, cx: &mut Context<Self>) -> bool {
        let favorite = !self
            .connection(id)
            .is_some_and(|connection| connection.is_favorite());
        self.set_favorite(id, favorite, cx);
        favorite
    }

    pub fn touch_last_used(&mut self, id: ConnectionId, cx: &mut Context<Self>) -> bool {
        let now = now_unix();
        self.edit_profile(
            id,
            cx,
            |profile| profile.last_used = Some(now),
            |stored| stored.last_used = Some(now),
        )
    }

    pub fn recent_connections(&self, limit: usize) -> Vec<&Connection> {
        let mut recent: Vec<&Connection> = self
            .connections
            .iter()
            .filter(|connection| connection.last_used().is_some())
            .collect();
        recent.sort_by_key(|connection| std::cmp::Reverse(connection.last_used()));
        recent.truncate(limit);
        recent
    }

    pub fn favorite_connections(&self) -> impl Iterator<Item = &Connection> {
        self.connections
            .iter()
            .filter(|connection| connection.is_favorite())
    }

    pub fn reload_connections(&mut self, cx: &mut Context<Self>) {
        let mut issues = Vec::new();
        let fresh = load_connections(&self.storage, &mut issues);
        self.issues.extend(issues);
        for connection in fresh {
            let id = connection.id;
            match self.connection_mut(id) {
                Some(existing) => {
                    if *existing.profile != *connection.profile {
                        existing.set_profile((*connection.profile).clone());
                        cx.emit(SessionEvent::ConnectionUpdated(id));
                    }
                }
                None => {
                    self.connections.push(connection);
                    cx.emit(SessionEvent::ConnectionAdded(id));
                }
            }
        }
        if self.active.is_none() {
            self.active = self.connections.first().map(|connection| connection.id);
            if let Some(active) = self.active {
                cx.emit(SessionEvent::ActiveConnectionChanged(active));
            }
        }
        cx.notify();
    }

    pub fn demo_database_path(&self) -> PathBuf {
        demo::database_path(self.storage.dir())
    }

    pub fn has_demo_connections(&self) -> bool {
        self.connections.iter().any(|connection| connection.demo)
    }

    pub fn load_demo_connections(&mut self, cx: &mut Context<Self>) -> Vec<ConnectionId> {
        let path = self.demo_database_path();
        let mut ids = Vec::new();
        for (id, profile) in demo::profiles(&path) {
            ids.push(id);
            if self.connection(id).is_some() {
                continue;
            }
            let mut connection = Connection::from_profile(id, profile);
            connection.demo = true;
            self.connections.push(connection);
            cx.emit(SessionEvent::ConnectionAdded(id));
        }
        if self
            .active
            .is_none_or(|active| self.connection(active).is_none())
            && let Some(first) = ids.first().copied()
        {
            self.active = Some(first);
            cx.emit(SessionEvent::ActiveConnectionChanged(first));
        }
        cx.notify();
        ids
    }

    pub fn saved_tabs(&self) -> Vec<OpenTab> {
        workspace_state::tabs(&self.workspace)
    }

    pub fn saved_active_tab(&self) -> Option<usize> {
        self.workspace.active_tab
    }

    pub fn save_tabs(&mut self, tabs: &[OpenTab], active: Option<usize>) {
        workspace_state::set_tabs(&mut self.workspace, tabs, active);
        self.persist_workspace();
    }

    pub fn workspace_state(&self) -> &WorkspaceState {
        &self.workspace
    }

    pub fn update_workspace_state(&mut self, edit: impl FnOnce(&mut WorkspaceState)) {
        edit(&mut self.workspace);
        self.persist_workspace();
    }

    pub(crate) fn drop_client(&mut self, id: ConnectionId) {
        if let Some(attempt) = self.attempts.remove(&id) {
            attempt.cancel.cancel();
        }
        if let Some(client) = self.clients.remove(&id) {
            runtime::spawn(async move { client.close().await });
        }
    }

    pub(crate) fn set_status(
        &mut self,
        id: ConnectionId,
        status: ConnectionStatus,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(connection) = self.connection_mut(id) else {
            return;
        };
        connection.status = status;
        connection.error = error.map(Into::into);
        self.changed(SessionEvent::StatusChanged(id), cx);
    }

    pub fn shutdown(&mut self) -> impl Future<Output = ()> + use<> {
        for attempt in self.attempts.drain().map(|(_, attempt)| attempt) {
            attempt.cancel.cancel();
        }
        let clients: Vec<Client> = self.clients.drain().map(|(_, client)| client).collect();
        let storage = self.storage.clone();
        let done = runtime::spawn_result(async move {
            futures::future::join_all(clients.iter().map(|client| client.close())).await;
        });
        async move {
            let _ = done.await;
            if let Err(error) = storage.flush() {
                eprintln!("cryo: failed to flush pending writes: {error}");
            }
        }
    }
}
