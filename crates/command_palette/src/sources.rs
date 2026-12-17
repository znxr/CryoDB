use std::{rc::Rc, sync::Arc};

use actions::workspace::{ActivateConnection, OpenSql, OpenTable};
use domain::{
    Connection, ExecutionStatus, HistoryEntry, ObjectKind, SavedQuery, SchemaObject, search_catalog,
};
use domain_ui::{execution_status_icon, object_icon};
use session::{HistoryStore, SavedQueryStore, Session};
use ui::prelude::*;

use crate::{
    commands::COMMANDS,
    entry::{EntryKind, Leading, PaletteEntry, Section, find_ci, match_fields},
    mode::Mode,
    recent,
};

const TABLE_SEARCH_LIMIT: usize = 200;
const TITLE_CHARS: usize = 90;
const TABLES_IN_ALL: usize = 8;
const BROWSE_CAP: usize = 4;
const SEARCH_CAP: usize = 6;

pub(crate) struct Group {
    pub section: Section,
    pub entries: Vec<PaletteEntry>,
    pub total: usize,
    pub more: Option<Mode>,
}

fn group(section: Section, mut entries: Vec<PaletteEntry>, cap: Option<(usize, Mode)>) -> Group {
    let total = entries.len();
    let more = match cap {
        Some((cap, mode)) if total > cap => {
            entries.truncate(cap);
            Some(mode)
        }
        _ => None,
    };
    Group {
        section,
        entries,
        total,
        more,
    }
}

const GATE_COMMANDS: [&str; 10] = [
    "New connection",
    "Open settings",
    "Toggle sidebar",
    "Import connections from DBeaver, DataGrip or TablePlus",
    "Import connections from a file",
    "Import settings from a file",
    "Export settings to a file",
    "What's new in Cryo",
    "Welcome tour",
    "Quit Cryo",
];

pub(crate) fn at_the_gate(title: &str) -> bool {
    GATE_COMMANDS.contains(&title)
}

pub(crate) fn collect(
    mode: Mode,
    query: &str,
    commands: &[PaletteEntry],
    available: &[bool],
    gated: bool,
    cx: &App,
) -> Vec<Group> {
    let query = query.trim();
    let mut groups = Vec::with_capacity(6);
    if gated {
        groups.push(group(Section::Connections, connections(query, cx), None));
        let mut commands: Vec<PaletteEntry> = filter_commands(commands, available, query, false)
            .into_iter()
            .filter(|entry| at_the_gate(&entry.key))
            .collect();
        commands.sort_by_key(|entry| {
            GATE_COMMANDS
                .iter()
                .position(|title| *title == entry.key.as_ref())
        });
        groups.push(group(Section::Commands, commands, None));
        groups.retain(|group| !group.entries.is_empty());
        return groups;
    }
    match mode {
        Mode::All => {
            if query.is_empty() {
                let current = connections("", cx);
                let recent = recent::entries(cx)
                    .into_iter()
                    .filter_map(|pick| match pick.section_origin() {
                        Some(false) => Some(pick),
                        Some(true) => current
                            .iter()
                            .find(|entry| entry.key == pick.key)
                            .map(|entry| entry.in_section(Section::Recent)),
                        None => commands
                            .iter()
                            .zip(available)
                            .any(|(entry, available)| entry.key == pick.key && *available)
                            .then_some(pick),
                    })
                    .collect();
                groups.push(group(Section::Recent, recent, None));
            }
            groups.push(group(
                Section::Commands,
                filter_commands(commands, available, query, workspace::ai_enabled(cx)),
                None,
            ));
            groups.push(group(Section::Connections, connections(query, cx), None));
            if !query.is_empty() {
                groups.push(group(
                    Section::Tables,
                    tables(query, cx),
                    Some((TABLES_IN_ALL, Mode::Tables)),
                ));
            }
            let cap = if query.is_empty() {
                BROWSE_CAP
            } else {
                SEARCH_CAP
            };
            groups.push(group(
                Section::Saved,
                saved(query, cx),
                Some((cap, Mode::Saved)),
            ));
            groups.push(group(
                Section::History,
                history(query, cx),
                Some((cap, Mode::History)),
            ));
        }
        Mode::Commands => groups.push(group(
            Section::Commands,
            filter_commands(commands, available, query, workspace::ai_enabled(cx)),
            None,
        )),
        Mode::Tables => {
            groups.push(group(Section::Connections, connections(query, cx), None));
            groups.push(group(Section::Tables, tables(query, cx), None));
        }
        Mode::Saved => groups.push(group(Section::Saved, saved(query, cx), None)),
        Mode::History => groups.push(group(Section::History, history(query, cx), None)),
    }
    groups.retain(|group| !group.entries.is_empty());
    groups
}

