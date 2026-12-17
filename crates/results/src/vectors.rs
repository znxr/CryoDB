use actions::{query::RunQuery, workspace::OpenSql};
use domain::{ConnectionId, DriverKind, Value};
use gpui::{DismissEvent, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Task, point};
use session::{
    Session,
    db::{CancelToken, ExecuteOptions, StatementOutcome},
    edit_source,
    sql_text::{qualified_ident, quote_ident},
    value_literal,
};
use ui::prelude::*;

use crate::{ResultsView, clipboard::copy_to_clipboard, editing::Editing};

const SIMILAR_LIMIT: usize = 20;
const CHART_BARS: usize = 96;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ParsedVector {
    pub values: Vec<f32>,
    pub dims: usize,
}

impl ParsedVector {
    pub fn complete(&self) -> bool {
        self.values.len() == self.dims
    }
}

fn floats(bytes: &[u8]) -> Option<Vec<f32>> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| {
            let value = f32::from_le_bytes(*chunk);
            value.is_finite().then_some(value)
        })
        .collect()
}

pub(crate) fn parse_vector(value: &Value) -> Option<ParsedVector> {
    let Value::Text(text) = value else {
        return None;
    };
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("0x") {
        let hex: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
        let total = rest
            .rsplit_once('(')
            .and_then(|(_, tail)| tail.strip_suffix(" bytes)"))
            .and_then(|count| count.trim().parse::<usize>().ok())
            .unwrap_or(hex.len() / 2);
        if total == 0 || !total.is_multiple_of(4) || !hex.len().is_multiple_of(2) {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..hex.len())
            .step_by(2)
            .map(|ix| u8::from_str_radix(&hex[ix..ix + 2], 16).ok())
            .collect();
        let bytes = bytes?;
        let usable = bytes.len() - bytes.len() % 4;
        return Some(ParsedVector {
            values: floats(&bytes[..usable])?,
            dims: total / 4,
        });
    }
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let values: Vec<f32> = if inner.trim().is_empty() {
        Vec::new()
    } else {
        inner
            .split(',')
            .map(|part| part.trim().parse::<f32>().ok())
            .collect::<Option<_>>()?
    };
    Some(ParsedVector {
        dims: values.len(),
        values,
    })
}

fn short(value: f32) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-" {
        String::from("0")
    } else {
        text.to_string()
    }
}

pub(crate) fn vector_label(vector: &ParsedVector) -> String {
    const SHOWN: usize = 6;
    let head = vector
        .values
        .iter()
        .take(SHOWN)
        .map(|value| short(*value))
        .collect::<Vec<_>>()
        .join(", ");
    if vector.dims > SHOWN {
        format!("[{head}, …] {}d", vector.dims)
    } else {
        format!("[{head}]")
    }
}

pub(crate) fn vector_text(values: &[f32]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn is_vector_type(ty: &str) -> bool {
    let lower = ty.trim().to_ascii_lowercase();
    lower.starts_with("vector") || lower.starts_with("halfvec")
}

fn similar_sql(driver: DriverKind, table: &str, column: &str, vector: &str) -> Option<String> {
    let column = quote_ident(driver, column);
    Some(match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => format!(
            "SELECT *, {column} <=> '{vector}' AS distance\nFROM {table}\nORDER BY {column} <=> '{vector}'\nLIMIT {SIMILAR_LIMIT};"
        ),
        DriverKind::MariaDb => format!(
            "SELECT *, VEC_DISTANCE_COSINE({column}, VEC_FromText('{vector}')) AS distance\nFROM {table}\nORDER BY distance\nLIMIT {SIMILAR_LIMIT};"
        ),
        DriverKind::MySql => format!(
            "SELECT *, DISTANCE({column}, STRING_TO_VECTOR('{vector}'), 'COSINE') AS distance\nFROM {table}\nORDER BY distance\nLIMIT {SIMILAR_LIMIT};"
        ),
        DriverKind::DuckDb => format!(
            "SELECT *, array_cosine_distance({column}, {vector}::FLOAT[{}]) AS distance\nFROM {table}\nORDER BY distance\nLIMIT {SIMILAR_LIMIT};",
            vector.matches(',').count() + 1
        ),
        _ => return None,
    })
}

