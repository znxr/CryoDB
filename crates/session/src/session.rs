use domain::{Connection, ConnectionId, ConnectionStatus};
use gpui::{App, Context, Entity, EventEmitter, Global};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SessionEvent {
    ActiveConnectionChanged(ConnectionId),
    ConnectionAdded(ConnectionId),
    ConnectionUpdated(ConnectionId),
    ConnectionRemoved(ConnectionId),
}

pub struct Session {
    connections: Vec<Connection>,
    active: Option<ConnectionId>,
}

struct GlobalSession(Entity<Session>);

impl Global for GlobalSession {}

impl EventEmitter<SessionEvent> for Session {}

impl Session {
    pub fn new(connections: Vec<Connection>) -> Self {
        let active = connections.first().map(|connection| connection.id);
        Self {
            connections,
            active,
        }
    }

    pub fn global(cx: &App) -> Entity<Session> {
        cx.global::<GlobalSession>().0.clone()
    }

    pub fn set_global(session: Entity<Session>, cx: &mut App) {
        cx.set_global(GlobalSession(session));
    }

    pub fn connections(&self) -> &[Connection] {
        &self.connections
    }

    pub fn connection(&self, id: ConnectionId) -> Option<&Connection> {
        self.connections
            .iter()
            .find(|connection| connection.id == id)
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
        cx.emit(SessionEvent::ActiveConnectionChanged(id));
        cx.notify();
    }

    pub fn next_connection_id(&self) -> ConnectionId {
        let max = self
            .connections
            .iter()
            .map(|connection| connection.id.0)
            .max()
            .unwrap_or(0);
        ConnectionId(max + 1)
    }

    pub fn add_connection(&mut self, connection: Connection, cx: &mut Context<Self>) {
        let id = connection.id;
        self.connections.push(connection);
        cx.emit(SessionEvent::ConnectionAdded(id));
        cx.notify();
    }

    pub fn duplicate_connection(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Option<ConnectionId> {
        let mut copy = self.connection(id)?.clone();
        copy.id = self.next_connection_id();
        copy.name = format!("{} (copy)", copy.name).into();
        copy.status = ConnectionStatus::Disconnected;
        let new_id = copy.id;
        self.add_connection(copy, cx);
        Some(new_id)
    }

    pub fn update_connection(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut Connection),
    ) -> bool {
        let Some(connection) = self
            .connections
            .iter_mut()
            .find(|connection| connection.id == id)
        else {
            return false;
        };
        update(connection);
        cx.emit(SessionEvent::ConnectionUpdated(id));
        cx.notify();
        true
    }

    pub fn set_status(
        &mut self,
        id: ConnectionId,
        status: ConnectionStatus,
        cx: &mut Context<Self>,
    ) {
        self.update_connection(id, cx, |connection| connection.status = status);
    }

    pub fn remove_connection(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Option<Connection> {
        let ix = self
            .connections
            .iter()
            .position(|connection| connection.id == id)?;
        let removed = self.connections.remove(ix);
        if self.active == Some(id) {
            self.active = self.connections.first().map(|connection| connection.id);
            if let Some(active) = self.active {
                cx.emit(SessionEvent::ActiveConnectionChanged(active));
            }
        }
        cx.emit(SessionEvent::ConnectionRemoved(id));
        cx.notify();
        Some(removed)
    }
}
