use std::sync::Arc;

use actions::{query::RunQuery, workspace::OpenSql};
use domain::{HistoryDay, NotificationLevel, SavedQuery};
use gpui::{Action, ClipboardItem};
use session::{HistoryStore, SavedQueryStore};
use ui::prelude::*;

use crate::rows::{EntryRow, preview_text};

const SAVED_NAME_CHARS: usize = 48;

pub(crate) fn copy_text(label: &'static str, text: SharedString, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    session::notify(cx, NotificationLevel::Success, label, text);
}

pub(crate) fn open_action(row: &EntryRow) -> Box<dyn Action> {
    OpenSql {
        connection: Some(row.entry.connection),
        title: row.title(),
        sql: row.sql(),
    }
    .boxed_clone()
}

pub(crate) fn run_again(row: &EntryRow, window: &mut Window, cx: &mut App) {
    window.dispatch_action(open_action(row), cx);
    window.dispatch_action(RunQuery.boxed_clone(), cx);
}

pub(crate) fn save_to_saved(row: &EntryRow, cx: &mut App) {
    let preview = preview_text(&row.entry.statement);
    let mut name: String = preview.chars().take(SAVED_NAME_CHARS).collect();
    if preview.chars().count() > SAVED_NAME_CHARS {
        name.push('\u{2026}');
    }
    let query = SavedQuery {
        id: 0,
        folder: Arc::from("Personal"),
        name: Arc::from(name.as_str()),
        description: Arc::from(format!(
            "Saved from history \u{b7} {} at {}",
            row.connection_name, row.entry.time
        )),
        statement: row.entry.statement.clone(),
        connection: Some(row.entry.connection),
        tags: vec![Arc::from("history")],
        shared: false,
        starred: false,
        owner: Arc::from("You"),
        updated: Arc::from("now"),
    };
    SavedQueryStore::global(cx).update(cx, |store, cx| store.save(query, cx));
    session::notify(
        cx,
        NotificationLevel::Success,
        "Saved to Personal",
        format!("\u{201c}{name}\u{201d} is now in your saved queries."),
    );
}

pub(crate) fn delete(id: u32, cx: &mut App) {
    HistoryStore::global(cx).update(cx, |store, cx| store.remove(id, cx));
    session::notify(
        cx,
        NotificationLevel::Info,
        "Removed from history",
        "The statement was deleted from your local history.",
    );
}

pub(crate) fn clear_day(day: HistoryDay, cx: &mut App) {
    let store = HistoryStore::global(cx);
    let ids: Vec<u32> = store
        .read(cx)
        .entries()
        .iter()
        .filter(|entry| entry.day == day)
        .map(|entry| entry.id)
        .collect();
    let count = ids.len();
    store.update(cx, |store, cx| {
        for id in ids {
            store.remove(id, cx);
        }
    });
    session::notify(
        cx,
        NotificationLevel::Warning,
        format!("{} cleared", day.label()),
        format!("{count} statements were removed from history."),
    );
}

pub(crate) fn clear_all(cx: &mut App) {
    let store = HistoryStore::global(cx);
    let count = store.read(cx).entries().len();
    store.update(cx, |store, cx| store.clear(cx));
    session::notify(
        cx,
        NotificationLevel::Warning,
        "History cleared",
        format!("{count} statements were removed."),
    );
}
