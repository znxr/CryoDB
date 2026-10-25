use std::{collections::HashSet, ops::Range, rc::Rc, time::Duration};

use actions::{menu::Cancel, workspace::OpenTable};
use domain::{
    ConnectionId, ConnectionStatus, Environment, NotificationLevel, ObjectId, ObjectKind,
    QueryLanguage,
};
use gpui::{
    EventEmitter, FocusHandle, Focusable, Subscription, Timer, UniformListScrollHandle,
    uniform_list,
};
use session::Session;
use settings::{Density, Settings};
use ui::{DriverMarkSize, EmptyState, ListItem, StatusDot, prelude::*};
use workspace::PanelEvent;

use crate::{
    ops,
    row_menu::{RowTarget, row_menu},
    tree::{self, NodeKey, Row, RowKind, SortMode, TreeOptions},
};

const ROW_HEIGHT: Pixels = px(28.);
const COMPACT_ROW_HEIGHT: Pixels = px(24.);
const REFRESH_DELAY: Duration = Duration::from_millis(900);

fn row_height(cx: &App) -> Pixels {
    match cx
        .try_global::<Settings>()
        .map(|settings| settings.appearance.density)
    {
        Some(Density::Compact) => COMPACT_ROW_HEIGHT,
        _ => ROW_HEIGHT,
    }
}

pub struct Explorer {
    session: Entity<Session>,
    pub(crate) expanded: HashSet<NodeKey>,
    selected: Option<NodeKey>,
    rows: Rc<[Row]>,
    pub(crate) options: TreeOptions,
    matches: usize,
    pub(crate) refreshing: bool,
    pub(crate) filter: Entity<TextInput>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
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
                .placeholder("Filter objects…")
                .icon(IconName::Search)
                .compact()
        });
        let observe_session = cx.observe(&session, |this, _, cx| this.rebuild(cx));
        let subscribe_filter = cx.subscribe(&filter, |this, input, event, cx| match event {
            TextInputEvent::Changed => {
                this.options.query = input.read(cx).text().trim().to_lowercase();
                this.rebuild(cx);
            }
            TextInputEvent::Submitted => this.open_first_match(cx),
        });
        let mut this = Self {
            session,
            expanded,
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

    fn toggle(&mut self, key: NodeKey, cx: &mut Context<Self>) {
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
        self.rebuild(cx);
    }

    pub(crate) fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.clear();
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
        self.refreshing = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            Timer::after(REFRESH_DELAY).await;
            this.update(cx, |this, cx| {
                this.refreshing = false;
                this.rebuild(cx);
                let total = this.session.read(cx).connections().len();
                session::notify(
                    cx,
                    NotificationLevel::Success,
                    "Catalog refreshed",
                    format!("Schemas, tables and columns were reloaded for {total} connections."),
                );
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows.get(ix).cloned() else {
            return;
        };
        self.selected = Some(row.key);

        let connection = row.key.connection();
        self.session
            .update(cx, |session, cx| session.activate(connection, cx));

        let open = match (row.key, row.kind) {
            (NodeKey::Object(_, object), RowKind::Object(kind)) if kind.is_queryable() => {
                Some((object, kind))
            }
            _ => None,
        };

        match open {
            Some((object, kind)) if event.click_count() >= 2 => {
                self.open_object(connection, object, kind, cx);
            }
            _ if row.expandable => self.toggle(row.key, cx),
            _ => cx.notify(),
        }
    }

    fn open_object(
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

    fn row_target(&self, row: &Row, cx: &App) -> RowTarget {
        let connection = row.key.connection();
        let found = self.session.read(cx).connection(connection);
        RowTarget {
            connection,
            name: row.label.clone(),
            kind: match row.kind {
                RowKind::Connection { .. } => None,
                RowKind::Object(kind) => Some(kind),
            },
            language: found.map_or(QueryLanguage::Sql, |found| found.driver.info().language),
            environment: found.map_or(Environment::Development, |found| found.environment),
            status: found.map_or(ConnectionStatus::Disconnected, |found| found.status),
            parent: row.parent.clone(),
        }
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<ListItem> {
        range
            .filter_map(|ix| self.rows.get(ix).map(|row| self.render_row(ix, row, cx)))
            .collect()
    }

    fn render_row(&self, ix: usize, row: &Row, cx: &mut Context<Self>) -> ListItem {
        let target = self.row_target(row, cx);
        let item = ListItem::new(ix)
            .height(row_height(cx))
            .depth(row.depth)
            .toggle(row.expandable.then_some(row.expanded))
            .selected(self.selected == Some(row.key))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click_row(ix, event, window, cx)
            }))
            .context_menu(move |menu, _, _| row_menu(menu, &target));

        match row.kind {
            RowKind::Connection {
                driver,
                environment,
                status,
            } => {
                let online = matches!(
                    status,
                    ConnectionStatus::Connected | ConnectionStatus::Connecting
                );
                let id = row.key.connection();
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
                        .map(|this| match status {
                            ConnectionStatus::Connecting => this.child(
                                Spinner::new()
                                    .id(("explorer-connecting", id.0))
                                    .size(IconSize::XSmall),
                            ),
                            ConnectionStatus::Failed => this
                                .child(
                                    Button::new(("explorer-retry", id.0), "Retry")
                                        .icon(IconName::RotateCcw)
                                        .size(ButtonSize::Compact)
                                        .style(ButtonStyle::Outlined)
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            ops::connect(id, cx)
                                        }),
                                )
                                .child(StatusDot::new(domain_ui::status_color(status))),
                            _ => this.child(StatusDot::new(domain_ui::status_color(status))),
                        }),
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
                .child(Label::new(row.label.clone()).truncate().color(label_color))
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
                    "No connections",
                    "Add a connection to start browsing schemas.",
                )
            } else {
                (
                    "No matching objects",
                    "Try another name or press Escape to clear the filter.",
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

    fn render_footer(&self, cx: &App) -> impl IntoElement {
        let session = self.session.read(cx);
        let total = session.connections().len();
        let online = session
            .connections()
            .iter()
            .filter(|connection| connection.status == ConnectionStatus::Connected)
            .count();
        let left = if self.options.query.is_empty() {
            format!("{total} connections")
        } else {
            format!("{} matches", self.matches)
        };

        h_flex()
            .w_full()
            .flex_none()
            .h(px(30.))
            .px_3()
            .justify_between()
            .border_t_1()
            .border_color(cx.theme().colors.border_variant)
            .child(
                Label::new(left)
                    .size(LabelSize::XSmall)
                    .color(Color::Placeholder),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .child(StatusDot::new(Color::Success))
                    .child(
                        Label::new(format!("{online} online"))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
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
            .size_full()
            .child(self.render_header(cx))
            .child(self.render_filter(cx))
            .child(self.render_list(cx))
            .child(self.render_footer(cx))
    }
}