impl ResultsView {
    pub(crate) fn is_vector(&self, column: usize) -> bool {
        if let Editing::Ready(source) = &self.editing {
            return source.vectors.get(column).copied().unwrap_or(false)
                || self.declared_vector(column);
        }
        self.declared_vector(column) || self.vector_columns.get(column).copied().unwrap_or(false)
    }

    fn declared_vector(&self, column: usize) -> bool {
        self.result
            .as_ref()
            .and_then(|result| result.columns().get(column))
            .and_then(|column| column.source_type.as_ref())
            .is_some_and(|ty| is_vector_type(ty))
    }

    pub(crate) fn refresh_vector_columns(&mut self, cx: &App) {
        self.vector_columns.clear();
        let (Some(result), Some(connection)) = (self.result.as_ref(), self.edit.connection) else {
            return;
        };
        let session = Session::global(cx).read(cx);
        self.vector_columns = result
            .columns()
            .iter()
            .map(|column| {
                column.source_type.as_ref().is_some_and(|ty| {
                    ty.to_ascii_uppercase().contains("BINARY")
                        || ty.to_ascii_uppercase().contains("BLOB")
                }) && session
                    .catalog_column_type(connection, &column.name)
                    .is_some_and(|ty| is_vector_type(&ty))
            })
            .collect();
    }

    pub(crate) fn vector_at(&self, data_row: usize, column: usize) -> Option<ParsedVector> {
        if !self.is_vector(column) {
            return None;
        }
        let result = self.result.as_ref()?;
        parse_vector(&result.value(data_row, column))
    }

    pub(crate) fn driver(&self, cx: &App) -> Option<(ConnectionId, DriverKind)> {
        let connection = self.edit.connection?;
        let driver = Session::global(cx).read(cx).connection(connection)?.driver;
        Some((connection, driver))
    }

    fn vector_table(&self, driver: DriverKind) -> Option<String> {
        let result = self.result.as_ref()?;
        let table = match &self.editing {
            Editing::Ready(source) => source.table.clone(),
            _ => {
                let statement = self
                    .edit_statement()
                    .unwrap_or_else(|| result.statement().to_string());
                edit_source(driver, &statement).ok()?
            }
        };
        Some(qualified_ident(
            driver,
            table.schema.as_deref().unwrap_or(""),
            &table.table,
        ))
    }

    fn similar_statement(
        &self,
        column: usize,
        values: &[f32],
        cx: &App,
    ) -> Option<(String, ConnectionId)> {
        let (connection, driver) = self.driver(cx)?;
        let name = self
            .result
            .as_ref()?
            .columns()
            .get(column)?
            .name
            .to_string();
        let table = self.vector_table(driver)?;
        similar_sql(driver, &table, &name, &vector_text(values)).map(|sql| (sql, connection))
    }

    fn full_vector_query(
        &self,
        data_row: usize,
        column: usize,
        cx: &App,
    ) -> Option<(ConnectionId, String)> {
        let (connection, driver) = self.driver(cx)?;
        let Editing::Ready(source) = &self.editing else {
            return None;
        };
        let result = self.result.as_ref()?;
        let name = quote_ident(driver, &result.columns().get(column)?.name);
        let text = match driver {
            DriverKind::MariaDb => format!("VEC_ToText({name})"),
            DriverKind::MySql => format!("VECTOR_TO_STRING({name})"),
            _ => return None,
        };
        let condition = source
            .key
            .iter()
            .map(|key| {
                let key_name = quote_ident(driver, &result.columns()[*key].name);
                format!(
                    "{key_name} = {}",
                    value_literal(driver, &result.value(data_row, *key))
                )
            })
            .collect::<Vec<_>>()
            .join(" AND ");
        let table = self.vector_table(driver)?;
        Some((
            connection,
            format!("SELECT {text} FROM {table} WHERE {condition} LIMIT 1"),
        ))
    }

