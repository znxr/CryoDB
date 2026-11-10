use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use actions::workspace::OpenSql;
use domain::{ConnectionId, ConnectionStatus, DriverKind, QueryLanguage, TableStructure};
use gpui::{AsyncApp, ClipboardItem, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Task};
use session::{
    Session,
    schema_compare::{MigrationTarget, TableChange, TableDelta, compare_schemas, migration_sql},
};
use ui::{EmptyState, Spinner, Switch, prelude::*};
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

const MAX_TABLES: usize = 400;
const SQL_PREVIEW_LINES: usize = 400;

#[derive(Clone, PartialEq, Debug)]
enum Phase {
    Idle,
    Running(SharedString),
    Done,
    Failed(SharedString),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Source,
    Target,
}

pub struct SchemaCompareItem {
    source: Option<ConnectionId>,
    target: Option<ConnectionId>,
    source_schema: Option<String>,
    target_schema: Option<String>,
    drop_extra: bool,
    deltas: Vec<TableDelta>,
    compared: Option<(DriverKind, DriverKind, String)>,
    selected: Option<usize>,
    truncated: bool,
    phase: Phase,
    cancel: Arc<AtomicBool>,
    task: Option<Task<()>>,
    focus_handle: FocusHandle,
}

impl EventEmitter<ItemEvent> for SchemaCompareItem {}

impl Focusable for SchemaCompareItem {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn closed() -> String {
    String::from(t("Cryo closed the comparison"))
}

async fn ensure_connected(id: ConnectionId, cx: &mut AsyncApp) -> Result<(), String> {
    let task = cx
        .update(|cx| {
            let session = Session::global(cx);
            match session.read(cx).connection(id).map(|c| c.status) {
                None => Some(Err(String::from(t("The connection was removed")))),
                Some(ConnectionStatus::Connected) => None,
                Some(_) => Some(Ok(
                    session.update(cx, |session, cx| session.connect(id, None, cx))
                )),
            }
        })
        .map_err(|_| closed())?;
    match task {
        None => Ok(()),
        Some(Err(error)) => Err(error),
        Some(Ok(task)) => task.await.map_err(|error| error.to_string()),
    }
}

fn schemas_of(id: ConnectionId, cx: &App) -> Vec<String> {
    let mut schemas: Vec<String> = Vec::new();
    for (schema, _) in Session::global(cx).read(cx).catalog_tables(id) {
        if !schemas.contains(&schema) {
            schemas.push(schema);
        }
    }
    schemas
}

fn default_schema(schemas: &[String]) -> Option<String> {
    schemas
        .iter()
        .find(|schema| schema.as_str() == "public" || schema.as_str() == "dbo")
        .or_else(|| schemas.first())
        .cloned()
}

impl SchemaCompareItem {
    pub fn new(source: Option<ConnectionId>, cx: &mut Context<Self>) -> Self {
        let connections = Self::connections(cx);
        let source = source.filter(|id| connections.iter().any(|(known, _, _)| known == id));
        let driver = source.and_then(|id| {
            connections
                .iter()
                .find(|(known, _, _)| *known == id)
                .map(|(_, _, driver)| *driver)
        });
        let target = connections
            .iter()
            .find(|(id, _, other)| Some(*id) != source && Some(*other) == driver)
            .map(|(id, _, _)| *id);
        cx.observe(&Session::global(cx), |_, _, cx| cx.notify())
            .detach();
        Self {
            source,
            target,
            source_schema: None,
            target_schema: None,
            drop_extra: false,
            deltas: Vec::new(),
            compared: None,
            selected: None,
            truncated: false,
            phase: Phase::Idle,
            cancel: Arc::new(AtomicBool::new(false)),
            task: None,
            focus_handle: cx.focus_handle(),
        }
    }

    fn connections(cx: &App) -> Vec<(ConnectionId, SharedString, DriverKind)> {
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

    fn name_of(id: Option<ConnectionId>, cx: &App) -> Option<SharedString> {
        Session::global(cx)
            .read(cx)
            .connection(id?)
            .map(|connection| SharedString::from(connection.name.to_string()))
    }

    fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running(_))
    }

