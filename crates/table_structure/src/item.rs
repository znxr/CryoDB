use std::{rc::Rc, sync::Arc};

use actions::workspace::StructureFocus;
use domain::{
    ConnectionId, DriverKind, ObjectKind, QueryLanguage, TableKind, TableStats, TableStructure,
};
use gpui::{EventEmitter, FocusHandle, Focusable, Task};
use session::{
    Session,
    db::{CancelToken, ExecuteOptions},
    sql_text::qualified_ident,
};
use syntax::HighlightedLine;
use ui::{EmptyState, prelude::*};
use workspace::{Item, ItemEvent, ItemStatus, TabContent};

use crate::util::{split_qualified, unqualified};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum StructureTab {
    Columns,
    Indexes,
    ForeignKeys,
    Constraints,
    Triggers,
    Ddl,
    Stats,
}

impl StructureTab {
    pub(crate) const ALL: [Self; 7] = [
        Self::Columns,
        Self::Indexes,
        Self::ForeignKeys,
        Self::Constraints,
        Self::Triggers,
        Self::Ddl,
        Self::Stats,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Columns => t("Columns"),
            Self::Indexes => t("Indexes"),
            Self::ForeignKeys => t("Foreign keys"),
            Self::Constraints => t("Constraints"),
            Self::Triggers => t("Triggers"),
            Self::Ddl => "DDL",
            Self::Stats => t("Stats"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Columns => IconName::Columns,
            Self::Indexes => IconName::Zap,
            Self::ForeignKeys => IconName::Link,
            Self::Constraints => IconName::Shield,
            Self::Triggers => IconName::Workflow,
            Self::Ddl => IconName::Code,
            Self::Stats => IconName::BarChart,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Maintenance {
    Vacuum,
    Analyze,
}

impl Maintenance {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Vacuum => "VACUUM",
            Self::Analyze => "ANALYZE",
        }
    }

    pub(crate) fn statement(self, driver: DriverKind, schema: &str, table: &str) -> Option<String> {
        let target = qualified_ident(driver, schema, table);
        match (self, driver) {
            (Self::Vacuum, DriverKind::Postgres) => Some(format!("VACUUM {target};")),
            (Self::Vacuum, DriverKind::Sqlite | DriverKind::DuckDb) => Some("VACUUM;".into()),
            (Self::Vacuum, DriverKind::MySql | DriverKind::MariaDb) => {
                Some(format!("OPTIMIZE TABLE {target};"))
            }
            (
                Self::Analyze,
                DriverKind::Postgres
                | DriverKind::CockroachDb
                | DriverKind::Sqlite
                | DriverKind::DuckDb,
            ) => Some(format!("ANALYZE {target};")),
            (Self::Analyze, DriverKind::MySql | DriverKind::MariaDb) => {
                Some(format!("ANALYZE TABLE {target};"))
            }
            _ => None,
        }
    }
}

fn placeholder(connection: ConnectionId, schema: &str, table: &str) -> TableStructure {
    let empty: Arc<str> = Arc::from("");
    TableStructure {
        connection,
        schema: Arc::from(schema),
        name: Arc::from(table),
        kind: TableKind::Table,
        owner: empty.clone(),
        comment: None,
        columns: Vec::new(),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        constraints: Vec::new(),
        triggers: Vec::new(),
        stats: TableStats {
            rows_estimate: 0,
            total_size: empty.clone(),
            table_size: empty.clone(),
            index_size: empty.clone(),
            toast_size: empty.clone(),
            seq_scans: 0,
            index_scans: 0,
            live_tuples: 0,
            dead_tuples: 0,
            last_vacuum: empty.clone(),
            last_analyze: empty.clone(),
        },
        ddl: empty,
    }
}

pub struct TableStructureItem {
    pub(crate) connection: ConnectionId,
    pub(crate) schema: SharedString,
    pub(crate) table: SharedString,
    pub(crate) structure: Rc<TableStructure>,
    pub(crate) ddl: Rc<[HighlightedLine]>,
    pub(crate) tab: StructureTab,
    pub(crate) selected_column: Option<usize>,
    pub(crate) refreshing: bool,
    pub(crate) loaded: bool,
    pub(crate) error: Option<SharedString>,
    pub(crate) armed: Option<String>,
    pub(crate) maintenance: Option<Maintenance>,
    pub(crate) diagram: crate::diagram::DiagramState,
    pub(crate) relations_view: crate::diagram::RelationsView,
    pending_focus: Option<StructureFocus>,
    pending_alter: Option<usize>,
    focus_handle: FocusHandle,
    refresh_task: Option<Task<()>>,
    maintenance_task: Option<Task<()>>,
}

impl EventEmitter<ItemEvent> for TableStructureItem {}

impl Focusable for TableStructureItem {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TableStructureItem {
    pub fn key(connection: ConnectionId, name: &str) -> SharedString {
        SharedString::from(format!("structure:{}:{}", connection.0, unqualified(name)))
    }