    pub(crate) fn can_find_similar(&self, data_row: usize, column: usize, cx: &App) -> bool {
        let Some(vector) = self.vector_at(data_row, column) else {
            return false;
        };
        let loadable = vector.complete() || self.full_vector_query(data_row, column, cx).is_some();
        loadable && self.similar_statement(column, &[0.0], cx).is_some()
    }

    pub(crate) fn can_inspect(&self, data_row: usize, column: usize, cx: &App) -> bool {
        self.vector_at(data_row, column).is_some_and(|vector| {
            vector.complete() || self.full_vector_query(data_row, column, cx).is_some()
        })
    }
}

fn load_vector(
    view: &Entity<ResultsView>,
    data_row: usize,
    column: usize,
    cx: &mut App,
) -> Task<Option<Vec<f32>>> {
    let Some(vector) = view.read(cx).vector_at(data_row, column) else {
        return Task::ready(None);
    };
    if vector.complete() {
        return Task::ready(Some(vector.values));
    }
    let Some((connection, sql)) = view.read(cx).full_vector_query(data_row, column, cx) else {
        return Task::ready(None);
    };
    let run = Session::global(cx).update(cx, |session, cx| {
        session.execute_untracked(
            connection,
            sql,
            ExecuteOptions::default().with_row_limit(Some(1)),
            CancelToken::new(),
            cx,
        )
    });
    cx.background_spawn(async move {
        let outcomes = run.await.ok()?;
        let rows = outcomes.iter().find_map(StatementOutcome::rows)?;
        let vector = parse_vector(&domain::ResultSet::value(rows.as_ref(), 0, 0))?;
        vector.complete().then_some(vector.values)
    })
}

pub(crate) fn inspect_vector(
    view: &Entity<ResultsView>,
    data_row: usize,
    column: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let name = view
        .read(cx)
        .result
        .as_ref()
        .and_then(|result| result.columns().get(column))
        .map(|column| SharedString::from(column.name.to_string()))
        .unwrap_or_default();
    let similar = view.read(cx).can_find_similar(data_row, column, cx);
    let position = window.mouse_position() + point(px(-12.), px(14.));
    let load = load_vector(view, data_row, column, cx);
    let weak = view.downgrade();
    window
        .spawn(cx, async move |cx| {
            let Some(values) = load.await else {
                return;
            };
            cx.update(|window, cx| {
                let inspector = cx.new(|cx| VectorInspector {
                    view: weak,
                    name,
                    values,
                    data_row,
                    column,
                    similar,
                    focus_handle: cx.focus_handle(),
                });
                ui::show_overlay(inspector.clone(), position, Corner::TopLeft, window, cx);
                window.focus(&inspector.focus_handle(cx));
            })
            .ok();
        })
        .detach();
}

pub(crate) fn find_similar(
    view: &Entity<ResultsView>,
    data_row: usize,
    column: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let load = load_vector(view, data_row, column, cx);
    let weak = view.downgrade();
    window
        .spawn(cx, async move |cx| {
            let Some(values) = load.await else {
                return;
            };
            cx.update(|window, cx| {
                let Some(target) = weak
                    .upgrade()
                    .and_then(|view| view.read(cx).similar_statement(column, &values, cx))
                else {
                    return;
                };
                let (sql, connection) = target;
                window.dispatch_action(
                    Box::new(OpenSql {
                        connection: Some(connection),
                        title: SharedString::from("similar-rows.sql"),
                        sql: sql.into(),
                    }),
                    cx,
                );
                window.dispatch_action(Box::new(RunQuery), cx);
            })
            .ok();
        })
        .detach();
}

