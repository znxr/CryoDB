use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use domain::{ConnectionId, ConnectionStatus, DriverKind, QueryLanguage, ResultSet};
use gpui::{
    AsyncApp, EventEmitter, FocusHandle, Focusable, Task, UniformListScrollHandle, WeakEntity,
};
use session::{
    Session, SessionError,
    compare::{DataDiff, SchemaDiff, data_diff, schema_diff},
    db::{CancelToken, ExecuteOptions, StatementOutcome},
    sql_text::qualified_ident,
};
use ui::prelude::*;
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

pub(crate) const MAX_ROWS: usize = 100_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Side {
    Source,
    Target,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum View {
    Schema,
    Changed,
    OnlySource,
    OnlyTarget,
}

#[derive(Clone)]
pub(crate) struct Endpoint {
    pub connection: Option<ConnectionId>,
    pub input: Entity<TextInput>,
}

pub(crate) struct Resolved {
    pub connection: ConnectionId,
    pub driver: DriverKind,
    pub label: SharedString,
    pub schema: String,
    pub table: String,
    pub rows: Arc<dyn ResultSet>,
    pub truncated: bool,
}

pub(crate) struct Report {
    pub source: Resolved,
    pub target: Resolved,
    pub schema: Vec<SchemaDiff>,
    pub diff: DataDiff,
}

pub(crate) enum Phase {
    Idle,
    Running(SharedString),
    Failed(SharedString),
    Done,
}

pub struct TableCompareItem {
    pub(crate) source: Endpoint,
    pub(crate) target: Endpoint,
    pub(crate) phase: Phase,
    pub(crate) report: Option<Arc<Report>>,
    pub(crate) view: View,
    pub(crate) scroll: UniformListScrollHandle,
    cancel: Arc<AtomicBool>,
    task: Option<Task<()>>,
    focus_handle: FocusHandle,
}

impl EventEmitter<ItemEvent> for TableCompareItem {}

impl Focusable for TableCompareItem {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn table_input(text: &str, cx: &mut App) -> Entity<TextInput> {
    cx.new(|cx| {
        TextInput::new(cx)
            .mono()
            .compact()
            .placeholder("schema.table")
            .with_text(text.to_string())
    })
}

fn split(name: &str) -> (String, String) {
    match name.rsplit_once('.') {
        Some((schema, table)) => (schema.trim().to_string(), table.trim().to_string()),
        None => (String::new(), name.trim().to_string()),
    }
}

fn closed() -> String {
    String::from(t("Cryo closed the comparison"))
}

fn first_rows(outcomes: Vec<StatementOutcome>) -> Result<Arc<dyn ResultSet>, String> {
    for outcome in &outcomes {
        if let Some(error) = outcome.error() {
            return Err(error.to_string());
        }
    }
    outcomes
        .iter()
        .find_map(StatementOutcome::rows)
        .map(|rows| rows.clone() as Arc<dyn ResultSet>)
        .ok_or_else(|| String::from(t("The query returned no rows")))
}

impl TableCompareItem {
    pub fn new(
        connection: ConnectionId,
        name: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let source = Endpoint {
            connection: Some(connection),
            input: table_input(&name, cx),
        };
        let others: Vec<ConnectionId> = Self::sql_connections(cx)
            .into_iter()
            .map(|(id, _, _)| id)
            .filter(|id| *id != connection)
            .collect();
        let target = Endpoint {
            connection: (others.len() == 1).then(|| others[0]),
            input: table_input(&name, cx),
        };
        for input in [&source.input, &target.input] {
            cx.subscribe_in(input, window, |this, _, event: &TextInputEvent, _, cx| {
                if *event == TextInputEvent::Submitted {
                    this.run(cx);
                }
            })
            .detach();
        }
        Self {
            source,
            target,
            phase: Phase::Idle,
            report: None,
            view: View::Changed,
            scroll: UniformListScrollHandle::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            task: None,
            focus_handle: cx.focus_handle(),
        }
    }

    pub(crate) fn endpoint(&self, side: Side) -> &Endpoint {
        match side {
            Side::Source => &self.source,
            Side::Target => &self.target,
        }
    }

    pub(crate) fn set_connection(&mut self, side: Side, id: ConnectionId, cx: &mut Context<Self>) {
        match side {
            Side::Source => self.source.connection = Some(id),
            Side::Target => self.target.connection = Some(id),
        }
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    pub(crate) fn swap(&mut self, cx: &mut Context<Self>) {
        std::mem::swap(&mut self.source, &mut self.target);
        self.report = None;
        self.phase = Phase::Idle;
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    pub(crate) fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.scroll = UniformListScrollHandle::new();
        cx.notify();
    }

    pub(crate) fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running(_))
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
        let id = id?;
        Session::global(cx)
            .read(cx)
            .connection(id)
            .map(|connection| SharedString::from(connection.name.to_string()))
    }

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.task = None;
        self.phase = Phase::Idle;
        cx.notify();
    }

    pub(crate) fn run(&mut self, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        let (Some(source), Some(target)) = (self.source.connection, self.target.connection) else {
            self.phase = Phase::Failed(t("Choose a target connection").into());
            cx.notify();
            return;
        };
        let source_name = self.source.input.read(cx).text().trim().to_string();
        let target_name = self.target.input.read(cx).text().trim().to_string();
        if source_name.is_empty() || target_name.is_empty() {
            self.phase = Phase::Failed(t("Enter both table names").into());
            cx.notify();
            return;
        }
        self.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.report = None;
        self.phase = Phase::Running(t("Connecting…").into());
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = compare(
                this.clone(),
                (source, source_name),
                (target, target_name),
                cancel.clone(),
                cx,
            )
            .await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            this.update(cx, |this, cx| {
                match result {
                    Ok(report) => {
                        this.view = if !report.diff.is_identical() {
                            if report.diff.changed_total > 0 {
                                View::Changed
                            } else if report.diff.only_source_total > 0 {
                                View::OnlySource
                            } else {
                                View::OnlyTarget
                            }
                        } else if !report.schema.is_empty() {
                            View::Schema
                        } else {
                            View::Changed
                        };
                        this.report = Some(Arc::new(report));
                        this.phase = Phase::Done;
                    }
                    Err(error) => this.phase = Phase::Failed(error.into()),
                }
                this.task = None;
                cx.emit(ItemEvent::UpdateTab);
                cx.notify();
            })
            .ok();
        }));
    }
}