    pub fn new(connection: ConnectionId, name: SharedString, cx: &mut Context<Self>) -> Self {
        let (schema, table) = split_qualified(&name);
        let resolved = schema.is_empty().then(|| {
            Session::global(cx)
                .read(cx)
                .relation_schema(connection, table)
        });
        let resolved = resolved.flatten();
        let schema = resolved.as_deref().unwrap_or(schema);
        let mut this = Self {
            connection,
            schema: SharedString::from(schema.to_string()),
            table: SharedString::from(table.to_string()),
            structure: Rc::new(placeholder(connection, schema, table)),
            ddl: Rc::from(Vec::new()),
            tab: StructureTab::Columns,
            selected_column: None,
            refreshing: false,
            loaded: false,
            error: None,
            armed: None,
            maintenance: None,
            diagram: crate::diagram::DiagramState::default(),
            relations_view: crate::diagram::RelationsView::default(),
            pending_focus: None,
            pending_alter: None,
            focus_handle: cx.focus_handle(),
            refresh_task: None,
            maintenance_task: None,
        };
        this.refresh(cx);
        this
    }

    pub(crate) fn qualified_name(&self) -> String {
        if self.structure.schema.is_empty() {
            self.structure.name.to_string()
        } else {
            format!("{}.{}", self.structure.schema, self.structure.name)
        }
    }

    pub(crate) fn connection_name(&self, cx: &App) -> SharedString {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| SharedString::from(connection.name.to_string()))
            .unwrap_or_else(|| SharedString::from(t("Unknown connection")))
    }

    pub(crate) fn driver(&self, cx: &App) -> Option<DriverKind> {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| connection.driver)
    }

    pub(crate) fn maintenance_statement(&self, kind: Maintenance, cx: &App) -> Option<String> {
        let driver = self.driver(cx)?;
        kind.statement(driver, &self.structure.schema, &self.structure.name)
    }

