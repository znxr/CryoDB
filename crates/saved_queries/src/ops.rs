use std::sync::Arc;

use actions::workspace::OpenSql;
use domain::SavedQuery;
use gpui::{Action, ClipboardItem};
use session::SavedQueryStore;
use ui::prelude::*;
use workspace::Workspace;

pub(crate) fn copy_text(text: SharedString, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
}

fn open_action(query: &SavedQuery, title: SharedString) -> Box<dyn Action> {
    OpenSql {
        connection: query.connection,
        title,
        sql: SharedString::from(&query.statement),
    }
    .boxed_clone()
}

pub(crate) fn query(id: u32, cx: &App) -> Option<SavedQuery> {
    SavedQueryStore::global(cx)
        .read(cx)
        .queries()
        .iter()
        .find(|query| query.id == id)
        .cloned()
}

pub(crate) fn open(
    workspace: &mut Workspace,
    query: &SavedQuery,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let title = SharedString::from(&query.name);
    let existing = workspace
        .items()
        .find(|item| item.tab_content(cx).label == title)
        .map(|item| item.item_id());
    match existing {
        Some(id) => workspace.activate_item_by_id(id, window, cx),
        None => window.dispatch_action(open_action(query, title), cx),
    }
}

pub(crate) fn open_in_new_tab(query: &SavedQuery, window: &mut Window, cx: &mut App) {
    let title = SharedString::from(format!("{} \u{b7} copy", query.name));
    window.dispatch_action(open_action(query, title), cx);
}

pub(crate) fn duplicate(query: &SavedQuery, cx: &mut App) -> u32 {
    let mut copy = query.clone();
    copy.name = Arc::from(format!("{} (copy)", query.name));
    copy.starred = false;
    copy.updated = Arc::from("now");
    SavedQueryStore::global(cx).update(cx, |store, cx| store.save(copy, cx))
}

pub(crate) fn rename(id: u32, name: Arc<str>, cx: &mut App) {
    SavedQueryStore::global(cx).update(cx, |store, cx| {
        store.update(id, cx, |query| {
            query.name = name;
            query.updated = Arc::from("now");
        })
    });
}

pub(crate) fn rename_folder(from: &Arc<str>, to: Arc<str>, cx: &mut App) {
    let store = SavedQueryStore::global(cx);
    let ids: Vec<u32> = store
        .read(cx)
        .queries()
        .iter()
        .filter(|query| query.folder == *from)
        .map(|query| query.id)
        .collect();
    store.update(cx, |store, cx| {
        for id in ids {
            let folder = to.clone();
            store.update(id, cx, |query| query.folder = folder);
        }
    });
}

pub(crate) fn move_to(id: u32, folder: Arc<str>, cx: &mut App) {
    SavedQueryStore::global(cx).update(cx, |store, cx| {
        store.update(id, cx, |query| {
            query.folder = folder;
            query.updated = Arc::from("now");
        })
    });
}

pub(crate) fn toggle_star(id: u32, cx: &mut App) {
    SavedQueryStore::global(cx).update(cx, |store, cx| {
        store.update(id, cx, |query| query.starred = !query.starred)
    });
}

pub(crate) fn delete(id: u32, cx: &mut App) {
    SavedQueryStore::global(cx).update(cx, |store, cx| store.remove(id, cx));
}
