use std::sync::Arc;

use actions::{query::RunQuery, workspace::OpenSql};
use domain::{ConnectionId, ResultSet, Value};
use gpui::{ClipboardItem, EventEmitter, FocusHandle, Focusable, Subscription, Task};
use session::{
    Session,
    db::{CancelToken, ExecuteOptions, StatementOutcome},
};
use ui::{ContextMenu, ContextMenuItem, EmptyState, Spinner, TextInputEvent, prelude::*};
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

use crate::model::{
    CellKind, MAX_CELLS, Notebooks, StoredCell, StoredNotebook, file_stem, markdown,
};

const ROW_LIMIT: usize = 200;
const PREVIEW_ROWS: usize = 25;
const PREVIEW_COLUMNS: usize = 20;
const CELL_CHARS: usize = 48;
const EDITOR_LINES: usize = 14;

#[derive(Clone)]
enum Outcome {
    Rows(Arc<dyn ResultSet>),
    Done(SharedString),
    Failed(SharedString),
}

struct Cell {
    key: usize,
    kind: CellKind,
    input: Entity<TextInput>,
    outcomes: Vec<Outcome>,
    running: bool,
    confirm: Option<SharedString>,
    task: Option<Task<()>>,
    _changed: Subscription,
}

pub struct NotebookItem {
    id: u32,
    name: SharedString,
    connection: Option<ConnectionId>,
    cells: Vec<Cell>,
    next_key: usize,
    queue: Vec<usize>,
    confirm_delete: bool,
    deleted: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<ItemEvent> for NotebookItem {}

impl Focusable for NotebookItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.cells.first().filter(|_| !self.deleted) {
            Some(cell) => cell.input.focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

fn cell_text(value: Value) -> (String, bool) {
    let text = match value {
        Value::Null => return (String::from("NULL"), true),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Text(text) => text.lines().next().unwrap_or_default().to_string(),
    };
    match text.char_indices().nth(CELL_CHARS) {
        Some((index, _)) => (format!("{}…", &text[..index]), false),
        None => (text, false),
    }
}

impl NotebookItem {
    pub fn key(id: u32) -> SharedString {
        SharedString::from(format!("notebook:{id}"))
    }

    pub(crate) fn new(stored: StoredNotebook, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let connection = stored
            .connection
            .map(ConnectionId)
            .filter(|id| Session::global(cx).read(cx).connection(*id).is_some());
        let mut this = Self {
            id: stored.id,
            name: SharedString::from(stored.name),
            connection,
            cells: Vec::new(),
            next_key: 0,
            queue: Vec::new(),
            confirm_delete: false,
            deleted: false,
            focus_handle: cx.focus_handle(),
        };
        let cells = if stored.cells.is_empty() {
            vec![StoredCell::default()]
        } else {
            stored.cells
        };
        for cell in cells.into_iter().take(MAX_CELLS) {
            let built = this.build_cell(cell.kind, cell.text, window, cx);
            this.cells.push(built);
        }
        cx.observe(&Session::global(cx), |_, _, cx| cx.notify())
            .detach();
        if let Some(first) = this.cells.first() {
            first.input.read(cx).focus(window);
        }
        this
    }

