use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

use domain::{
    Column, ConnectionId, DriverKind, Environment, NotificationLevel, ResultSet, TableKind,
    TableStructure, Value,
};
use gpui::{Focusable, Subscription};
use session::{
    AppliedEdits, CellInput, Session, SessionError, SessionEvent, SourceTable, delete_statement,
    edit_source, input_literal, insert_statement, sql_text::relation_container,
    supports_default_values, supports_editing, update_statement,
};
use ui::{TextInput, TextInputEvent, prelude::*};

use crate::{
    ResultMessage, ResultsView,
    format::{self, thousands},
    results_view::MessageLevel,
    selection::{CellPos, Selection},
};

const WIDE_TEXT: usize = 60;

pub enum ResultsEvent {
    ApplyChanges {
        connection: ConnectionId,
        statements: Vec<String>,
    },
    Reload {
        connection: ConnectionId,
        statement: String,
        row_limit: Option<usize>,
    },
}

pub(crate) struct EditSource {
    pub connection: ConnectionId,
    pub driver: DriverKind,
    pub table: SourceTable,
    pub label: SharedString,
    pub key: Vec<usize>,
    pub editable: Vec<bool>,
    pub nullable: Vec<bool>,
    pub vectors: Vec<bool>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ForeignTarget {
    pub schema: String,
    pub table: Arc<str>,
    pub columns: Vec<(usize, Arc<str>)>,
}

impl ForeignTarget {
    pub fn label(&self) -> String {
        let columns: Vec<&str> = self.columns.iter().map(|(_, name)| name.as_ref()).collect();
        format!("{}.{}", self.table, columns.join(", "))
    }
}

#[derive(Clone, Default)]
pub(crate) struct References {
    pub connection: Option<ConnectionId>,
    pub targets: Vec<Option<ForeignTarget>>,
}

fn foreign_targets(
    table: &SourceTable,
    result: &dyn ResultSet,
    structure: &TableStructure,
) -> Vec<Option<ForeignTarget>> {
    let columns = result.columns();
    let targets: Vec<ForeignTarget> = structure
        .foreign_keys
        .iter()
        .filter(|fk| fk.columns.len() == fk.references_columns.len() && !fk.columns.is_empty())
        .filter_map(|fk| {
            let mapped: Option<Vec<(usize, Arc<str>)>> = fk
                .columns
                .iter()
                .zip(fk.references_columns.iter())
                .map(|(column, referenced)| {
                    find_column(columns, column).map(|index| (index, referenced.clone()))
                })
                .collect();
            let (schema, name) = match fk.references_table.split_once('.') {
                Some((schema, name)) => (schema.to_string(), Arc::from(name)),
                None => (
                    table.schema.clone().unwrap_or_default(),
                    fk.references_table.clone(),
                ),
            };
            mapped.map(|columns| ForeignTarget {
                schema,
                table: name,
                columns,
            })
        })
        .collect();
    (0..columns.len())
        .map(|index| {
            targets
                .iter()
                .find(|target| target.columns.iter().any(|(column, _)| *column == index))
                .cloned()
        })
        .collect()
}

impl EditSource {
    pub fn can_edit(&self, column: usize) -> bool {
        self.editable.get(column).copied().unwrap_or(false)
    }

    pub fn can_null(&self, column: usize) -> bool {
        self.nullable.get(column).copied().unwrap_or(false)
    }

    pub fn can_default(&self) -> bool {
        supports_default_values(self.driver)
    }
}

pub(crate) enum Editing {
    Off,
    Checking,
    Ready(Arc<EditSource>),
    ReadOnly(SharedString),
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Changes {
    pub cells: BTreeMap<(usize, usize), CellInput>,
    pub deleted: BTreeSet<usize>,
    pub base_rows: usize,
    pub added: usize,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.deleted.is_empty() && self.added == 0
    }

    pub fn is_new(&self, row: usize) -> bool {
        self.added > 0 && row >= self.base_rows
    }

    pub fn count(&self) -> usize {
        let edited = self
            .cells
            .keys()
            .filter(|(row, _)| !self.deleted.contains(row) && !self.is_new(*row))
            .count();
        edited + self.deleted.len() + self.added
    }

    pub fn row_edited(&self, row: usize) -> bool {
        self.cells.range((row, 0)..(row + 1, 0)).next().is_some()
    }

    fn has_computed(&self) -> bool {
        self.cells
            .iter()
            .any(|((row, _), input)| input.is_computed() && !self.deleted.contains(row))
    }
}

pub(crate) struct CellEditor {
    pub row: usize,
    pub col: usize,
    pub data_row: usize,
    pub data_col: usize,
    pub input: Entity<TextInput>,
    pub wide: bool,
    _subscriptions: Vec<Subscription>,
}

type StructureKey = (ConnectionId, String, String);

#[derive(Default)]
pub(crate) struct EditState {
    pub connection: Option<ConnectionId>,
    pub structures: HashMap<StructureKey, Result<Arc<TableStructure>, SharedString>>,
    pub generation: u64,
    pub task: Option<gpui::Task<()>>,
    pub applying: bool,
    pub armed: Option<String>,
    pub base: Option<Arc<dyn ResultSet>>,
    pub references: References,
    pub undo: Vec<Changes>,
    pub redo: Vec<Changes>,
    pub _catalog: Option<Subscription>,
}

const HISTORY_LIMIT: usize = 200;

impl EditState {
    pub fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

struct NewRows {
    base: Arc<dyn ResultSet>,
    extra: usize,
}

impl ResultSet for NewRows {
    fn columns(&self) -> &[Column] {
        self.base.columns()
    }

    fn row_count(&self) -> usize {
        self.base.row_count() + self.extra
    }

    fn value(&self, row: usize, column: usize) -> Value {
        if row < self.base.row_count() {
            self.base.value(row, column)
        } else {
            Value::Null
        }
    }

