use std::rc::Rc;

use domain::HistoryDay;
use gpui::WeakEntity;
use ui::{ContextMenu, prelude::*};

use crate::{
    HistoryPanel,
    ops::{self, copy_text, open_action},
    rows::EntryRow,
};

pub(crate) fn entry_menu(menu: ContextMenu, row: &Rc<EntryRow>) -> ContextMenu {
    let run = row.clone();
    let save = row.clone();
    let sql = row.sql();
    let id = row.entry.id;
    let menu = menu
        .header(row.title())
        .action(
            t("Open in new tab"),
            Some(IconName::FilePlus),
            open_action(row),
        )
        .entry(t("Run again"), Some(IconName::Play), move |window, cx| {
            ops::run_again(&run, window, cx)
        })
        .separator()
        .entry(t("Copy SQL"), Some(IconName::Code), move |_, cx| {
            copy_text(sql.clone(), cx)
        });
    let menu = match row.error.clone() {
        Some(error) => menu.entry(
            t("Copy error"),
            Some(IconName::AlertCircle),
            move |_, cx| copy_text(error.clone(), cx),
        ),
        None => menu,
    };
    menu.entry(
        t("Save to saved queries"),
        Some(IconName::Bookmark),
        move |_, cx| ops::save_to_saved(&save, cx),
    )
    .separator()
    .item(
        ContextMenuItem::new(t("Delete from history"))
            .icon(IconName::Trash)
            .danger()
            .on_click(move |_, cx| ops::delete(id, cx)),
    )
}

pub(crate) fn header_menu(
    menu: ContextMenu,
    day: HistoryDay,
    collapsed: bool,
    panel: WeakEntity<HistoryPanel>,
) -> ContextMenu {
    menu.header(day.label())
        .entry(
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
                panel.update(cx, |this, cx| this.toggle_day(day, cx)).ok();
            },
        )
        .separator()
        .item(
            ContextMenuItem::new(ui::tf("Clear {}", &[&day.label().to_lowercase()]))
                .icon(IconName::Trash)
                .danger()
                .on_click(move |_, cx| ops::clear_day(day, cx)),
        )
}

pub(crate) fn clear_menu(menu: ContextMenu, count: usize) -> ContextMenu {
    let label = if count == 1 {
        String::from(t("Delete 1 statement"))
    } else {
        ui::tf("Delete {} statements", &[&count])
    };
    menu.header(t("Clear all history?")).item(
        ContextMenuItem::new(label)
            .icon(IconName::Trash)
            .danger()
            .on_click(|_, cx| ops::clear_all(cx)),
    )
}
