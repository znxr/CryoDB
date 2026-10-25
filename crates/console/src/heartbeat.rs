use std::time::Duration;

use domain::{ConnectionStatus, ConsoleLevel};
use session::Session;
use ui::prelude::*;

use crate::item::ConsoleItem;

const HEARTBEATS: [(ConsoleLevel, &str); 8] = [
    (ConsoleLevel::Debug, "keepalive ok"),
    (ConsoleLevel::Info, "pool: 3 idle / 1 busy"),
    (ConsoleLevel::Debug, "ping 12 ms"),
    (ConsoleLevel::Info, "replication lag 0.2 s"),
    (ConsoleLevel::Debug, "statement cache: 128 entries, 97% hit"),
    (ConsoleLevel::Info, "pool: 2 idle / 2 busy"),
    (ConsoleLevel::Debug, "keepalive ok"),
    (
        ConsoleLevel::Info,
        "autovacuum: public.events processed (412 dead tuples)",
    ),
];

pub(crate) const INTERVAL: Duration = Duration::from_millis(3500);

impl ConsoleItem {
    pub(crate) fn start_heartbeat(cx: &mut Context<Self>) -> gpui::Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(INTERVAL).await;
                if this.update(cx, |this, cx| this.heartbeat(cx)).is_err() {
                    break;
                }
            }
        })
    }

    fn heartbeat(&mut self, cx: &mut Context<Self>) {
        if self.store.read(cx).is_paused() {
            return;
        }
        let sources: Vec<String> = Session::global(cx)
            .read(cx)
            .connections()
            .iter()
            .filter(|connection| connection.status == ConnectionStatus::Connected)
            .map(|connection| connection.name.to_string())
            .collect();
        let tick = self.ticks;
        self.ticks = self.ticks.wrapping_add(1);
        let (level, message) = HEARTBEATS[tick % HEARTBEATS.len()];
        let source = if sources.is_empty() {
            "Cryo".to_string()
        } else {
            sources[tick % sources.len()].clone()
        };
        self.store
            .update(cx, |store, cx| store.push(level, source, message, None, cx));
    }
}
