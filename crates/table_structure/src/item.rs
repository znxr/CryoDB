use std::{rc::Rc, time::Duration};

use domain::{
    ConnectionId, NotificationLevel, ObjectKind, QueryLanguage, TableKind, TableStructure, fixtures,
};
use gpui::{EventEmitter, FocusHandle, Focusable, Task};
use session::Session;
use syntax::HighlightedLine;
use ui::prelude::*;
use workspace::{Item, ItemEvent, ItemStatus, TabContent};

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
            Self::Columns => "Columns",
            Self::Indexes => "Indexes",
            Self::ForeignKeys => "Foreign keys",
            Self::Constraints => "Constraints",
            Self::Triggers => "Triggers",
            Self::Ddl => "DDL",
            Self::Stats => "Stats",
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
}

pub struct TableStructureItem {
    pub(crate) connection: ConnectionId,
    pub(crate) table: SharedString,
    pub(crate) structure: Rc<TableStructure>,
    pub(crate) ddl: Rc<[HighlightedLine]>,
    pub(crate) tab: StructureTab,
    pub(crate) selected_column: Option<usize>,
    pub(crate) refreshing: bool,
    pub(crate) maintenance: Option<Maintenance>,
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

fn unqualified(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

impl TableStructureItem {
    pub fn key(connection: ConnectionId, name: &str) -> SharedString {
        SharedString::from(format!("structure:{}:{}", connection.0, unqualified(name)))
    }

    pub fn new(connection: ConnectionId, name: SharedString, cx: &mut Context<Self>) -> Self {
        let structure = fixtures::structure_for(connection, &name);
        let ddl: Rc<[HighlightedLine]> = syntax::highlight(&structure.ddl).into();
        Self {
            connection,
            table: SharedString::from(unqualified(&name).to_string()),
            structure: Rc::new(structure),
            ddl,
            tab: StructureTab::Columns,
            selected_column: None,
            refreshing: false,
            maintenance: None,
            focus_handle: cx.focus_handle(),
            refresh_task: None,
            maintenance_task: None,
        }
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
            .unwrap_or_else(|| SharedString::from("Unknown connection"))
    }

    pub(crate) fn language(&self, cx: &App) -> QueryLanguage {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| connection.driver.info().language)
            .unwrap_or(QueryLanguage::Sql)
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
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(700))
                .await;
            this.update(cx, |this, cx| {
                let structure = fixtures::structure_for(this.connection, &this.table);
                this.ddl = syntax::highlight(&structure.ddl).into();
                this.structure = Rc::new(structure);
                this.refreshing = false;
                let title = this.qualified_name();
                session::notify(
                    cx,
                    NotificationLevel::Success,
                    "Structure refreshed",
                    format!("{title} metadata reloaded from the catalog."),
                );
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn run_maintenance(&mut self, kind: Maintenance, cx: &mut Context<Self>) {
        if self.maintenance.is_some() {
            return;
        }
        self.maintenance = Some(kind);
        cx.notify();
        self.maintenance_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1200))
                .await;
            this.update(cx, |this, cx| {
                let stamp = format!("{} (manual)", session::clock_time());
                let structure = Rc::make_mut(&mut this.structure);
                match kind {
                    Maintenance::Vacuum => {
                        structure.stats.dead_tuples = 0;
                        structure.stats.last_vacuum = stamp.into();
                    }
                    Maintenance::Analyze => {
                        structure.stats.rows_estimate = structure.stats.live_tuples;
                        structure.stats.last_analyze = stamp.into();
                    }
                }
                this.maintenance = None;
                let title = this.qualified_name();
                session::notify(
                    cx,
                    NotificationLevel::Success,
                    format!("{} finished", kind.label()),
                    format!("{} {title} completed in 1.2 s.", kind.label()),
                );
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn toggle_nullable(&mut self, ix: usize, cx: &mut Context<Self>) {
        let table = self.qualified_name();
        let structure = Rc::make_mut(&mut self.structure);
        let Some(column) = structure.columns.get_mut(ix) else {
            return;
        };
        column.nullable = !column.nullable;
        let clause = if column.nullable {
            "DROP NOT NULL"
        } else {
            "SET NOT NULL"
        };
        session::notify(
            cx,
            NotificationLevel::Info,
            "Column change staged",
            format!("ALTER TABLE {table} ALTER COLUMN {} {clause};", column.name),
        );
        cx.notify();
    }

    pub(crate) fn toggle_trigger(&mut self, ix: usize, cx: &mut Context<Self>) {
        let table = self.qualified_name();
        let structure = Rc::make_mut(&mut self.structure);
        let Some(trigger) = structure.triggers.get_mut(ix) else {
            return;
        };
        trigger.enabled = !trigger.enabled;
        let (title, verb) = if trigger.enabled {
            ("Trigger enabled", "ENABLE")
        } else {
            ("Trigger disabled", "DISABLE")
        };
        session::notify(
            cx,
            NotificationLevel::Info,
            title,
            format!("ALTER TABLE {table} {verb} TRIGGER {};", trigger.name),
        );
        cx.notify();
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

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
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
        TabContent::new(format!("{} · structure", self.table))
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
            language: Some(SharedString::from("Structure")),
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let header = self.render_header(cx);
        let tabs = self.render_tabs(cx);
        let body = self.render_body(cx);
        v_flex()
            .key_context("TableStructure")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.editor)
            .child(header)
            .child(tabs)
            .child(v_flex().flex_1().min_h_0().child(body))
    }
}