    pub(crate) fn language(&self, cx: &App) -> QueryLanguage {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| connection.driver.info().language)
            .unwrap_or(QueryLanguage::Sql)
    }

    pub(crate) fn tracks_index_usage(&self, cx: &App) -> bool {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .is_some_and(|connection| {
                matches!(
                    connection.driver,
                    domain::DriverKind::Postgres | domain::DriverKind::CockroachDb
                )
            })
    }

    pub(crate) fn is_sql(&self, cx: &App) -> bool {
        self.language(cx) == QueryLanguage::Sql
    }

    pub(crate) fn object_kind(&self) -> ObjectKind {
        match self.structure.kind {
            TableKind::Table => ObjectKind::Table,
            TableKind::View => ObjectKind::View,
            TableKind::MaterializedView => ObjectKind::MaterializedView,
        }
    }

    pub(crate) fn set_tab(&mut self, tab: StructureTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            cx.notify();
        }
    }

    pub fn focus_on(&mut self, focus: StructureFocus, cx: &mut Context<Self>) {
        if !self.loaded {
            self.pending_focus = Some(focus);
            return;
        }
        match focus {
            StructureFocus::Ddl => self.set_tab(StructureTab::Ddl, cx),
            StructureFocus::Column(name) => self.select_column(&name, cx),
            StructureFocus::AlterColumn(name) => {
                self.select_column(&name, cx);
                if self.can_alter_columns(cx) {
                    self.pending_alter = self.selected_column;
                }
                cx.notify();
            }
        }
    }

    pub(crate) fn take_pending_alter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.pending_alter.take() {
            cx.defer_in(window, move |this, window, cx| {
                this.alter_column(ix, false, window, cx);
            });
        }
    }

    pub(crate) fn select_column(&mut self, name: &str, cx: &mut Context<Self>) {
        self.selected_column = self
            .structure
            .columns
            .iter()
            .position(|column| &*column.name == name);
        self.tab = StructureTab::Columns;
        cx.notify();
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        cx.notify();
        let (connection, schema, table) = (
            self.connection,
            self.schema.to_string(),
            self.table.to_string(),
        );
        let load = Session::global(cx).update(cx, |session, cx| {
            session.structure(connection, schema, table, cx)
        });
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(structure) => {
                        this.ddl = syntax::highlight(&structure.ddl).into();
                        this.selected_column = this
                            .selected_column
                            .filter(|ix| *ix < structure.columns.len());
                        this.structure = Rc::new(structure);
                        this.loaded = true;
                        this.reset_diagram();
                        this.error = None;
                        if let Some(focus) = this.pending_focus.take() {
                            this.focus_on(focus, cx);
                        }
                    }
                    Err(error) => this.error = Some(SharedString::from(error.to_string())),
                }
                this.refreshing = false;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn hold_for_production(&mut self, statement: &str, cx: &mut Context<Self>) -> bool {
        let production = Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .is_some_and(|connection| connection.environment == domain::Environment::Production);
        if !production || self.armed.as_deref() == Some(statement) {
            self.armed = None;
            return false;
        }
        self.armed = Some(statement.to_string());
        let flat = statement.split_whitespace().collect::<Vec<_>>().join(" ");
        self.error = Some(
            ui::tf(
                "Production · do the same again to run: {}",
                &[&flat.chars().take(160).collect::<String>()],
            )
            .into(),
        );
        cx.notify();
        true
    }

    pub(crate) fn run_maintenance(&mut self, kind: Maintenance, cx: &mut Context<Self>) {
        if self.maintenance.is_some() {
            return;
        }
        let Some(statement) = self.maintenance_statement(kind, cx) else {
            return;
        };
        if self.hold_for_production(&statement, cx) {
            return;
        }
        self.error = None;
        self.maintenance = Some(kind);
        cx.notify();
        let connection = self.connection;
        let run = Session::global(cx).update(cx, |session, cx| {
            session.execute(
                connection,
                statement,
                ExecuteOptions::default(),
                CancelToken::new(),
                cx,
            )
        });
        self.maintenance_task = Some(cx.spawn(async move |this, cx| {
            let failure = match run.await {
                Ok(outcomes) => outcomes
                    .iter()
                    .find_map(|outcome| outcome.error().map(ToString::to_string)),
                Err(error) => Some(error.to_string()),
            };
            this.update(cx, |this, cx| {
                this.maintenance = None;
                match failure {
                    Some(message) => {
                        this.error = Some(SharedString::from(message));
                        cx.notify();
                    }
                    None => this.refresh(cx),
                }
            })
            .ok();
        }));
    }

    pub(crate) fn can_alter_columns(&self, cx: &App) -> bool {
        self.structure.kind == TableKind::Table
            && self
                .driver(cx)
                .is_some_and(session::schema_sql::supports_alter_column)
    }

    pub(crate) fn trigger_statement(&self, ix: usize, cx: &App) -> Option<String> {
        let trigger = self.structure.triggers.get(ix)?;
        session::schema_sql::trigger_toggle_sql(
            self.driver(cx)?,
            &self.structure.schema,
            &self.structure.name,
            &trigger.name,
            !trigger.enabled,
        )
    }

    pub(crate) fn toggle_trigger(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.maintenance_task.is_some() {
            return;
        }
        let Some(statement) = self.trigger_statement(ix, cx) else {
            return;
        };
        if self.hold_for_production(&statement, cx) {
            return;
        }
        self.error = None;
        let connection = self.connection;
        let run = Session::global(cx).update(cx, |session, cx| {
            session.execute(
                connection,
                statement,
                ExecuteOptions::default(),
                CancelToken::new(),
                cx,
            )
        });
        self.maintenance_task = Some(cx.spawn(async move |this, cx| {
            let failure = match run.await {
                Ok(outcomes) => outcomes
                    .iter()
                    .find_map(|outcome| outcome.error().map(ToString::to_string)),
                Err(error) => Some(error.to_string()),
            };
            this.update(cx, |this, cx| {
                this.maintenance_task = None;
                match failure {
                    Some(message) => {
                        this.error = Some(SharedString::from(message));
                        cx.notify();
                    }
                    None => this.refresh(cx),
                }
            })
            .ok();
        }));
    }

    fn tab_count(&self, tab: StructureTab) -> Option<usize> {
        let structure = &self.structure;
        match tab {
            StructureTab::Columns => Some(structure.columns.len()),
            StructureTab::Indexes => Some(structure.indexes.len()),
            StructureTab::ForeignKeys => Some(structure.foreign_keys.len()),
            StructureTab::Constraints => Some(structure.constraints.len()),
            StructureTab::Triggers => Some(structure.triggers.len()),
            StructureTab::Ddl | StructureTab::Stats => None,
        }
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let selected = StructureTab::ALL
            .iter()
            .position(|tab| *tab == self.tab)
            .unwrap_or(0);
        let control = StructureTab::ALL.iter().fold(
            SegmentedControl::new("structure-tabs")
                .size(ButtonSize::Compact)
                .selected(selected),
            |control, tab| {
                let label = match self.tab_count(*tab) {
                    Some(count) => format!("{} {count}", tab.label()),
                    None => tab.label().to_string(),
                };
                control.option(label, Some(tab.icon()))
            },
        );
        h_flex()
            .w_full()
            .flex_none()
            .px_4()
            .py_2()
            .flex_wrap()
            .gap_2()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(control.on_select(move |ix, _, cx| {
                let Some(tab) = StructureTab::ALL.get(ix).copied() else {
                    return;
                };
                weak.update(cx, |this, cx| this.set_tab(tab, cx)).ok();
            }))
    }

    fn render_error_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let message = self.error.clone()?;
        let colors = cx.theme().colors;
        Some(
            h_flex()
                .w_full()
                .flex_none()
                .px_4()
                .py_2()
                .gap_2()
                .border_b_1()
                .border_color(colors.border_variant)
                .child(
                    Icon::new(IconName::AlertTriangle)
                        .size(IconSize::Small)
                        .color(Color::Danger),
                )
                .child(
                    Label::new(message)
                        .size(LabelSize::Small)
                        .color(Color::Danger)
                        .truncate(),
                )
                .into_any_element(),
        )
    }

    fn render_unloaded(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.error.clone() {
            Some(message) if !self.refreshing => EmptyState::new(
                IconName::AlertTriangle,
                t("Could not load the structure"),
                message,
            )
            .action(
                Button::new("structure-retry", t("Retry"))
                    .icon(IconName::Refresh)
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.refresh(cx))),
            )
            .into_any_element(),
            _ => h_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(Spinner::new().size(IconSize::Small).id("structure-loading"))
                .child(
                    Label::new(t("Loading structure…"))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .into_any_element(),
        }
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.loaded {
            return self.render_unloaded(cx);
        }
        match self.tab {
            StructureTab::Columns => self.render_columns(cx).into_any_element(),
            StructureTab::Indexes => self.render_indexes(cx).into_any_element(),
            StructureTab::ForeignKeys => self.render_relations(cx).into_any_element(),
            StructureTab::Constraints => self.render_constraints(cx).into_any_element(),
            StructureTab::Triggers => self.render_triggers(cx).into_any_element(),
            StructureTab::Ddl => self.render_ddl(cx).into_any_element(),
            StructureTab::Stats => self.render_stats(cx).into_any_element(),
        }
    }
}

impl Item for TableStructureItem {
    fn tab_content(&self, cx: &App) -> TabContent {
        TabContent::new(tf("{} · structure", &[&self.table]))
            .icon(IconName::Table2, Color::Accent)
            .tooltip(format!(
                "{} · {}",
                self.qualified_name(),
                self.connection_name(cx)
            ))
    }

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        Some(Self::key(self.connection, &self.table))
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        Some(self.connection)
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus {
            language: Some(SharedString::from(t("Structure"))),
            rows: Some(self.structure.columns.len()),
            selection: self
                .selected_column
                .and_then(|ix| self.structure.columns.get(ix))
                .map(|column| SharedString::from(column.name.to_string())),
            ..ItemStatus::default()
        }
    }
}

impl Render for TableStructureItem {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take_pending_alter(window, cx);
        let colors = cx.theme().colors;
        let header = self.render_header(cx);
        let tabs = self.loaded.then(|| self.render_tabs(cx));
        let banner = if self.loaded {
            self.render_error_banner(cx)
        } else {
            None
        };
        let body = self.render_body(cx);
        v_flex()
            .key_context("TableStructure")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.editor)
            .child(header)
            .children(banner)
            .children(tabs)
            .child(v_flex().flex_1().min_h_0().child(body))
    }
}
