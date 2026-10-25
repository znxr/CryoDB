use std::rc::Rc;

use domain::NotificationLevel;
use gpui::WeakEntity;
use ui::{ContextMenu, prelude::*};

use crate::{
    SavedQueriesPanel,
    model::{QueryRow, SectionKey},
    ops::{self, copy_text},
};

pub(crate) fn query_menu(
    menu: ContextMenu,
    row: &Rc<QueryRow>,
    panel: WeakEntity<SavedQueriesPanel>,
) -> ContextMenu {
    let id = row.query.id;
    let starred = row.query.starred;
    let current_folder = row.query.folder.clone();
    let open = row.clone();
    let open_new = row.clone();
    let rename = row.clone();
    let duplicate = row.clone();
    let share = row.clone();
    let sql = row.sql();
    let menu = menu
        .header(row.name())
        .entry("Open", Some(IconName::FileCode), move |window, cx| {
            let id = open.query.id;
            panel.update(cx, |this, cx| this.select(id, cx)).ok();
            ops::open(&open.query, window, cx)
        })
        .entry(
            "Open in new tab",
            Some(IconName::FilePlus),
            move |window, cx| ops::open_in_new_tab(&open_new.query, window, cx),
        )
        .separator()
        .entry("Rename\u{2026}", Some(IconName::Pencil), move |_, cx| {
            ops::rename(&rename.query, cx)
        })
        .entry("Duplicate", Some(IconName::Copy), move |_, cx| {
            ops::duplicate(&duplicate.query, cx)
        })
        .item(
            ContextMenuItem::new(if starred { "Unstar" } else { "Star" })
                .icon(IconName::Star)
                .checked(starred)
                .on_click(move |_, cx| ops::toggle_star(id, cx)),
        )
        .separator();
    let folders = row.clone();
    menu.submenu("Move to", Some(IconName::FolderOpen), move |menu, _, _| {
        folders.folders.iter().fold(menu, |menu, folder| {
            let is_current = *folder == current_folder;
            let target = folder.clone();
            menu.item(
                ContextMenuItem::new(SharedString::from(folder))
                    .icon(if is_current {
                        IconName::FolderOpen
                    } else {
                        IconName::Folder
                    })
                    .checked(is_current)
                    .disabled(is_current)
                    .on_click(move |_, cx| ops::move_to(id, target.clone(), cx)),
            )
        })
    })
    .separator()
    .entry("Copy SQL", Some(IconName::Code), move |_, cx| {
        copy_text("SQL copied", sql.clone(), cx)
    })
    .entry("Share link", Some(IconName::Link), move |_, cx| {
        ops::share(&share.query, cx)
    })
    .separator()
    .item(
        ContextMenuItem::new("Delete")
            .icon(IconName::Trash)
            .danger()
            .key("Del")
            .on_click(move |_, cx| ops::delete(id, cx)),
    )
}

pub(crate) fn section_menu(
    menu: ContextMenu,
    key: SectionKey,
    label: SharedString,
    collapsed: bool,
    panel: WeakEntity<SavedQueriesPanel>,
) -> ContextMenu {
    let toggle = panel.clone();
    let collapse_all = panel.clone();
    let expand_all = panel.clone();
    let toggle_key = key.clone();
    let menu = menu
        .header(label.clone())
        .entry(
            if collapsed { "Expand" } else { "Collapse" },
            Some(if collapsed {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }),
            move |_, cx| {
                toggle
                    .update(cx, |this, cx| this.toggle_section(toggle_key.clone(), cx))
                    .ok();
            },
        )
        .entry("Collapse all", Some(IconName::Minimize2), move |_, cx| {
            collapse_all
                .update(cx, |this, cx| this.set_all_collapsed(true, cx))
                .ok();
        })
        .entry("Expand all", Some(IconName::Maximize2), move |_, cx| {
            expand_all
                .update(cx, |this, cx| this.set_all_collapsed(false, cx))
                .ok();
        });
    match key {
        SectionKey::Starred => menu,
        SectionKey::Folder(folder) => {
            let copy_name = label.clone();
            let rename_name = label;
            let filter = panel;
            let filter_name = folder.clone();
            menu.separator()
                .entry("New query here", Some(IconName::FilePlus), |window, cx| {
                    ops::new_query(window, cx)
                })
                .entry(
                    "Show only this folder",
                    Some(IconName::ListFilter),
                    move |_, cx| {
                        filter
                            .update(cx, |this, cx| this.focus_folder(filter_name.clone(), cx))
                            .ok();
                    },
                )
                .entry(
                    "Rename folder\u{2026}",
                    Some(IconName::Pencil),
                    move |_, cx| {
                        session::notify(
                            cx,
                            NotificationLevel::Info,
                            "Rename folder",
                            format!(
                                "Folder renaming for \u{201c}{rename_name}\u{201d} is coming soon."
                            ),
                        )
                    },
                )
                .entry("Copy folder name", Some(IconName::Copy), move |_, cx| {
                    copy_text("Folder name copied", copy_name.clone(), cx)
                })
        }
    }
}
