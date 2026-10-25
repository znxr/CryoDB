use actions::workspace::{OpenSql, OpenStructure};
use domain::NotificationLevel;
use gpui::{ClipboardItem, WeakEntity};
use session::HistoryStore;
use ui::prelude::*;

use crate::{
    entry::{EntryKind, PaletteEntry, Section, Target},
    mode::Mode,
    palette::CommandPalette,
    recent,
};

fn pick(
    palette: &WeakEntity<CommandPalette>,
    entry: &PaletteEntry,
    target: Target,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let palette = palette.clone();
    let entry = entry.clone();
    move |window, cx| {
        recent::record(&entry, cx);
        palette
            .update(cx, |this, cx| this.run_target(target.clone(), window, cx))
            .ok();
    }
}

fn copy(label: &'static str, text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) {
    let text = text.into();
    move |_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        session::notify(cx, NotificationLevel::Success, label, text.clone());
    }
}

fn open_sql(connection: Option<domain::ConnectionId>, title: String, sql: String) -> Target {
    Target::Action(Box::new(OpenSql {
        connection,
        title: SharedString::from(title),
        sql: SharedString::from(sql),
    }))
}

pub(crate) fn entry_menu(
    menu: ContextMenu,
    entry: &PaletteEntry,
    palette: &WeakEntity<CommandPalette>,
) -> ContextMenu {
    let primary = pick(palette, entry, entry.target.clone());
    let menu = menu.header(entry.title.clone());
    let menu = match &entry.kind {
        EntryKind::Command => {
            let menu = menu
                .entry("Run command", Some(IconName::Play), primary)
                .separator()
                .entry(
                    "Copy command name",
                    Some(IconName::Copy),
                    copy("Copied command name", entry.title.clone()),
                );
            let menu = match entry.hint.clone() {
                Some(hint) => menu.entry(
                    "Copy shortcut",
                    Some(IconName::Keyboard),
                    copy("Copied shortcut", hint),
                ),
                None => menu,
            };
            let title = entry.title.clone();
            menu.entry(
                "Change keybinding…",
                Some(IconName::Pencil),
                move |_, cx| {
                    session::notify(
                        cx,
                        NotificationLevel::Info,
                        "Keymap editor",
                        format!("Rebinding \u{201c}{title}\u{201d} will be possible from the keymap editor."),
                    )
                },
            )
        }
        EntryKind::Connection { id, endpoint } => menu
            .entry("Activate connection", Some(IconName::Plug), primary)
            .entry(
                "New query on connection",
                Some(IconName::FilePlus),
                pick(
                    palette,
                    entry,
                    open_sql(Some(*id), "untitled.sql".into(), String::new()),
                ),
            )
            .separator()
            .entry(
                "Copy name",
                Some(IconName::Copy),
                copy("Copied connection name", entry.title.clone()),
            )
            .entry(
                "Copy endpoint",
                Some(IconName::Link),
                copy("Copied endpoint", endpoint.to_string()),
            ),
        EntryKind::Table {
            connection,
            name,
            kind,
            path,
        } => menu
            .entry(
                if kind.is_queryable() && *kind != domain::ObjectKind::Table {
                    "Browse rows"
                } else {
                    "Open data"
                },
                Some(IconName::Table),
                primary,
            )
            .entry(
                "Open structure",
                Some(IconName::Table2),
                pick(
                    palette,
                    entry,
                    Target::Action(Box::new(OpenStructure {
                        connection: *connection,
                        name: name.clone(),
                    })),
                ),
            )
            .entry(
                "Select top 100",
                Some(IconName::FileCode),
                pick(
                    palette,
                    entry,
                    open_sql(
                        Some(*connection),
                        format!("{name}.sql"),
                        format!("SELECT *\nFROM {name}\nLIMIT 100;"),
                    ),
                ),
            )
            .separator()
            .entry(
                "Copy name",
                Some(IconName::Copy),
                copy("Copied object name", name.clone()),
            )
            .entry(
                "Copy full path",
                Some(IconName::ListTree),
                copy("Copied object path", format!("{path} / {name}")),
            ),
        EntryKind::Saved { connection, sql } => menu
            .entry("Open in editor", Some(IconName::FileCode), primary)
            .entry(
                "Open as scratch copy",
                Some(IconName::FilePlus),
                pick(
                    palette,
                    entry,
                    open_sql(
                        *connection,
                        format!("{} (copy).sql", entry.title),
                        sql.to_string(),
                    ),
                ),
            )
            .separator()
            .entry(
                "Copy SQL",
                Some(IconName::Copy),
                copy("Copied SQL", sql.to_string()),
            )
            .entry(
                "Copy name",
                Some(IconName::Bookmark),
                copy("Copied query name", entry.title.clone()),
            ),
        EntryKind::History {
            id,
            connection,
            sql,
        } => {
            let id = *id;
            let new_query = pick(
                palette,
                entry,
                open_sql(Some(*connection), "untitled.sql".into(), String::new()),
            );
            let palette = palette.clone();
            menu.entry("Open in editor", Some(IconName::FileCode), primary)
                .entry(
                    "New query on same connection",
                    Some(IconName::FilePlus),
                    new_query,
                )
                .entry(
                    "Copy SQL",
                    Some(IconName::Copy),
                    copy("Copied SQL", sql.to_string()),
                )
                .separator()
                .item(
                    ContextMenuItem::new("Remove from history")
                        .icon(IconName::Trash)
                        .danger()
                        .on_click(move |_, cx| {
                            HistoryStore::global(cx).update(cx, |store, cx| store.remove(id, cx));
                            palette.update(cx, |this, cx| this.refresh(cx)).ok();
                        }),
                )
        }
        EntryKind::Line(line) => menu
            .entry(
                format!("Go to line {line}"),
                Some(IconName::ArrowRight),
                primary,
            )
            .entry(
                "Copy line reference",
                Some(IconName::Copy),
                copy("Copied line reference", format!(":{line}")),
            ),
    };
    if entry.section == Section::Recent {
        let palette = palette.clone();
        let key = entry.key.clone();
        menu.separator()
            .entry("Remove from recent", Some(IconName::Close), move |_, cx| {
                palette
                    .update(cx, |this, cx| this.remove_recent(key.clone(), cx))
                    .ok();
            })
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
    match section_mode(section) {
        Some(mode) => {
            let palette = palette.clone();
            menu.entry(
                format!("Show only {}", mode.label().to_lowercase()),
                Some(mode.icon()),
                move |window, cx| {
                    palette
                        .update(cx, |this, cx| this.set_mode(mode, window, cx))
                        .ok();
                },
            )
        }
        None => {
            let palette = palette.clone();
            menu.entry("Clear recent picks", Some(IconName::Trash), move |_, cx| {
                recent::clear(cx);
                palette.update(cx, |this, cx| this.refresh(cx)).ok();
            })
        }
    }
}

pub(crate) fn mode_menu(
    menu: ContextMenu,
    mode: Mode,
    palette: &WeakEntity<CommandPalette>,
) -> ContextMenu {
    let palette = palette.clone();
    menu.header(mode.label())
        .entry(
            format!("Search {}", mode.label().to_lowercase()),
            Some(mode.icon()),
            move |window, cx| {
                palette
                    .update(cx, |this, cx| this.set_mode(mode, window, cx))
                    .ok();
            },
        )
        .entry(
            "Copy prefix",
            Some(IconName::Copy),
            copy("Copied prefix", mode.prefix()),
        )
}

pub(crate) const fn section_mode(section: Section) -> Option<Mode> {
    match section {
        Section::Recent => None,
        Section::Commands => Some(Mode::Commands),
        Section::Connections | Section::Tables => Some(Mode::Tables),
        Section::Saved => Some(Mode::Saved),
        Section::History => Some(Mode::History),
        Section::Line => Some(Mode::Line),
    }
}
