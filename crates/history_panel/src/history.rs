use std::rc::Rc;

use actions::menu::Cancel;
use domain::{ConnectionId, HistoryDay};
use gpui::{
    EventEmitter, FocusHandle, Focusable, ListAlignment, ListOffset, ListState, Subscription,
    WeakEntity, list,
};
use session::{HistoryStore, Session};
use ui::{DriverMarkSize, EmptyState, SectionHeader, prelude::*};
use workspace::PanelEvent;

use crate::{
    menu::{clear_menu, entry_menu, header_menu},
    ops::{copy_text, open_action},
    rows::{self, EntryRow, Filters, Row, StatusFilter, duration_text, rows_text},
};

const HEADER_HEIGHT: Pixels = px(28.);

pub struct HistoryPanel {
    store: Entity<HistoryStore>,
    session: Entity<Session>,
    input: Entity<TextInput>,
    filters: Filters,
    collapsed: Vec<HistoryDay>,
    rows: Rc<[Row]>,
    total: usize,
    selected: Option<u32>,
    list: ListState,
    focus_handle: FocusHandle,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<PanelEvent> for HistoryPanel {}

impl Focusable for HistoryPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HistoryPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let store = HistoryStore::global(cx);
        let session = Session::global(cx);
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Filter statements, errors, connections…")
                .icon(IconName::ListFilter)
                .compact()
        });
        let observe_store = cx.observe(&store, |this, _, cx| this.rebuild(true, cx));
        let observe_session = cx.observe(&session, |this, _, cx| this.rebuild(true, cx));
        let subscribe_input = cx.subscribe(&input, |this, input, event, cx| match event {
            TextInputEvent::Changed => {
                this.filters.query = input.read(cx).text().trim().to_lowercase();
                this.rebuild(false, cx);
            }
            TextInputEvent::Submitted => this.open_first(cx),
        });
        let list = ListState::new(0, ListAlignment::Top, px(240.));
        let weak = cx.entity().downgrade();
        list.set_scroll_handler(move |_, _, cx| {
            weak.update(cx, |_, cx| cx.notify()).ok();
        });
        let mut panel = Self {
            store,
            session,
            input,
            filters: Filters::default(),
            collapsed: Vec::new(),
            rows: Rc::from([]),
            total: 0,
            selected: None,
            list,
            focus_handle: cx.focus_handle(),
            _subscriptions: [observe_store, observe_session, subscribe_input],
        };
        panel.rebuild(false, cx);
        panel
    }

    pub fn focus_input(&self, window: &mut Window, cx: &App) {
        self.input.read(cx).focus(window);
    }

    fn rebuild(&mut self, keep_scroll: bool, cx: &mut Context<Self>) {
        let entries = self.store.read(cx).entries();
        let connections = self.session.read(cx).connections();
        let (rows, total) = rows::build(entries, connections, &self.filters, &self.collapsed);
        let top = self.list.logical_scroll_top();
        self.total = total;
        self.rows = rows.into();
        self.list.reset(self.rows.len());
        if keep_scroll && top.item_ix < self.rows.len() {
            self.list.scroll_to(top);
        }
        cx.notify();
    }

    pub(crate) fn toggle_day(&mut self, day: HistoryDay, cx: &mut Context<Self>) {
        if let Some(ix) = self.collapsed.iter().position(|current| *current == day) {
            self.collapsed.remove(ix);
        } else {
            self.collapsed.push(day);
        }
        self.rebuild(true, cx);
    }

    pub(crate) fn set_all_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        self.collapsed = if collapsed {
            HistoryDay::ALL.to_vec()
        } else {
            Vec::new()
        };
        self.rebuild(false, cx);
    }

    fn set_status(&mut self, status: StatusFilter, cx: &mut Context<Self>) {
        self.filters.status = status;
        self.rebuild(false, cx);
    }

    fn set_connection(&mut self, connection: Option<ConnectionId>, cx: &mut Context<Self>) {
        self.filters.connection = connection;
        self.rebuild(false, cx);
    }

    fn reset_filters(&mut self, cx: &mut Context<Self>) {
        self.filters.status = StatusFilter::All;
        self.filters.connection = None;
        self.collapsed.clear();
        self.input.update(cx, |input, cx| input.clear(cx));
        self.rebuild(false, cx);
    }

    fn open_first(&mut self, cx: &mut Context<Self>) {
        let first = self.rows.iter().find_map(|row| match row {
            Row::Entry(entry) => Some(entry.clone()),
            Row::Header { .. } => None,
        });
        if let Some(entry) = first {
            self.selected = Some(entry.entry.id);
            let action = open_action(&entry);
            cx.defer(move |cx| cx.dispatch_action(action.as_ref()));
            cx.notify();
        }
    }

    fn cancel(&mut self, _: &Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).is_empty() {
            cx.propagate();
            return;
        }
        self.input.update(cx, |input, cx| input.clear(cx));
    }

    fn sticky_day(&self) -> Option<(HistoryDay, usize, bool)> {
        let ListOffset {
            item_ix,
            offset_in_item,
        } = self.list.logical_scroll_top();
        if item_ix == 0 && offset_in_item <= px(0.) {
            return None;
        }
        if matches!(self.rows.get(item_ix), Some(Row::Header { .. })) && offset_in_item <= px(0.) {
            return None;
        }
        self.rows[..=item_ix.min(self.rows.len().saturating_sub(1))]
            .iter()
            .rev()
            .find_map(|row| match row {
                Row::Header {
                    day,
                    count,
                    collapsed,
                } => Some((*day, *count, *collapsed)),
                Row::Entry(_) => None,
            })
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let all_collapsed = self.collapsed.len() == HistoryDay::ALL.len();
        SectionHeader::new("HISTORY")
            .action(
                IconButton::new(
                    "history-collapse-all",
                    if all_collapsed {
                        IconName::Maximize2
                    } else {
                        IconName::Minimize2
                    },
                )
                .size(ButtonSize::Compact)
                .tooltip(if all_collapsed {
                    "Expand all days"
                } else {
                    "Collapse all days"
                })
                .on_click(
                    cx.listener(move |this, _, _, cx| this.set_all_collapsed(!all_collapsed, cx)),
                ),
            )
            .action(
                IconButton::new("history-reset", IconName::RotateCcw)
                    .size(ButtonSize::Compact)
                    .disabled(!self.filters.is_active() && self.collapsed.is_empty())
                    .tooltip("Reset filters")
                    .on_click(cx.listener(|this, _, _, cx| this.reset_filters(cx))),
            )
    }

    fn render_filters(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let session = self.session.read(cx);
        let entries = self.store.read(cx).entries();
        let failed = entries
            .iter()
            .filter(|entry| entry.status != domain::ExecutionStatus::Success)
            .count();
        let current = self
            .filters
            .connection
            .and_then(|id| session.connection(id))
            .map_or(SharedString::from("All connections"), |connection| {
                SharedString::from(&connection.name)
            });
        let weak = cx.entity().downgrade();
        let all = {
            let weak = weak.clone();
            SelectOption::new("All connections")
                .icon(IconName::Database)
                .selected(self.filters.connection.is_none())
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| this.set_connection(None, cx))
                        .ok();
                })
        };
        let options: Vec<SelectOption> = std::iter::once(all)
            .chain(session.connections().iter().map(|connection| {
                let id = connection.id;
                let weak = weak.clone();
                let count = entries
                    .iter()
                    .filter(|entry| entry.connection == id)
                    .count();
                SelectOption::new(SharedString::from(&connection.name))
                    .detail(format!("{count}"))
                    .selected(self.filters.connection == Some(id))
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| this.set_connection(Some(id), cx))
                            .ok();
                    })
            }))
            .collect();
        let selected = StatusFilter::ALL
            .iter()
            .position(|status| *status == self.filters.status)
            .unwrap_or(0);
        let status_weak = weak.clone();
        let input = self.input.clone();

        v_flex()
            .flex_none()
            .px_2()
            .pb_2()
            .gap_2()
            .child(
                div()
                    .id("history-input")
                    .child(self.input.clone())
                    .context_menu(move |menu, _, cx| {
                        let text = SharedString::from(input.read(cx).text().to_string());
                        let clear = input.clone();
                        menu.header("Filter")
                            .entry("Clear filter", Some(IconName::Close), move |_, cx| {
                                clear.update(cx, |input, cx| input.clear(cx))
                            })
                            .entry("Copy filter text", Some(IconName::Copy), move |_, cx| {
                                copy_text("Filter copied", text.clone(), cx)
                            })
                    }),
            )
            .child(
                SegmentedControl::new("history-status")
                    .option(StatusFilter::All.label(), Some(IconName::History))
                    .option(StatusFilter::Success.label(), Some(IconName::CheckCircle))
                    .option(format!("Failed {failed}"), Some(IconName::XCircle))
                    .selected(selected)
                    .size(ButtonSize::Compact)
                    .full_width()
                    .on_select(move |ix, _, cx| {
                        let status = StatusFilter::ALL
                            .get(ix)
                            .copied()
                            .unwrap_or(StatusFilter::All);
                        status_weak
                            .update(cx, |this, cx| this.set_status(status, cx))
                            .ok();
                    }),
            )
            .child(
                Select::new("history-connection", current)
                    .icon(IconName::Database)
                    .size(ButtonSize::Compact)
                    .full_width()
                    .options(options),
            )
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.rows.is_empty() {
            let (title, description) = if self.store.read(cx).entries().is_empty() {
                (
                    "No history yet",
                    "Statements you run appear here, newest first.",
                )
            } else {
                (
                    "No matching statements",
                    "Try another filter or reset the status and connection.",
                )
            };
            return div()
                .flex_1()
                .p_4()
                .child(EmptyState::new(IconName::History, title, description))
                .into_any_element();
        }

        let rows = self.rows.clone();
        let weak = cx.entity().downgrade();
        let selected = self.selected;
        let sticky = self
            .sticky_day()
            .map(|(day, count, collapsed)| render_day(day, count, collapsed, true, &weak, cx));

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                list(self.list.clone(), move |ix, _window, cx| {
                    match rows.get(ix) {
                        Some(Row::Header {
                            day,
                            count,
                            collapsed,
                        }) => render_day(*day, *count, *collapsed, false, &weak, cx),
                        Some(Row::Entry(row)) => render_entry(row, selected, &weak, cx),
                        None => div().into_any_element(),
                    }
                })
                .size_full(),
            )
            .children(
                sticky.map(|header| div().absolute().top_0().left_0().right_0().child(header)),
            )
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let count = self.store.read(cx).entries().len();
        let colors = &cx.theme().colors;
        let text = if self.total == count {
            format!("{count} statements")
        } else {
            format!("{} of {count} statements", self.total)
        };
        h_flex()
            .w_full()
            .flex_none()
            .h(px(30.))
            .px_3()
            .gap_1()
            .border_t_1()
            .border_color(colors.border_variant)
            .child(
                div().min_w_0().child(
                    Label::new(text)
                        .size(LabelSize::XSmall)
                        .color(Color::Placeholder)
                        .truncate(),
                ),
            )
            .child(
                Label::new("\u{b7}")
                    .size(LabelSize::XSmall)
                    .color(Color::Placeholder),
            )
            .child(
                div()
                    .id("history-clear")
                    .flex_none()
                    .px_1()
                    .rounded_sm()
                    .when(count > 0, |this| {
                        this.cursor_pointer()
                            .hover(|style| style.bg(colors.element_hover))
                            .on_click(move |event, window, cx| {
                                ui::deploy_context_menu(
                                    event.position(),
                                    window,
                                    cx,
                                    move |menu, _, _| clear_menu(menu, count),
                                )
                            })
                    })
                    .child(Label::new("Clear history").size(LabelSize::XSmall).color(
                        if count > 0 {
                            Color::Danger
                        } else {
                            Color::Disabled
                        },
                    )),
            )
    }
}