    fn elapsed(&self) -> Duration {
        self.base.elapsed()
    }

    fn statement(&self) -> &str {
        self.base.statement()
    }

    fn is_truncated(&self) -> bool {
        self.base.is_truncated()
    }
}

struct PatchedRows {
    base: Arc<dyn ResultSet>,
    rows: Vec<usize>,
    values: HashMap<(usize, usize), Value>,
}

impl ResultSet for PatchedRows {
    fn columns(&self) -> &[Column] {
        self.base.columns()
    }

    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn value(&self, row: usize, column: usize) -> Value {
        let Some(base) = self.rows.get(row).copied() else {
            return Value::Null;
        };
        match self.values.get(&(base, column)) {
            Some(value) => value.clone(),
            None => self.base.value(base, column),
        }
    }

    fn elapsed(&self) -> Duration {
        self.base.elapsed()
    }

    fn statement(&self) -> &str {
        self.base.statement()
    }

    fn is_truncated(&self) -> bool {
        self.base.is_truncated()
    }
}

fn raw_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Int(int) => Some(int.to_string()),
        Value::Float(float) => Some(float.to_string()),
        Value::Text(text) => Some(text.to_string()),
    }
}

pub(crate) fn editor_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(int) => int.to_string(),
        Value::Float(float) => float.to_string(),
        Value::Text(text) if text.starts_with('=') => format!("={text}"),
        Value::Text(text) => text.to_string(),
    }
}

fn looks_structured(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with('{') || text.starts_with('[')
}

fn find_column(columns: &[Column], name: &str) -> Option<usize> {
    columns
        .iter()
        .position(|column| *column.name == *name)
        .or_else(|| {
            columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(name))
        })
}

fn key_source(
    connection: ConnectionId,
    table: SourceTable,
    shape: session::db::KeyShape,
    result: &dyn ResultSet,
) -> Editing {
    use session::db::KeyShape;
    let columns = result.columns();
    let (names, key, locked): (&[&str], &[&str], &[&str]) = match shape {
        KeyShape::Text => (&["value"], &[], &[]),
        KeyShape::Hash => (&["field", "value"], &["field", "value"], &[]),
        KeyShape::List => (&["#", "value"], &["#"], &["#"]),
        KeyShape::Set => (&["#", "member"], &["member"], &["#"]),
        KeyShape::SortedSet => (&["member", "score"], &["member", "score"], &[]),
    };
    let matches = columns.len() == names.len()
        && columns
            .iter()
            .zip(names)
            .all(|(column, name)| *column.name == **name);
    if !matches {
        return Editing::ReadOnly(SharedString::from(t(
            "This result does not have the columns of the key, so it cannot be edited.",
        )));
    }
    let position = |name: &&str| columns.iter().position(|column| *column.name == **name);
    Editing::Ready(Arc::new(EditSource {
        connection,
        driver: DriverKind::Redis,
        label: SharedString::from(table.table.clone()),
        table,
        key: key.iter().filter_map(position).collect(),
        editable: columns
            .iter()
            .map(|column| !locked.contains(&&*column.name))
            .collect(),
        nullable: vec![false; columns.len()],
        vectors: vec![false; columns.len()],
    }))
}

fn build_source(
    connection: ConnectionId,
    driver: DriverKind,
    table: SourceTable,
    result: &dyn ResultSet,
    structure: &TableStructure,
) -> Editing {
    if structure.kind != TableKind::Table {
        return Editing::ReadOnly(SharedString::from(ui::tf(
            "{} is a {}. Edit the rows of its base table instead.",
            &[&structure.name, &t(structure.kind.label()).to_lowercase()],
        )));
    }
    let columns = result.columns();
    let keys: Vec<_> = structure
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .collect();
    if keys.is_empty() {
        return Editing::ReadOnly(SharedString::from(ui::tf(
            "{} has no primary key, so edited rows cannot be matched safely.",
            &[&structure.name],
        )));
    }
    let mut key = Vec::with_capacity(keys.len());
    for column in keys {
        match find_column(columns, &column.name) {
            Some(index) => key.push(index),
            None => {
                return Editing::ReadOnly(SharedString::from(ui::tf(
                    "Include the primary key column {} in the SELECT to edit rows.",
                    &[&column.name],
                )));
            }
        }
    }
    let definition = |name: &str| {
        structure
            .columns
            .iter()
            .find(|column| *column.name == *name)
            .or_else(|| {
                structure
                    .columns
                    .iter()
                    .find(|column| column.name.eq_ignore_ascii_case(name))
            })
    };
    let editable = columns
        .iter()
        .map(|column| definition(&column.name).is_some())
        .collect();
    let nullable = columns
        .iter()
        .map(|column| definition(&column.name).is_some_and(|definition| definition.nullable))
        .collect();
    let vectors = columns
        .iter()
        .map(|column| {
            definition(&column.name).is_some_and(|definition| {
                definition
                    .data_type
                    .to_ascii_lowercase()
                    .starts_with("vector")
            })
        })
        .collect();
    Editing::Ready(Arc::new(EditSource {
        connection,
        driver,
        label: SharedString::from(structure.name.to_string()),
        table,
        key,
        editable,
        nullable,
        vectors,
    }))
}

enum Resolved {
    Done(Editing),
    Known(Editing, References),
    Fetch {
        connection: ConnectionId,
        driver: DriverKind,
        table: SourceTable,
        key: StructureKey,
        read_only: bool,
    },
}

impl ResultsView {
    pub fn set_connection(&mut self, connection: Option<ConnectionId>, cx: &mut Context<Self>) {
        if self.edit.connection != connection {
            self.edit.connection = connection;
            self.discard_changes(cx);
            self.edit.clear_history();
            self.detect_editing(cx);
        }
    }

    pub fn has_pending_changes(&self) -> bool {
        !self.changes.is_empty()
    }

