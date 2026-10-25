use std::rc::Rc;

use domain::{HistoryDay, NotificationLevel};
use gpui::WeakEntity;
use ui::{ContextMenu, prelude::*};

use crate::{
    HistoryPanel,
    ops::{self, copy_text, open_action},
    rows::{EntryRow, duration_text},
};

pub(crate) fn entry_menu(menu: ContextMenu, row: &Rc<EntryRow>) -> ContextMenu {
    let run = row.clone();
    let save = row.clone();
    let sql = row.sql();
    let id = row.entry.id;
    let summary = format!(
        "{} \u{b7} {} \u{b7} {}",
        row.connection_name,
        row.entry.time,
        duration_text(row.entry.duration_ms)
    );
    let menu = menu
        .header(row.title())
        .action(
            "Open in new tab",
            Some(IconName::FilePlus),
            open_action(row),
        )
        .entry("Run again", Some(IconName::Play), move |window, cx| {
            ops::run_again(&run, window, cx)
        })
        .separator()
        .entry("Copy SQL", Some(IconName::Copy), move |_, cx| {
            copy_text("SQL copied", sql.clone(), cx)
        });
    let menu = match row.error.clone() {
        Some(error) => menu.entry("Copy error", Some(IconName::AlertCircle), move |_, cx| {
            copy_text("Error copied", error.clone(), cx)
        }),
        None => menu,
    };
    menu.entry("Copy details", Some(IconName::Info), move |_, cx| {
        copy_text("Details copied", SharedString::from(summary.clone()), cx)
    })
    .entry(
        "Save to saved queries",
        Some(IconName::Bookmark),
        move |_, cx| ops::save_to_saved(&save, cx),
    )
    .separator()
    .item(
        ContextMenuItem::new("Delete from history")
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
    let toggle = panel.clone();
    let collapse_all = panel.clone();
    let expand_all = panel;
    menu.header(day.label())
        .entry(
            if collapsed { "Expand" } else { "Collapse" },
            Some(if collapsed {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }),
            move |_, cx| {
                toggle.update(cx, |this, cx| this.toggle_day(day, cx)).ok();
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
        })
        .separator()
        .item(
            ContextMenuItem::new(format!("Clear {}", day.label().to_lowercase()))
                .icon(IconName::Trash)
                .danger()
                .on_click(move |_, cx| ops::clear_day(day, cx)),
        )
}

pub(crate) fn clear_menu(menu: ContextMenu, count: usize) -> ContextMenu {
    menu.header("Clear all history?")
        .item(
            ContextMenuItem::new(format!("Confirm \u{2014} delete {count} statements"))
                .icon(IconName::Trash)
                .danger()
                .on_click(|_, cx| ops::clear_all(cx)),
        )
        .entry("Cancel", Some(IconName::Close), |_, cx| {
            session::notify(
                cx,
                NotificationLevel::Info,
                "History kept",
                "Nothing was deleted.",
            )
        })
}