fn render_day(
    day: HistoryDay,
    count: usize,
    collapsed: bool,
    sticky: bool,
    panel: &WeakEntity<HistoryPanel>,
    cx: &App,
) -> AnyElement {
    let colors = &cx.theme().colors;
    let toggle = panel.clone();
    let menu_panel = panel.clone();
    h_flex()
        .id(if sticky {
            ElementId::from(SharedString::from("history-sticky"))
        } else {
            ElementId::NamedInteger("history-day".into(), day as u64)
        })
        .w_full()
        .h(HEADER_HEIGHT)
        .px_3()
        .gap_1p5()
        .bg(colors.surface)
        .when(sticky, |this| {
            this.border_b_1().border_color(colors.border_variant)
        })
        .cursor_pointer()
        .hover(|style| style.bg(colors.element_hover))
        .child(
            Icon::new(if collapsed {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            })
            .size(IconSize::XSmall)
            .color(Color::IconMuted),
        )
        .child(
            div().flex_1().min_w_0().child(
                Label::new(day.label().to_uppercase())
                    .size(LabelSize::XSmall)
                    .semibold()
                    .color(Color::Muted),
            ),
        )
        .child(
            div()
                .flex_none()
                .child(CountBadge::new(count).color(Color::Muted)),
        )
        .on_click(move |_, _, cx| {
            toggle.update(cx, |this, cx| this.toggle_day(day, cx)).ok();
        })
        .context_menu(move |menu, _, _| header_menu(menu, day, collapsed, menu_panel.clone()))
        .into_any_element()
}

