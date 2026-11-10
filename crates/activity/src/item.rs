use std::{ops::Range, sync::Arc, time::Duration};

use actions::workspace::OpenSql;
use domain::{ConnectionId, DriverKind, Environment, ResultSet};
use gpui::{
    ClipboardItem, EventEmitter, FocusHandle, Focusable, Task, UniformListScrollHandle,
    uniform_list,
};
use session::{
    Session,
    activity::{
        Activity, activity_query, blocking_query, cancel_sql, duration_label, kill_sql,
        merge_blocking, parse_activity,
    },
    db::{CancelToken, ExecuteOptions, StatementOutcome},
};
use ui::{EmptyState, Spinner, Switch, TextInputEvent, prelude::*};
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

const REFRESH_EVERY: Duration = Duration::from_secs(3);
const MAX_SESSIONS: usize = 2_000;
const SLOW_SECONDS: f64 = 30.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stop {
    Cancel,
    Kill,
}

pub struct ActivityItem {
    connection: ConnectionId,
    driver: DriverKind,
    sessions: Vec<Activity>,
    visible: Vec<usize>,
    selected: Option<String>,
    filter: Entity<TextInput>,
    active_only: bool,
    auto_refresh: bool,
    loaded: bool,
    loading: bool,
    stopping: bool,
    confirm: Option<(String, Stop)>,
    error: Option<SharedString>,
    notice: Option<SharedString>,
    load_task: Option<Task<()>>,
    stop_task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _ticker: Task<()>,
}

impl EventEmitter<ItemEvent> for ActivityItem {}