pub(crate) struct VectorInspector {
    view: gpui::WeakEntity<ResultsView>,
    name: SharedString,
    values: Vec<f32>,
    data_row: usize,
    column: usize,
    similar: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for VectorInspector {}

impl Focusable for VectorInspector {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn stats(values: &[f32]) -> (f32, f32, f32, f32, usize) {
    if values.is_empty() {
        return (0., 0., 0., 0., 0);
    }
    let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
    let min = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mean = values.iter().sum::<f32>() / values.len() as f32;
    let zeros = values.iter().filter(|value| **value == 0.).count();
    (norm, min, max, mean, zeros)
}

impl Render for VectorInspector {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let (norm, min, max, mean, zeros) = stats(&self.values);
        let peak = min.abs().max(max.abs()).max(f32::EPSILON);
        let buckets = self.values.len().clamp(1, CHART_BARS);
        let per = self.values.len().div_ceil(buckets).max(1);
        let bars: Vec<f32> = self
            .values
            .chunks(per)
            .map(|chunk| chunk.iter().sum::<f32>() / chunk.len() as f32)
            .collect();
        let chart_height = 64.;
        let bar_elements = bars.iter().map(|value| {
            let height = (value.abs() / peak * (chart_height / 2.)).max(1.);
            let positive = *value >= 0.;
            v_flex()
                .flex_1()
                .h(px(chart_height))
                .child(
                    div()
                        .h(px(chart_height / 2.))
                        .flex()
                        .flex_col()
                        .justify_end()
                        .when(positive, |this| {
                            this.child(div().h(px(height)).bg(colors.accent).rounded_t(px(1.)))
                        }),
                )
                .child(div().h(px(chart_height / 2.)).when(!positive, |this| {
                    this.child(div().h(px(height)).bg(colors.warning).rounded_b(px(1.)))
                }))
        });
        let stat = |label: &'static str, value: String| {
            v_flex()
                .gap_0p5()
                .child(
                    Label::new(t(label))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .child(Label::new(value).size(LabelSize::Small).mono())
        };
        let copy_text = vector_text(&self.values);
        let similar = self.similar;
        div()
            .id("vector-inspector")
            .occlude()
            .track_focus(&self.focus_handle)
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(DismissEvent);
                }
            }))
            .child(
                Popover::new()
                    .title(ui::tf(
                        "{} · {} dimensions",
                        &[&self.name, &self.values.len()],
                    ))
                    .width(px(420.))
                    .child(
                        v_flex()
                            .gap_3()
                            .child(
                                h_flex()
                                    .gap_4()
                                    .child(stat("Norm", short(norm)))
                                    .child(stat("Min", short(min)))
                                    .child(stat("Max", short(max)))
                                    .child(stat("Mean", short(mean)))
                                    .child(stat("Zeros", zeros.to_string())),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap(px(1.))
                                    .p_1()
                                    .rounded_md()
                                    .bg(colors.editor)
                                    .border_1()
                                    .border_color(colors.border_variant)
                                    .children(bar_elements),
                            )
                            .child(
                                div()
                                    .max_h(rems_from_px(96.))
                                    .overflow_hidden()
                                    .text_size(rems_from_px(11.))
                                    .font_mono(cx)
                                    .text_color(colors.text_muted)
                                    .child(vector_label(&ParsedVector {
                                        dims: self.values.len(),
                                        values: self.values.clone(),
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .justify_end()
                                    .child(
                                        Button::new("vector-copy", t("Copy as array"))
                                            .icon(IconName::Copy)
                                            .size(ButtonSize::Compact)
                                            .style(ButtonStyle::Ghost)
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                copy_to_clipboard(cx, copy_text.clone());
                                                cx.emit(DismissEvent);
                                            })),
                                    )
                                    .when(similar, |this| {
                                        this.child(
                                            Button::new("vector-similar", t("Find similar rows"))
                                                .icon(IconName::Search)
                                                .size(ButtonSize::Compact)
                                                .style(ButtonStyle::Filled)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let (row, column) =
                                                        (this.data_row, this.column);
                                                    if let Some(view) = this.view.upgrade() {
                                                        find_similar(
                                                            &view, row, column, window, cx,
                                                        );
                                                    }
                                                    cx.emit(DismissEvent);
                                                })),
                                        )
                                    }),
                            ),
                    ),
            )
    }
}