    fn build_cell(
        &mut self,
        kind: CellKind,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Cell {
        let input = cx.new(|cx| {
            let input = TextInput::new(cx)
                .multiline(EDITOR_LINES)
                .borderless()
                .with_text(text);
            match kind {
                CellKind::Sql => input
                    .mono()
                    .placeholder(t("SQL — Ctrl+Enter runs this cell")),
                CellKind::Note => input.placeholder(t("Write a note")),
            }
        });
        let changed = cx.subscribe_in(&input, window, |this, _, event: &TextInputEvent, _, cx| {
            if *event == TextInputEvent::Changed {
                for cell in &mut this.cells {
                    cell.confirm = None;
                }
                this.save(cx);
            }
        });
        let key = self.next_key;
        self.next_key += 1;
        Cell {
            key,
            kind,
            input,
            outcomes: Vec::new(),
            running: false,
            confirm: None,
            task: None,
            _changed: changed,
        }
    }

    fn stored(&self, cx: &App) -> StoredNotebook {
        StoredNotebook {
            id: self.id,
            name: self.name.to_string(),
            connection: self.connection.map(|id| id.0),
            cells: self
                .cells
                .iter()
                .map(|cell| StoredCell {
                    kind: cell.kind,
                    text: cell.input.read(cx).text().to_string(),
                })
                .collect(),
            updated_at: session::now_unix(),
        }
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        if !self.confirm_delete {
            self.confirm_delete = true;
            cx.notify();
            return;
        }
        let storage = Session::global(cx).read(cx).storage().clone();
        let mut all = storage.load_notebooks::<Notebooks>().value;
        all.remove(self.id);
        if let Err(error) = storage.save_notebooks(&all) {
            session::notify(
                cx,
                domain::NotificationLevel::Error,
                t("Couldn't save the notebook"),
                error.to_string(),
            );
            return;
        }
        self.deleted = true;
        self.queue.clear();
        cx.emit(ItemEvent::Close);
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.deleted {
            return;
        }
        self.confirm_delete = false;
        let storage = Session::global(cx).read(cx).storage().clone();
        let stored = self.stored(cx);
        let mut all = storage.load_notebooks::<Notebooks>().value;
        all.put(stored);
        if let Err(error) = storage.save_notebooks(&all) {
            session::notify(
                cx,
                domain::NotificationLevel::Error,
                t("Couldn't save the notebook"),
                error.to_string(),
            );
        }
        cx.notify();
    }

    fn position(&self, key: usize) -> Option<usize> {
        self.cells.iter().position(|cell| cell.key == key)
    }

    fn add_cell(
        &mut self,
        kind: CellKind,
        after: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cells.len() >= MAX_CELLS {
            return;
        }
        let cell = self.build_cell(kind, String::new(), window, cx);
        cell.input.read(cx).focus(window);
        let at = after
            .and_then(|key| self.position(key))
            .map_or(self.cells.len(), |ix| ix + 1);
        self.cells.insert(at, cell);
        self.save(cx);
    }

    fn remove_cell(&mut self, key: usize, cx: &mut Context<Self>) {
        if self.cells.len() <= 1 {
            return;
        }
        if let Some(ix) = self.position(key) {
            self.cells.remove(ix);
            self.queue.retain(|queued| *queued != key);
            self.save(cx);
        }
    }

    fn move_cell(&mut self, key: usize, up: bool, cx: &mut Context<Self>) {
        let Some(ix) = self.position(key) else {
            return;
        };
        let target = if up {
            ix.checked_sub(1)
        } else {
            (ix + 1 < self.cells.len()).then_some(ix + 1)
        };
        if let Some(target) = target {
            self.cells.swap(ix, target);
            self.save(cx);
        }
    }

    fn set_connection(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        self.connection = Some(id);
        for cell in &mut self.cells {
            cell.confirm = None;
        }
        cx.emit(ItemEvent::UpdateTab);
        self.save(cx);
    }

    fn run_cell(&mut self, key: usize, cx: &mut Context<Self>) {
        let Some(ix) = self.position(key) else {
            return;
        };
        if self.cells[ix].kind != CellKind::Sql || self.cells[ix].running {
            self.run_next(cx);
            return;
        }
        let sql = self.cells[ix].input.read(cx).text().trim().to_string();
        if sql.is_empty() {
            self.run_next(cx);
            return;
        }
        let session = Session::global(cx);
        let Some(connection) = self
            .connection
            .and_then(|id| session.read(cx).connection(id))
        else {
            self.queue.clear();
            self.cells[ix].outcomes = vec![Outcome::Failed(
                t("Choose a connection for this notebook first.").into(),
            )];
            cx.notify();
            return;
        };
        let id = connection.id;
        if let Some(reason) = query_editor::confirmation_reason(connection, &sql)
            && self.cells[ix].confirm.is_none()
        {
            self.queue.clear();
            self.cells[ix].confirm = Some(reason.into());
            cx.notify();
            return;
        }
        let cell = &mut self.cells[ix];
        cell.confirm = None;
        cell.running = true;
        cell.outcomes.clear();
        let run = session.update(cx, |session, cx| {
            let connected = session
                .connection(id)
                .is_some_and(|found| found.status == domain::ConnectionStatus::Connected);
            let connect = (!connected).then(|| session.connect(id, None, cx));
            let weak = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                if let Some(connect) = connect {
                    connect.await.map_err(|error| error.to_string())?;
                }
                weak.update(cx, |session, cx| {
                    session.execute(
                        id,
                        sql,
                        ExecuteOptions::default().with_row_limit(Some(ROW_LIMIT)),
                        CancelToken::new(),
                        cx,
                    )
                })
                .map_err(|_| String::from(t("Cryo closed the notebook")))?
                .await
                .map_err(|error| error.to_string())
            })
        });
        cell.task = Some(cx.spawn(async move |this, cx| {
            let result: Result<Vec<StatementOutcome>, String> = run.await;
            this.update(cx, |this, cx| {
                let mut failed = false;
                if let Some(ix) = this.position(key) {
                    let cell = &mut this.cells[ix];
                    cell.running = false;
                    cell.outcomes = match result {
                        Ok(outcomes) => outcomes
                            .iter()
                            .map(|outcome| {
                                if let Some(error) = outcome.error() {
                                    failed = true;
                                    Outcome::Failed(error.to_string().into())
                                } else if let Some(rows) = outcome.rows() {
                                    Outcome::Rows(rows.clone() as Arc<dyn ResultSet>)
                                } else {
                                    Outcome::Done(
                                        tf(
                                            "{} rows affected",
                                            &[&outcome.rows_affected().unwrap_or(0)],
                                        )
                                        .into(),
                                    )
                                }
                            })
                            .collect(),
                        Err(error) => {
                            failed = true;
                            vec![Outcome::Failed(error.into())]
                        }
                    };
                }
                if failed {
                    this.queue.clear();
                }
                cx.emit(ItemEvent::UpdateTab);
                cx.notify();
                this.run_next(cx);
            })
            .ok();
        }));
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    fn run_next(&mut self, cx: &mut Context<Self>) {
        if self.queue.is_empty() {
            return;
        }
        let key = self.queue.remove(0);
        self.run_cell(key, cx);
    }