fn progress(this: &WeakEntity<TableCompareItem>, label: &str, cx: &mut AsyncApp) {
    let label = SharedString::from(label.to_string());
    this.update(cx, |this, cx| {
        if this.is_running() {
            this.phase = Phase::Running(label);
            cx.notify();
        }
    })
    .ok();
}

async fn ensure_connected(id: ConnectionId, cx: &mut AsyncApp) -> Result<(), String> {
    let connect = cx
        .update(|cx| {
            let session = Session::global(cx);
            let status = session.read(cx).connection(id).map(|c| c.status);
            match status {
                None => Some(Err(String::from(t("The connection was removed")))),
                Some(ConnectionStatus::Connected) => None,
                Some(_) => Some(Ok(
                    session.update(cx, |session, cx| session.connect(id, None, cx))
                )),
            }
        })
        .map_err(|_| closed())?;
    match connect {
        None => Ok(()),
        Some(Err(error)) => Err(error),
        Some(Ok(task)) => task.await.map_err(|error: SessionError| error.to_string()),
    }
}

async fn resolve(
    this: &WeakEntity<TableCompareItem>,
    id: ConnectionId,
    name: &str,
    cx: &mut AsyncApp,
) -> Result<(Resolved, domain::TableStructure), String> {
    let (schema, table) = split(name);
    let (driver, label, schema) = cx
        .update(|cx| {
            let session = Session::global(cx).read(cx);
            let connection = session.connection(id)?;
            let schema = if schema.is_empty() {
                session.relation_schema(id, &table).unwrap_or_default()
            } else {
                schema.clone()
            };
            Some((
                connection.driver,
                SharedString::from(connection.name.to_string()),
                schema,
            ))
        })
        .map_err(|_| closed())?
        .ok_or_else(|| String::from(t("The connection was removed")))?;
    progress(this, &tf("Reading {} structure…", &[&label]), cx);
    let structure = cx
        .update(|cx| {
            Session::global(cx).update(cx, |session, cx| {
                session.structure(id, schema.clone(), table.clone(), cx)
            })
        })
        .map_err(|_| closed())?
        .await
        .map_err(|error| format!("{label}: {error}"))?;
    progress(this, &tf("Reading rows from {}…", &[&label]), cx);
    let sql = format!("SELECT * FROM {}", qualified_ident(driver, &schema, &table));
    let rows = cx
        .update(|cx| {
            Session::global(cx).update(cx, |session, cx| {
                session.execute_untracked(
                    id,
                    sql,
                    ExecuteOptions::default().with_row_limit(Some(MAX_ROWS)),
                    CancelToken::new(),
                    cx,
                )
            })
        })
        .map_err(|_| closed())?
        .await
        .map_err(|error| format!("{label}: {error}"))
        .and_then(first_rows)
        .map_err(|error| format!("{label}: {error}"))?;
    let truncated = rows.is_truncated();
    Ok((
        Resolved {
            connection: id,
            driver,
            label,
            schema,
            table,
            rows,
            truncated,
        },
        structure,
    ))
}

