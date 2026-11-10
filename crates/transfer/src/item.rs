use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use domain::{ConnectionId, DriverKind, Environment, QueryLanguage};
use gpui::{EventEmitter, FocusHandle, Focusable, Task};
use session::{Session, import::ImportTable};
use ui::prelude::*;
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Copy,
    Export,
    Import,
    Load,
}

impl Mode {
    pub const ALL: [Mode; 4] = [Self::Copy, Self::Export, Self::Import, Self::Load];

    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => t("Copy to connection"),
            Self::Export => t("Export to SQL file"),
            Self::Import => t("Import SQL file"),
            Self::Load => t("Import CSV, JSON or Excel"),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum TableStatus {
    Idle,
    Waiting,
    Running { done: usize, total: Option<u64> },
    Done { rows: usize },
    Failed(SharedString),
}

#[derive(Clone, Debug)]
pub(crate) struct TableRow {
    pub schema: String,
    pub name: String,
    pub selected: bool,
    pub status: TableStatus,
}

impl TableRow {
    pub fn label(&self) -> String {
        if self.schema.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.schema, self.name)
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Phase {
    Idle,
    Running(SharedString),
    Done(SharedString),
    Failed(SharedString),
}

pub struct TransferItem {
    pub(crate) mode: Mode,
    pub(crate) source: Option<ConnectionId>,
    pub(crate) target: Option<ConnectionId>,
    pub(crate) tables: Vec<TableRow>,
    pub(crate) preselect: Option<String>,
    pub(crate) target_schema: Entity<TextInput>,
    pub(crate) create_tables: bool,
    pub(crate) empty_first: bool,
    pub(crate) include_schema: bool,
    pub(crate) include_rows: bool,
    pub(crate) continue_on_error: bool,
    pub(crate) import_file: Option<PathBuf>,
    pub(crate) import_progress: Option<(usize, usize, usize)>,
    pub(crate) load_table: Entity<TextInput>,
    pub(crate) load_file: Option<PathBuf>,
    pub(crate) load_data: Option<Arc<ImportTable>>,
    pub(crate) load_reading: bool,
    pub(crate) load_progress: Option<(usize, usize)>,
    pub(crate) phase: Phase,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) task: Option<Task<()>>,
    focus_handle: FocusHandle,
}

impl EventEmitter<ItemEvent> for TransferItem {}

impl Focusable for TransferItem {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TransferItem {
    pub fn new(
        connection: Option<ConnectionId>,
        table: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let target_schema = cx.new(|cx| {
            TextInput::new(cx)
                .mono()
                .compact()
                .placeholder(t("Same as source"))
        });
        let load_table = cx.new(|cx| {
            TextInput::new(cx)
                .mono()
                .compact()
                .placeholder(t("Table name, or schema.table"))
        });
        let mut this = Self {
            mode: Mode::Copy,
            source: connection,
            target: None,
            tables: Vec::new(),
            preselect: table.map(|table| table.to_string()),
            target_schema,
            create_tables: true,
            empty_first: false,
            include_schema: true,
            include_rows: true,
            continue_on_error: false,
            import_file: None,
            import_progress: None,
            load_table,
            load_file: None,
            load_data: None,
            load_reading: false,
            load_progress: None,
            phase: Phase::Idle,
            cancel: Arc::new(AtomicBool::new(false)),
            task: None,
            focus_handle: cx.focus_handle(),
        };
        cx.observe(&Session::global(cx), |this, _, cx| this.sync_tables(cx))
            .detach();
        if let Some(source) = connection {
            this.ensure_catalog(source, cx);
        }
        this.sync_tables(cx);
        this
    }

    pub fn for_import(
        connection: Option<ConnectionId>,
        table: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(None, None, cx);
        this.mode = Mode::Load;
        this.target = connection.filter(|id| {
            Self::sql_connections(cx)
                .iter()
                .any(|(known, _, _)| known == id)
        });
        if let Some(table) = table {
            this.create_tables = false;
            this.load_table
                .update(cx, |input, cx| input.set_text(table.to_string(), cx));
        }
        this
    }

    pub(crate) fn sql_connections(cx: &App) -> Vec<(ConnectionId, SharedString, DriverKind)> {
        Session::global(cx)
            .read(cx)
            .connections()
            .iter()
            .filter(|connection| connection.driver.info().language == QueryLanguage::Sql)
            .map(|connection| {
                (
                    connection.id,
                    SharedString::from(connection.name.to_string()),
                    connection.driver,
                )
            })
            .collect()
    }