    fn schema_for(&self, side: Side, cx: &App) -> Option<String> {
        let (id, chosen) = match side {
            Side::Source => (self.source?, &self.source_schema),
            Side::Target => (self.target?, &self.target_schema),
        };
        let schemas = schemas_of(id, cx);
        chosen
            .clone()
            .filter(|schema| schemas.contains(schema))
            .or_else(|| default_schema(&schemas))
    }

    fn set_connection(&mut self, side: Side, id: ConnectionId, cx: &mut Context<Self>) {
        match side {
            Side::Source => {
                self.source = Some(id);
                self.source_schema = None;
            }
            Side::Target => {
                self.target = Some(id);
                self.target_schema = None;
            }
        }
        let session = Session::global(cx);
        let connected = session
            .read(cx)
            .connection(id)
            .is_some_and(|connection| connection.status == ConnectionStatus::Connected);
        if !connected {
            session
                .update(cx, |session, cx| session.connect(id, None, cx))
                .detach();
        }
        self.reset(cx);
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.deltas.clear();
        self.compared = None;
        self.selected = None;
        self.phase = Phase::Idle;
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.task = None;
        self.phase = Phase::Failed(t("Cancelled").into());
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        let (Some(source), Some(target)) = (self.source, self.target) else {
            self.phase = Phase::Failed(t("Choose the two connections to compare").into());
            cx.notify();
            return;
        };
        self.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.deltas.clear();
        self.selected = None;
        self.compared = None;
        self.phase = Phase::Running(t("Connecting…").into());
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = compare(&this, source, target, &cancel, cx).await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            this.update(cx, |this, cx| {
                match result {
                    Ok(done) => {
                        this.deltas = done.deltas;
                        this.truncated = done.truncated;
                        this.compared = Some((done.source_driver, done.target_driver, done.schema));
                        this.selected = this
                            .deltas
                            .iter()
                            .position(|delta| delta.change != TableChange::Same);
                        this.phase = Phase::Done;
                    }
                    Err(error) => this.phase = Phase::Failed(error.into()),
                }
                cx.emit(ItemEvent::UpdateTab);
                cx.notify();
            })
            .ok();
        }));
    }

    fn migration(&self) -> Vec<String> {
        let Some((source_driver, driver, schema)) = self.compared.as_ref() else {
            return Vec::new();
        };
        migration_sql(
            &self.deltas,
            &MigrationTarget {
                source_driver: *source_driver,
                driver: *driver,
                schema,
                drop_extra: self.drop_extra,
            },
        )
    }

    fn counts(&self) -> (usize, usize, usize, usize) {
        let count = |change: TableChange| {
            self.deltas
                .iter()
                .filter(|delta| delta.change == change)
                .count()
        };
        (
            count(TableChange::OnlySource),
            count(TableChange::Changed),
            count(TableChange::OnlyTarget),
            count(TableChange::Same),
        )
    }

    fn handle_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" => self.start(cx),
            "up" | "down" if !self.deltas.is_empty() => {
                let last = self.deltas.len() - 1;
                let delta: isize = if event.keystroke.key == "up" { -1 } else { 1 };
                self.selected = Some(match self.selected {
                    Some(row) => row.saturating_add_signed(delta).min(last),
                    None => 0,
                });
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn side_select(&self, side: Side, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        let (current, id) = match side {
            Side::Source => (self.source, "schemas-source"),
            Side::Target => (self.target, "schemas-target"),
        };
        let label = Self::name_of(current, cx)
            .unwrap_or_else(|| SharedString::from(t("Choose connection")));
        let options = Self::connections(cx)
            .into_iter()
            .map(|(conn, name, driver)| {
                let weak = weak.clone();
                SelectOption::new(name)
                    .detail(driver.info().name)
                    .selected(current == Some(conn))
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| this.set_connection(side, conn, cx))
                            .ok();
                    })
            });
        let schema = self.schema_for(side, cx);
        let schemas = current.map(|id| schemas_of(id, cx)).unwrap_or_default();
        let schema_select = (schemas.len() > 1).then(|| {
            let weak = weak.clone();
            Select::new(
                match side {
                    Side::Source => "schemas-source-schema",
                    Side::Target => "schemas-target-schema",
                },
                schema.clone().unwrap_or_default(),
            )
            .icon(IconName::Layers)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Outlined)
            .disabled(self.is_running())
            .options(schemas.into_iter().map(move |name| {
                let weak = weak.clone();
                let picked = name.clone();
                SelectOption::new(name.clone())
                    .selected(schema.as_deref() == Some(name.as_str()))
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| {
                            match side {
                                Side::Source => this.source_schema = Some(picked.clone()),
                                Side::Target => this.target_schema = Some(picked.clone()),
                            }
                            this.reset(cx);
                        })
                        .ok();
                    })
            }))
        });
        h_flex()
            .gap_2()
            .child(
                Select::new(id, label)
                    .icon(IconName::Database)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Outlined)
                    .placeholder(current.is_none())
                    .disabled(self.is_running())
                    .options(options),
            )
            .children(schema_select)
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let rows = self.deltas.iter().enumerate().map(|(ix, delta)| {
            let (status, color) = match delta.change {
                TableChange::OnlySource => (String::from(t("Missing in target")), Color::Success),
                TableChange::OnlyTarget => (String::from(t("Only in target")), Color::Warning),
                TableChange::Changed => (
                    tf("{} differences", &[&delta.difference_count()]),
                    Color::Accent,
                ),
                TableChange::Same => (String::from(t("Same")), Color::Muted),
            };
            h_flex()
                .id(("schemas-table", ix))
                .w_full()
                .h(rems_from_px(28.))
                .px_3()
                .gap_2()
                .cursor_pointer()
                .when(self.selected == Some(ix), |this| {
                    this.bg(colors.element_selected)
                })
                .hover(|this| this.bg(colors.element_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = Some(ix);
                    cx.notify();
                }))
                .child(
                    Icon::new(IconName::Table)
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(delta.name.clone())
                            .size(LabelSize::Small)
                            .mono()
                            .truncate(),
                    ),
                )
                .child(Label::new(status).size(LabelSize::XSmall).color(color))
        });
        v_flex()
            .id("schemas-tables")
            .w(rems_from_px(340.))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(colors.border_variant)
            .children(rows)
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let selected = self.selected.and_then(|ix| self.deltas.get(ix));
        let lines: Vec<String> = match selected {
            Some(delta) => match delta.change {
                TableChange::OnlySource => delta
                    .source
                    .iter()
                    .flat_map(|table| &table.columns)
                    .map(|column| format!("+ {} {}", column.name, column.data_type))
                    .collect(),
                TableChange::OnlyTarget => delta
                    .target
                    .iter()
                    .flat_map(|table| &table.columns)
                    .map(|column| format!("- {} {}", column.name, column.data_type))
                    .collect(),
                TableChange::Changed => delta.summary(),
                TableChange::Same => vec![String::from(t("Both sides match."))],
            },
            None => Vec::new(),
        };
        let sql = self.migration();
        let shown = sql.len().min(SQL_PREVIEW_LINES);
        let text = sql.join("\n");
        let copy = text.clone();
        let open = text.clone();
        let target = self.target;
        let box_style = |id: &'static str| {
            div()
                .id(id)
                .w_full()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(colors.border_variant)
                .bg(colors.editor)
                .overflow_y_scroll()
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_3()
            .gap_2()
            .child(
                Label::new(selected.map(|delta| delta.name.clone()).unwrap_or_default())
                    .size(LabelSize::Small)
                    .medium(),
            )
            .child(
                box_style("schemas-diff")
                    .max_h(rems_from_px(180.))
                    .children(lines.into_iter().map(|line| {
                        let color = match line.chars().next() {
                            Some('+') => Color::Success,
                            Some('-') => Color::Warning,
                            Some('~') => Color::Accent,
                            _ => Color::Muted,
                        };
                        Label::new(line).size(LabelSize::Small).mono().color(color)
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Label::new(tf("Script for the target · {} statements", &[&sql.len()]))
                            .size(LabelSize::Small)
                            .medium(),
                    )
                    .child(div().flex_1())
                    .child(
                        Switch::new("schemas-drop", self.drop_extra)
                            .label(t("Also drop what the source doesn't have"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.drop_extra = !this.drop_extra;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("schemas-copy", t("Copy"))
                            .icon(IconName::Copy)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .disabled(sql.is_empty())
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            }),
                    )
                    .child(
                        Button::new("schemas-open", t("Open in editor"))
                            .icon(IconName::FilePlus)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Filled)
                            .disabled(sql.is_empty())
                            .on_click(move |_, window, cx| {
                                window.dispatch_action(
                                    Box::new(OpenSql {
                                        connection: target,
                                        title: SharedString::from("schema-migration.sql"),
                                        sql: SharedString::from(open.clone()),
                                    }),
                                    cx,
                                );
                            }),
                    ),
            )
            .child(box_style("schemas-sql").flex_1().min_h_0().map(|this| {
                if sql.is_empty() {
                    this.child(
                        Label::new(t("Nothing to change on the target."))
                            .size(LabelSize::Small)
                            .color(Color::Placeholder),
                    )
                } else {
                    this.children(sql.iter().take(shown).map(|statement| {
                        Label::new(statement.clone()).size(LabelSize::Small).mono()
                    }))
                    .when(sql.len() > shown, |this| {
                        this.child(
                            Label::new(t("The rest is in the copied or opened script."))
                                .size(LabelSize::XSmall)
                                .color(Color::Muted),
                        )
                    })
                }
            }))
    }
}

