use std::{collections::HashMap, ops::Range};
use ui::t;

use actions::workspace::{OpenSavedQuery, OpenSql, OpenTable};
use domain::{
    Connection, ConnectionId, DriverKind, ObjectKind, SavedQuery, SearchHit, search_catalog,
};
use gpui::{Action, SharedString};
use ui::IconName;

const LIMIT: usize = 600;
const PATH_SEPARATOR: &str = " / ";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Scope {
    Tables,
    Views,
    Columns,
    Functions,
    Saved,
}

impl Scope {
    pub const ALL: [Self; 5] = [
        Self::Tables,
        Self::Views,
        Self::Columns,
        Self::Functions,
        Self::Saved,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tables => t("Tables"),
            Self::Views => t("Views"),
            Self::Columns => t("Columns"),
            Self::Functions => t("Functions"),
            Self::Saved => t("Saved queries"),
        }
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Tables => IconName::Table,
            Self::Views => IconName::Eye,
            Self::Columns => IconName::Columns,
            Self::Functions => IconName::Function,
            Self::Saved => IconName::Bookmark,
        }
    }

    const fn of(kind: ObjectKind) -> Option<Self> {
        match kind {
            ObjectKind::Table | ObjectKind::Collection | ObjectKind::Key => Some(Self::Tables),
            ObjectKind::View | ObjectKind::MaterializedView => Some(Self::Views),
            ObjectKind::Column | ObjectKind::PrimaryKey | ObjectKind::Index => Some(Self::Columns),
            ObjectKind::Function | ObjectKind::Sequence => Some(Self::Functions),
            ObjectKind::Database | ObjectKind::Schema | ObjectKind::Group => None,
        }
    }
}

pub(crate) struct Filters {
    pub query: String,
    pub scopes: Vec<Scope>,
    pub connection: Option<ConnectionId>,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            query: String::new(),
            scopes: Scope::ALL.to_vec(),
            connection: None,
        }
    }
}

impl Filters {
    pub fn has(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
    }

    pub fn is_default(&self) -> bool {
        self.connection.is_none() && self.scopes.len() == Scope::ALL.len()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum GroupKey {
    Connection(ConnectionId),
    Saved,
}

#[derive(Clone)]
pub(crate) struct SavedHit {
    pub id: u32,
    pub name: SharedString,
    pub folder: SharedString,
    pub statement: SharedString,
}

#[derive(Clone)]
pub(crate) enum Row {
    Group {
        key: GroupKey,
        label: SharedString,
        driver: Option<DriverKind>,
        count: usize,
        collapsed: bool,
    },
    Hit {
        hit: SearchHit,
        driver: DriverKind,
        matched: Option<Range<usize>>,
    },
    Saved {
        hit: SavedHit,
        matched: Option<Range<usize>>,
    },
}

pub(crate) struct Results {
    pub rows: Vec<Row>,
    pub total: usize,
    pub groups: usize,
}

pub(crate) fn match_range(text: &str, needle: &str) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return None;
    }
    let start = lower.find(needle)?;
    let end = start + needle.len();
    (text.is_char_boundary(start) && text.is_char_boundary(end)).then_some(start..end)
}

pub(crate) fn short_path(path: &str) -> &str {
    path.split_once(PATH_SEPARATOR)
        .map_or(path, |(_, rest)| rest)
}

pub(crate) fn parent_name(path: &str) -> &str {
    path.rsplit(PATH_SEPARATOR).next().unwrap_or(path)
}

pub(crate) fn table_target(hit: &SearchHit) -> Option<(SharedString, ObjectKind)> {
    match hit.kind {
        kind if kind.is_queryable() => Some((SharedString::from(&hit.name), kind)),
        ObjectKind::Column | ObjectKind::PrimaryKey | ObjectKind::Index => Some((
            SharedString::from(parent_name(&hit.path).to_string()),
            ObjectKind::Table,
        )),
        _ => None,
    }
}

pub(crate) fn open_action(hit: &SearchHit, driver: DriverKind) -> Option<Box<dyn Action>> {
    match table_target(hit) {
        Some((name, kind)) => Some(
            OpenTable {
                connection: hit.connection,
                name,
                kind,
            }
            .boxed_clone(),
        ),
        None => definition_sql(driver, hit.kind, &hit.name).map(|sql| {
            OpenSql {
                connection: Some(hit.connection),
                title: SharedString::from(format!("{}.sql", hit.name)),
                sql: SharedString::from(sql),
            }
            .boxed_clone()
        }),
    }
}