    pub(crate) fn connection_label(id: Option<ConnectionId>, cx: &App) -> Option<SharedString> {
        Session::global(cx)
            .read(cx)
            .connection(id?)
            .map(|connection| SharedString::from(connection.name.to_string()))
    }

    pub(crate) fn is_production(id: Option<ConnectionId>, cx: &App) -> bool {
        id.and_then(|id| {
            Session::global(cx)
                .read(cx)
                .connection(id)
                .map(|connection| connection.environment == Environment::Production)
        })
        .unwrap_or(false)
    }

    pub(crate) fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running(_))
    }

    fn sync_tables(&mut self, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        let Some(source) = self.source else {
            if !self.tables.is_empty() {
                self.tables.clear();
                cx.notify();
            }
            return;
        };
        let found = Session::global(cx).read(cx).catalog_tables(source);
        let same = found.len() == self.tables.len()
            && found
                .iter()
                .zip(&self.tables)
                .all(|((schema, name), row)| *schema == row.schema && *name == row.name);
        if same {
            return;
        }
        let previous: Vec<(String, bool)> = self
            .tables
            .iter()
            .map(|row| (row.label(), row.selected))
            .collect();
        let preselect = self.preselect.clone();
        self.tables = found
            .into_iter()
            .map(|(schema, name)| {
                let mut row = TableRow {
                    schema,
                    name,
                    selected: false,
                    status: TableStatus::Idle,
                };
                row.selected = match &preselect {
                    Some(table) => row.name == *table || row.label() == *table,
                    None => previous
                        .iter()
                        .find(|(label, _)| *label == row.label())
                        .is_none_or(|(_, selected)| *selected),
                };
                row
            })
            .collect();
        cx.notify();
    }

    pub(crate) fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        self.mode = mode;
        self.phase = Phase::Idle;
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    pub(crate) fn set_source(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        self.source = Some(id);
        self.preselect = None;
        self.tables.clear();
        self.ensure_catalog(id, cx);
        self.sync_tables(cx);
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    pub(crate) fn set_target(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        self.target = Some(id);
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    pub(crate) fn ensure_catalog(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        let session = Session::global(cx);
        let connected = session
            .read(cx)
            .connection(id)
            .is_some_and(|connection| connection.status == domain::ConnectionStatus::Connected);
        if !connected {
            session
                .update(cx, |session, cx| session.connect(id, None, cx))
                .detach();
        }
    }

    pub(crate) fn toggle_table(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.tables.get_mut(ix) {
            row.selected = !row.selected;
            cx.notify();
        }
    }

    pub(crate) fn select_all(&mut self, selected: bool, cx: &mut Context<Self>) {
        for row in &mut self.tables {
            row.selected = selected;
        }
        cx.notify();
    }

    pub(crate) fn selected_count(&self) -> usize {
        self.tables.iter().filter(|row| row.selected).count()
    }

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.task = None;
        for row in &mut self.tables {
            if matches!(
                row.status,
                TableStatus::Running { .. } | TableStatus::Waiting
            ) {
                row.status = TableStatus::Failed(t("Cancelled").into());
            }
        }
        self.phase = Phase::Failed(t("Cancelled").into());
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    pub(crate) fn fresh_cancel(&mut self) -> Arc<AtomicBool> {
        self.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        cancel
    }
}

impl Item for TransferItem {
    fn tab_content(&self, _cx: &App) -> TabContent {
        TabContent::new(match self.mode {
            Mode::Copy => t("Transfer data"),
            Mode::Export => t("Export SQL"),
            Mode::Import => t("Import SQL"),
            Mode::Load => t("Import data"),
        })
        .icon(IconName::ArrowLeftRight, Color::Accent)
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        self.source.or(self.target)
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        let state = match &self.phase {
            Phase::Idle => None,
            Phase::Running(label) => Some(ItemState::busy(label.clone())),
            Phase::Done(label) => Some(ItemState::new(label.clone()).color(Color::Success)),
            Phase::Failed(label) => Some(ItemState::new(label.clone()).color(Color::Danger)),
        };
        ItemStatus {
            language: Some(SharedString::from(t("Transfer"))),
            state,
            ..ItemStatus::default()
        }
    }
}
