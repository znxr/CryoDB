use std::rc::Rc;

use actions::workspace::{OpenSql, OpenStructure};
use domain::ConnectionId;
use gpui::{Action, ClipboardItem, WeakEntity};
use session::{HistoryStore, Session};
use ui::prelude::*;

use crate::{
    entry::{EntryKind, PaletteEntry, Section},
    palette::CommandPalette,
    recent,
};

fn pick(
    palette: &WeakEntity<CommandPalette>,
    entry: &PaletteEntry,
    action: Rc<dyn Action>,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let palette = palette.clone();
    let entry = entry.clone();
    move |window, cx| {
        recent::record(&entry, cx);
        palette
            .update(cx, |this, cx| this.run(&*action, window, cx))
            .ok();
    }
}

fn copy(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) {
    let text = text.into();
    move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()))
}

fn open_sql(connection: Option<ConnectionId>, title: String, sql: String) -> Rc<dyn Action> {
    Rc::new(OpenSql {
        connection,
        title: SharedString::from(title),
        sql: SharedString::from(sql),
    })
}

fn select_rows(connection: ConnectionId, name: &str, cx: &App) -> String {
    Session::global(cx)
        .read(cx)
        .select_rows_sql(connection, name)
}

pub(crate) fn entry_menu(
    menu: ContextMenu,
    entry: &PaletteEntry,
    palette: &WeakEntity<CommandPalette>,
    cx: &App,
) -> ContextMenu {
    let primary = pick(palette, entry, entry.action.clone());
    let menu = menu.header(entry.title.clone());
    let menu = match &entry.kind {
        EntryKind::Command => menu.entry(t("Run command"), Some(IconName::Play), primary),
        EntryKind::Connection { id, url } => menu
            .entry(t("Activate connection"), Some(IconName::Plug), primary)
            .entry(
                t("New query on connection"),
                Some(IconName::FilePlus),
                pick(
                    palette,
                    entry,
                    open_sql(Some(*id), "untitled.sql".into(), String::new()),
                ),
            )
            .separator()
            .entry(
                t("Copy name"),
                Some(IconName::Copy),
                copy(entry.title.clone()),
            )
            .entry(
                t("Copy connection URL"),
                Some(IconName::Copy),
                copy(url.to_string()),
            ),
        EntryKind::Table {
            connection,
            name,
            path,
        } => menu
            .entry(t("Open data"), Some(IconName::Table), primary)
            .entry(
                t("Open structure"),
                Some(IconName::Table2),
                pick(
                    palette,
                    entry,
                    Rc::new(OpenStructure {
                        connection: *connection,
                        name: name.clone(),
                    }),
                ),
            )
            .entry(
                t("Query in new tab"),
                Some(IconName::FilePlus),
                pick(
                    palette,
                    entry,
                    open_sql(
                        Some(*connection),
                        format!("{name}.sql"),
                        select_rows(*connection, name, cx),
                    ),
                ),
            )
            .separator()
            .entry(t("Copy name"), Some(IconName::Copy), copy(name.clone()))
            .entry(
                t("Copy full path"),
                Some(IconName::Copy),
                copy(format!("{path} / {name}")),
            ),
        EntryKind::Saved { sql } => menu
            .entry(t("Open in editor"), Some(IconName::FileCode), primary)
            .separator()
            .entry(t("Copy SQL"), Some(IconName::Copy), copy(sql.to_string()))
            .entry(
                t("Copy name"),
                Some(IconName::Copy),
                copy(entry.title.clone()),
            ),
        EntryKind::History { id, sql } => {
            let id = *id;
            let palette = palette.clone();
            menu.entry(t("Open in editor"), Some(IconName::FileCode), primary)
                .entry(t("Copy SQL"), Some(IconName::Copy), copy(sql.to_string()))
                .separator()
                .item(
                    ContextMenuItem::new(t("Delete from history"))
                        .icon(IconName::Trash)
                        .danger()
                        .on_click(move |_, cx| {
                            HistoryStore::global(cx).update(cx, |store, cx| store.remove(id, cx));
                            palette.update(cx, |this, cx| this.refresh(cx)).ok();
                        }),
                )
        }
    };
    if entry.section == Section::Recent {
        let palette = palette.clone();
        let key = entry.key.clone();
        menu.separator().entry(
            t("Remove from recent"),
            Some(IconName::Close),
            move |_, cx| {
                palette
                    .update(cx, |this, cx| this.remove_recent(key.clone(), cx))
                    .ok();
            },
        )
    } else {
        menu
    }
}

pub(crate) fn header_menu(
    menu: ContextMenu,
    section: Section,
    palette: &WeakEntity<CommandPalette>,
) -> ContextMenu {
    let menu = menu.header(section.title());
    let palette = palette.clone();
    match section.mode() {
        Some(mode) => menu.entry(
            ui::tf("Show only {}", &[&mode.label().to_lowercase()]),
            Some(mode.icon()),
            move |window, cx| {
                palette
                    .update(cx, |this, cx| this.set_mode(mode, window, cx))
                    .ok();
            },
        ),
        None => menu.entry(t("Clear recent"), Some(IconName::Trash), move |_, cx| {
            recent::clear(cx);
            palette.update(cx, |this, cx| this.refresh(cx)).ok();
        }),
    }
}
