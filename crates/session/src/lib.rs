mod connection;
mod notification_center;
mod session;
mod stores;

pub use connection::{ENVIRONMENTS, SIMULATED_LATENCY, connection_url, environment_name};
pub use notification_center::{
    Notification, NotificationCenter, NotificationEvent, NotificationId,
};
pub use session::{Session, SessionEvent};
pub use stores::{
    ConsoleStore, DEFAULT_SAVED_FOLDER, HistoryRecord, HistoryStore, SavedQueryStore, StoreEvent,
    clock_time,
};

use domain::{NotificationLevel, fixtures};
use gpui::{App, AppContext, SharedString};

pub fn init(cx: &mut App) {
    let session = cx.new(|_| Session::new(fixtures::connections()));
    Session::set_global(session, cx);
    let notifications = cx.new(|_| NotificationCenter::seeded(fixtures::notifications()));
    NotificationCenter::set_global(notifications, cx);
    let console = cx.new(|_| ConsoleStore::new(fixtures::console_lines()));
    ConsoleStore::set_global(console, cx);
    let history = cx.new(|_| HistoryStore::new(fixtures::history()));
    HistoryStore::set_global(history, cx);
    let saved = cx.new(|_| SavedQueryStore::new(fixtures::saved_queries()));
    SavedQueryStore::set_global(saved, cx);
}

pub fn notify(
    cx: &mut App,
    level: NotificationLevel,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
) {
    let (title, body) = (title.into(), body.into());
    NotificationCenter::global(cx).update(cx, |center, cx| {
        center.push(level, title, body, "Cryo", cx);
    });
}