    fn run_all(&mut self, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        self.queue = self
            .cells
            .iter()
            .filter(|cell| cell.kind == CellKind::Sql)
            .map(|cell| cell.key)
            .collect();
        self.run_next(cx);
    }

    fn run_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self
            .cells
            .iter()
            .find(|cell| cell.input.read(cx).is_focused(window))
            .map(|cell| cell.key);
        match focused {
            Some(key) => {
                self.queue.clear();
                self.run_cell(key, cx);
            }
            None => self.run_all(cx),
        }
    }

    fn is_running(&self) -> bool {
        self.cells.iter().any(|cell| cell.running)
    }

    fn export(&self, cx: &mut Context<Self>) {
        let stored = self.stored(cx);
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        let picked =
            cx.prompt_for_new_path(&home, Some(&format!("{}.md", file_stem(&stored.name))));
        let text = markdown(&stored);
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let target = path.clone();
            let written = cx
                .background_executor()
                .spawn(async move { std::fs::write(&target, text) })
                .await;
            cx.update(|cx| match written {
                Ok(()) => session::notify(
                    cx,
                    domain::NotificationLevel::Success,
                    t("Notebook exported"),
                    path.display().to_string(),
                ),
                Err(error) => session::notify(
                    cx,
                    domain::NotificationLevel::Error,
                    t("Couldn't export the notebook"),
                    error.to_string(),
                ),
            })
            .ok();
        })
        .detach();
    }

    fn render_rows(&self, rows: &Arc<dyn ResultSet>, cx: &App) -> AnyElement {
        let colors = cx.theme().colors;
        let columns = rows.columns().len().min(PREVIEW_COLUMNS);
        let shown = rows.row_count().min(PREVIEW_ROWS);
        let cell = |text: String, color: Color, strong: bool| {
            div().w(rems_from_px(150.)).flex_none().px_2().child(
                Label::new(text)
                    .size(LabelSize::XSmall)
                    .mono()
                    .color(color)
                    .when(strong, |label| label.medium())
                    .truncate(),
            )
        };
        let header = h_flex()
            .h(rems_from_px(24.))
            .flex_none()
            .border_b_1()
            .border_color(colors.border_variant)
            .children(
                rows.columns()
                    .iter()
                    .take(columns)
                    .map(|column| cell(column.name.to_string(), Color::Muted, true)),
            );
        let body = (0..shown).map(|row| {
            h_flex()
                .h(rems_from_px(22.))
                .flex_none()
                .children((0..columns).map(|column| {
                    let (text, null) = cell_text(rows.value(row, column));
                    cell(
                        text,
                        if null { Color::Muted } else { Color::Default },
                        false,
                    )
                }))
        });
        let total = rows.row_count();
        let mut summary = tf("{} rows", &[&total]);
        if total > shown || rows.columns().len() > columns {
            summary.push_str(" · ");
            summary.push_str(&tf("showing {} rows and {} columns", &[&shown, &columns]));
        }
        v_flex()
            .w_full()
            .child(
                div()
                    .id("notebook-rows")
                    .w_full()
                    .overflow_x_scroll()
                    .child(v_flex().child(header).children(body)),
            )
            .child(
                div().px_2().pt_1().child(
                    Label::new(summary)
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                ),
            )
            .into_any_element()
    }

    fn render_cell(&self, ix: usize, cell: &Cell, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let key = cell.key;
        let sql = cell.kind == CellKind::Sql;
        let text = cell.input.read(cx).text().to_string();
        let connection = self.connection;
        let weak = cx.entity().downgrade();
        let run_label = match (&cell.confirm, cell.running) {
            (_, true) => t("Running…"),
            (Some(_), _) => t("Run anyway"),
            _ => t("Run"),
        };
        let bar = h_flex()
            .gap_1()
            .child(
                Label::new(if sql {
                    tf("SQL {}", &[&(ix + 1)])
                } else {
                    tf("Note {}", &[&(ix + 1)])
                })
                .size(LabelSize::XSmall)
                .color(Color::Muted),
            )
            .child(div().flex_1())
            .when(cell.running, |this| {
                this.child(
                    Spinner::new()
                        .id(("notebook-spin", key))
                        .size(IconSize::XSmall),
                )
            })
            .when(sql, |this| {
                this.child(
                    Button::new(("notebook-run", key), run_label)
                        .icon(IconName::Play)
                        .size(ButtonSize::Compact)
                        .style(if cell.confirm.is_some() {
                            ButtonStyle::Filled
                        } else {
                            ButtonStyle::Ghost
                        })
                        .disabled(cell.running)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.queue.clear();
                            this.run_cell(key, cx)
                        })),
                )
            })
            .child(
                IconButton::new(("notebook-more", key), IconName::Ellipsis)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Cell actions")),
            );
        let bar = div().id(("notebook-bar", key)).child(bar).context_menu(
            move |menu: ContextMenu, _, _| {
                let act = |weak: &gpui::WeakEntity<Self>,
                           run: fn(&mut Self, usize, &mut Window, &mut Context<Self>)| {
                    let weak = weak.clone();
                    move |window: &mut Window, cx: &mut App| {
                        weak.update(cx, |this, cx| run(this, key, window, cx)).ok();
                    }
                };
                let copy = text.clone();
                let open = text.clone();
                menu.entry(
                    t("Add SQL cell below"),
                    Some(IconName::Plus),
                    act(&weak, |this, key, window, cx| {
                        this.add_cell(CellKind::Sql, Some(key), window, cx)
                    }),
                )
                .entry(
                    t("Add note below"),
                    Some(IconName::FileText),
                    act(&weak, |this, key, window, cx| {
                        this.add_cell(CellKind::Note, Some(key), window, cx)
                    }),
                )
                .separator()
                .entry(
                    t("Move up"),
                    Some(IconName::ArrowUp),
                    act(&weak, |this, key, _, cx| this.move_cell(key, true, cx)),
                )
                .entry(
                    t("Move down"),
                    Some(IconName::ArrowDown),
                    act(&weak, |this, key, _, cx| this.move_cell(key, false, cx)),
                )
                .separator()
                .entry(t("Copy"), Some(IconName::Copy), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                })
                .entry(
                    t("Open in editor"),
                    Some(IconName::FilePlus),
                    move |window, cx| {
                        window.dispatch_action(
                            Box::new(OpenSql {
                                connection,
                                title: SharedString::from("notebook-cell.sql"),
                                sql: SharedString::from(open.clone()),
                            }),
                            cx,
                        );
                    },
                )
                .separator()
                .item(
                    ContextMenuItem::new(t("Delete cell"))
                        .icon(IconName::Trash)
                        .danger()
                        .on_click(act(&weak, |this, key, _, cx| this.remove_cell(key, cx))),
                )
            },
        );
        let outcomes = cell.outcomes.iter().map(|outcome| match outcome {
            Outcome::Rows(rows) => self.render_rows(rows, cx),
            Outcome::Done(message) => Label::new(message.clone())
                .size(LabelSize::Small)
                .color(Color::Success)
                .into_any_element(),
            Outcome::Failed(message) => Label::new(message.clone())
                .size(LabelSize::Small)
                .color(Color::Danger)
                .into_any_element(),
        });
        v_flex()
            .id(("notebook-cell", key))
            .w_full()
            .p_2()
            .gap_1p5()
            .rounded_md()
            .border_1()
            .border_color(colors.border_variant)
            .bg(if sql { colors.editor } else { colors.surface })
            .child(bar)
            .child(cell.input.clone())
            .children(cell.confirm.clone().map(|reason| {
                Label::new(tf("{} — press Run anyway to go ahead.", &[&reason]))
                    .size(LabelSize::Small)
                    .color(Color::Warning)
            }))
            .children(outcomes)
            .into_any_element()
    }
}

