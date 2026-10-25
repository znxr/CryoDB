use std::sync::Arc;

use actions::workspace::OpenSql;
use domain::{NotificationLevel, SavedQuery};
use gpui::{Action, ClipboardItem};
use session::SavedQueryStore;
use ui::prelude::*;
use workspace::Workspace;

const NEW_QUERY_SQL: &str = "-- Untitled saved query\n-- Write a statement and press Ctrl S to keep it.\nSELECT\n    *\nFROM\n    public.orders\nLIMIT 100;\n";

pub(crate) fn copy_text(label: &'static str, text: SharedString, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    session::notify(cx, NotificationLevel::Success, label, text);
}

pub(crate) fn open_action(query: &SavedQuery, title: SharedString) -> Box<dyn Action> {
    OpenSql {
        connection: query.connection,
        title,
        sql: SharedString::from(&query.statement),
    }
    .boxed_clone()
}

pub(crate) fn open(query: &SavedQuery, window: &mut Window, cx: &mut App) {
    let title = SharedString::from(&query.name);
    let existing = window.root::<Workspace>().flatten().and_then(|workspace| {
        workspace
            .read(cx)
            .items()
            .find(|item| item.tab_content(cx).label == title)
            .map(|item| (workspace.clone(), item.item_id()))
    });
    match existing {
        Some((workspace, id)) => {
            workspace.update(cx, |workspace, cx| {
                workspace.activate_item_by_id(id, window, cx)
            });
        }
        None => window.dispatch_action(open_action(query, title), cx),
    }
}

pub(crate) fn open_in_new_tab(query: &SavedQuery, window: &mut Window, cx: &mut App) {
    let title = SharedString::from(format!("{} \u{b7} copy", query.name));
    window.dispatch_action(open_action(query, title), cx);
}

pub(crate) fn new_query(window: &mut Window, cx: &mut App) {
    window.dispatch_action(
        OpenSql {
            connection: None,
            title: SharedString::from("Untitled saved query"),
            sql: SharedString::from(NEW_QUERY_SQL),
        }
        .boxed_clone(),
        cx,
    );
}

pub(crate) fn duplicate(query: &SavedQuery, cx: &mut App) {
    let mut copy = query.clone();
    copy.name = Arc::from(format!("{} (copy)", query.name));
    copy.starred = false;
    copy.shared = false;
    copy.owner = Arc::from("You");
    copy.updated = Arc::from("now");
    let name = copy.name.clone();
    SavedQueryStore::global(cx).update(cx, |store, cx| store.save(copy, cx));
    session::notify(
        cx,
        NotificationLevel::Success,
        "Query duplicated",
        format!("\u{201c}{name}\u{201d} was added to {}.", query.folder),
    );
}

pub(crate) fn move_to(id: u32, folder: Arc<str>, cx: &mut App) {
    let target = folder.clone();
    let moved = SavedQueryStore::global(cx).update(cx, |store, cx| {
        store.update(id, cx, |query| {
            query.folder = target;
            query.updated = Arc::from("now");
        })
    });
    if moved {
        session::notify(
            cx,
            NotificationLevel::Success,
            "Query moved",
            format!("Moved to {folder}."),
        );
    }
}

pub(crate) fn toggle_star(id: u32, cx: &mut App) {
    let mut starred = false;
    SavedQueryStore::global(cx).update(cx, |store, cx| {
        store.update(id, cx, |query| {
            query.starred = !query.starred;
            starred = query.starred;
        })
    });
    session::notify(
        cx,
        NotificationLevel::Info,
        if starred { "Starred" } else { "Unstarred" },
        if starred {
            "The query is pinned to the Starred section."
        } else {
            "The query was removed from Starred."
        },
    );
}

pub(crate) fn delete(id: u32, cx: &mut App) {
    let removed = SavedQueryStore::global(cx).update(cx, |store, cx| store.remove(id, cx));
    if let Some(query) = removed {
        session::notify(
            cx,
            NotificationLevel::Warning,
            "Saved query deleted",
            format!(
                "\u{201c}{}\u{201d} was removed from {}.",
                query.name, query.folder
            ),
        );
    }
}

pub(crate) fn share(query: &SavedQuery, cx: &mut App) {
    let link = SharedString::from(format!("https://cryo.app/q/{}", query.id));
    cx.write_to_clipboard(ClipboardItem::new_string(link.to_string()));
    session::notify(
        cx,
        NotificationLevel::Success,
        "Share link copied",
        format!("Anyone in your workspace can open {link}"),
    );
}

pub(crate) fn rename(query: &SavedQuery, cx: &mut App) {
    session::notify(
        cx,
        NotificationLevel::Info,
        "Rename saved query",
        format!(
            "Renaming \u{201c}{}\u{201d} inline is coming soon. Open it and use Save as.",
            query.name
        ),
    );
}