fn render_entry(
    row: &Rc<EntryRow>,
    selected: Option<u32>,
    panel: &WeakEntity<HistoryPanel>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let colors = &theme.colors;
    let id = row.entry.id;
    let is_selected = selected == Some(id);
    let (icon, icon_color) = domain_ui::execution_status_icon(row.entry.status);
    let open_row = row.clone();
    let menu_row = row.clone();
    let panel = panel.clone();
    let meta = format!(
        "{} \u{b7} {}",
        duration_text(row.entry.duration_ms),
        rows_text(row.entry.rows)
    );

    let entry = v_flex()
        .id(("history-entry", id as usize))
        .w_full()
        .my_px()
        .px_2()
        .py_1p5()
        .gap_1()
        .rounded_md()
        .cursor_pointer()
        .map(|this| {
            if is_selected {
                this.bg(colors.element_selected)
            } else {
                this.hover(|style| style.bg(colors.element_hover))
            }
        })
        .child(
            h_flex()
                .w_full()
                .gap_1p5()
                .child(Icon::new(icon).size(IconSize::Small).color(icon_color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ellipsis()
                        .font_family(theme.fonts.mono.clone())
                        .text_size(px(12.))
                        .text_color(colors.text)
                        .child(syntax::styled_line(&row.preview, &theme.syntax)),
                )
                .child(
                    div().flex_none().child(
                        Label::new(SharedString::from(&row.entry.time))
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder)
                            .mono(),
                    ),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .pl(px(20.))
                .gap_1p5()
                .children(
                    row.driver
                        .map(|driver| domain_ui::driver_mark(driver, DriverMarkSize::Small)),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(row.connection_name.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Muted)
                            .truncate(),
                    ),
                )
                .child(
                    div().flex_none().child(
                        Label::new(meta)
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder),
                    ),
                ),
        )
        .when_some(row.error.clone(), |this, error| {
            this.child(
                h_flex()
                    .w_full()
                    .pl(px(20.))
                    .gap_1()
                    .child(
                        Icon::new(IconName::AlertCircle)
                            .size(IconSize::XSmall)
                            .color(Color::Custom(colors.danger.opacity(0.75))),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(error)
                                .size(LabelSize::XSmall)
                                .color(Color::Custom(colors.danger.opacity(0.75)))
                                .truncate(),
                        ),
                    ),
            )
        })
        .on_click(move |_, window, cx| {
            panel
                .update(cx, |this, cx| {
                    this.selected = Some(id);
                    cx.notify();
                })
                .ok();
            window.dispatch_action(open_action(&open_row), cx);
        })
        .context_menu(move |menu, _, _| entry_menu(menu, &menu_row));
    div().w_full().px_1p5().child(entry).into_any_element()
}

impl Render for HistoryPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("HistoryPanel")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::cancel))
            .size_full()
            .child(self.render_header(cx))
            .child(self.render_filters(cx))
            .child(self.render_list(cx))
            .child(self.render_footer(cx))
    }
}