async fn compare(
    this: WeakEntity<TableCompareItem>,
    (source_id, source_name): (ConnectionId, String),
    (target_id, target_name): (ConnectionId, String),
    cancel: Arc<AtomicBool>,
    cx: &mut AsyncApp,
) -> Result<Report, String> {
    ensure_connected(source_id, cx).await?;
    ensure_connected(target_id, cx).await?;
    let (source, source_structure) = resolve(&this, source_id, &source_name, cx).await?;
    let (target, target_structure) = resolve(&this, target_id, &target_name, cx).await?;
    progress(&this, t("Comparing…"), cx);
    let schema = schema_diff(&source_structure.columns, &target_structure.columns);
    let key: Vec<Arc<str>> = source_structure
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.clone())
        .collect();
    let (source_rows, target_rows) = (source.rows.clone(), target.rows.clone());
    let diff = cx
        .background_executor()
        .spawn(async move { data_diff(source_rows.as_ref(), target_rows.as_ref(), &key, &cancel) })
        .await
        .ok_or_else(|| String::from(t("Cancelled")))?;
    Ok(Report {
        source,
        target,
        schema,
        diff,
    })
}

impl Item for TableCompareItem {
    fn tab_content(&self, cx: &App) -> TabContent {
        let table = self.source.input.read(cx).text().to_string();
        let target = Self::connection_label(self.target.connection, cx);
        let content = TabContent::new(tf("{} · compare", &[&table]))
            .icon(IconName::GitCompare, Color::Accent);
        match target {
            Some(target) => content.tooltip(tf("Compare {} with {}", &[&table, &target])),
            None => content,
        }
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        self.source.connection
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        let state = match &self.phase {
            Phase::Running(label) => Some(ItemState::busy(label.clone())),
            Phase::Failed(error) => Some(
                ItemState::new(t("Failed"))
                    .color(Color::Danger)
                    .detail(error.clone()),
            ),
            Phase::Done => self.report.as_ref().map(|report| {
                if report.diff.is_identical() && report.schema.is_empty() {
                    ItemState::new(t("Identical")).color(Color::Success)
                } else {
                    ItemState::new(t("Differences")).color(Color::Warning)
                }
            }),
            Phase::Idle => None,
        };
        ItemStatus {
            language: Some(SharedString::from(t("Compare"))),
            state,
            ..ItemStatus::default()
        }
    }
}
