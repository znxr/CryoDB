use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use domain::{ConnectionId, ConnectionStatus, ConsoleLevel};
use gpui::{Context, Task};

use crate::{Session, SessionEvent};

const TICK: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Keepalive {
    last: HashMap<ConnectionId, Instant>,
    in_flight: HashSet<ConnectionId>,
}

fn settings_interval(cx: &gpui::App) -> u32 {
    cx.try_global::<settings::Settings>()
        .map_or(30, |settings| settings.connections.keepalive_secs)
}

fn reconnects(cx: &gpui::App) -> bool {
    cx.try_global::<settings::Settings>()
        .is_none_or(|settings| settings.connections.reconnect_automatically)
}

impl Session {
    pub(crate) fn start_keepalive(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this
                    .update(cx, |session, cx| session.keepalive_tick(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    fn keepalive_interval(&self, id: ConnectionId, cx: &gpui::App) -> Option<Duration> {
        let connection = self.connection(id)?;
        if connection.demo || connection.profile.is_file_based() || !connection.is_connected() {
            return None;
        }
        let secs = connection
            .profile
            .options
            .keepalive_secs
            .unwrap_or_else(|| settings_interval(cx));
        (secs > 0).then(|| Duration::from_secs(u64::from(secs)))
    }

    fn keepalive_tick(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let ids: Vec<ConnectionId> = self.clients.keys().copied().collect();
        self.keepalive
            .last
            .retain(|id, _| self.clients.contains_key(id));
        for id in ids {
            let Some(interval) = self.keepalive_interval(id, cx) else {
                continue;
            };
            if self.keepalive.in_flight.contains(&id) {
                continue;
            }
            let last = *self.keepalive.last.entry(id).or_insert(now);
            if now.duration_since(last) < interval {
                continue;
            }
            let Some(client) = self.clients.get(&id).cloned() else {
                continue;
            };
            self.keepalive.in_flight.insert(id);
            let receiver = runtime::spawn_result(async move { client.ping().await });
            cx.spawn(async move |this, cx| {
                let result = receiver.await;
                this.update(cx, |session, cx| {
                    session.keepalive.in_flight.remove(&id);
                    match result {
                        Ok(Ok(_)) => {
                            session.keepalive.last.insert(id, Instant::now());
                        }
                        Ok(Err(error)) => session.connection_lost(id, error.to_string(), cx),
                        Err(_) => {}
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    fn connection_lost(&mut self, id: ConnectionId, error: String, cx: &mut Context<Self>) {
        if !self.connection(id).is_some_and(|c| c.is_connected()) {
            return;
        }
        self.keepalive.last.remove(&id);
        if let Some(client) = self.clients.remove(&id) {
            runtime::spawn(async move { client.close().await });
        }
        self.log(
            Some(id),
            ConsoleLevel::Warning,
            i18n::tf("Lost the connection: {}", &[&error]),
            None,
            cx,
        );
        if reconnects(cx) {
            let read_only = self.connection(id).map(|connection| connection.read_only);
            self.log(
                Some(id),
                ConsoleLevel::Info,
                i18n::t("Reconnecting…"),
                None,
                cx,
            );
            self.connect(id, read_only, cx).detach();
        } else {
            if let Some(connection) = self.connection_mut(id) {
                connection.status = ConnectionStatus::Failed;
                connection.error = Some(error.into());
            }
            cx.emit(SessionEvent::StatusChanged(id));
            cx.notify();
        }
    }
}
