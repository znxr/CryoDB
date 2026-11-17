use std::{ops::Range, rc::Rc, sync::Arc};

use domain::{ConnectionId, DriverKind};
use gpui::Action;
use ui::prelude::*;

use crate::mode::Mode;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Section {
    Recent,
    Commands,
    Connections,
    Tables,
    Saved,
    History,
}

impl Section {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Section::Recent => t("Recent"),
            Section::Commands => t("Commands"),
            Section::Connections => t("Connections"),
            Section::Tables => t("Tables & views"),
            Section::Saved => t("Saved queries"),
            Section::History => t("History"),
        }
    }

    pub(crate) const fn mode(self) -> Option<Mode> {
        match self {
            Section::Recent => None,
            Section::Commands => Some(Mode::Commands),
            Section::Connections | Section::Tables => Some(Mode::Tables),
            Section::Saved => Some(Mode::Saved),
            Section::History => Some(Mode::History),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Leading {
    Icon(IconName, Color),
    Driver(DriverKind),
}

#[derive(Clone)]
pub(crate) enum EntryKind {
    Command,
    Connection {
        id: ConnectionId,
        url: Arc<str>,
    },
    Table {
        connection: ConnectionId,
        name: SharedString,
        path: Arc<str>,
    },
    Saved {
        sql: Arc<str>,
    },
    History {
        id: u32,
        sql: Arc<str>,
    },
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
    pub action: Rc<dyn Action>,
    pub kind: EntryKind,
}

impl PaletteEntry {
    pub(crate) fn section_origin(&self) -> Option<bool> {
        match self.kind {
            EntryKind::Command => None,
            EntryKind::Connection { .. } => Some(true),
            _ => Some(false),
        }
    }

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
    let plain = |text: &str| text.to_lowercase().replace(['\'', '\u{2019}'], "");
    let mut haystack = plain(title);
    for field in extra {
        haystack.push(' ');
        haystack.push_str(&plain(field));
    }
    plain(query)
        .split_whitespace()
        .all(|word| haystack.contains(word))
        .then_some(None)
}
