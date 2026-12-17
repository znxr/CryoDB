use std::rc::Rc;
use ui::{t, tf};

use domain::{Connection, ConnectionId, DriverKind, ExecutionStatus, HistoryDay, HistoryEntry};
use gpui::SharedString;
use syntax::HighlightedLine;

const PREVIEW_CHARS: usize = 160;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) enum StatusFilter {
    #[default]
    All,
    Success,
    Failed,
}

impl StatusFilter {
    pub const ALL: [Self; 3] = [Self::All, Self::Success, Self::Failed];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => t("All"),
            Self::Success => t("Success"),
            Self::Failed => t("Failed"),
        }
    }

    fn accepts(self, status: ExecutionStatus) -> bool {
        match self {
            Self::All => true,
            Self::Success => status == ExecutionStatus::Success,
            Self::Failed => status != ExecutionStatus::Success,
        }
    }
}

#[derive(Default)]
pub(crate) struct Filters {
    pub query: String,
    pub status: StatusFilter,
    pub connection: Option<ConnectionId>,
}

impl Filters {
    pub fn is_active(&self) -> bool {
        !self.query.is_empty() || self.status != StatusFilter::All || self.connection.is_some()
    }
}

pub(crate) struct EntryRow {
    pub entry: HistoryEntry,
    pub preview: HighlightedLine,
    pub connection_name: SharedString,
    pub driver: Option<DriverKind>,
    pub error: Option<SharedString>,
}

impl EntryRow {
    pub fn title(&self) -> SharedString {
        SharedString::from(ui::tf("History · {}", &[&self.entry.time]))
    }

    pub fn sql(&self) -> SharedString {
        SharedString::from(&self.entry.statement)
    }
}

#[derive(Clone)]
pub(crate) enum Row {
    Header {
        day: HistoryDay,
        count: usize,
        collapsed: bool,
    },
    Entry(Rc<EntryRow>),
}

pub(crate) fn preview_text(statement: &str) -> String {
    let mut text = String::with_capacity(PREVIEW_CHARS);
    let words = statement
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("--"))
        .flat_map(str::split_whitespace);
    for word in words {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(word);
        if text.chars().count() > PREVIEW_CHARS {
            let cut: String = text.chars().take(PREVIEW_CHARS).collect();
            return format!("{cut}\u{2026}");
        }
    }
    text
}

pub(crate) fn duration_text(ms: u32) -> String {
    match ms {
        0..1_000 => format!("{ms} ms"),
        1_000..60_000 => format!("{:.1} s", f64::from(ms) / 1_000.),
        _ => format!("{}m {}s", ms / 60_000, ms % 60_000 / 1_000),
    }
}

pub(crate) fn rows_text(rows: Option<u64>) -> String {
    match rows {
        None => "\u{2014}".into(),
        Some(1) => t("1 row").into(),
        Some(rows) => {
            let digits = rows.to_string();
            let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
            for (ix, ch) in digits.chars().enumerate() {
                if ix > 0 && (digits.len() - ix) % 3 == 0 {
                    grouped.push(',');
                }
                grouped.push(ch);
            }
            tf("{} rows", &[&grouped])
        }
    }
}

fn matches(entry: &HistoryEntry, name: &str, needle: &str) -> bool {
    needle.is_empty()
        || entry.statement.to_lowercase().contains(needle)
        || name.to_lowercase().contains(needle)
        || entry
            .error
            .as_ref()
            .is_some_and(|error| error.to_lowercase().contains(needle))
}

pub(crate) fn build(
    entries: &[HistoryEntry],
    connections: &[Connection],
    filters: &Filters,
    collapsed: &[HistoryDay],
) -> (Vec<Row>, usize) {
    let mut rows = Vec::with_capacity(entries.len() + HistoryDay::ALL.len());
    let mut total = 0;
    for day in HistoryDay::ALL {
        let is_collapsed = collapsed.contains(&day);
        let header = rows.len();
        let mut count = 0;
        for entry in entries.iter().filter(|entry| entry.day == day) {
            let connection = connections.iter().find(|c| c.id == entry.connection);
            let name = connection.map_or(t("Unknown connection"), |c| &*c.name);
            if !filters.status.accepts(entry.status)
                || filters.connection.is_some_and(|id| id != entry.connection)
                || !matches(entry, name, &filters.query)
            {
                continue;
            }
            count += 1;
            if is_collapsed {
                continue;
            }
            rows.push(Row::Entry(Rc::new(EntryRow {
                preview: syntax::highlight_line(&preview_text(&entry.statement)),
                connection_name: SharedString::from(name.to_string()),
                driver: connection.map(|c| c.driver),
                error: entry.error.as_ref().map(|error| {
                    SharedString::from(error.lines().next().unwrap_or_default().to_string())
                }),
                entry: entry.clone(),
            })));
        }
        if count > 0 {
            total += count;
            rows.insert(
                header,
                Row::Header {
                    day,
                    count,
                    collapsed: is_collapsed,
                },
            );
        }
    }
    (rows, total)
}