    pub fn pending_change_count(&self) -> usize {
        self.changes.count()
    }

    pub(crate) fn ready_source(&self) -> Option<Arc<EditSource>> {
        match &self.editing {
            Editing::Ready(source) => Some(source.clone()),
            _ => None,
        }
    }

    pub(crate) fn read_only_reason(&self) -> Option<SharedString> {
        match &self.editing {
            Editing::ReadOnly(reason) => Some(reason.clone()),
            _ => None,
        }
    }

    pub(crate) fn watch_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(session) = Session::try_global(cx) else {
            return;
        };
        self.edit._catalog = Some(cx.subscribe(&session, |this, _, event, cx| {
            if let SessionEvent::CatalogLoaded(id) = event {
                this.edit
                    .structures
                    .retain(|(connection, _, _), _| connection != id);
                if this.edit.connection == Some(*id)
                    && this.changes.is_empty()
                    && this.editor.is_none()
                {
                    this.detect_editing(cx);
                }
            }
        }));
    }

    fn resolve_editing(&self, cx: &App) -> Resolved {
        let Some(result) = self.result.as_ref() else {
            return Resolved::Done(Editing::Off);
        };
        let Some(id) = self.edit.connection else {
            return Resolved::Done(Editing::Off);
        };
        let session = Session::global(cx).read(cx);
        let Some(connection) = session.connection(id) else {
            return Resolved::Done(Editing::Off);
        };
        let driver = connection.driver;
        if !supports_editing(driver) {
            return Resolved::Done(Editing::ReadOnly(SharedString::from(ui::tf(
                "{} results are read-only.",
                &[&driver.name()],
            ))));
        }
        let read_only = connection.read_only;
        let statement = self
            .edit_statement()
            .unwrap_or_else(|| result.statement().to_string());
        let mut table = match edit_source(driver, &statement) {
            Ok(table) => table,
            Err(reason) => {
                return Resolved::Done(Editing::ReadOnly(SharedString::from(reason.message())));
            }
        };
        if let Some(shape) = table.shape {
            return Resolved::Done(if read_only {
                Editing::ReadOnly(SharedString::from(t("This connection is read-only.")))
            } else {
                key_source(id, table, shape, result.as_ref())
            });
        }
        let schema = table
            .schema
            .clone()
            .or_else(|| {
                relation_container(
                    &connection.objects,
                    &table.table,
                    connection.database.as_deref(),
                )
                .map(|container| container.to_string())
            })
            .or_else(|| {
                matches!(driver, DriverKind::MySql | DriverKind::MariaDb)
                    .then(|| connection.database.as_deref().map(str::to_string))
                    .flatten()
            })
            .unwrap_or_default();
        if !schema.is_empty() {
            table.schema = Some(schema.clone());
        }
        let key = (id, schema, table.table.clone());
        match self.edit.structures.get(&key) {
            Some(Ok(structure)) => {
                let references = References {
                    connection: Some(id),
                    targets: foreign_targets(&table, result.as_ref(), structure),
                };
                let editing = if read_only {
                    Editing::ReadOnly(SharedString::from(t("This connection is read-only.")))
                } else {
                    build_source(id, driver, table, result.as_ref(), structure)
                };
                Resolved::Known(editing, references)
            }
            Some(Err(reason)) => Resolved::Done(Editing::ReadOnly(reason.clone())),
            None => Resolved::Fetch {
                connection: id,
                driver,
                table,
                key,
                read_only,
            },
        }
    }

    pub(crate) fn detect_editing(&mut self, cx: &mut Context<Self>) {
        self.edit.generation += 1;
        self.edit.task = None;
        self.edit.references = References::default();
        self.editing = match self.resolve_editing(cx) {
            Resolved::Done(editing) => editing,
            Resolved::Known(editing, references) => {
                self.edit.references = references;
                editing
            }
            Resolved::Fetch {
                connection,
                driver,
                table,
                key,
                read_only,
            } => {
                let generation = self.edit.generation;
                let (schema, name) = (key.1.clone(), key.2.clone());
                let fetch = Session::global(cx).update(cx, |session, cx| {
                    session.structure(connection, schema, name, cx)
                });
                self.edit.task = Some(cx.spawn(async move |this, cx| {
                    let fetched = fetch.await;
                    this.update(cx, |this, cx| {
                        let stored = fetched.map(Arc::new).map_err(|error| {
                            SharedString::from(ui::tf(
                                "Could not read the structure of {}: {}",
                                &[&table.table, &error],
                            ))
                        });
                        let mut references = References::default();
                        let editing = match (&stored, this.result.as_ref()) {
                            (Ok(structure), Some(result)) => {
                                references = References {
                                    connection: Some(connection),
                                    targets: foreign_targets(&table, result.as_ref(), structure),
                                };
                                if read_only {
                                    Editing::ReadOnly(SharedString::from(t(
                                        "This connection is read-only.",
                                    )))
                                } else {
                                    build_source(
                                        connection,
                                        driver,
                                        table,
                                        result.as_ref(),
                                        structure,
                                    )
                                }
                            }
                            (Err(reason), _) => Editing::ReadOnly(reason.clone()),
                            (_, None) => Editing::Off,
                        };
                        if stored.is_ok() {
                            this.edit.structures.insert(key, stored);
                        }
                        if this.edit.generation == generation {
                            this.editing = editing;
                            this.edit.references = references;
                            this.edit.task = None;
                            cx.notify();
                        }
                    })
                    .ok();
                }));
                Editing::Checking
            }
        };
        cx.notify();
    }

    pub(crate) fn explain_read_only(&self, cx: &mut Context<Self>) {
        let reason = match &self.editing {
            Editing::ReadOnly(reason) => reason.clone(),
            Editing::Checking => {
                SharedString::from(t("Cryo is still reading the table structure."))
            }
            Editing::Off | Editing::Ready(_) => return,
        };
        session::notify(
            cx,
            NotificationLevel::Info,
            t("These results are read-only"),
            reason,
        );
    }

    pub(crate) fn cell_input(&self, data_row: usize, data_col: usize) -> Option<&CellInput> {
        self.changes.cells.get(&(data_row, data_col))
    }

    pub(crate) fn start_edit(
        &mut self,
        row: usize,
        col: usize,
        initial: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_edit(cx);
        let Some(source) = self.ready_source() else {
            self.explain_read_only(cx);
            return;
        };
        let (Some(result), Some(layout)) = (self.result.clone(), self.layout.as_ref()) else {
            return;
        };
        let Some(data_col) = layout.data_column(col) else {
            return;
        };
        let Some(column) = result.columns().get(data_col) else {
            return;
        };
        if row >= self.page_range().len() {
            return;
        }
        if !source.can_edit(data_col) {
            session::notify(
                cx,
                NotificationLevel::Info,
                ui::tf("{} cannot be edited", &[&column.name]),
                ui::tf("It is not a column of {}.", &[&source.label]),
            );
            return;
        }
        let data_row = self.data_row(row);
        if self.changes.deleted.contains(&data_row) {
            return;
        }
        let text = initial.unwrap_or_else(|| match self.cell_input(data_row, data_col) {
            Some(input) => input.editor_text(),
            None => editor_text(&result.value(data_row, data_col)),
        });
        let wide =
            text.contains('\n') || text.chars().count() > WIDE_TEXT || looks_structured(&text);
        let placeholder = if source.can_null(data_col) {
            "NULL"
        } else {
            ""
        };
        let input = cx.new(|cx| {
            let input = TextInput::new(cx)
                .compact()
                .borderless()
                .mono()
                .placeholder(placeholder)
                .with_text(text);
            if wide { input.multiline(8) } else { input }
        });
        let submitted = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &TextInputEvent, window, cx| {
                if *event == TextInputEvent::Submitted {
                    this.commit_edit(cx);
                    window.focus(&this.focus_handle);
                }
            },
        );
        let focus = input.read(cx).focus_handle(cx);
        let blurred = cx.on_blur(&focus, window, |this, window, cx| {
            if window.is_window_active() {
                this.commit_edit(cx);
            }
        });
        input.read(cx).focus(window);
        self.editor = Some(CellEditor {
            row,
            col,
            data_row,
            data_col,
            input,
            wide,
            _subscriptions: vec![submitted, blurred],
        });
        self.set_selection(Some(Selection::cell(CellPos::new(row, col))), cx);
    }

    pub(crate) fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.take() else {
            return;
        };
        let text = editor.input.read(cx).text().to_string();
        let before = self.changes.clone();
        self.set_cell(editor.data_row, editor.data_col, CellInput::parse(&text));
        self.record(before);
        cx.notify();
    }

    fn record(&mut self, before: Changes) {
        if before == self.changes {
            return;
        }
        self.edit.undo.push(before);
        if self.edit.undo.len() > HISTORY_LIMIT {
            self.edit.undo.remove(0);
        }
        self.edit.redo.clear();
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.edit.undo.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.edit.redo.is_empty()
    }

    pub(crate) fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            self.cancel_edit(window, cx);
            return;
        }
        if let Some(snapshot) = self.edit.undo.pop() {
            let current = std::mem::take(&mut self.changes);
            self.edit.redo.push(current);
            self.restore_changes(snapshot, cx);
        }
    }

    pub(crate) fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            self.commit_edit(cx);
            window.focus(&self.focus_handle);
        }
        if let Some(snapshot) = self.edit.redo.pop() {
            let current = std::mem::take(&mut self.changes);
            self.edit.undo.push(current);
            self.restore_changes(snapshot, cx);
        }
    }

    fn restore_changes(&mut self, snapshot: Changes, cx: &mut Context<Self>) {
        self.editor = None;
        let added = snapshot.added;
        self.changes = snapshot;
        self.set_added(added);
        let first = self.changes.base_rows;
        if let Some(order) = self.order.as_ref() {
            let mut rows: Vec<u32> = order
                .iter()
                .copied()
                .filter(|row| (*row as usize) < first)
                .collect();
            rows.extend((first..first + added).map(|row| row as u32));
            self.order = Some(rows.into());
        }
        self.page = self.page.min(self.page_count() - 1);
        let visible = self.page_range().len();
        if self
            .selection
            .as_ref()
            .is_some_and(|selection| *selection.rows().end() >= visible)
        {
            self.selection = None;
        }
        self.refresh_summary();
        cx.notify();
    }

    pub(crate) fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.take().is_some() {
            window.focus(&self.focus_handle);
            cx.notify();
        }
    }

    fn set_cell(&mut self, data_row: usize, data_col: usize, input: CellInput) {
        let Some(result) = self.result.as_ref() else {
            return;
        };
        if self.changes.is_new(data_row) {
            if input == CellInput::Text(String::new()) {
                self.changes.cells.remove(&(data_row, data_col));
            } else {
                self.changes.cells.insert((data_row, data_col), input);
            }
            return;
        }
        let original = result.value(data_row, data_col);
        let unchanged = match (&input, &original) {
            (CellInput::Null, Value::Null) => true,
            (CellInput::Text(text), Value::Null) => text.is_empty(),
            (CellInput::Text(text), original) => {
                editor_text(original) == CellInput::Text(text.clone()).editor_text()
            }
            _ => false,
        };
        if unchanged {
            self.changes.cells.remove(&(data_row, data_col));
        } else {
            self.changes.cells.insert((data_row, data_col), input);
        }
    }

    fn selected_cells(&self) -> Vec<(usize, usize)> {
        let (Some(selection), Some(layout)) = (self.selection.as_ref(), self.layout.as_ref())
        else {
            return Vec::new();
        };
        let all_cols: Vec<usize> = (0..layout.visible.len()).collect();
        let mut cells = Vec::new();
        for (row, whole) in selection.row_iter() {
            let data_row = self.data_row(row);
            let cols: Vec<usize> = if whole {
                all_cols.clone()
            } else {
                selection.cols().collect()
            };
            for col in cols {
                if let Some(data_col) = layout.data_column(col) {
                    cells.push((data_row, data_col));
                }
            }
        }
        cells
    }

    fn selected_data_rows(&self) -> Vec<usize> {
        let Some(selection) = self.selection.as_ref() else {
            return Vec::new();
        };
        let limit = self.page_range().len();
        selection
            .row_iter()
            .map(|(row, _)| row)
            .filter(|row| *row < limit)
            .map(|row| self.data_row(row))
            .collect()
    }

    pub(crate) fn set_selection_input(&mut self, input: CellInput, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        let Some(source) = self.ready_source() else {
            self.explain_read_only(cx);
            return;
        };
        let columns = match self.result.as_ref() {
            Some(result) => result.columns().to_vec(),
            None => return,
        };
        let mut refused = BTreeSet::new();
        let before = self.changes.clone();
        for (data_row, data_col) in self.selected_cells() {
            if !source.can_edit(data_col) || self.changes.deleted.contains(&data_row) {
                continue;
            }
            if input == CellInput::Null && !source.can_null(data_col) {
                refused.insert(data_col);
                continue;
            }
            self.set_cell(data_row, data_col, input.clone());
        }
        self.record(before);
        if !refused.is_empty() {
            let names: Vec<_> = refused
                .iter()
                .filter_map(|col| columns.get(*col))
                .map(|column| column.name.to_string())
                .collect();
            session::notify(
                cx,
                NotificationLevel::Warning,
                t("NULL is not allowed"),
                ui::tf("{} cannot be NULL.", &[&names.join(", ")]),
            );
        }
        cx.notify();
    }

    pub(crate) fn toggle_delete_rows(&mut self, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        if self.ready_source().is_none() {
            self.explain_read_only(cx);
            return;
        }
        let before = self.changes.clone();
        let (fresh, rows): (Vec<usize>, Vec<usize>) = self
            .selected_data_rows()
            .into_iter()
            .partition(|row| self.changes.is_new(*row));
        if !fresh.is_empty() {
            self.remove_new_rows(fresh, cx);
            self.selection = None;
            self.refresh_summary();
        }
        if rows.is_empty() {
            self.record(before);
            cx.notify();
            return;
        }
        if rows.iter().all(|row| self.changes.deleted.contains(row)) {
            for row in rows {
                self.changes.deleted.remove(&row);
            }
        } else {
            self.changes.deleted.extend(rows);
        }
        self.record(before);
        cx.notify();
    }

    pub(crate) fn revert_selection(&mut self, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        let before = self.changes.clone();
        for row in self.selected_data_rows() {
            self.changes.deleted.remove(&row);
        }
        for cell in self.selected_cells() {
            self.changes.cells.remove(&cell);
        }
        self.record(before);
        cx.notify();
    }

    pub(crate) fn selection_has_changes(&self) -> bool {
        self.selected_data_rows()
            .iter()
            .any(|row| self.changes.deleted.contains(row))
            || self
                .selected_cells()
                .iter()
                .any(|cell| self.changes.cells.contains_key(cell))
    }

    pub(crate) fn selection_deleted(&self) -> bool {
        let rows = self.selected_data_rows();
        !rows.is_empty() && rows.iter().all(|row| self.changes.deleted.contains(row))
    }

    pub(crate) fn discard_changes(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        let before = self.changes.clone();
        if self.changes.added > 0 {
            let first = self.changes.base_rows;
            let fresh: Vec<usize> = (first..first + self.changes.added).collect();
            self.remove_new_rows(fresh, cx);
            self.selection = None;
            self.refresh_summary();
        }
        self.changes = Changes::default();
        self.record(before);
        cx.notify();
    }

    fn set_added(&mut self, added: usize) {
        let Some(base) = self.edit.base.clone().or_else(|| self.result.clone()) else {
            return;
        };
        self.changes.base_rows = base.row_count();
        self.changes.added = added;
        if added == 0 {
            self.result = Some(base);
            self.edit.base = None;
        } else {
            self.result = Some(Arc::new(NewRows {
                base: base.clone(),
                extra: added,
            }));
            self.edit.base = Some(base);
        }
    }

    fn remove_new_rows(&mut self, mut rows: Vec<usize>, cx: &mut Context<Self>) {
        self.editor = None;
        rows.sort_unstable();
        rows.dedup();
        for row in rows.iter().rev() {
            let row = *row;
            self.changes.cells = std::mem::take(&mut self.changes.cells)
                .into_iter()
                .filter(|((cell_row, _), _)| *cell_row != row)
                .map(|((cell_row, col), input)| {
                    let shifted = if cell_row > row {
                        cell_row - 1
                    } else {
                        cell_row
                    };
                    ((shifted, col), input)
                })
                .collect();
            if let Some(order) = self.order.as_ref() {
                let index = row as u32;
                let kept: Vec<u32> = order
                    .iter()
                    .filter(|entry| **entry != index)
                    .map(|entry| if *entry > index { entry - 1 } else { *entry })
                    .collect();
                self.order = Some(kept.into());
            }
        }
        let added = self.changes.added.saturating_sub(rows.len());
        self.set_added(added);
        self.page = self.page.min(self.page_count() - 1);
        cx.notify();
    }

    fn add_rows(
        &mut self,
        templates: Vec<Vec<(usize, CellInput)>>,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_edit(cx);
        let Some(source) = self.ready_source() else {
            self.explain_read_only(cx);
            return;
        };
        if templates.is_empty() || self.result.is_none() {
            return;
        }
        let start = self
            .edit
            .base
            .as_ref()
            .or(self.result.as_ref())
            .map_or(0, |base| base.row_count())
            + self.changes.added;
        let count = templates.len();
        let before = self.changes.clone();
        self.set_added(self.changes.added + count);
        for (offset, template) in templates.into_iter().enumerate() {
            for (col, input) in template {
                self.changes.cells.insert((start + offset, col), input);
            }
        }
        if let Some(order) = self.order.as_ref() {
            let mut extended = order.to_vec();
            extended.extend((start..start + count).map(|row| row as u32));
            self.order = Some(extended.into());
        }
        self.record(before);
        let Some(layout) = self.layout.as_ref() else {
            return;
        };
        let display = layout
            .visible
            .iter()
            .position(|col| source.can_edit(*col) && !source.key.contains(col))
            .or_else(|| layout.visible.iter().position(|col| source.can_edit(*col)))
            .unwrap_or(0);
        let index = match self.order.as_ref() {
            Some(order) => order
                .iter()
                .position(|row| *row as usize == start)
                .unwrap_or(0),
            None => start,
        };
        if let Some(size) = self.page_size {
            let page = index / size.max(1);
            if page != self.page {
                self.page = page;
                self.reset_view(cx);
            }
        }
        let row = index - self.page_range().start;
        self.select_cell(CellPos::new(row, display), false, cx);
        if edit {
            self.start_edit(row, display, None, window, cx);
        }
        cx.notify();
    }

    pub(crate) fn add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_rows(vec![Vec::new()], true, window, cx);
    }

    pub(crate) fn duplicate_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.ready_source() else {
            self.explain_read_only(cx);
            return;
        };
        let Some(result) = self.result.clone() else {
            return;
        };
        let columns = result.columns().len();
        let templates = self
            .selected_data_rows()
            .into_iter()
            .filter(|row| !self.changes.deleted.contains(row))
            .map(|row| {
                (0..columns)
                    .filter(|col| source.can_edit(*col) && !source.key.contains(col))
                    .filter_map(|col| match self.cell_input(row, col) {
                        Some(input) => Some((col, input.clone())),
                        None if self.changes.is_new(row) => None,
                        None => Some((
                            col,
                            raw_text(&result.value(row, col))
                                .map_or(CellInput::Null, CellInput::Text),
                        )),
                    })
                    .collect()
            })
            .collect();
        self.add_rows(templates, false, window, cx);
    }

    pub(crate) fn change_statements(&self, source: &EditSource) -> Vec<String> {
        let Some(result) = self.result.as_ref() else {
            return Vec::new();
        };
        let columns = result.columns();
        let key_values = |row: usize| -> Vec<(usize, Value)> {
            source
                .key
                .iter()
                .map(|col| (*col, result.value(row, *col)))
                .collect()
        };
        let mut statements = Vec::new();
        for row in &self.changes.deleted {
            let values = key_values(*row);
            let key: Vec<(&str, &Value)> = values
                .iter()
                .map(|(col, value)| (columns[*col].name.as_ref(), value))
                .collect();
            statements.push(delete_statement(source.driver, &source.table, &key));
        }
        let mut rows: BTreeMap<usize, Vec<(usize, &CellInput)>> = BTreeMap::new();
        for ((row, col), input) in &self.changes.cells {
            if !self.changes.deleted.contains(row) && !self.changes.is_new(*row) {
                rows.entry(*row).or_default().push((*col, input));
            }
        }
        for (row, cells) in rows {
            let set: Vec<(&str, String)> = cells
                .iter()
                .filter_map(|(col, input)| {
                    let column = columns.get(*col)?;
                    Some((
                        column.name.as_ref(),
                        input_literal(source.driver, column, input),
                    ))
                })
                .collect();
            let values = key_values(row);
            let key: Vec<(&str, &Value)> = values
                .iter()
                .map(|(col, value)| (columns[*col].name.as_ref(), value))
                .collect();
            statements.push(update_statement(source.driver, &source.table, &set, &key));
        }
        let first = self.changes.base_rows;
        for row in first..first + self.changes.added {
            let values: Vec<(&str, String)> = self
                .changes
                .cells
                .range((row, 0)..(row + 1, 0))
                .filter_map(|((_, col), input)| {
                    let column = columns.get(*col)?;
                    Some((
                        column.name.as_ref(),
                        input_literal(source.driver, column, input),
                    ))
                })
                .collect();
            statements.push(insert_statement(source.driver, &source.table, &values));
        }
        statements
    }

    pub(crate) fn final_statements(&self, source: &EditSource) -> Vec<String> {
        let mut statements = self.change_statements(source);
        session::finish_statements(source.driver, &source.table, &mut statements);
        statements
    }

    pub(crate) fn pending_sql(&self) -> Option<String> {
        let source = self.ready_source()?;
        let statements = self.final_statements(&source);
        let end = if source.table.shape.is_some() {
            ""
        } else {
            ";"
        };
        (!statements.is_empty()).then(|| {
            statements
                .into_iter()
                .map(|statement| format!("{statement}{end}"))
                .collect::<Vec<_>>()
                .join("\n")
        })
    }

    pub(crate) fn follow_target(&self, column: usize) -> Option<ForeignTarget> {
        self.edit.references.targets.get(column)?.clone()
    }

    pub(crate) fn follow_active_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.selection.as_ref().map(|selection| selection.active) else {
            return;
        };
        let Some(column) = self
            .layout
            .as_ref()
            .and_then(|layout| layout.data_column(active.col))
        else {
            return;
        };
        let row = self.rows().data_row(active.row);
        if let Some(action) = self.foreign_key_action(row, column, cx) {
            window.dispatch_action(Box::new(action), cx);
        }
    }

    pub(crate) fn foreign_key_action(
        &self,
        row: usize,
        column: usize,
        cx: &App,
    ) -> Option<actions::workspace::OpenReferencedRow> {
        let target = self.follow_target(column)?;
        let connection = self.edit.references.connection?;
        let result = self.result.as_ref()?;
        let mut filters = Vec::with_capacity(target.columns.len());
        for (index, name) in &target.columns {
            let value = match result.value(row, *index) {
                Value::Null => return None,
                Value::Bool(value) => value.to_string(),
                Value::Int(value) => value.to_string(),
                Value::Float(value) => value.to_string(),
                Value::Text(value) => value.into_owned(),
            };
            filters.push((
                SharedString::from(name.to_string()),
                SharedString::from(value),
            ));
        }
        let same_schema = target.schema.is_empty()
            || Session::try_global(cx)
                .and_then(|session| session.read(cx).relation_schema(connection, &target.table))
                .is_some_and(|schema| schema == target.schema);
        let table = if same_schema {
            target.table.to_string()
        } else {
            format!("{}.{}", target.schema, target.table)
        };
        Some(actions::workspace::OpenReferencedRow {
            connection,
            table: SharedString::from(table),
            filters,
        })
    }

    pub(crate) fn on_production(&self, connection: ConnectionId, cx: &App) -> bool {
        Session::try_global(cx)
            .and_then(|session| {
                session
                    .read(cx)
                    .connection(connection)
                    .map(|connection| connection.environment == Environment::Production)
            })
            .unwrap_or(false)
    }

    pub(crate) fn production_armed(&self) -> bool {
        self.edit.armed.is_some() && self.edit.armed == self.pending_sql()
    }

    pub(crate) fn apply_changes(&mut self, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        if self.edit.applying || self.changes.is_empty() {
            return;
        }
        let Some(source) = self.ready_source() else {
            self.explain_read_only(cx);
            return;
        };
        let statements = self.final_statements(&source);
        if statements.is_empty() {
            return;
        }
        let pending = self.pending_sql();
        if self.on_production(source.connection, cx) && self.edit.armed != pending {
            self.edit.armed = pending;
            cx.notify();
            return;
        }
        self.edit.armed = None;
        self.edit.applying = true;
        cx.emit(ResultsEvent::ApplyChanges {
            connection: source.connection,
            statements,
        });
        cx.notify();
    }

    pub fn finish_apply(
        &mut self,
        outcome: Result<AppliedEdits, SessionError>,
        in_transaction: bool,
        cx: &mut Context<Self>,
    ) {
        self.edit.applying = false;
        let Some(source) = self.ready_source() else {
            cx.notify();
            return;
        };
        let applied = match outcome {
            Ok(applied) => applied,
            Err(error) => {
                session::notify(
                    cx,
                    NotificationLevel::Error,
                    t("Changes were not saved"),
                    format!("{} · {error}", source.label),
                );
                let mut messages = self.messages.clone();
                messages.push(ResultMessage::new(MessageLevel::Error, error.to_string()));
                self.set_messages(messages, cx);
                return;
            }
        };
        let statements = self.change_statements(&source);
        let missed = applied.affected.iter().filter(|count| **count == 0).count();
        let deleted = self.changes.deleted.len();
        let inserted = self.changes.added;
        let updated = statements.len() - deleted - inserted;
        let reload = self.changes.has_computed() || inserted > 0 || source.table.shape.is_some();
        self.patch_result(cx);

        let mut parts = Vec::new();
        if updated > 0 {
            parts.push(ui::tf("{} updated", &[&rows_label(updated)]));
        }
        if inserted > 0 {
            parts.push(ui::tf("{} inserted", &[&rows_label(inserted)]));
        }
        if deleted > 0 {
            parts.push(ui::tf("{} deleted", &[&rows_label(deleted)]));
        }
        let mut body = ui::tf(
            "{} · {} in {} ms.",
            &[
                &source.label,
                &parts.join(", "),
                &applied.elapsed.as_millis(),
            ],
        );
        if in_transaction {
            body.push(' ');
            body.push_str(t("Commit the transaction to make them permanent."));
        }
        session::notify(
            cx,
            NotificationLevel::Success,
            if in_transaction {
                t("Changes saved in the open transaction")
            } else {
                t("Changes saved")
            },
            body,
        );
        if missed > 0 {
            session::notify(
                cx,
                NotificationLevel::Warning,
                t("Some rows were not found"),
                if missed == 1 {
                    String::from(t(
                        "1 change matched no rows. It may have been changed or deleted since the query ran.",
                    ))
                } else {
                    ui::tf(
                        "{} changes matched no rows. They may have been changed or deleted since the query ran.",
                        &[&missed],
                    )
                },
            );
        }
        let mut messages: Vec<ResultMessage> = statements
            .iter()
            .map(|statement| ResultMessage::new(MessageLevel::Statement, statement.clone()))
            .collect();
        messages.push(ResultMessage::new(
            MessageLevel::Success,
            ui::tf("{} saved", &[&parts.join(", ")]),
        ));
        self.set_messages(messages, cx);
        if reload {
            self.paging.requested = self.server_mode();
            cx.emit(ResultsEvent::Reload {
                connection: source.connection,
                row_limit: self.paging.server.as_ref().map(|server| server.limit),
                statement: self
                    .result
                    .as_ref()
                    .map(|result| result.statement().to_string())
                    .unwrap_or_default(),
            });
        }
    }

    fn patch_result(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.result.clone() else {
            return;
        };
        let changes = std::mem::take(&mut self.changes);
        self.editor = None;
        self.edit.base = None;
        self.edit.clear_history();
        let columns = base.columns();
        let values = changes
            .cells
            .iter()
            .filter(|((row, _), _)| !changes.deleted.contains(row))
            .filter_map(|((row, col), input)| {
                let column = columns.get(*col)?;
                Some(((*row, *col), input.value(column)))
            })
            .collect();
        let rows = (0..base.row_count())
            .filter(|row| !changes.deleted.contains(row))
            .collect();
        self.result = Some(Arc::new(PatchedRows {
            base: base.clone(),
            rows,
            values,
        }));
        if changes.deleted.is_empty() {
            self.refresh_summary();
            cx.notify();
        } else {
            let page = self.page;
            self.refilter(cx);
            self.page = page.min(self.page_count() - 1);
            cx.notify();
        }
    }

    pub fn replace_rows(&mut self, rows: Arc<dyn ResultSet>, cx: &mut Context<Self>) {
        let page = self.page;
        self.result = Some(rows);
        self.changes = Changes::default();
        self.editor = None;
        self.edit.base = None;
        self.edit.clear_history();
        self.retain_filters();
        self.detect_paging(cx);
        self.refilter(cx);
        self.refresh_vector_columns(cx);
        self.page = page.min(self.page_count() - 1);
        cx.notify();
    }

    pub(crate) fn move_active(
        &mut self,
        rows: isize,
        cols: isize,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((row_count, col_count)) = self.dims() else {
            return;
        };
        let current = self
            .selection
            .as_ref()
            .map(|selection| {
                if extend {
                    selection.head
                } else {
                    selection.active
                }
            })
            .unwrap_or(CellPos::new(0, 0));
        let clamp = |value: usize, delta: isize, len: usize| {
            value
                .saturating_add_signed(delta)
                .min(len.saturating_sub(1))
        };
        let target = CellPos::new(
            clamp(current.row, rows, row_count),
            clamp(current.col, cols, col_count),
        );
        self.select_cell(target, extend, cx);
    }

    pub(crate) fn select_cell(&mut self, target: CellPos, extend: bool, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        let selection = match self.selection.take() {
            Some(mut selection) if extend => {
                selection.head = target;
                selection.extra_rows.clear();
                selection
            }
            _ => Selection::cell(target),
        };
        self.set_selection(Some(selection), cx);
        self.reveal_cell(target, cx);
    }

    pub(crate) fn step_cell(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let editing = self.editor.is_some();
        self.commit_edit(cx);
        let Some((row_count, col_count)) = self.dims() else {
            return;
        };
        let current = self
            .selection
            .as_ref()
            .map(|selection| selection.active)
            .unwrap_or(CellPos::new(0, 0));
        let index = current.row * col_count + current.col;
        let last = row_count * col_count - 1;
        let next = if forward {
            (index + 1).min(last)
        } else {
            index.saturating_sub(1)
        };
        let target = CellPos::new(next / col_count, next % col_count);
        self.select_cell(target, false, cx);
        if editing {
            self.start_edit(target.row, target.col, None, window, cx);
        }
    }

    pub fn focus_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.result.is_none() || self.tab != crate::results_view::ResultsTab::Data {
            return false;
        }
        window.focus(&self.focus_handle);
        if self.selection.is_none() && self.dims().is_some() {
            self.select_cell(CellPos::new(0, 0), false, cx);
        }
        true
    }

    pub(crate) fn edit_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.selection.as_ref().map(|selection| selection.active) else {
            return;
        };
        self.start_edit(active.row, active.col, None, window, cx);
    }

    pub(crate) fn type_to_edit(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.is_some() || self.ready_source().is_none() {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt || modifiers.function {
            return;
        }
        let Some(text) = keystroke.key_char.clone() else {
            return;
        };
        if text.is_empty() || text.chars().any(char::is_control) {
            return;
        }
        let Some(active) = self.selection.as_ref().map(|selection| selection.active) else {
            return;
        };
        cx.stop_propagation();
        self.start_edit(active.row, active.col, Some(text), window, cx);
    }

    pub(crate) fn editing_status(&self) -> Option<(IconName, SharedString, Color)> {
        match &self.editing {
            Editing::Ready(source) if self.changes.is_empty() => {
                Some((IconName::Pencil, source.label.clone(), Color::Muted))
            }
            Editing::Ready(_) => {
                let count = self.changes.count();
                Some((
                    IconName::Pencil,
                    SharedString::from(if count == 1 {
                        String::from(t("1 unsaved change"))
                    } else {
                        ui::tf("{} unsaved changes", &[&thousands(count)])
                    }),
                    Color::Warning,
                ))
            }
            Editing::ReadOnly(_) => Some((IconName::Lock, t("Read-only").into(), Color::Muted)),
            Editing::Checking | Editing::Off => None,
        }
    }

    pub(crate) fn cell_display(
        &self,
        column: &Column,
        data_row: usize,
        data_col: usize,
        original: Value,
    ) -> (format::Cell, bool) {
        match self.cell_input(data_row, data_col) {
            None if self.changes.is_new(data_row) => (
                format::Cell {
                    text: "DEFAULT".into(),
                    tone: format::CellTone::Null,
                    align_right: false,
                },
                false,
            ),
            Some(CellInput::Default) => (
                format::Cell {
                    text: "DEFAULT".into(),
                    tone: format::CellTone::Muted,
                    align_right: false,
                },
                true,
            ),
            Some(CellInput::Expression(expression)) => (
                format::Cell {
                    text: SharedString::from(format!("= {expression}")),
                    tone: format::CellTone::Json,
                    align_right: false,
                },
                true,
            ),
            Some(input) => (format::cell(column, input.value(column)), true),
            None if self.is_vector(data_col) => match crate::vectors::parse_vector(&original) {
                Some(values) => (
                    format::Cell {
                        text: SharedString::from(crate::vectors::vector_label(&values)),
                        tone: format::CellTone::Vector,
                        align_right: false,
                    },
                    false,
                ),
                None => (format::cell(column, original), false),
            },
            None => (format::cell(column, original), false),
        }
    }
}

fn rows_label(count: usize) -> String {
    if count == 1 {
        String::from(ui::t("1 row"))
    } else {
        ui::tf("{} rows", &[&thousands(count)])
    }
}