impl Focusable for ActivityItem {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn first_rows(outcomes: &[StatementOutcome]) -> Result<Arc<dyn ResultSet>, String> {
    if let Some(error) = outcomes.iter().find_map(|outcome| outcome.error()) {
        return Err(error.to_string());
    }
    outcomes
        .iter()
        .find_map(StatementOutcome::rows)
        .map(|rows| rows.clone() as Arc<dyn ResultSet>)
        .ok_or_else(|| String::from(t("The server returned no session list")))
}

fn matches(session: &Activity, needle: &str) -> bool {
    needle.is_empty()
        || [
            &session.id,
            &session.user,
            &session.database,
            &session.client,
            &session.state,
            &session.query,
        ]
        .iter()
        .any(|field| field.to_lowercase().contains(needle))
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl ActivityItem {
    pub fn key(connection: ConnectionId) -> SharedString {
        SharedString::from(format!("activity:{}", connection.0))
    }

    pub fn new(connection: ConnectionId, driver: DriverKind, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            TextInput::new(cx)
                .compact()
                .icon(IconName::Search)
                .placeholder(t("Filter sessions"))
        });
        cx.subscribe(&filter, |this, _, event: &TextInputEvent, cx| {
            if *event == TextInputEvent::Changed {
                this.refilter(cx);
            }
        })
        .detach();
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH_EVERY).await;
                let alive = this.update(cx, |this, cx| {
                    if this.auto_refresh && !this.loading && !this.stopping {
                        this.reload(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            connection,
            driver,
            sessions: Vec::new(),
            visible: Vec::new(),
            selected: None,
            filter,
            active_only: false,
            auto_refresh: true,
            loaded: false,
            loading: false,
            stopping: false,
            confirm: None,
            error: None,
            notice: None,
            load_task: None,
            stop_task: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _ticker: ticker,
        };
        this.reload(cx);
        this
    }

    fn connection_name(&self, cx: &App) -> SharedString {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| SharedString::from(connection.name.to_string()))
            .unwrap_or_default()
    }

    fn guard(&self, cx: &App) -> (bool, bool) {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map_or((true, false), |connection| {
                (
                    connection.read_only,
                    connection.environment == Environment::Production,
                )
            })
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let needle = self.filter.read(cx).text().trim().to_lowercase();
        self.visible = self
            .sessions
            .iter()
            .enumerate()
            .filter(|(_, session)| !self.active_only || session.is_active())
            .filter(|(_, session)| matches(session, &needle))
            .map(|(index, _)| index)
            .collect();
        cx.notify();
    }

    fn run(
        &self,
        sql: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<StatementOutcome>, String>> {
        let connection = self.connection;
        let task = Session::global(cx).update(cx, |session, cx| {
            session.execute_untracked(
                connection,
                sql,
                ExecuteOptions::default().with_row_limit(Some(MAX_SESSIONS)),
                CancelToken::new(),
                cx,
            )
        });
        cx.background_spawn(async move { task.await.map_err(|error| error.to_string()) })
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(query) = activity_query(self.driver) else {
            return;
        };
        self.loading = true;
        let sessions = self.run(query.to_string(), cx);
        let blocking = blocking_query(self.driver).map(|query| self.run(query.to_string(), cx));
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let result = sessions.await.and_then(|outcomes| first_rows(&outcomes));
            let waits = match blocking {
                Some(blocking) => blocking
                    .await
                    .ok()
                    .and_then(|outcomes| first_rows(&outcomes).ok()),
                None => None,
            };
            this.update(cx, |this, cx| {
                this.loading = false;
                this.loaded = true;
                match result {
                    Ok(rows) => {
                        let mut sessions = parse_activity(rows.as_ref());
                        if let Some(waits) = waits {
                            merge_blocking(&mut sessions, waits.as_ref());
                        }
                        this.sessions = sessions;
                        this.error = None;
                        if let Some(selected) = &this.selected
                            && !this.sessions.iter().any(|session| session.id == *selected)
                        {
                            this.selected = None;
                            this.confirm = None;
                        }
                    }
                    Err(error) => {
                        this.error = Some(error.into());
                        this.auto_refresh = false;
                    }
                }
                this.refilter(cx);
                cx.emit(ItemEvent::UpdateTab);
            })
            .ok();
        }));
        cx.notify();
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected.as_ref() != Some(&id) {
            self.confirm = None;
            self.notice = None;
        }
        self.selected = Some(id);
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        let current = self.selected.as_ref().and_then(|id| {
            self.visible
                .iter()
                .position(|index| self.sessions[*index].id == *id)
        });
        let last = self.visible.len() - 1;
        let next = match current {
            Some(row) => row.saturating_add_signed(delta).min(last),
            None if delta < 0 => last,
            None => 0,
        };
        let id = self.sessions[self.visible[next]].id.clone();
        self.scroll.scroll_to_item(next, gpui::ScrollStrategy::Top);
        self.select(id, cx);
    }

    fn handle_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.filter.read(cx).is_focused(window) {
            if event.keystroke.key == "escape" {
                window.focus(&self.focus_handle);
                cx.stop_propagation();
            }
            return;
        }
        let selected = self.selected.clone();
        match event.keystroke.key.as_str() {
            "up" => self.move_selection(-1, cx),
            "down" => self.move_selection(1, cx),
            "escape" if self.confirm.is_some() => {
                self.confirm = None;
                cx.notify();
            }
            "delete" => {
                let own = self.selected_session().is_none_or(|session| session.own);
                if let Some(id) = selected.filter(|_| !own) {
                    self.stop(id, Stop::Kill, cx);
                }
            }
            "f5" => self.reload(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn selected_session(&self) -> Option<&Activity> {
        let id = self.selected.as_ref()?;
        self.sessions.iter().find(|session| session.id == *id)
    }

    fn stop(&mut self, id: String, kind: Stop, cx: &mut Context<Self>) {
        let (read_only, _) = self.guard(cx);
        if read_only || self.stopping {
            return;
        }
        if self.confirm.as_ref() != Some(&(id.clone(), kind)) {
            self.confirm = Some((id, kind));
            self.notice = None;
            cx.notify();
            return;
        }
        self.confirm = None;
        let sql = match kind {
            Stop::Cancel => cancel_sql(self.driver, &id),
            Stop::Kill => kill_sql(self.driver, &id),
        };
        let Some(sql) = sql else {
            return;
        };
        self.stopping = true;
        let run = self.run(sql, cx);
        self.stop_task = Some(cx.spawn(async move |this, cx| {
            let result = run.await.and_then(|outcomes| {
                match outcomes.iter().find_map(|outcome| outcome.error()) {
                    Some(error) => Err(error.to_string()),
                    None => Ok(()),
                }
            });
            this.update(cx, |this, cx| {
                this.stopping = false;
                match result {
                    Ok(()) => {
                        this.error = None;
                        this.notice = Some(
                            match kind {
                                Stop::Cancel => tf("Asked session {} to cancel its query", &[&id]),
                                Stop::Kill => tf("Session {} was closed", &[&id]),
                            }
                            .into(),
                        );
                    }
                    Err(error) => this.error = Some(error.into()),
                }
                this.reload(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    fn summary(&self) -> String {
        let active = self
            .sessions
            .iter()
            .filter(|session| session.is_active())
            .count();
        let blocked = self
            .sessions
            .iter()
            .filter(|session| !session.blocked_by.is_empty())
            .count();
        let mut text = tf("{} sessions · {} active", &[&self.sessions.len(), &active]);
        if blocked > 0 {
            text.push_str(" · ");
            text.push_str(&tf("{} blocked", &[&blocked]));
        }
        text
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        h_flex()
            .w_full()
            .flex_none()
            .h(rems_from_px(44.))
            .px_4()
            .gap_3()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                div()
                    .w(rems_from_px(240.))
                    .flex_none()
                    .child(self.filter.clone()),
            )
            .child(
                Switch::new("activity-active", self.active_only)
                    .label(t("Active only"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_only = !this.active_only;
                        this.refilter(cx);
                    })),
            )
            .child(
                Switch::new("activity-auto", self.auto_refresh)
                    .label(t("Refresh every 3 s"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.auto_refresh = !this.auto_refresh;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                Label::new(self.summary())
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                IconButton::new("activity-refresh", IconName::Refresh)
                    .size(ButtonSize::Compact)
                    .disabled(self.loading)
                    .tooltip(t("Refresh"))
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            )
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = cx.theme().colors;
        range
            .filter_map(|row| {
                let session = self.sessions.get(*self.visible.get(row)?)?;
                let id = session.id.clone();
                let selected = self.selected.as_ref() == Some(&id);
                let blocked = !session.blocked_by.is_empty();
                let slow =
                    session.is_active() && session.seconds.is_some_and(|s| s >= SLOW_SECONDS);
                let state_color = if blocked {
                    Color::Warning
                } else if session.is_active() {
                    Color::Success
                } else {
                    Color::Muted
                };
                let cell = |width: f32, text: String, color: Color| {
                    div().w(rems_from_px(width)).flex_none().pr_2().child(
                        Label::new(text)
                            .size(LabelSize::Small)
                            .mono()
                            .color(color)
                            .truncate(),
                    )
                };
                Some(
                    h_flex()
                        .id(("activity-row", row))
                        .w_full()
                        .h(rems_from_px(28.))
                        .px_4()
                        .border_b_1()
                        .border_color(colors.border_variant.opacity(0.4))
                        .cursor_pointer()
                        .when(selected, |this| this.bg(colors.element_selected))
                        .hover(|this| this.bg(colors.element_hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.select(id.clone(), cx)))
                        .child(cell(
                            COLUMNS[0].1,
                            if session.own {
                                format!("{} ●", session.id)
                            } else {
                                session.id.clone()
                            },
                            Color::Default,
                        ))
                        .child(cell(COLUMNS[1].1, session.user.clone(), Color::Default))
                        .child(cell(COLUMNS[2].1, session.database.clone(), Color::Muted))
                        .child(cell(COLUMNS[3].1, session.state.clone(), state_color))
                        .child(cell(
                            COLUMNS[4].1,
                            session.seconds.map(duration_label).unwrap_or_default(),
                            if slow { Color::Warning } else { Color::Default },
                        ))
                        .child(cell(
                            COLUMNS[5].1,
                            session.blocked_by.join(", "),
                            Color::Warning,
                        ))
                        .child(cell(COLUMNS[6].1, session.client.clone(), Color::Muted))
                        .child(
                            div().flex_1().min_w_0().child(
                                Label::new(one_line(&session.query))
                                    .size(LabelSize::Small)
                                    .mono()
                                    .truncate(),
                            ),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn render_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let header = h_flex()
            .w_full()
            .flex_none()
            .h(rems_from_px(30.))
            .px_4()
            .border_b_1()
            .border_color(colors.border_variant)
            .children(COLUMNS.iter().map(|(title, width)| {
                div().w(rems_from_px(*width)).flex_none().pr_2().child(
                    Label::new(t(title))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted)
                        .truncate(),
                )
            }))
            .child(
                Label::new(t("Query"))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            );
        let body = if self.visible.is_empty() {
            div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(
                    IconName::Activity,
                    t("No sessions match"),
                    t("Change the filter or turn off Active only."),
                ))
                .into_any_element()
        } else {
            uniform_list(
                "activity-rows",
                self.visible.len(),
                cx.processor(|this, range: Range<usize>, _, cx| this.render_rows(range, cx)),
            )
            .track_scroll(self.scroll.clone())
            .flex_1()
            .min_h_0()
            .into_any_element()
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let session = self.selected_session()?.clone();
        let colors = cx.theme().colors;
        let (read_only, production) = self.guard(cx);
        let can_cancel = cancel_sql(self.driver, &session.id).is_some();
        let can_kill = kill_sql(self.driver, &session.id).is_some();
        let locked = read_only || session.own || self.stopping;
        let confirming = |kind: Stop| self.confirm.as_ref() == Some(&(session.id.clone(), kind));
        let mut facts = vec![tf("Session {}", &[&session.id])];
        if session.own {
            facts.push(String::from(t("this is Cryo's own session")));
        }
        if !session.wait.is_empty() {
            facts.push(tf("waiting on {}", &[&session.wait]));
        }
        if !session.blocked_by.is_empty() {
            facts.push(tf("blocked by {}", &[&session.blocked_by.join(", ")]));
        }
        if read_only {
            facts.push(String::from(t(
                "read-only connection, sessions can't be stopped",
            )));
        } else if production {
            facts.push(String::from(t("production")));
        }
        let query = session.query.clone();
        let copy_query = query.clone();
        let open_query = query.clone();
        let connection = self.connection;
        let cancel_id = session.id.clone();
        let kill_id = session.id.clone();
        let blockers = session.blocked_by.clone();
        Some(
            v_flex()
                .w_full()
                .flex_none()
                .p_3()
                .gap_2()
                .border_t_1()
                .border_color(colors.border_variant)
                .bg(ui::chrome_background(cx))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Label::new(facts.join(" · "))
                                .size(LabelSize::Small)
                                .color(if session.blocked_by.is_empty() {
                                    Color::Muted
                                } else {
                                    Color::Warning
                                })
                                .truncate(),
                        )
                        .child(div().flex_1())
                        .children(blockers.into_iter().take(3).map(|blocker| {
                            let target = blocker.clone();
                            Button::new(
                                SharedString::from(format!("activity-blocker-{blocker}")),
                                tf("Go to {}", &[&blocker]),
                            )
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.select(target.clone(), cx)),
                            )
                        })),
                )
                .child(
                    div()
                        .id("activity-query")
                        .w_full()
                        .max_h(rems_from_px(140.))
                        .overflow_y_scroll()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(colors.border_variant)
                        .bg(colors.editor)
                        .child(if query.is_empty() {
                            Label::new(t("No statement"))
                                .size(LabelSize::Small)
                                .color(Color::Placeholder)
                        } else {
                            Label::new(query).size(LabelSize::Small).mono()
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .children(self.error.clone().map(|error| {
                            Label::new(error)
                                .size(LabelSize::Small)
                                .color(Color::Danger)
                                .truncate()
                        }))
                        .children(self.notice.clone().map(|notice| {
                            Label::new(notice)
                                .size(LabelSize::Small)
                                .color(Color::Success)
                        }))
                        .child(div().flex_1())
                        .child(
                            Button::new("activity-copy", t("Copy query"))
                                .icon(IconName::Copy)
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Ghost)
                                .disabled(copy_query.is_empty())
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_query.clone(),
                                    ));
                                }),
                        )
                        .child(
                            Button::new("activity-open", t("Open in editor"))
                                .icon(IconName::FilePlus)
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Ghost)
                                .disabled(open_query.is_empty())
                                .on_click(move |_, window, cx| {
                                    window.dispatch_action(
                                        Box::new(OpenSql {
                                            connection: Some(connection),
                                            title: SharedString::from("session-query.sql"),
                                            sql: SharedString::from(open_query.clone()),
                                        }),
                                        cx,
                                    );
                                }),
                        )
                        .when(can_cancel, |this| {
                            this.child(
                                Button::new(
                                    "activity-cancel",
                                    if confirming(Stop::Cancel) {
                                        t("Click again to cancel the query")
                                    } else {
                                        t("Cancel query")
                                    },
                                )
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Outlined)
                                .disabled(locked || !session.is_active())
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.stop(cancel_id.clone(), Stop::Cancel, cx)
                                    },
                                )),
                            )
                        })
                        .when(can_kill, |this| {
                            this.child(
                                Button::new(
                                    "activity-kill",
                                    if confirming(Stop::Kill) {
                                        t("Click again to close the session")
                                    } else {
                                        t("Kill session")
                                    },
                                )
                                .icon(IconName::Power)
                                .size(ButtonSize::Compact)
                                .style(if confirming(Stop::Kill) {
                                    ButtonStyle::Filled
                                } else {
                                    ButtonStyle::Outlined
                                })
                                .disabled(locked)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.stop(kill_id.clone(), Stop::Kill, cx)
                                    },
                                )),
                            )
                        }),
                ),
        )
    }
}