impl Render for NotebookItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let session = Session::global(cx);
        let current = self.connection;
        let label = current
            .and_then(|id| session.read(cx).connection(id))
            .map(|connection| SharedString::from(connection.name.to_string()))
            .unwrap_or_else(|| SharedString::from(t("Choose connection")));
        let options: Vec<SelectOption> = session
            .read(cx)
            .connections()
            .iter()
            .map(|connection| {
                let weak = weak.clone();
                let id = connection.id;
                SelectOption::new(connection.name.to_string())
                    .detail(connection.driver.info().name)
                    .selected(current == Some(id))
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| this.set_connection(id, cx)).ok();
                    })
            })
            .collect();
        if self.deleted {
            return div()
                .id("notebook")
                .track_focus(&self.focus_handle)
                .size_full()
                .bg(colors.background)
                .p_6()
                .child(EmptyState::new(
                    IconName::Trash,
                    t("Notebook deleted"),
                    t("You can close this tab."),
                ))
                .into_any_element();
        }
        let others: Vec<SelectOption> = session
            .read(cx)
            .storage()
            .load_notebooks::<Notebooks>()
            .value
            .recent()
            .into_iter()
            .map(|notebook| {
                let id = notebook.id;
                SelectOption::new(notebook.name.clone())
                    .selected(id == self.id)
                    .on_select(move |window, cx| {
                        window.dispatch_action(
                            Box::new(actions::workspace::OpenNotebook { id: Some(id) }),
                            cx,
                        );
                    })
            })
            .collect();
        let running = self.is_running();
        let cells: Vec<AnyElement> = (0..self.cells.len())
            .map(|ix| {
                let cell = &self.cells[ix];
                self.render_cell(ix, cell, cx)
            })
            .collect();
        let empty = self.cells.is_empty();
        v_flex()
            .id("notebook")
            .key_context("Notebook")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &RunQuery, window, cx| this.run_focused(window, cx)))
            .size_full()
            .bg(colors.background)
            .child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .h(rems_from_px(44.))
                    .px_4()
                    .gap_2()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(
                        Select::new("notebook-connection", label)
                            .icon(IconName::Database)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Outlined)
                            .placeholder(current.is_none())
                            .disabled(running)
                            .options(options),
                    )
                    .child(
                        Select::new("notebook-list", self.name.clone())
                            .icon(IconName::FileText)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .options(others),
                    )
                    .child(
                        Button::new("notebook-run-all", t("Run all"))
                            .icon(IconName::PlayCircle)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .disabled(running)
                            .on_click(cx.listener(|this, _, _, cx| this.run_all(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("notebook-add-sql", t("SQL cell"))
                            .icon(IconName::Plus)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_cell(CellKind::Sql, None, window, cx)
                            })),
                    )
                    .child(
                        Button::new("notebook-add-note", t("Note"))
                            .icon(IconName::Plus)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_cell(CellKind::Note, None, window, cx)
                            })),
                    )
                    .child(
                        Button::new("notebook-export", t("Export…"))
                            .icon(IconName::Download)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                    )
                    .child(
                        Button::new(
                            "notebook-delete",
                            if self.confirm_delete {
                                t("Click again to delete")
                            } else {
                                t("Delete")
                            },
                        )
                        .icon(IconName::Trash)
                        .size(ButtonSize::Compact)
                        .style(if self.confirm_delete {
                            ButtonStyle::Filled
                        } else {
                            ButtonStyle::Ghost
                        })
                        .disabled(running)
                        .on_click(cx.listener(|this, _, _, cx| this.delete(cx))),
                    ),
            )
            .child(if empty {
                div()
                    .flex_1()
                    .p_6()
                    .child(EmptyState::new(
                        IconName::FileText,
                        t("Empty notebook"),
                        t("Add a SQL cell or a note to start."),
                    ))
                    .into_any_element()
            } else {
                v_flex()
                    .id("notebook-cells")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .gap_3()
                    .children(cells)
                    .into_any_element()
            })
            .into_any_element()
    }
}

impl Item for NotebookItem {
    fn tab_content(&self, _cx: &App) -> TabContent {
        TabContent::new(self.name.clone()).icon(IconName::FileText, Color::Accent)
    }

    fn can_rename(&self, _cx: &App) -> bool {
        true
    }

    fn rename(&mut self, title: SharedString, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() || title.chars().any(char::is_control) {
            return;
        }
        self.name = SharedString::from(title.chars().take(80).collect::<String>());
        cx.emit(ItemEvent::UpdateTab);
        self.save(cx);
    }

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        Some(Self::key(self.id))
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        self.connection
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus {
            language: Some(SharedString::from(t("Notebook"))),
            rows: Some(self.cells.len()),
            state: self.is_running().then(|| ItemState::busy(t("Running…"))),
            ..ItemStatus::default()
        }
    }
}