fn filter_commands(
    commands: &[PaletteEntry],
    available: &[bool],
    query: &str,
    ai: bool,
) -> Vec<PaletteEntry> {
    commands
        .iter()
        .zip(COMMANDS)
        .zip(available)
        .filter_map(|(pair, available)| available.then_some(pair))
        .filter(|(_, spec)| ai || !(spec.build)().name().starts_with("assistant::"))
        .filter_map(|(command, spec)| {
            match_fields(query, &command.title, &[spec.keywords, spec.title]).map(|highlight| {
                let mut entry = command.clone();
                entry.highlight = highlight;
                entry
            })
        })
        .collect()
}

fn connections(query: &str, cx: &App) -> Vec<PaletteEntry> {
    let session = Session::global(cx).read(cx);
    let active = session.active_id();
    session
        .connections()
        .iter()
        .filter_map(|connection| {
            let highlight = match_fields(
                query,
                &connection.name,
                &[
                    &connection.endpoint,
                    connection.driver.name(),
                    connection.environment.label(),
                ],
            )?;
            let is_active = active == Some(connection.id)
                && connection.status == domain::ConnectionStatus::Connected;
            let hint = if is_active {
                SharedString::new_static(t("Active"))
            } else {
                SharedString::new_static(connection.status.label())
            };
            Some(PaletteEntry {
                key: SharedString::from(format!("connection:{}", connection.id.0)),
                section: Section::Connections,
                leading: Leading::Driver(connection.driver),
                title: SharedString::from(connection.name.to_string()),
                detail: Some(SharedString::from(format!(
                    "{} · {}",
                    connection.driver.name(),
                    connection.endpoint
                ))),
                hint: Some(hint),
                highlight,
                action: Rc::new(ActivateConnection {
                    connection: connection.id,
                }),
                kind: EntryKind::Connection {
                    id: connection.id,
                    url: Arc::from(session::connection_url(connection)),
                },
            })
        })
        .collect()
}

struct CatalogObject {
    connection: domain::ConnectionId,
    kind: ObjectKind,
    name: Arc<str>,
    path: Arc<str>,
}

fn tables(query: &str, cx: &App) -> Vec<PaletteEntry> {
    let session = Session::global(cx).read(cx);
    let connections = session.connections();
    let objects: Vec<CatalogObject> = if query.is_empty() {
        browse_catalog(connections, TABLE_SEARCH_LIMIT)
    } else {
        search_catalog(connections, query, TABLE_SEARCH_LIMIT)
            .into_iter()
            .filter(|hit| hit.kind.is_queryable())
            .map(|hit| CatalogObject {
                connection: hit.connection,
                kind: hit.kind,
                name: hit.name,
                path: hit.path,
            })
            .collect()
    };
    objects
        .into_iter()
        .map(|object| {
            let (icon, color) = object_icon(object.kind);
            let name = SharedString::from(object.name.to_string());
            PaletteEntry {
                key: SharedString::from(format!("table:{}:{}", object.connection.0, object.name)),
                section: Section::Tables,
                leading: Leading::Icon(icon, color),
                title: name.clone(),
                detail: Some(SharedString::from(object.path.to_string())),
                hint: Some(SharedString::new_static(kind_label(object.kind))),
                highlight: find_ci(&object.name, query),
                action: Rc::new(OpenTable {
                    connection: object.connection,
                    name: name.clone(),
                    kind: object.kind,
                }),
                kind: EntryKind::Table {
                    connection: object.connection,
                    name,
                    path: object.path,
                },
            }
        })
        .collect()
}

fn kind_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Table => t("table"),
        ObjectKind::View => t("view"),
        ObjectKind::MaterializedView => t("mat. view"),
        ObjectKind::Collection => t("collection"),
        ObjectKind::Key => t("key"),
        _ => t("object"),
    }
}

fn browse_catalog(connections: &[Connection], limit: usize) -> Vec<CatalogObject> {
    let mut out = Vec::new();
    for connection in connections {
        let mut path = vec![connection.name.to_string()];
        walk(connection, &connection.objects, &mut path, &mut out, limit);
        if out.len() >= limit {
            break;
        }
    }
    out
}