const COLUMNS: [(&str, f32); 7] = [
    ("ID", 90.),
    ("User", 120.),
    ("Database", 120.),
    ("State", 150.),
    ("Time", 90.),
    ("Blocked by", 100.),
    ("Client", 200.),
];

impl Render for ActivityItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let body = if !self.loaded {
            h_flex()
                .size_full()
                .justify_center()
                .items_center()
                .gap_2()
                .child(Spinner::new().id("activity-loading").size(IconSize::Small))
                .child(Label::new(t("Reading sessions…")).color(Color::Muted))
                .into_any_element()
        } else if self.sessions.is_empty() && self.error.is_some() {
            div()
                .p_6()
                .child(EmptyState::new(
                    IconName::AlertTriangle,
                    t("Couldn't read the sessions"),
                    self.error.clone().unwrap_or_default(),
                ))
                .into_any_element()
        } else {
            let failure = self
                .error
                .clone()
                .filter(|_| self.selected_session().is_none());
            v_flex()
                .size_full()
                .child(self.render_toolbar(cx))
                .children(failure.map(|error| {
                    div().px_4().py_1().child(
                        Label::new(error)
                            .size(LabelSize::Small)
                            .color(Color::Danger)
                            .truncate(),
                    )
                }))
                .child(self.render_table(cx))
                .children(self.render_detail(cx))
                .into_any_element()
        };
        div()
            .id("activity")
            .key_context("ServerActivity")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key))
            .on_action(cx.listener(|this, _: &actions::query::CancelQuery, _, cx| {
                let target = this
                    .selected_session()
                    .filter(|session| !session.own && session.is_active())
                    .map(|session| session.id.clone());
                if let Some(id) = target {
                    this.stop(id, Stop::Cancel, cx);
                }
            }))
            .size_full()
            .bg(colors.background)
            .child(body)
    }
}

impl Item for ActivityItem {
    fn tab_content(&self, cx: &App) -> TabContent {
        TabContent::new(tf("{} · activity", &[&self.connection_name(cx)]))
            .icon(IconName::Activity, Color::Accent)
    }

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        Some(Self::key(self.connection))
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        Some(self.connection)
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus {
            language: Some(SharedString::from(t("Activity"))),
            rows: Some(self.sessions.len()),
            state: self.stopping.then(|| ItemState::busy(t("Stopping…"))),
            ..ItemStatus::default()
        }
    }
}
