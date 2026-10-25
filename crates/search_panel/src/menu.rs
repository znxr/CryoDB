use actions::workspace::{FocusExplorer, FocusSavedQueries, OpenSql, OpenStructure, OpenTable};
use domain::{NotificationLevel, SearchHit};
use gpui::{Action, ClipboardItem};
use ui::{ContextMenu, prelude::*};

use crate::results::{SavedHit, open_action, open_saved, table_target};

pub(crate) fn copy_text(label: &'static str, text: SharedString, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    session::notify(cx, NotificationLevel::Success, label, text);
}

pub(crate) fn hit_menu(menu: ContextMenu, hit: &SearchHit) -> ContextMenu {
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
            ),
        None => menu.action("Open definition", Some(IconName::Code), open_action(hit)),
    };
    let reveal_path = path.clone();
    menu.separator()
        .entry("Copy name", Some(IconName::Copy), move |_, cx| {
            copy_text("Name copied", name.clone(), cx)
        })
        .entry("Copy path", Some(IconName::Link), move |_, cx| {
            copy_text("Path copied", path.clone(), cx)
        })
        .separator()
        .entry(
            "Reveal in explorer",
            Some(IconName::ListTree),
            move |window, cx| {
                window.dispatch_action(FocusExplorer.boxed_clone(), cx);
                session::notify(
                    cx,
                    NotificationLevel::Info,
                    "Revealed in explorer",
                    reveal_path.clone(),
                );
            },
        )
}

pub(crate) fn saved_menu(menu: ContextMenu, hit: &SavedHit) -> ContextMenu {
    let name = hit.name.clone();
    let statement = hit.statement.clone();
    let folder = hit.folder.clone();
    let link = SharedString::from(format!("https://cryo.app/q/{}", hit.id));
    menu.header(hit.name.clone())
        .action("Open", Some(IconName::FileCode), open_saved(hit))
        .action(
            "Open as scratch copy",
            Some(IconName::FilePlus),
            OpenSql {
                connection: hit.connection,
                title: SharedString::from(format!("{} (scratch)", hit.name)),
                sql: hit.statement.clone(),
            }
            .boxed_clone(),
        )
        .separator()
        .entry("Copy SQL", Some(IconName::Code), move |_, cx| {
            copy_text("SQL copied", statement.clone(), cx)
        })
        .entry("Copy name", Some(IconName::Copy), move |_, cx| {
            copy_text("Name copied", name.clone(), cx)
        })
        .entry("Copy share link", Some(IconName::Link), move |_, cx| {
            copy_text("Share link copied", link.clone(), cx)
        })
        .separator()
        .entry(
            "Show in saved queries",
            Some(IconName::Bookmark),
            move |window, cx| {
                window.dispatch_action(FocusSavedQueries.boxed_clone(), cx);
                session::notify(
                    cx,
                    NotificationLevel::Info,
                    "Saved queries",
                    format!("Look in the {folder} folder."),
                );
            },
        )
}
