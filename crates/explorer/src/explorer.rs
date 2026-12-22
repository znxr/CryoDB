use std::{collections::HashSet, ops::Range, rc::Rc};

use actions::{menu::Cancel, workspace::OpenTable};
use domain::{ConnectionId, ConnectionStatus, DriverKind, Environment, ObjectId, ObjectKind};
use gpui::{
    EventEmitter, FocusHandle, Focusable, Subscription, UniformListScrollHandle, uniform_list,
};
use session::Session;
use ui::{DriverMarkSize, EmptyState, ListItem, StatusDot, prelude::*};
use workspace::PanelEvent;

use crate::{
    ops,
    row_menu::{RowTarget, row_menu},
    tree::{self, NodeKey, Row, RowKind, SortMode, TreeOptions},
};

fn row_height(cx: &App) -> Rems {
    ui::density_rems(28., 24., cx)
}

pub struct Explorer {
    pub(crate) session: Entity<Session>,
    pub(crate) expanded: HashSet<NodeKey>,
    opened: HashSet<ConnectionId>,
    pub(crate) selected: Option<NodeKey>,
    pub(crate) rows: Rc<[Row]>,
    pub(crate) options: TreeOptions,
    matches: usize,
    pub(crate) refreshing: bool,
    pub(crate) filter: Entity<TextInput>,
    pub(crate) scroll: UniformListScrollHandle,
    pub(crate) focus_handle: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<PanelEvent> for Explorer {}

impl Focusable for Explorer {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Explorer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let session = Session::global(cx);
        let expanded = tree::default_expanded(session.read(cx).connections());
        let filter = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(t("Filter objects"))
                .icon(IconName::Search)
                .compact()
        });
        let observe_session = cx.observe(&session, |this, _, cx| this.rebuild(cx));
        let subscribe_filter = cx.subscribe(&filter, |this, input, event, cx| match event {
            TextInputEvent::Changed => {
                this.options.query = input.read(cx).text().trim().to_lowercase();
                this.options.collapsed.clear();
                this.rebuild(cx);
            }
            TextInputEvent::Submitted => this.open_first_match(cx),
        });
        let mut this = Self {
            session,
            expanded,
            opened: HashSet::new(),
            selected: None,
            rows: Rc::from([]),
            options: TreeOptions::default(),
            matches: 0,
            refreshing: false,
            filter,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscriptions: [observe_session, subscribe_filter],
        };
        this.rebuild(cx);
        this
    }

    pub(crate) fn rebuild(&mut self, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        for connection in session.connections() {
            let open = connection.status == ConnectionStatus::Connected;
            if !open {
                self.opened.remove(&connection.id);
            } else if !connection.objects.is_empty() && self.opened.insert(connection.id) {
                tree::expand_into(connection, &mut self.expanded);
            }
        }
        let rows = tree::flatten(session.connections(), &self.expanded, &self.options);
        self.matches = if self.options.query.is_empty() {
            0
        } else {
            rows.iter()
                .filter(|row| row.label.to_lowercase().contains(&self.options.query))
                .count()
        };
        self.rows = rows.into();
        cx.notify();
    }

    pub(crate) fn set_expanded(&mut self, row: &Row, expand: bool, cx: &mut Context<Self>) {
        if expand {
            if matches!(row.kind, RowKind::Object(ObjectKind::Database))
                && let Some(connection) = row.key.connection()
            {
                self.use_database(connection, row.label.to_string(), cx);
            }
            self.expanded.insert(row.key);
            self.options.collapsed.remove(&row.key);
        } else {
            self.expanded.remove(&row.key);
            self.options.collapsed.insert(row.key);
        }
        self.rebuild(cx);
    }

    pub(crate) fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.clear();
        self.options.collapsed.extend(
            self.rows
                .iter()
                .filter(|row| row.expandable)
                .map(|row| row.key),
        );
        self.rebuild(cx);
    }

    pub(crate) fn set_sort(&mut self, sort: SortMode, cx: &mut Context<Self>) {
        self.options.sort = sort;
        self.rebuild(cx);
    }

    pub(crate) fn toggle_system(&mut self, cx: &mut Context<Self>) {
        self.options.show_system = !self.options.show_system;
        self.rebuild(cx);
    }

    pub(crate) fn toggle_counts(&mut self, cx: &mut Context<Self>) {
        self.options.show_counts = !self.options.show_counts;
        self.rebuild(cx);
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            return;
        }
        let session = self.session.clone();
        let connected: Vec<_> = session
            .read(cx)
            .connections()
            .iter()
            .filter(|connection| connection.is_connected())
            .map(|connection| connection.id)
            .collect();
        if connected.is_empty() {
            self.rebuild(cx);
            return;
        }
        self.refreshing = true;
        cx.notify();
        let tasks: Vec<_> = connected
            .into_iter()
            .map(|id| session.update(cx, |session, cx| session.refresh_catalog(id, cx)))
            .collect();
        cx.spawn(async move |this, cx| {
            for task in tasks {
                let _ = task.await;
            }
            this.update(cx, |this, cx| {
                this.refreshing = false;
                this.rebuild(cx);
            })
            .ok();
        })
        .detach();
    }

    fn cancel(&mut self, _: &Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.read(cx).is_empty() {
            cx.propagate();
            return;
        }
        self.filter.update(cx, |input, cx| input.clear(cx));
    }

    fn open_first_match(&mut self, cx: &mut Context<Self>) {
        if self.options.query.is_empty() {
            return;
        }
        let found = self.rows.iter().find_map(|row| match (row.key, row.kind) {
            (NodeKey::Object(connection, object), RowKind::Object(kind))
                if kind.is_queryable()
                    && row.label.to_lowercase().contains(&self.options.query) =>
            {
                Some((row.key, connection, object, kind))
            }
            _ => None,
        });
        if let Some((key, connection, object, kind)) = found {
            self.selected = Some(key);
            self.open_object(connection, object, kind, cx);
        }
    }

    fn click_row(
        &mut self,
        ix: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows.get(ix).cloned() else {
            return;
        };
        self.selected = Some(row.key);
        window.focus(&self.focus_handle);

        let Some(connection) = row.key.connection() else {
            self.set_expanded(&row, !row.expanded, cx);
            return;
        };
        self.session
            .update(cx, |session, cx| session.activate(connection, cx));

        let open = match (row.key, row.kind) {
            (NodeKey::Object(_, object), RowKind::Object(kind)) if kind.is_queryable() => {
                Some((object, kind))
            }
            _ => None,
        };

        let offline = matches!(
            row.kind,
            RowKind::Connection {
                status: ConnectionStatus::Disconnected | ConnectionStatus::Failed,
                ..
            }
        );
        match open {
            Some((object, kind)) if event.click_count() >= 2 => {
                self.open_object(connection, object, kind, cx);
            }
            _ if offline && event.click_count() >= 2 => {
                self.expanded.insert(row.key);
                ops::connect(connection, None, cx);
            }
            _ if row.expandable => self.set_expanded(&row, !row.expanded, cx),
            _ => cx.notify(),
        }
    }

    fn use_database(&mut self, connection: ConnectionId, database: String, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let current = session
            .connection(connection)
            .and_then(|connection| connection.database.clone());
        if current.as_deref() == Some(database.as_str())
            || !session.supports_database_switch(connection)
        {
            return;
        }
        let task = self.session.update(cx, |session, cx| {
            session.switch_database(connection, database, cx)
        });
        cx.spawn(async move |_, cx| {
            if let Err(error) = task.await {
                cx.update(|cx| {
                    session::notify(
                        cx,
                        domain::NotificationLevel::Error,
                        t("Could not switch database"),
                        error.to_string(),
                    )
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn open_object(
        &mut self,
        connection: ConnectionId,
        object: ObjectId,
        kind: ObjectKind,
        cx: &mut Context<Self>,
    ) {
        let session = self.session.read(cx);
        let Some(found) = tree::find_object(session.connections(), connection, object) else {
            return;
        };
        let action = OpenTable {
            connection,
            name: SharedString::from(&found.name),
            kind,
        };
        cx.defer(move |cx| cx.dispatch_action(&action));
        cx.notify();
    }

    fn row_target(&self, row: &Row, cx: &App) -> Option<RowTarget> {
        let connection = row.key.connection()?;
        let found = self.session.read(cx).connection(connection);
        Some(RowTarget {
            connection,
            name: row.label.clone(),
            kind: match row.kind {
                RowKind::Connection { .. } | RowKind::Others => None,
                RowKind::Object(kind) => Some(kind),
            },
            driver: found.map_or(DriverKind::Postgres, |found| found.driver),
            environment: found.map_or(Environment::Development, |found| found.environment),
            status: found.map_or(ConnectionStatus::Disconnected, |found| found.status),
            parent: row.parent.clone(),
        })
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<ListItem> {
        range
            .filter_map(|ix| self.rows.get(ix).map(|row| self.render_row(ix, row, cx)))
            .collect()
    }

    fn render_row(&self, ix: usize, row: &Row, cx: &mut Context<Self>) -> ListItem {
        let target = self.row_target(row, cx);
        let explorer = cx.entity().downgrade();
        let item = ListItem::new(ix)
            .height(row_height(cx))
            .depth(row.depth)
            .toggle(row.expandable.then_some(row.expanded))
            .selected(self.selected == Some(row.key))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click_row(ix, event, window, cx)
            }))
            .when_some(target, |item, target| {
                item.context_menu(move |menu, _, cx| row_menu(menu, &target, explorer.clone(), cx))
            });

        match row.kind {
            RowKind::Others => item
                .child(
                    Label::new(row.label.clone())
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .when_some(row.detail.clone(), |item, detail| {
                    item.end_slot(
                        Label::new(detail)
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder)
                            .mono(),
                    )
                }),
            RowKind::Connection {
                driver,
                environment,
                status,
            } => {
                let online = matches!(
                    status,
                    ConnectionStatus::Connected | ConnectionStatus::Connecting
                );
                let id = row.key.connection().unwrap_or(ConnectionId(0));
                item.start_slot(
                    div()
                        .when(!online, |this| this.opacity(0.45))
                        .child(domain_ui::driver_mark(driver, DriverMarkSize::Small)),
                )
                .child(
                    Label::new(row.label.clone())
                        .medium()
                        .truncate()
                        .color(if online { Color::Default } else { Color::Muted }),
                )
                .end_slot(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .when(!online, |this| this.opacity(0.6))
                                .child(domain_ui::environment_tag(environment)),
                        )
                        .child(
                            h_flex()
                                .flex_none()
                                .w(rems_from_px(20.))
                                .justify_center()
                                .map(|this| match status {
                                    ConnectionStatus::Connecting => this.child(
                                        Spinner::new()
                                            .id(("explorer-connecting", id.0))
                                            .size(IconSize::XSmall),
                                    ),
                                    ConnectionStatus::Failed => this.child(
                                        IconButton::new(
                                            ("explorer-retry", id.0),
                                            IconName::RotateCcw,
                                        )
                                        .size(ButtonSize::Compact)
                                        .icon_color(Color::Danger)
                                        .tooltip(t("Retry"))
                                        .on_click(
                                            move |_, _, cx| {
                                                cx.stop_propagation();
                                                ops::connect(id, None, cx)
                                            },
                                        ),
                                    ),
                                    _ => {
                                        this.child(StatusDot::new(domain_ui::status_color(status)))
                                    }
                                }),
                        ),
                )
            }
            RowKind::Object(kind) => {
                let (icon, color) = domain_ui::object_icon(kind);
                let label_color = match kind {
                    _ if row.system => Color::Placeholder,
                    ObjectKind::Column | ObjectKind::Group => Color::Muted,
                    _ => Color::Default,
                };
                item.start_slot(Icon::new(icon).size(IconSize::Small).color(if row.system {
                    Color::Placeholder
                } else {
                    color
                }))
                .child(
                    Label::new(if kind == ObjectKind::Group {
                        SharedString::from(ui::translate(&row.label))
                    } else {
                        row.label.clone()
                    })
                    .truncate()
                    .color(label_color),
                )
                .when_some(row.detail.clone(), |item, detail| {
                    item.end_slot(
                        Label::new(detail)
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder)
                            .mono(),
                    )
                })
            }
        }
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.rows.is_empty() {
            let (title, description) = if self.options.query.is_empty() {
                (
                    t("No connections"),
                    t("Add a connection to start browsing schemas."),
                )
            } else {
                (
                    t("No matching objects"),
                    t("Try another name or press Escape to clear the filter."),
                )
            };
            return div()
                .flex_1()
                .p_4()
                .child(EmptyState::new(IconName::Search, title, description))
                .into_any_element();
        }
        uniform_list(
            "explorer-rows",
            self.rows.len(),
            cx.processor(|this, range: Range<usize>, _window, cx| this.render_rows(range, cx)),
        )
        .track_scroll(self.scroll.clone())
        .flex_1()
        .px_1p5()
        .into_any_element()
    }

    fn render_footer(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        if self.options.query.is_empty() {
            return None;
        }
        let label = match self.matches {
            1 => t("1 match").to_string(),
            count => tf("{} matches", &[&count]),
        };
        Some(
            h_flex()
                .w_full()
                .flex_none()
                .h(ui::panel_footer_height(cx))
                .px_3()
                .border_t_1()
                .border_color(cx.theme().colors.border_variant)
                .child(
                    Label::new(label)
                        .size(LabelSize::XSmall)
                        .color(Color::Placeholder),
                ),
        )
    }
}

impl Render for Explorer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("Explorer")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::cancel))
            .capture_action(cx.listener(Self::filter_down))
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .child(self.render_header(cx))
            .child(self.render_filter(cx))
            .child(self.render_list(cx))
            .children(self.render_footer(cx))
    }
}
