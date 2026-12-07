use std::rc::Rc;

use actions::workspace::OpenSavedQuery;
use gpui::{Action, WeakEntity};
use ui::{ContextMenu, prelude::*};

use crate::{
    SavedQueriesPanel,
    model::{QueryRow, RenameTarget, SectionKey},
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
    let open_new = row.clone();
    let duplicate = row.clone();
    let rename_panel = panel.clone();
    let sql = row.sql();
    let menu = menu
        .header(row.name())
        .action(
            t("Open"),
            Some(IconName::FileCode),
            OpenSavedQuery { id }.boxed_clone(),
        )
        .entry(
            t("Open in new tab"),
            Some(IconName::FilePlus),
            move |window, cx| ops::open_in_new_tab(&open_new.query, window, cx),
        )
        .separator()
        .entry(
            t("Rename\u{2026}"),
            Some(IconName::Pencil),
            move |window, cx| {
                rename_panel
                    .update(cx, |this, cx| {
                        this.start_rename(RenameTarget::Query(id), window, cx)
                    })
                    .ok();
            },
        )
        .entry(t("Duplicate"), Some(IconName::Copy), move |_, cx| {
            let copy = ops::duplicate(&duplicate.query, cx);
            panel.update(cx, |this, cx| this.select(copy, cx)).ok();
        })
        .item(
            ContextMenuItem::new(if starred { t("Unstar") } else { t("Star") })
                .icon(IconName::Star)
                .checked(starred)
                .on_click(move |_, cx| ops::toggle_star(id, cx)),
        )
        .separator();
    let folders = row.clone();
    menu.submenu(
        t("Move to"),
        Some(IconName::FolderOpen),
        move |menu, _, _| {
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
        },
    )
    .separator()
    .entry(t("Copy SQL"), Some(IconName::Code), move |_, cx| {
        copy_text(sql.clone(), cx)
    })
    .separator()
    .item(
        ContextMenuItem::new(t("Delete"))
            .icon(IconName::Trash)
            .danger()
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
    let toggle_key = key.clone();
    let menu = menu.header(label).entry(
        if collapsed {
            t("Expand")
        } else {
            t("Collapse")
        },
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
    );
    match key {
        SectionKey::Starred => menu,
        SectionKey::Folder(folder) => {
            let filter = panel.clone();
            let filter_name = folder.clone();
            menu.entry(
                t("Show only this folder"),
                Some(IconName::ListFilter),
                move |_, cx| {
                    filter
                        .update(cx, |this, cx| this.focus_folder(filter_name.clone(), cx))
                        .ok();
                },
            )
            .separator()
            .entry(
                t("Rename folder\u{2026}"),
                Some(IconName::Pencil),
                move |window, cx| {
                    panel
                        .update(cx, |this, cx| {
                            this.start_rename(RenameTarget::Folder(folder.clone()), window, cx)
                        })
                        .ok();
                },
            )
        }
    }
}