struct Compared {
    deltas: Vec<TableDelta>,
    source_driver: DriverKind,
    target_driver: DriverKind,
    schema: String,
    truncated: bool,
}

async fn load_side(
    this: &gpui::WeakEntity<SchemaCompareItem>,
    id: ConnectionId,
    schema: &str,
    cancel: &AtomicBool,
    cx: &mut AsyncApp,
) -> Result<(Vec<TableStructure>, bool), String> {
    let mut tables: Vec<String> = cx
        .update(|cx| Session::global(cx).read(cx).catalog_tables(id))
        .map_err(|_| closed())?
        .into_iter()
        .filter(|(found, _)| found == schema)
        .map(|(_, table)| table)
        .collect();
    let truncated = tables.len() > MAX_TABLES;
    tables.truncate(MAX_TABLES);
    let total = tables.len();
    let mut structures = Vec::with_capacity(total);
    for (index, table) in tables.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(String::from(t("Cancelled")));
        }
        this.update(cx, |this, cx| {
            this.phase =
                Phase::Running(tf("Reading {} ({} of {})", &[&table, &(index + 1), &total]).into());
            cx.notify();
        })
        .map_err(|_| closed())?;
        let (schema, name) = (schema.to_string(), table.clone());
        let structure = cx
            .update(|cx| {
                Session::global(cx)
                    .update(cx, |session, cx| session.structure(id, schema, name, cx))
            })
            .map_err(|_| closed())?
            .await
            .map_err(|error| format!("{table}: {error}"))?;
        structures.push(structure);
    }
    Ok((structures, truncated))
}