pub(crate) struct SemanticSearch {
    view: gpui::WeakEntity<ResultsView>,
    columns: Vec<(usize, SharedString, usize)>,
    column: usize,
    input: Entity<TextInput>,
    busy: bool,
    error: Option<SharedString>,
    task: Option<Task<()>>,
    _subscription: gpui::Subscription,
}

impl EventEmitter<DismissEvent> for SemanticSearch {}

impl Focusable for SemanticSearch {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl ResultsView {
    pub(crate) fn semantic_columns(&self, cx: &App) -> Vec<(usize, SharedString, usize)> {
        let Some(result) = self.result.as_ref() else {
            return Vec::new();
        };
        if self.driver(cx).is_none() {
            return Vec::new();
        }
        (0..result.columns().len())
            .filter(|column| self.is_vector(*column))
            .filter(|column| self.similar_statement(*column, &[0.0], cx).is_some())
            .filter_map(|column| {
                let dims = (0..result.row_count().min(20))
                    .find_map(|row| self.vector_at(row, column))
                    .map_or(0, |vector| vector.dims);
                Some((
                    column,
                    SharedString::from(result.columns().get(column)?.name.to_string()),
                    dims,
                ))
            })
            .collect()
    }

    pub(crate) fn open_semantic_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let columns = self.semantic_columns(cx);
        let Some(first) = columns.first().map(|(column, _, _)| *column) else {
            return;
        };
        let view = cx.entity().downgrade();
        let search = cx.new(|cx| {
            let input = cx.new(|cx| {
                TextInput::new(cx)
                    .compact()
                    .placeholder(t("Describe the rows you are looking for"))
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                |this: &mut SemanticSearch, _, event: &TextInputEvent, window, cx| {
                    if *event == TextInputEvent::Submitted {
                        this.submit(window, cx);
                    }
                },
            );
            SemanticSearch {
                view,
                columns,
                column: first,
                input,
                busy: false,
                error: None,
                task: None,
                _subscription: subscription,
            }
        });
        let position = window.mouse_position() + point(px(-240.), px(14.));
        ui::show_overlay(search.clone(), position, Corner::TopLeft, window, cx);
        let input = search.read(cx).input.clone();
        input.read(cx).focus(window);
    }
}

impl SemanticSearch {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() || self.busy {
            return;
        }
        let Some(store) = settings::AiStore::global(cx) else {
            self.error = Some(t("Cryo AI is not set up").into());
            cx.notify();
            return;
        };
        let config = store.update(cx, |store, _| store.embedding_config());
        let column = self.column;
        let expected = self
            .columns
            .iter()
            .find(|(candidate, _, _)| *candidate == column)
            .map_or(0, |(_, _, dims)| *dims);
        self.busy = true;
        self.error = None;
        cx.notify();
        let embedding = runtime::spawn_result(async move { ai::embed(&config, &text).await });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result: Result<Vec<f32>, String> = match embedding.await {
                Ok(result) => result.map_err(|error| error.to_string()),
                Err(_) => Err(String::from(t("The embedding request was cancelled"))),
            };
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                let values = match result {
                    Ok(values) if expected > 0 && values.len() != expected => {
                        this.error = Some(
                            ui::tf(
                                "The model returns {} dimensions but this column has {}. Pick an embedding model that matches in Settings › Cryo AI.",
                                &[&values.len(), &expected],
                            )
                            .into(),
                        );
                        cx.notify();
                        return;
                    }
                    Ok(values) => values,
                    Err(error) => {
                        this.error = Some(error.into());
                        cx.notify();
                        return;
                    }
                };
                let target = this
                    .view
                    .upgrade()
                    .and_then(|view| view.read(cx).similar_statement(column, &values, cx));
                let Some((sql, connection)) = target else {
                    this.error = Some(t("This result has no table to search").into());
                    cx.notify();
                    return;
                };
                window.dispatch_action(
                    Box::new(OpenSql {
                        connection: Some(connection),
                        title: SharedString::from("semantic-search.sql"),
                        sql: sql.into(),
                    }),
                    cx,
                );
                window.dispatch_action(Box::new(RunQuery), cx);
                cx.emit(DismissEvent);
            })
            .ok();
        }));
    }
}

