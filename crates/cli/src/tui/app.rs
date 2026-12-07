use std::{collections::HashSet, sync::mpsc, time::Instant};

use db::{CancelToken, Client, ExecuteOptions, Output as DbOutput};
use domain::{DriverKind, ObjectKind, QueryLanguage, ResultSet as _, SchemaObject, TableStructure};
use engine::sql_text::{qualified_ident, read_key, select_rows};
use ratatui::widgets::{ListState, TableState};
use storage::{HistoryFilter, SecretKey, Storage, StoredConnection};
use tui_textarea::TextArea;

use crate::{
    args::TargetArgs,
    commands::catalog::split_name,
    target::{Target, resolve, saved_connections},
    tui::state::{
        App, Event, FORM_DRIVERS, FORM_FIELDS, Form, Mode, Output, Pane, PickerKind, ResultTab,
        Running, Screen, Session, TreeRow,
    },
};

pub const PREVIEW_ROWS: usize = 200;

pub fn editor() -> TextArea<'static> {
    let mut area = TextArea::default();
    area.set_cursor_line_style(ratatui::style::Style::default());
    area.set_line_number_style(
        ratatui::style::Style::default().fg(ratatui::style::Color::DarkGray),
    );
    area
}

fn prompt() -> TextArea<'static> {
    let mut area = TextArea::default();
    area.set_cursor_line_style(ratatui::style::Style::default());
    area
}

fn form() -> Form {
    Form {
        driver: 0,
        field: 0,
        inputs: FORM_FIELDS
            .iter()
            .map(|name| {
                let mut input = prompt();
                if *name == "Password" {
                    input.set_mask_char('•');
                }
                input
            })
            .collect(),
    }
}

fn spawn<F>(tx: &mpsc::Sender<Event>, work: F)
where
    F: std::future::Future<Output = Event> + Send + 'static,
{
    let tx = tx.clone();
    runtime::spawn(async move {
        let _ = tx.send(work.await);
    });
}

impl App {
    pub fn new(storage: Storage, max_rows: Option<usize>) -> Self {
        let (tx, rx) = mpsc::channel();
        let connections = sorted(saved_connections(&storage).unwrap_or_default());
        let history = storage
            .read_history(&HistoryFilter::recent(200))
            .map(|entries| entries.into_iter().map(|entry| entry.statement).collect())
            .unwrap_or_default();
        let mut connection_state = ListState::default();
        connection_state.select((!connections.is_empty()).then_some(0));
        let mut editor = editor();
        editor.set_line_number_style(
            ratatui::style::Style::default().fg(ratatui::style::Color::DarkGray),
        );
        Self {
            storage,
            screen: Screen::Connections,
            mode: Mode::Normal,
            pane: Pane::Editor,
            quit: false,
            status: String::new(),
            tx,
            rx,
            connections,
            connection_state,
            connection_filter: String::new(),
            target: None,
            client: None,
            objects: Vec::new(),
            expanded: HashSet::new(),
            tree: Vec::new(),
            tree_state: ListState::default(),
            tree_filter: String::new(),
            editor,
            prompt: prompt(),
            results: Vec::new(),
            result_ix: 0,
            grid: TableState::default(),
            column: 0,
            column_offset: 0,
            running: None,
            picker_kind: PickerKind::Database,
            picker: Vec::new(),
            picker_state: ListState::default(),
            history,
            max_rows,
            form: form(),
            cell_text: String::new(),
            cell_scroll: 0,
            pending_window: false,
            tick: 0,
        }
    }

    pub fn visible_connections(&self) -> Vec<&StoredConnection> {
        let filter = self.connection_filter.to_lowercase();
        self.connections
            .iter()
            .filter(|connection| {
                filter.is_empty()
                    || connection.name.to_lowercase().contains(&filter)
                    || connection.driver.contains(&filter)
                    || connection.host.to_lowercase().contains(&filter)
            })
            .collect()
    }

    pub fn driver(&self) -> Option<DriverKind> {
        self.target.as_ref().map(Target::driver)
    }

