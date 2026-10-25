use std::{cmp::Ordering, rc::Rc, sync::Arc};

use domain::{Connection, DriverKind, SavedQuery};
use gpui::SharedString;
use ui::IconName;

const PERSONAL: &str = "Personal";
const TODAY_DAY_OF_YEAR: u32 = 297;
const MINUTES_PER_DAY: u32 = 1_440;
const MONTHS: [(&str, u32); 12] = [
    ("Jan", 0),
    ("Feb", 31),
    ("Mar", 59),
    ("Apr", 90),
    ("May", 120),
    ("Jun", 151),
    ("Jul", 181),
    ("Aug", 212),
    ("Sep", 243),
    ("Oct", 273),
    ("Nov", 304),
    ("Dec", 334),
];

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) enum Sort {
    #[default]
    Name,
    Updated,
    Owner,
}

impl Sort {
    pub const ALL: [Self; 3] = [Self::Name, Self::Updated, Self::Owner];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Updated => "Updated",
            Self::Owner => "Owner",
        }
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Name => IconName::SortAsc,
            Self::Updated => IconName::Clock,
            Self::Owner => IconName::Users,
        }
    }

    fn compare(self, a: &SavedQuery, b: &SavedQuery) -> Ordering {
        let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
        match self {
            Self::Name => by_name(),
            Self::Updated => age_minutes(&a.updated)
                .cmp(&age_minutes(&b.updated))
                .then_with(by_name),
            Self::Owner => owner_rank(&a.owner)
                .cmp(&owner_rank(&b.owner))
                .then_with(by_name),
        }
    }
}

fn owner_rank(owner: &str) -> (bool, String) {
    (owner != "You", owner.to_lowercase())
}

pub(crate) fn age_minutes(updated: &str) -> u32 {
    let text = updated.trim();
    match text {
        "now" | "just now" => return 0,
        "Today" => return 60,
        "Yesterday" => return MINUTES_PER_DAY,
        _ => {}
    }
    if let Some(amount) = text.strip_suffix(" ago") {
        let (digits, unit) = amount.split_at(amount.len().saturating_sub(1));
        let value: u32 = digits.trim().parse().unwrap_or(0);
        return match unit {
            "m" => value,
            "h" => value * 60,
            "d" => value * MINUTES_PER_DAY,
            _ => u32::MAX / 2,
        };
    }
    let mut parts = text.split_whitespace();
    let month = parts
        .next()
        .and_then(|month| MONTHS.iter().find(|(name, _)| *name == month));
    let day = parts.next().and_then(|day| day.parse::<u32>().ok());
    match (month, day) {
        (Some((_, offset)), Some(day)) => {
            TODAY_DAY_OF_YEAR.saturating_sub(offset + day) * MINUTES_PER_DAY
        }
        _ => u32::MAX / 2,
    }
}

pub(crate) fn initials(owner: &str) -> SharedString {
    let letters: String = owner
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    SharedString::from(letters)
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum SectionKey {
    Starred,
    Folder(Arc<str>),
}

pub(crate) struct QueryRow {
    pub query: SavedQuery,
    pub connection_name: SharedString,
    pub driver: Option<DriverKind>,
    pub initials: SharedString,
    pub folders: Rc<[Arc<str>]>,
    pub in_starred: bool,
}

impl QueryRow {
    pub fn name(&self) -> SharedString {
        SharedString::from(&self.query.name)
    }

    pub fn sql(&self) -> SharedString {
        SharedString::from(&self.query.statement)
    }
}

pub(crate) enum Row {
    Section {
        key: SectionKey,
        label: SharedString,
        count: usize,
        collapsed: bool,
    },
    Query(Rc<QueryRow>),
    Empty(SharedString),
}

pub(crate) fn ordered_folders(store: Vec<Arc<str>>, extra: &[Arc<str>]) -> Vec<Arc<str>> {
    let mut folders = store;
    for folder in extra {
        if !folders.contains(folder) {
            folders.push(folder.clone());
        }
    }
    folders.sort_by(|a, b| {
        (&**a == PERSONAL)
            .cmp(&(&**b == PERSONAL))
            .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
    });
    folders
}

fn matches(query: &SavedQuery, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if let Some(tag) = needle.strip_prefix('#') {
        return query
            .tags
            .iter()
            .any(|current| current.to_lowercase() == tag);
    }
    query.name.to_lowercase().contains(needle)
        || query.description.to_lowercase().contains(needle)
        || query
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(needle))
}

pub(crate) struct Built {
    pub rows: Vec<Row>,
    pub matched: usize,
}

pub(crate) fn build(
    queries: &[SavedQuery],
    connections: &[Connection],
    folders: &[Arc<str>],
    needle: &str,
    sort: Sort,
    collapsed: &[SectionKey],
) -> Built {
    let shared_folders: Rc<[Arc<str>]> = folders.into();
    let mut matching: Vec<&SavedQuery> = queries
        .iter()
        .filter(|query| matches(query, needle))
        .collect();
    matching.sort_by(|a, b| sort.compare(a, b));

    let make_row = |query: &SavedQuery, in_starred: bool| {
        let connection = query
            .connection
            .and_then(|id| connections.iter().find(|connection| connection.id == id));
        Row::Query(Rc::new(QueryRow {
            query: query.clone(),
            connection_name: connection.map_or(SharedString::from("Any connection"), |c| {
                SharedString::from(&c.name)
            }),
            driver: connection.map(|c| c.driver),
            initials: initials(&query.owner),
            folders: shared_folders.clone(),
            in_starred,
        }))
    };

    let mut rows = Vec::with_capacity(matching.len() * 2 + folders.len() + 1);
    let starred: Vec<&SavedQuery> = matching
        .iter()
        .copied()
        .filter(|query| query.starred)
        .collect();
    if !starred.is_empty() {
        let is_collapsed = collapsed.contains(&SectionKey::Starred);
        rows.push(Row::Section {
            key: SectionKey::Starred,
            label: SharedString::from("Starred"),
            count: starred.len(),
            collapsed: is_collapsed,
        });
        if !is_collapsed {
            rows.extend(starred.into_iter().map(|query| make_row(query, true)));
        }
    }

    for folder in folders {
        let inside: Vec<&SavedQuery> = matching
            .iter()
            .copied()
            .filter(|query| query.folder == *folder)
            .collect();
        if inside.is_empty() && !needle.is_empty() {
            continue;
        }
        let key = SectionKey::Folder(folder.clone());
        let is_collapsed = collapsed.contains(&key);
        rows.push(Row::Section {
            key,
            label: SharedString::from(folder),
            count: inside.len(),
            collapsed: is_collapsed,
        });
        if is_collapsed {
            continue;
        }
        if inside.is_empty() {
            rows.push(Row::Empty(SharedString::from(
                "Empty folder \u{b7} right-click a query to move it here",
            )));
        }
        rows.extend(inside.into_iter().map(|query| make_row(query, false)));
    }

    Built {
        rows,
        matched: matching.len(),
    }
}