fn walk(
    connection: &Connection,
    objects: &[SchemaObject],
    path: &mut Vec<String>,
    out: &mut Vec<CatalogObject>,
    limit: usize,
) {
    for object in objects {
        if out.len() >= limit {
            return;
        }
        if object.kind.is_queryable() {
            out.push(CatalogObject {
                connection: connection.id,
                kind: object.kind,
                name: object.name.clone(),
                path: Arc::from(path.join(" / ")),
            });
        }
        if object.has_children() {
            let pushed = object.kind != ObjectKind::Group;
            if pushed {
                path.push(object.name.to_string());
            }
            walk(connection, &object.children, path, out, limit);
            if pushed {
                path.pop();
            }
        }
    }
}

fn saved(query: &str, cx: &App) -> Vec<PaletteEntry> {
    let store = SavedQueryStore::global(cx).read(cx);
    store
        .queries()
        .iter()
        .filter_map(|saved| {
            let tags = saved.tags.join(" ");
            let highlight = match_fields(
                query,
                &saved.name,
                &[&saved.folder, &saved.description, &tags, &saved.statement],
            )?;
            Some(saved_entry(saved, highlight))
        })
        .collect()
}

fn saved_entry(saved: &SavedQuery, highlight: Option<std::ops::Range<usize>>) -> PaletteEntry {
    let leading = if saved.starred {
        Leading::Icon(IconName::Star, Color::Warning)
    } else {
        Leading::Icon(IconName::Bookmark, Color::Accent)
    };
    PaletteEntry {
        key: SharedString::from(format!("saved:{}", saved.id)),
        section: Section::Saved,
        leading,
        title: SharedString::from(saved.name.to_string()),
        detail: Some(SharedString::from(format!(
            "{} · {}",
            saved.folder, saved.description
        ))),
        hint: Some(SharedString::from(saved.updated.to_string())),
        highlight,
        action: Rc::new(OpenSql {
            connection: saved.connection,
            title: SharedString::from(format!("{}.sql", saved.name)),
            sql: SharedString::from(saved.statement.to_string()),
        }),
        kind: EntryKind::Saved {
            sql: saved.statement.clone(),
        },
    }
}

fn history(query: &str, cx: &App) -> Vec<PaletteEntry> {
    let store = HistoryStore::global(cx).read(cx);
    let session = Session::global(cx).read(cx);
    store
        .entries()
        .iter()
        .filter_map(|entry| {
            let connection = session
                .connection(entry.connection)
                .map_or(t("Unknown connection"), |connection| &connection.name);
            let title = first_line(&entry.statement);
            let highlight = match_fields(query, &title, &[&entry.statement, connection])?;
            Some(history_entry(entry, title, connection, highlight))
        })
        .collect()
}

fn history_entry(
    entry: &HistoryEntry,
    title: String,
    connection: &str,
    highlight: Option<std::ops::Range<usize>>,
) -> PaletteEntry {
    let (icon, color) = execution_status_icon(entry.status);
    let outcome = match (entry.status, entry.rows) {
        (ExecutionStatus::Success, Some(rows)) => {
            tf("{} rows · {} ms", &[&rows, &entry.duration_ms])
        }
        (ExecutionStatus::Success, None) => format!("{} ms", entry.duration_ms),
        (status, _) => status.label().to_string(),
    };
    PaletteEntry {
        key: SharedString::from(format!("history:{}", entry.id)),
        section: Section::History,
        leading: Leading::Icon(icon, color),
        title: SharedString::from(title),
        detail: Some(SharedString::from(format!("{connection} · {outcome}"))),
        hint: Some(SharedString::from(entry.time.to_string())),
        highlight,
        action: Rc::new(OpenSql {
            connection: Some(entry.connection),
            title: SharedString::from(format!("history-{}.sql", entry.id)),
            sql: SharedString::from(entry.statement.to_string()),
        }),
        kind: EntryKind::History {
            id: entry.id,
            sql: entry.statement.clone(),
        },
    }
}

fn first_line(statement: &str) -> String {
    let line = statement
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if line.chars().count() > TITLE_CHARS {
        let mut short: String = line.chars().take(TITLE_CHARS).collect();
        short.push('…');
        short
    } else {
        line.to_string()
    }
}
