use std::{ops::Range, sync::Arc};

use domain::{ConnectionId, DriverKind, ObjectKind};
use gpui::Action;
use ui::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Section {
    Recent,
    Commands,
    Connections,
    Tables,
    Saved,
    History,
    Line,
}

impl Section {
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Section::Recent => "Recent",
            Section::Commands => "Commands",
            Section::Connections => "Connections",
            Section::Tables => "Tables & views",
            Section::Saved => "Saved queries",
            Section::History => "History",
            Section::Line => "Go to line",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Leading {
    Icon(IconName, Color),
    Driver(DriverKind),
}

pub(crate) enum Target {
    Action(Box<dyn Action>),
    GoToLine(u32),
}

impl Clone for Target {
    fn clone(&self) -> Self {
        match self {
            Target::Action(action) => Target::Action(action.boxed_clone()),
            Target::GoToLine(line) => Target::GoToLine(*line),
        }
    }
}

#[derive(Clone)]
pub(crate) enum EntryKind {
    Command,
    Connection {
        id: ConnectionId,
        endpoint: Arc<str>,
    },
    Table {
        connection: ConnectionId,
        name: SharedString,
        kind: ObjectKind,
        path: Arc<str>,
    },
    Saved {
        connection: Option<ConnectionId>,
        sql: Arc<str>,
    },
    History {
        id: u32,
        connection: ConnectionId,
        sql: Arc<str>,
    },
    Line(u32),
}

#[derive(Clone)]
pub(crate) struct PaletteEntry {
    pub key: SharedString,
    pub section: Section,
    pub leading: Leading,
    pub title: SharedString,
    pub detail: Option<SharedString>,
    pub hint: Option<SharedString>,
    pub highlight: Option<Range<usize>>,
    pub target: Target,
    pub kind: EntryKind,
}

impl PaletteEntry {
    pub(crate) fn in_section(&self, section: Section) -> Self {
        let mut entry = self.clone();
        entry.section = section;
        entry.highlight = None;
        entry
    }
}

pub(crate) fn find_ci(haystack: &str, needle: &str) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    for (start, _) in haystack.char_indices() {
        let mut rest = haystack[start..].char_indices();
        let mut end = start;
        let mut matched = true;
        for wanted in needle.chars() {
            match rest.next() {
                Some((offset, found)) if found.to_lowercase().eq(wanted.to_lowercase()) => {
                    end = start + offset + found.len_utf8();
                }
                _ => {
                    matched = false;
                    break;
                }
            }
        }
        if matched {
            return Some(start..end);
        }
    }
    None
}

pub(crate) fn match_fields(
    query: &str,
    title: &str,
    extra: &[&str],
) -> Option<Option<Range<usize>>> {
    if query.is_empty() {
        return Some(None);
    }
    if let Some(range) = find_ci(title, query) {
        return Some(Some(range));
    }
    extra
        .iter()
        .any(|field| find_ci(field, query).is_some())
        .then_some(None)
}
