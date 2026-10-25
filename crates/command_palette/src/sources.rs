use std::sync::Arc;

use actions::workspace::{ActivateConnection, OpenSql, OpenTable};
use domain::{
    Connection, ExecutionStatus, HistoryEntry, ObjectKind, SavedQuery, SchemaObject, search_catalog,
};
use domain_ui::{execution_status_icon, object_icon};
use session::{HistoryStore, SavedQueryStore, Session};
use ui::prelude::*;

use crate::{
    commands,
    entry::{EntryKind, Leading, PaletteEntry, Section, Target, find_ci, match_fields},
    mode::Mode,
    recent,
};

const TABLE_SEARCH_LIMIT: usize = 200;
const TITLE_CHARS: usize = 90;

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

pub(crate) fn collect(mode: Mode, query: &str, commands: &[PaletteEntry], cx: &App) -> Vec<Group> {
    let query = query.trim();
    let mut groups = Vec::with_capacity(6);
    match mode {
        Mode::All => {
            if query.is_empty() {
                groups.push(group(Section::Recent, recent::entries(cx), None));
            }
            groups.push(group(
                Section::Commands,
                filter_commands(commands, query),
                None,
            ));
            groups.push(group(Section::Connections, connections(query, cx), None));
            if !query.is_empty() {
                groups.push(group(
                    Section::Tables,
                    tables(query, cx),
                    Some((8, Mode::Tables)),
                ));
            }
            let cap = if query.is_empty() { 4 } else { 6 };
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
            filter_commands(commands, query),
            None,
        )),
        Mode::Tables => {
            groups.push(group(Section::Connections, connections(query, cx), None));
            groups.push(group(Section::Tables, tables(query, cx), None));
        }
        Mode::Saved => groups.push(group(Section::Saved, saved(query, cx), None)),
        Mode::History => groups.push(group(Section::History, history(query, cx), None)),
        Mode::Line => groups.push(group(Section::Line, line(query), None)),
    }
    groups.retain(|group| !group.entries.is_empty());
    groups
}

fn filter_commands(commands: &[PaletteEntry], query: &str) -> Vec<PaletteEntry> {
    commands
        .iter()
        .filter_map(|command| {
            let keywords = commands::keywords(&command.title);
            match_fields(query, &command.title, &[keywords]).map(|highlight| {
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
            let is_active = active == Some(connection.id);
            let hint = if is_active {
                SharedString::new_static("Active")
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
                target: Target::Action(Box::new(ActivateConnection {
                    connection: connection.id,
                })),
                kind: EntryKind::Connection {
                    id: connection.id,
                    endpoint: connection.endpoint.clone(),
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
                target: Target::Action(Box::new(OpenTable {
                    connection: object.connection,
                    name: name.clone(),
                    kind: object.kind,
                })),
                kind: EntryKind::Table {
                    connection: object.connection,
                    name,
                    kind: object.kind,
                    path: object.path,
                },
            }
        })
        .collect()
}

fn kind_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Table => "table",
        ObjectKind::View => "view",
        ObjectKind::MaterializedView => "mat. view",
        ObjectKind::Collection => "collection",
        ObjectKind::Key => "key",
        _ => "object",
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
        target: Target::Action(Box::new(OpenSql {
            connection: saved.connection,
            title: SharedString::from(format!("{}.sql", saved.name)),
            sql: SharedString::from(saved.statement.to_string()),
        })),
        kind: EntryKind::Saved {
            connection: saved.connection,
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
                .map_or("Unknown connection", |connection| &connection.name);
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
        (ExecutionStatus::Success, Some(rows)) => format!("{rows} rows · {} ms", entry.duration_ms),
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
        target: Target::Action(Box::new(OpenSql {
            connection: Some(entry.connection),
            title: SharedString::from(format!("history-{}.sql", entry.id)),
            sql: SharedString::from(entry.statement.to_string()),
        })),
        kind: EntryKind::History {
            id: entry.id,
            connection: entry.connection,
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

fn line(query: &str) -> Vec<PaletteEntry> {
    let Ok(line) = query.parse::<u32>() else {
        return Vec::new();
    };
    if line == 0 {
        return Vec::new();
    }
    vec![PaletteEntry {
        key: SharedString::from(format!("line:{line}")),
        section: Section::Line,
        leading: Leading::Icon(IconName::ArrowRight, Color::Accent),
        title: SharedString::from(format!("Go to line {line}")),
        detail: Some(SharedString::new_static("in the active editor")),
        hint: None,
        highlight: None,
        target: Target::GoToLine(line),
        kind: EntryKind::Line(line),
    }]
}
