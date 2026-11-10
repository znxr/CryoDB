pub mod activity;
pub mod compare;
mod connection;
pub mod datagen;
mod demo;
pub mod dump;
mod edits;
mod error;
pub mod import;
mod keepalive;
mod mapping;
mod notification_center;
mod ops;
pub mod paging;
pub mod roles;
pub mod schema_compare;
pub mod schema_edit;
pub mod schema_sql;
mod session;
pub mod sql_text;
mod stores;
mod time;
mod transaction;
pub mod transfer;
pub mod vectors;

pub use db;
use i18n::t;
pub use storage;

pub use connection::{ENVIRONMENTS, connection_url, environment_name};
pub use demo::{DEMO_ID_BASE, is_demo_id};
pub use edits::{
    AppliedEdits, CellInput, NotEditable, SourceTable, delete_statement, edit_source,
    finish_statements, input_literal, insert_statement, string_literal, supports_default_values,
    supports_editing, update_statement, value_literal,
};
pub use error::SessionError;
pub use mapping::{
    SAVED_FOLDER_SEPARATOR, connect_params, profile_from_stored, stored_from_profile,
};
pub use notification_center::{
    Notification, NotificationCenter, NotificationEvent, NotificationId,
};
pub use ops::ConnectionTest;
pub use session::{CONSOLE_SOURCE, Session, SessionEvent};
pub use stores::{
    ConsoleStore, DEFAULT_SAVED_FOLDER, HistoryRecord, HistoryStore, SavedQueryStore, StoreEvent,
    console_log,
};
pub use time::{clock_label, clock_time, history_day, history_time_label, now_unix, relative_time};
pub use transaction::TransactionStep;

use domain::NotificationLevel;
use gpui::{App, AppContext, SharedString};
use storage::{MemoryBackend, Storage};

pub fn open_storage() -> (Storage, Option<String>) {
    match Storage::open() {
        Ok(storage) => (storage, None),
        Err(error) => {
            let dir = std::env::temp_dir().join("cryo");
            let storage =
                Storage::with_backend(&dir, std::sync::Arc::new(MemoryBackend::default()));
            let _ = storage.ensure_dir();
            (
                storage,
                Some(format!(
                    "Cryo could not open its settings folder ({error}). Changes are kept in {} for now.",
                    dir.display()
                )),
            )
        }
    }
}

pub fn init(storage: Storage, startup_issues: Vec<String>, cx: &mut App) {
    let notifications = cx.new(|_| NotificationCenter::new());
    NotificationCenter::set_global(notifications, cx);
    let mut issues = stores::init_stores(&storage, cx);
    let keyring = storage.keyring_unavailable_reason();
    let session = cx.new(|cx| Session::new(storage, cx));
    let session_issues = session.update(cx, |session, _| session.take_load_issues());
    Session::set_global(session, cx);
    for issue in issues.drain(..) {
        notify(
            cx,
            NotificationLevel::Warning,
            t("Some saved data could not be read"),
            issue.to_string(),
        );
    }
    for issue in startup_issues {
        notify(cx, NotificationLevel::Warning, t("Settings"), issue);
    }
    for issue in session_issues {
        notify(cx, NotificationLevel::Warning, t("Connections"), issue);
    }
    if let Some(reason) = keyring {
        notify(
            cx,
            NotificationLevel::Warning,
            t("System keyring unavailable"),
            format!("Passwords are only kept until Cryo quits. {reason}"),
        );
    }
}

pub fn notify(
    cx: &mut App,
    level: NotificationLevel,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
) {
    let (title, body) = (title.into(), body.into());
    NotificationCenter::global(cx).update(cx, |center, cx| {
        center.push(level, title, body, t("Cryo"), cx);
    });
}