    pub fn connect(&mut self, args: TargetArgs) {
        let target = match resolve(&args, &self.storage) {
            Ok(target) => target,
            Err(error) => {
                self.status = error.message;
                return;
            }
        };
        self.status = format!("Connecting to {}…", target.label);
        self.running = Some(Running {
            cancel: CancelToken::new(),
            started: Instant::now(),
            label: format!("Connecting to {}", target.label),
        });
        spawn(&self.tx, async move {
            let result = async {
                let client = Client::connect(target.params.clone())
                    .await
                    .map_err(|error| error.to_string())?;
                let objects = client
                    .catalog(target.database.as_deref())
                    .await
                    .map_err(|error| error.to_string())?;
                Ok(Session {
                    client,
                    target,
                    objects,
                })
            }
            .await;
            Event::Connected(Box::new(result))
        });
    }

    pub fn connect_selected(&mut self) {
        let Some(connection) = self.connection_state.selected().and_then(|ix| {
            self.visible_connections()
                .get(ix)
                .map(|connection| connection.id)
        }) else {
            return;
        };
        self.connect(TargetArgs {
            connection: Some(connection.to_string()),
            ..TargetArgs::default()
        });
    }

    pub fn disconnect(&mut self) {
        if let Some(client) = self.client.take() {
            runtime::spawn(async move { client.close().await });
        }
        self.target = None;
        self.objects.clear();
        self.tree.clear();
        self.results.clear();
        self.screen = Screen::Connections;
        self.mode = Mode::Normal;
        self.status = String::from("Disconnected.");
    }

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Connected(result) => match *result {
                Ok(Session {
                    client,
                    target,
                    objects,
                }) => {
                    if let Some(old) = self.client.replace(client) {
                        runtime::spawn(async move { old.close().await });
                    }
                    self.status = format!(
                        "Connected to {} · {}{}",
                        target.label,
                        target.driver().name(),
                        if target.read_only {
                            " · read-only"
                        } else {
                            ""
                        }
                    );
                    self.target = Some(target);
                    self.objects = objects;
                    self.expanded.clear();
                    self.expand_single_root();
                    self.rebuild_tree();
                    let first_table = self
                        .tree
                        .iter()
                        .position(|row| row.kind.is_queryable())
                        .unwrap_or(0);
                    self.tree_state
                        .select((!self.tree.is_empty()).then_some(first_table));
                    self.screen = Screen::Workspace;
                    self.pane = Pane::Explorer;
                    self.mode = Mode::Normal;
                    self.running = None;
                }
                Err(error) => {
                    self.running = None;
                    self.status = format!("Could not connect: {error}");
                }
            },
            Event::Catalog(Ok(objects)) => {
                self.objects = objects;
                self.rebuild_tree();
                self.running = None;
                self.status = String::from("Explorer refreshed.");
            }
            Event::Catalog(Err(error)) | Event::Databases(Err(error)) => {
                self.running = None;
                self.status = error;
            }
            Event::Executed {
                result,
                elapsed,
                title,
            } => {
                self.running = None;
                let ms = elapsed.as_millis();
                match result {
                    Ok(outcomes) => self.show_outcomes(outcomes, ms, &title),
                    Err(error) => self.push_result(ResultTab {
                        title: String::from("Error"),
                        output: Output::Error(error),
                        elapsed_ms: ms,
                    }),
                }
            }
            Event::Described(result) => {
                self.running = None;
                match *result {
                    Ok(structure) => self.show_structure(&structure),
                    Err(error) => self.status = error,
                }
            }
            Event::Databases(Ok(names)) => {
                self.running = None;
                self.open_picker(PickerKind::Database, names);
            }
            Event::Generated(result) => {
                self.running = None;
                match result {
                    Ok(sql) => {
                        self.editor = editor();
                        self.editor.insert_str(sql);
                        self.pane = Pane::Editor;
                        self.status =
                            String::from("Cryo AI wrote the query. Review it, then F5 or :run.");
                    }
                    Err(error) => self.status = format!("Cryo AI: {error}"),
                }
            }
        }
    }

    fn expand_single_root(&mut self) {
        let database = self.target.as_ref().and_then(|target| {
            target
                .database
                .clone()
                .or_else(|| target.params.database.clone())
        });
        let mut level: &[SchemaObject] = &self.objects;
        let mut prefix = String::new();
        loop {
            let next = match level {
                [only]
                    if matches!(
                        only.kind,
                        ObjectKind::Database | ObjectKind::Schema | ObjectKind::Group
                    ) =>
                {
                    Some(only)
                }
                many => many.iter().find(|object| {
                    object.kind == ObjectKind::Database
                        && database.as_deref() == Some(object.name.as_ref())
                }),
            };
            let Some(next) = next else {
                break;
            };
            prefix = format!("{prefix}/{}", next.name);
            self.expanded.insert(prefix.clone());
            level = &next.children;
        }
        if let Some(first) = level.first()
            && first.kind == ObjectKind::Group
        {
            self.expanded.insert(format!("{prefix}/{}", first.name));
        }
    }

    pub fn rebuild_tree(&mut self) {
        let filter = self.tree_filter.to_lowercase();
        let mut rows = Vec::new();
        walk(
            &self.objects,
            0,
            "",
            None,
            &self.expanded,
            &filter,
            &mut rows,
        );
        self.tree = rows;
        if let Some(selected) = self.tree_state.selected()
            && selected >= self.tree.len()
        {
            self.tree_state.select(self.tree.len().checked_sub(1));
        }
    }

    pub fn toggle_selected(&mut self, open: Option<bool>) {
        let Some(row) = self.tree_state.selected().and_then(|ix| self.tree.get(ix)) else {
            return;
        };
        if !row.expandable {
            return;
        }
        let key = row.key.clone();
        let is_open = self.expanded.contains(&key);
        match open {
            Some(true) if is_open => return,
            Some(false) if !is_open => return,
            _ => {}
        }
        if is_open {
            self.expanded.remove(&key);
        } else {
            self.expanded.insert(key);
        }
        self.rebuild_tree();
    }

    pub fn selected_relation(&self) -> Option<(Option<String>, String, ObjectKind)> {
        let row = self.tree.get(self.tree_state.selected()?)?;
        row.kind
            .is_queryable()
            .then(|| (row.schema.clone(), row.label.clone(), row.kind))
    }

    pub fn preview_selected(&mut self) {
        let Some((schema, name, kind)) = self.selected_relation() else {
            self.toggle_selected(None);
            return;
        };
        let Some(driver) = self.driver() else {
            return;
        };
        let sql = if kind == ObjectKind::Key {
            let detail = self
                .tree_state
                .selected()
                .and_then(|ix| self.tree.get(ix))
                .and_then(|row| row.detail.clone())
                .unwrap_or_default();
            read_key(&name, &detail, PREVIEW_ROWS)
        } else if driver.info().language == QueryLanguage::Sql {
            select_rows(
                driver,
                schema.as_deref().unwrap_or_default(),
                &name,
                PREVIEW_ROWS,
            )
        } else {
            select_rows(driver, "", &name, PREVIEW_ROWS)
        };
        self.editor = editor();
        self.editor.insert_str(&sql);
        self.execute(sql, name);
    }

    pub fn describe_selected(&mut self) {
        let Some((schema, name, _)) = self.selected_relation() else {
            return;
        };
        self.describe(match schema {
            Some(schema) => format!("{schema}.{name}"),
            None => name,
        });
    }

    pub fn describe(&mut self, name: String) {
        let (Some(client), Some(target)) = (self.client.clone(), self.target.as_ref()) else {
            return;
        };
        let (schema, table) = split_name(&name);
        let schema = schema
            .map(str::to_string)
            .or_else(|| {
                engine::sql_text::relation_container(
                    &self.objects,
                    table,
                    target
                        .database
                        .as_deref()
                        .or(target.params.database.as_deref()),
                )
                .map(|schema| schema.to_string())
            })
            .unwrap_or_default();
        let table = table.to_string();
        self.running = Some(Running {
            cancel: CancelToken::new(),
            started: Instant::now(),
            label: format!("Describing {table}"),
        });
        spawn(&self.tx, async move {
            Event::Described(Box::new(
                client
                    .structure(&schema, &table)
                    .await
                    .map_err(|error| error.to_string()),
            ))
        });
    }

    fn show_structure(&mut self, structure: &TableStructure) {
        let mut lines = vec![format!(
            "{} {}.{}",
            structure.kind.label(),
            structure.schema,
            structure.name
        )];
        for column in &structure.columns {
            let mut line = format!(
                "  {:<28} {:<24} {}",
                column.name,
                column.data_type,
                if column.nullable { "null" } else { "not null" }
            );
            if column.primary_key {
                line.push_str("  PK");
            }
            if let Some(reference) = &column.foreign_key {
                line.push_str(&format!("  → {}.{}", reference.table, reference.column));
            }
            if let Some(default) = &column.default {
                line.push_str(&format!("  default {default}"));
            }
            lines.push(line);
        }
        if !structure.indexes.is_empty() {
            lines.push(String::new());
            for index in &structure.indexes {
                let columns: Vec<_> = index.columns.iter().map(|name| name.as_ref()).collect();
                lines.push(format!(
                    "  index {} ({}){}",
                    index.name,
                    columns.join(", "),
                    if index.unique || index.primary {
                        " unique"
                    } else {
                        ""
                    }
                ));
            }
        }
        if !structure.ddl.trim().is_empty() {
            lines.push(String::new());
            lines.extend(structure.ddl.lines().map(str::to_string));
        }
        self.push_result(ResultTab {
            title: format!("{} structure", structure.name),
            output: Output::Message(lines.join("\n")),
            elapsed_ms: 0,
        });
    }

    pub fn run_editor(&mut self) {
        let sql = self.editor.lines().join("\n");
        if sql.trim().is_empty() {
            self.status = String::from("The editor is empty.");
            return;
        }
        self.execute(sql, String::from("Query"));
    }

    pub fn execute(&mut self, sql: String, title: String) {
        let (Some(client), Some(target)) = (self.client.clone(), self.target.as_ref()) else {
            self.status = String::from("Not connected.");
            return;
        };
        if self.running.is_some() {
            self.status = String::from("Still running; Ctrl+C cancels.");
            return;
        }
        self.history.retain(|entry| entry != &sql);
        self.history.insert(0, sql.clone());
        let options = ExecuteOptions {
            row_limit: self.max_rows,
            read_only: target.read_only,
            database: target.database.clone(),
            continue_on_error: false,
            collect_warnings: true,
            single_statement: false,
        };
        let cancel = CancelToken::new();
        let started = Instant::now();
        self.running = Some(Running {
            cancel: cancel.clone(),
            started,
            label: title.clone(),
        });
        self.status = String::from("Running… Ctrl+C cancels.");
        spawn(&self.tx, async move {
            let result = client
                .execute(&sql, options, cancel)
                .await
                .map_err(|error| error.to_string());
            Event::Executed {
                result,
                elapsed: started.elapsed(),
                title,
            }
        });
    }

    pub fn cancel(&mut self) -> bool {
        match &self.running {
            Some(running) => {
                running.cancel.cancel();
                self.status = String::from("Cancelling…");
                true
            }
            None => false,
        }
    }

    fn show_outcomes(&mut self, outcomes: Vec<db::StatementOutcome>, ms: u128, title: &str) {
        let mut affected = 0u64;
        let mut statements = 0usize;
        let mut first_error = None;
        let mut shown = 0usize;
        let several = outcomes
            .iter()
            .filter(|outcome| {
                outcome
                    .rows()
                    .is_some_and(|rows| !rows.columns().is_empty())
            })
            .count()
            > 1;
        for outcome in outcomes {
            statements += 1;
            match outcome.output {
                Ok(DbOutput::Rows(rows)) if !rows.columns().is_empty() => {
                    shown += 1;
                    let title = if several || title == "Query" {
                        one_line(&outcome.statement, 32)
                    } else {
                        title.to_string()
                    };
                    self.push_result(ResultTab {
                        title,
                        output: Output::Rows(rows),
                        elapsed_ms: outcome.elapsed.as_millis(),
                    });
                }
                Ok(DbOutput::Rows(_)) => {}
                Ok(DbOutput::Affected(count)) => affected += count,
                Err(error) => {
                    first_error.get_or_insert_with(|| error.to_string());
                }
            }
        }
        if let Some(error) = first_error {
            self.push_result(ResultTab {
                title: String::from("Error"),
                output: Output::Error(error),
                elapsed_ms: ms,
            });
        } else if shown == 0 {
            self.status = format!("{statements} statements · {affected} rows affected · {ms} ms");
        }
    }

    fn push_result(&mut self, tab: ResultTab) {
        const KEEP: usize = 12;
        if let Output::Rows(rows) = &tab.output {
            let more = if rows.is_truncated() { "+" } else { "" };
            self.status = format!(
                "{}{more} rows · {} ms",
                domain::ResultSet::row_count(rows.as_ref()),
                tab.elapsed_ms
            );
        } else if let Output::Error(error) = &tab.output {
            self.status = format!("Error: {}", one_line(error, 120));
        }
        self.results.insert(0, tab);
        self.results.truncate(KEEP);
        self.result_ix = 0;
        self.grid = TableState::default();
        self.grid.select(Some(0));
        self.column = 0;
        self.column_offset = 0;
        self.pane = Pane::Results;
    }

    pub fn refresh_catalog(&mut self) {
        let (Some(client), Some(target)) = (self.client.clone(), self.target.as_ref()) else {
            return;
        };
        let database = target.database.clone();
        self.running = Some(Running {
            cancel: CancelToken::new(),
            started: Instant::now(),
            label: String::from("Refreshing"),
        });
        spawn(&self.tx, async move {
            Event::Catalog(
                client
                    .catalog(database.as_deref())
                    .await
                    .map_err(|error| error.to_string()),
            )
        });
    }

    pub fn list_databases(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        spawn(&self.tx, async move {
            Event::Databases(
                client
                    .databases()
                    .await
                    .map(|names| names.iter().map(|name| name.to_string()).collect())
                    .map_err(|error| error.to_string()),
            )
        });
    }

    pub fn use_database(&mut self, name: &str) {
        let Some(target) = &self.target else {
            return;
        };
        let mut args = TargetArgs::default();
        match target.connection_id {
            Some(id) => args.connection = Some(id.to_string()),
            None => {
                self.status = String::from("Switching databases needs a saved connection.");
                return;
            }
        }
        args.database = Some(name.to_string());
        args.read_only = target.read_only;
        self.connect(args);
    }

    pub fn open_picker(&mut self, kind: PickerKind, items: Vec<String>) {
        if items.is_empty() {
            self.status = String::from("Nothing to pick from.");
            return;
        }
        self.picker_kind = kind;
        self.picker = items;
        self.picker_state = ListState::default();
        self.picker_state.select(Some(0));
        self.mode = Mode::Picker;
    }

    pub fn pick(&mut self) {
        let Some(choice) = self
            .picker_state
            .selected()
            .and_then(|ix| self.picker.get(ix))
            .cloned()
        else {
            return;
        };
        self.mode = Mode::Normal;
        match self.picker_kind {
            PickerKind::Database => self.use_database(&choice),
            PickerKind::Connection => self.connect(TargetArgs {
                connection: Some(choice),
                ..TargetArgs::default()
            }),
            PickerKind::History => {
                self.editor = editor();
                self.editor.insert_str(choice);
                self.pane = Pane::Editor;
            }
        }
    }

    pub fn ask(&mut self, question: String) {
        let Some(target) = &self.target else {
            return;
        };
        let Some(config) = engine::ai_setup::active_config(&self.storage) else {
            self.status = String::from("Set up Cryo AI in the app's settings first.");
            return;
        };
        let mut outline = String::new();
        engine::sql_text::outline_into(&self.objects, "", &mut outline, 6_000);
        let request = if outline.is_empty() {
            question
        } else {
            format!("Schema:\n{outline}\nRequest: {question}")
        };
        let driver = target.driver().name().to_string();
        let read_only = target.read_only;
        self.running = Some(Running {
            cancel: CancelToken::new(),
            started: Instant::now(),
            label: String::from("Cryo AI is writing SQL"),
        });
        spawn(&self.tx, async move {
            Event::Generated(
                ai::generate_sql(&config, &request, &driver, read_only)
                    .await
                    .map_err(|error| error.to_string()),
            )
        });
    }

    pub fn save_form(&mut self) {
        let value = |ix: usize| self.form.inputs[ix].lines().join("").trim().to_string();
        let name = value(0);
        if name.is_empty() {
            self.status = String::from("The connection needs a name.");
            return;
        }
        let driver = FORM_DRIVERS[self.form.driver];
        let mut connection = StoredConnection::new(name.clone(), driver);
        let file_based = matches!(driver, "sqlite" | "duckdb");
        if file_based {
            connection.file = value(6);
            connection.auth_method = String::from("none");
        } else {
            connection.host = value(1);
            connection.port = value(2).parse().ok();
            connection.user = value(3);
            connection.database = value(5);
            if connection.user.is_empty() && value(4).is_empty() {
                connection.auth_method = String::from("none");
            }
        }
        let password = value(4);
        match self
            .storage
            .update_connections(|book| book.insert(connection))
        {
            Ok(id) => {
                if !password.is_empty() && !file_based {
                    let _ = self
                        .storage
                        .set_secret(&SecretKey::Connection(id), Some(&password));
                }
                self.connections = sorted(saved_connections(&self.storage).unwrap_or_default());
                self.form = form();
                self.mode = Mode::Normal;
                self.status = format!("Saved \"{name}\".");
                self.connect(TargetArgs {
                    connection: Some(id.to_string()),
                    ..TargetArgs::default()
                });
            }
            Err(error) => self.status = format!("Could not save: {error}"),
        }
    }

    pub fn current_cell(&self) -> Option<String> {
        let tab = self.results.get(self.result_ix)?;
        let Output::Rows(rows) = &tab.output else {
            return None;
        };
        let row = self.grid.selected()?;
        let value = rows.cell(row, self.column)?;
        Some(crate::output::plain(value))
    }

    pub fn current_row_json(&self) -> Option<String> {
        let tab = self.results.get(self.result_ix)?;
        let Output::Rows(rows) = &tab.output else {
            return None;
        };
        let row = rows.row(self.grid.selected()?)?;
        let columns: Vec<String> = rows
            .columns()
            .iter()
            .map(|column| column.name.to_string())
            .collect();
        Some(crate::output::row_object(&columns, row).to_string())
    }

    pub fn qualified_selected(&self) -> Option<String> {
        let driver = self.driver()?;
        let (schema, name, _) = self.selected_relation()?;
        Some(qualified_ident(
            driver,
            schema.as_deref().unwrap_or_default(),
            &name,
        ))
    }
}

