use std::{
    collections::HashSet,
    sync::{Arc, mpsc},
    time::Instant,
};

use db::{CancelToken, Client, QueryResult, StatementOutcome};
use domain::{ObjectKind, SchemaObject, TableStructure};
use ratatui::widgets::{ListState, TableState};
use storage::{Storage, StoredConnection};
use tui_textarea::TextArea;

use crate::target::Target;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Connections,
    Workspace,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pane {
    Explorer,
    Editor,
    Results,
}

impl Pane {
    pub const fn next(self) -> Self {
        match self {
            Self::Explorer => Self::Editor,
            Self::Editor => Self::Results,
            Self::Results => Self::Explorer,
        }
    }

    pub const fn previous(self) -> Self {
        match self {
            Self::Explorer => Self::Results,
            Self::Editor => Self::Explorer,
            Self::Results => Self::Editor,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal,
    Insert,
    Command,
    Filter,
    Ask,
    Picker,
    Form,
    Help,
    Cell,
}

impl Mode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Command => "COMMAND",
            Self::Filter => "FILTER",
            Self::Ask => "ASK AI",
            Self::Picker => "PICK",
            Self::Form => "NEW CONNECTION",
            Self::Help => "HELP",
            Self::Cell => "VALUE",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickerKind {
    Database,
    Connection,
    History,
}

pub struct Session {
    pub client: Client,
    pub target: Target,
    pub objects: Vec<SchemaObject>,
}

pub enum Event {
    Connected(Box<Result<Session, String>>),
    Catalog(Result<Vec<SchemaObject>, String>),
    Executed {
        result: Result<Vec<StatementOutcome>, String>,
        elapsed: std::time::Duration,
        title: String,
    },
    Described(Box<Result<TableStructure, String>>),
    Databases(Result<Vec<String>, String>),
    Generated(Result<String, String>),
}

pub struct TreeRow {
    pub depth: usize,
    pub key: String,
    pub label: String,
    pub detail: Option<String>,
    pub kind: ObjectKind,
    pub schema: Option<String>,
    pub expandable: bool,
}

pub enum Output {
    Rows(Arc<QueryResult>),
    Message(String),
    Error(String),
}

pub struct ResultTab {
    pub title: String,
    pub output: Output,
    pub elapsed_ms: u128,
}

pub struct Running {
    pub cancel: CancelToken,
    pub started: Instant,
    pub label: String,
}

pub struct Form {
    pub driver: usize,
    pub field: usize,
    pub inputs: Vec<TextArea<'static>>,
}

pub const FORM_FIELDS: [&str; 7] = [
    "Name", "Host", "Port", "User", "Password", "Database", "File",
];
pub const FORM_DRIVERS: [&str; 9] = [
    "postgres",
    "mysql",
    "mariadb",
    "sqlite",
    "duckdb",
    "sqlserver",
    "cockroachdb",
    "mongodb",
    "redis",
];

pub struct App {
    pub storage: Storage,
    pub screen: Screen,
    pub mode: Mode,
    pub pane: Pane,
    pub quit: bool,
    pub status: String,
    pub tx: mpsc::Sender<Event>,
    pub rx: mpsc::Receiver<Event>,
    pub connections: Vec<StoredConnection>,
    pub connection_state: ListState,
    pub connection_filter: String,
    pub target: Option<Target>,
    pub client: Option<Client>,
    pub objects: Vec<SchemaObject>,
    pub expanded: HashSet<String>,
    pub tree: Vec<TreeRow>,
    pub tree_state: ListState,
    pub tree_filter: String,
    pub editor: TextArea<'static>,
    pub prompt: TextArea<'static>,
    pub results: Vec<ResultTab>,
    pub result_ix: usize,
    pub grid: TableState,
    pub column: usize,
    pub column_offset: usize,
    pub running: Option<Running>,
    pub picker_kind: PickerKind,
    pub picker: Vec<String>,
    pub picker_state: ListState,
    pub history: Vec<String>,
    pub max_rows: Option<usize>,
    pub form: Form,
    pub cell_text: String,
    pub cell_scroll: u16,
    pub pending_window: bool,
    pub tick: u64,
}