fn definition_sql(driver: DriverKind, kind: ObjectKind, name: &str) -> Option<String> {
    use session::{sql_text::quote_ident, string_literal};
    let object = if kind == ObjectKind::Sequence {
        "SEQUENCE"
    } else {
        "FUNCTION"
    };
    let literal = string_literal(driver, name);
    let quoted = quote_ident(driver, name);
    Some(match driver {
        DriverKind::Postgres if kind == ObjectKind::Sequence => {
            format!("SELECT * FROM pg_sequences WHERE sequencename = {literal};")
        }
        DriverKind::Postgres => format!(
            "SELECT pg_get_functiondef({}::regproc);",
            string_literal(driver, &quoted)
        ),
        DriverKind::CockroachDb | DriverKind::MySql | DriverKind::MariaDb => {
            format!("SHOW CREATE {object} {quoted};")
        }
        DriverKind::SqlServer if kind == ObjectKind::Sequence => {
            format!("SELECT * FROM sys.sequences WHERE name = {literal};")
        }
        DriverKind::SqlServer => format!("EXEC sp_helptext {literal};"),
        DriverKind::Oracle => {
            format!("SELECT DBMS_METADATA.GET_DDL('{object}', {literal}) FROM dual;")
        }
        _ => return None,
    })
}

pub(crate) fn open_saved(hit: &SavedHit) -> Box<dyn Action> {
    OpenSavedQuery { id: hit.id }.boxed_clone()
}

pub(crate) fn build(
    connections: &[Connection],
    saved: &[SavedQuery],
    filters: &Filters,
    collapsed: &[GroupKey],
) -> Results {
    let mut results = Results {
        rows: Vec::new(),
        total: 0,
        groups: 0,
    };
    let needle = filters.query.as_str();
    if needle.is_empty() {
        return results;
    }

    let pool = match filters.connection {
        Some(id) => connections
            .iter()
            .position(|connection| connection.id == id)
            .map_or(&connections[..0], |ix| &connections[ix..=ix]),
        None => connections,
    };

    let mut buckets: HashMap<ConnectionId, Vec<SearchHit>> = HashMap::new();
    for hit in search_catalog(pool, needle, LIMIT) {
        if Scope::of(hit.kind).is_some_and(|scope| filters.has(scope)) {
            buckets.entry(hit.connection).or_default().push(hit);
        }
    }

    for connection in pool {
        let Some(hits) = buckets.remove(&connection.id) else {
            continue;
        };
        let key = GroupKey::Connection(connection.id);
        let is_collapsed = collapsed.contains(&key);
        results.total += hits.len();
        results.groups += 1;
        results.rows.push(Row::Group {
            key,
            label: SharedString::from(&connection.name),
            driver: Some(connection.driver),
            count: hits.len(),
            collapsed: is_collapsed,
        });
        if !is_collapsed {
            let driver = connection.driver;
            results.rows.extend(hits.into_iter().map(|hit| {
                let matched = match_range(&hit.name, needle);
                Row::Hit {
                    hit,
                    driver,
                    matched,
                }
            }));
        }
    }

    if filters.has(Scope::Saved) {
        let hits: Vec<Row> = saved
            .iter()
            .filter(|query| {
                filters
                    .connection
                    .is_none_or(|id| query.connection == Some(id))
            })
            .filter(|query| {
                query.name.to_lowercase().contains(needle)
                    || query.statement.to_lowercase().contains(needle)
            })
            .map(|query| Row::Saved {
                matched: match_range(&query.name, needle),
                hit: saved_hit(query),
            })
            .collect();
        if !hits.is_empty() {
            let is_collapsed = collapsed.contains(&GroupKey::Saved);
            results.total += hits.len();
            results.groups += 1;
            results.rows.push(Row::Group {
                key: GroupKey::Saved,
                label: SharedString::from(t("Saved queries")),
                driver: None,
                count: hits.len(),
                collapsed: is_collapsed,
            });
            if !is_collapsed {
                results.rows.extend(hits);
            }
        }
    }
    results
}

fn saved_hit(query: &SavedQuery) -> SavedHit {
    SavedHit {
        id: query.id,
        name: SharedString::from(&query.name),
        folder: SharedString::from(&query.folder),
        statement: SharedString::from(&query.statement),
    }
}