impl Render for SemanticSearch {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let current = self
            .columns
            .iter()
            .find(|(column, _, _)| *column == self.column)
            .map(|(_, name, dims)| format!("{name} · {dims}d"))
            .unwrap_or_default();
        let picker = (self.columns.len() > 1).then(|| {
            Select::new("semantic-column", current.clone())
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Outlined)
                .options(self.columns.iter().map(|(column, name, dims)| {
                    let weak = weak.clone();
                    let column = *column;
                    SelectOption::new(format!("{name} · {dims}d")).on_select(move |_, cx| {
                        weak.update(cx, |this, cx| {
                            this.column = column;
                            cx.notify();
                        })
                        .ok();
                    })
                }))
        });
        let model = settings::AiStore::global(cx)
            .map(|store| {
                let store = store.read(cx);
                format!(
                    "{} · {}",
                    store.embedding_provider().label(),
                    store.embedding_model()
                )
            })
            .unwrap_or_default();
        div()
            .id("semantic-search")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if !this.busy {
                    cx.emit(DismissEvent)
                }
            }))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(DismissEvent);
                }
            }))
            .child(
                Popover::new()
                    .title(if picker.is_some() {
                        String::from(t("Semantic search"))
                    } else {
                        ui::tf("Semantic search · {}", &[&current])
                    })
                    .width(px(420.))
                    .child(
                        v_flex()
                            .gap_2()
                            .children(picker)
                            .child(self.input.clone())
                            .child(
                                h_flex()
                                    .gap_2()
                                    .when(self.busy, |this| {
                                        this.child(
                                            ui::Spinner::new()
                                                .id("semantic-spinner")
                                                .size(IconSize::XSmall),
                                        )
                                    })
                                    .child(
                                        Label::new(match &self.error {
                                            Some(error) => error.clone(),
                                            None if self.busy => t("Embedding the text…").into(),
                                            None => SharedString::from(ui::tf(
                                                "Enter to search · {}",
                                                &[&model],
                                            )),
                                        })
                                        .size(LabelSize::XSmall)
                                        .color(
                                            if self.error.is_some() {
                                                Color::Danger
                                            } else {
                                                Color::Muted
                                            },
                                        ),
                                    ),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    #[test]
    fn parses_text_and_mariadb_bytes() {
        let text = Value::Text(Cow::Borrowed("[0.5, -1, 2e-3]"));
        assert_eq!(parse_vector(&text).unwrap().values, vec![0.5, -1.0, 0.002]);
        let bytes = [0.9f32, 0.1]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let hex = Value::Text(Cow::Owned(format!("0x{bytes} (8 bytes)")));
        let parsed = parse_vector(&hex).unwrap();
        assert!(parsed.complete());
        assert_eq!(vector_label(&parsed), "[0.9, 0.1]");
        let preview = Value::Text(Cow::Owned(format!("0x{bytes}… (1536 bytes)")));
        let parsed = parse_vector(&preview).unwrap();
        assert!(!parsed.complete());
        assert_eq!(vector_label(&parsed), "[0.9, 0.1, …] 384d");
    }

    #[test]
    fn similar_rows_sql_per_engine() {
        let sql = similar_sql(DriverKind::MariaDb, "`docs`", "emb", "[1,0]").unwrap();
        assert!(sql.contains("VEC_DISTANCE_COSINE(`emb`, VEC_FromText('[1,0]'))"));
        assert!(similar_sql(DriverKind::Sqlite, "t", "v", "[1]").is_none());
    }
}