fn sorted(mut connections: Vec<StoredConnection>) -> Vec<StoredConnection> {
    connections.sort_by(|a, b| {
        b.favorite
            .cmp(&a.favorite)
            .then(b.last_used.unwrap_or(0).cmp(&a.last_used.unwrap_or(0)))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    connections
}

fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", &flat[..cut]),
        None => flat,
    }
}

fn matches_filter(object: &SchemaObject, filter: &str) -> bool {
    filter.is_empty()
        || object.name.to_lowercase().contains(filter)
        || object
            .children
            .iter()
            .any(|child| matches_filter(child, filter))
}

fn walk(
    objects: &[SchemaObject],
    depth: usize,
    parent: &str,
    schema: Option<&str>,
    expanded: &HashSet<String>,
    filter: &str,
    out: &mut Vec<TreeRow>,
) {
    for object in objects {
        if !matches_filter(object, filter) {
            continue;
        }
        let key = format!("{parent}/{}", object.name);
        let expandable = !object.children.is_empty();
        let next_schema = match object.kind {
            ObjectKind::Database | ObjectKind::Schema => Some(object.name.as_ref()),
            _ => schema,
        };
        out.push(TreeRow {
            depth,
            key: key.clone(),
            label: object.name.to_string(),
            detail: object.detail.as_deref().map(str::to_string),
            kind: object.kind,
            schema: schema.map(str::to_string),
            expandable,
        });
        let open = expanded.contains(&key)
            || (!filter.is_empty() && expandable && object.kind != ObjectKind::Table);
        if expandable && open {
            walk(
                &object.children,
                depth + 1,
                &key,
                next_schema,
                expanded,
                filter,
                out,
            );
        }
    }
}

pub fn kind_icon(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Database => "◆",
        ObjectKind::Schema => "◇",
        ObjectKind::Group => "≡",
        ObjectKind::Table | ObjectKind::Collection => "▪",
        ObjectKind::View | ObjectKind::MaterializedView => "◫",
        ObjectKind::Function => "ƒ",
        ObjectKind::Sequence => "#",
        ObjectKind::Index => "↯",
        ObjectKind::Column => "·",
        ObjectKind::PrimaryKey => "⚿",
        ObjectKind::Key => "⚷",
    }
}
