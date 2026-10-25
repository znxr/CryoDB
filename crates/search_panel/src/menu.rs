use actions::workspace::{OpenStructure, OpenTable, RevealSavedQuery};
use domain::{DriverKind, SearchHit};
use gpui::{Action, ClipboardItem};
use ui::{ContextMenu, prelude::*};

use crate::results::{SavedHit, open_action, open_saved, table_target};

pub(crate) fn copy_text(text: SharedString, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
}

pub(crate) fn hit_menu(menu: ContextMenu, hit: &SearchHit, driver: DriverKind) -> ContextMenu {
    let connection = hit.connection;
    let name = SharedString::from(&hit.name);
    let path = SharedString::from(&hit.path);
    let menu = menu.header(name.clone());
    let menu = match table_target(hit) {
        Some((table, kind)) => menu
            .action(
                "Open data",
                Some(IconName::Table),
                OpenTable {
                    connection,
                    name: table.clone(),
                    kind,
                }
                .boxed_clone(),
            )
            .action(
                "View structure",
                Some(IconName::Table2),
                OpenStructure {
                    connection,
                    name: table,
                }
                .boxed_clone(),
            )
            .separator(),
        None => match open_action(hit, driver) {
            Some(action) => menu
                .action("Show definition", Some(IconName::Code), action)
                .separator(),
            None => menu,
        },
    };
    menu.entry("Copy name", Some(IconName::Copy), move |_, cx| {
        copy_text(name.clone(), cx)
    })
    .entry("Copy path", Some(IconName::Link), move |_, cx| {
        copy_text(path.clone(), cx)
    })
}

pub(crate) fn saved_menu(menu: ContextMenu, hit: &SavedHit) -> ContextMenu {
    let name = hit.name.clone();
    let statement = hit.statement.clone();
    menu.header(hit.name.clone())
        .action("Open", Some(IconName::FileCode), open_saved(hit))
        .action(
            "Show in saved queries",
            Some(IconName::Bookmark),
            RevealSavedQuery { id: hit.id }.boxed_clone(),
        )
        .separator()
        .entry("Copy SQL", Some(IconName::Code), move |_, cx| {
            copy_text(statement.clone(), cx)
        })
        .entry("Copy name", Some(IconName::Copy), move |_, cx| {
            copy_text(name.clone(), cx)
        })
}