async fn compare(
    this: &gpui::WeakEntity<SchemaCompareItem>,
    source: ConnectionId,
    target: ConnectionId,
    cancel: &AtomicBool,
    cx: &mut AsyncApp,
) -> Result<Compared, String> {
    ensure_connected(source, cx).await?;
    ensure_connected(target, cx).await?;
    let (source_schema, target_schema, source_driver, target_driver) = this
        .update(cx, |this, cx| {
            let driver = |id: ConnectionId| {
                Session::global(cx)
                    .read(cx)
                    .connection(id)
                    .map(|connection| connection.driver)
            };
            (
                this.schema_for(Side::Source, cx).unwrap_or_default(),
                this.schema_for(Side::Target, cx).unwrap_or_default(),
                driver(source),
                driver(target),
            )
        })
        .map_err(|_| closed())?;
    let (Some(source_driver), Some(target_driver)) = (source_driver, target_driver) else {
        return Err(String::from(t("The connection was removed")));
    };
    let (source_tables, cut_source) = load_side(this, source, &source_schema, cancel, cx).await?;
    let (target_tables, cut_target) = load_side(this, target, &target_schema, cancel, cx).await?;
    Ok(Compared {
        deltas: compare_schemas(&source_tables, &target_tables),
        source_driver,
        target_driver,
        schema: target_schema,
        truncated: cut_source || cut_target,
    })
}

impl Render for SchemaCompareItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let running = self.is_running();
        let (missing, changed, extra, same) = self.counts();
        let status: (Option<SharedString>, Color) = match &self.phase {
            Phase::Idle => (None, Color::Muted),
            Phase::Running(label) => (Some(label.clone()), Color::Muted),
            Phase::Failed(label) => (Some(label.clone()), Color::Danger),
            Phase::Done => {
                let mut text = tf(
                    "{} missing in target · {} different · {} only in target · {} same",
                    &[&missing, &changed, &extra, &same],
                );
                if self.truncated {
                    text.push_str(" · ");
                    text.push_str(t("only the first 400 tables of each side were read"));
                }
                (Some(text.into()), Color::Muted)
            }
        };
        let body = if self.deltas.is_empty() {
            let (title, text) = if self.phase == Phase::Done {
                (
                    t("No tables on either side"),
                    t("Pick another schema or connection."),
                )
            } else {
                (
                    t("Compare two schemas"),
                    t(
                        "Cryo reads every table on both sides and writes the script that makes the target match the source. Nothing runs until you open the script and run it.",
                    ),
                )
            };
            div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(IconName::GitCompare, title, text))
                .into_any_element()
        } else {
            h_flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .child(self.render_list(cx))
                .child(self.render_detail(cx))
                .into_any_element()
        };
        v_flex()
            .id("schema-compare")
            .key_context("SchemaCompare")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key))
            .size_full()
            .bg(colors.background)
            .child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .px_4()
                    .py_3()
                    .gap_3()
                    .flex_wrap()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(
                        Label::new(t("Source"))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(self.side_select(Side::Source, cx))
                    .child(
                        Icon::new(IconName::ArrowRight)
                            .size(IconSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(t("Target"))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(self.side_select(Side::Target, cx))
                    .child(div().flex_1())
                    .when(running, |this| {
                        this.child(Spinner::new().id("schemas-spinner").size(IconSize::Small))
                    })
                    .child(if running {
                        Button::new("schemas-cancel", t("Cancel"))
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                    } else {
                        Button::new("schemas-run", t("Compare"))
                            .icon(IconName::GitCompare)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, _, cx| this.start(cx)))
                    }),
            )
            .child(body)
            .children(status.0.map(|text| {
                div()
                    .w_full()
                    .flex_none()
                    .px_4()
                    .py_1p5()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .child(
                        Label::new(text)
                            .size(LabelSize::Small)
                            .color(status.1)
                            .truncate(),
                    )
            }))
    }
}

impl Item for SchemaCompareItem {
    fn tab_content(&self, _cx: &App) -> TabContent {
        TabContent::new(t("Compare schemas")).icon(IconName::GitCompare, Color::Accent)
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        self.source.or(self.target)
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus {
            language: Some(SharedString::from(t("Compare"))),
            state: match &self.phase {
                Phase::Running(label) => Some(ItemState::busy(label.clone())),
                _ => None,
            },
            ..ItemStatus::default()
        }
    }
}
