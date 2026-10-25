use std::{ops::Range, rc::Rc};

use actions::menu::Cancel;
use domain::{ConnectionId, NotificationLevel};
use gpui::{
    EventEmitter, FocusHandle, Focusable, HighlightStyle, StyledText, Subscription,
    UniformListScrollHandle, uniform_list,
};
use session::{SavedQueryStore, Session};
use ui::{DriverMarkSize, EmptyState, ListItem, SectionHeader, prelude::*};
use workspace::PanelEvent;

use crate::{
    menu::{copy_text, hit_menu, saved_menu},
    results::{self, Filters, GroupKey, Row, Scope, open_action, open_saved, short_path},
};

const ROW_HEIGHT: Pixels = px(28.);
const MAX_RECENT: usize = 8;

struct Tip {
    icon: IconName,
    text: &'static str,
    keys: &'static str,
}

const TIPS: [Tip; 4] = [
    Tip {
        icon: IconName::AtSign,
        text: "Jump to a table with @",
        keys: "Ctrl K",
    },
    Tip {
        icon: IconName::ListTree,
        text: "Browse the catalog",
        keys: "Ctrl Shift E",
    },
    Tip {
        icon: IconName::History,
        text: "Find a past statement",
        keys: "Ctrl Shift H",
    },
    Tip {
        icon: IconName::Bookmark,
        text: "Open a saved query",
        keys: "Ctrl Shift S",
    },
];

pub struct SearchPanel {
    session: Entity<Session>,
    saved: Entity<SavedQueryStore>,
    input: Entity<TextInput>,
    filters: Filters,
    collapsed: Vec<GroupKey>,
    rows: Rc<[Row]>,
    total: usize,
    groups: usize,
    selected: Option<usize>,
    recent: Vec<SharedString>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<PanelEvent> for SearchPanel {}

impl Focusable for SearchPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SearchPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let session = Session::global(cx);
        let saved = SavedQueryStore::global(cx);
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Search tables, columns, saved queries…")
                .icon(IconName::Search)
                .compact()
        });
        let observe_session = cx.observe(&session, |this, _, cx| this.rebuild(cx));
        let observe_saved = cx.observe(&saved, |this, _, cx| this.rebuild(cx));
        let subscribe_input = cx.subscribe(&input, |this, input, event, cx| match event {
            TextInputEvent::Changed => {
                this.filters.query = input.read(cx).text().trim().to_lowercase();
                this.selected = None;
                this.rebuild(cx);
            }
            TextInputEvent::Submitted => this.submit(cx),
        });
        Self {
            session,
            saved,
            input,
            filters: Filters::default(),
            collapsed: Vec::new(),
            rows: Rc::from([]),
            total: 0,
            groups: 0,
            selected: None,
            recent: ["orders", "email", "revenue", "created_at"]
                .into_iter()
                .map(SharedString::from)
                .collect(),
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscriptions: [observe_session, observe_saved, subscribe_input],
        }
    }

    pub fn focus_input(&self, window: &mut Window, cx: &App) {
        self.input.read(cx).focus(window);
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let connections = self.session.read(cx).connections();
        let saved = self.saved.read(cx).queries();
        let built = results::build(connections, saved, &self.filters, &self.collapsed);
        self.total = built.total;
        self.groups = built.groups;
        self.rows = built.rows.into();
        cx.notify();
    }

    fn set_query(&mut self, text: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_text(text.to_string(), cx));
        self.filters.query = text.trim().to_lowercase();
        self.selected = None;
        self.input.read(cx).focus(window);
        self.remember(text);
        self.rebuild(cx);
    }

    fn remember(&mut self, text: SharedString) {
        let text = SharedString::from(text.trim().to_string());
        if text.is_empty() {
            return;
        }
        self.recent.retain(|recent| recent != &text);
        self.recent.insert(0, text);
        self.recent.truncate(MAX_RECENT);
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let text = SharedString::from(self.input.read(cx).text().to_string());
        self.remember(text);
        let first = self
            .rows
            .iter()
            .position(|row| !matches!(row, Row::Group { .. }));
        if let Some(ix) = first {
            self.open_row(ix, cx);
        }
    }

    fn toggle_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.filters.has(scope) {
            self.filters.scopes.retain(|current| *current != scope);
        } else {
            self.filters.scopes.push(scope);
        }
        self.rebuild(cx);
    }

    fn only_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.filters.scopes = vec![scope];
        self.rebuild(cx);
    }

    fn reset_filters(&mut self, cx: &mut Context<Self>) {
        self.filters.scopes = Scope::ALL.to_vec();
        self.filters.connection = None;
        self.collapsed.clear();
        self.rebuild(cx);
    }

    fn set_connection(&mut self, connection: Option<ConnectionId>, cx: &mut Context<Self>) {
        self.filters.connection = connection;
        self.rebuild(cx);
    }

    fn toggle_group(&mut self, key: GroupKey, cx: &mut Context<Self>) {
        if let Some(ix) = self.collapsed.iter().position(|current| *current == key) {
            self.collapsed.remove(ix);
        } else {
            self.collapsed.push(key);
        }
        self.rebuild(cx);
    }

    fn open_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let action = match self.rows.get(ix) {
            Some(Row::Hit { hit, .. }) => {
                let connection = hit.connection;
                self.session
                    .update(cx, |session, cx| session.activate(connection, cx));
                open_action(hit)
            }
            Some(Row::Saved { hit, .. }) => open_saved(hit),
            Some(Row::Group { key, .. }) => {
                let key = *key;
                self.toggle_group(key, cx);
                return;
            }
            None => return,
        };
        self.selected = Some(ix);
        let text = SharedString::from(self.input.read(cx).text().to_string());
        self.remember(text);
        cx.defer(move |cx| cx.dispatch_action(action.as_ref()));
        cx.notify();
    }

    fn cancel(&mut self, _: &Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).is_empty() {
            cx.propagate();
            return;
        }
        self.input.update(cx, |input, cx| input.clear(cx));
    }

    fn highlighted(
        &self,
        text: SharedString,
        matched: Option<Range<usize>>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let colors = &cx.theme().colors;
        let style = HighlightStyle {
            color: Some(colors.text_accent),
            font_weight: Some(FontWeight::SEMIBOLD),
            background_color: Some(colors.accent_muted),
            ..Default::default()
        };
        div()
            .flex_none()
            .max_w(relative(0.7))
            .min_w_0()
            .ellipsis()
            .text_size(px(13.))
            .text_color(colors.text)
            .child(StyledText::new(text).with_highlights(matched.map(|range| (range, style))))
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        range
            .filter_map(|ix| self.rows.get(ix).map(|row| self.render_row(ix, row, cx)))
            .collect()
    }

    fn render_row(&self, ix: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        match row {
            Row::Group { .. } => self.render_group(ix, row, cx),
            Row::Hit { hit, matched } => {
                let (icon, color) = domain_ui::object_icon(hit.kind);
                let target = hit.clone();
                ListItem::new(("search-hit", ix))
                    .height(ROW_HEIGHT)
                    .depth(1)
                    .selected(self.selected == Some(ix))
                    .start_slot(Icon::new(icon).size(IconSize::Small).color(color))
                    .child(self.highlighted(SharedString::from(&hit.name), matched.clone(), cx))
                    .child(
                        Label::new(SharedString::from(short_path(&hit.path).to_string()))
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder)
                            .truncate(),
                    )
                    .when_some(hit.detail.as_ref(), |item, detail| {
                        item.end_slot(
                            Label::new(SharedString::from(detail))
                                .size(LabelSize::XSmall)
                                .color(Color::Placeholder)
                                .mono(),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.open_row(ix, cx)))
                    .context_menu(move |menu, _, _| hit_menu(menu, &target))
                    .into_any_element()
            }
            Row::Saved { hit, matched } => {
                let target = hit.clone();
                ListItem::new(("search-saved", ix))
                    .height(ROW_HEIGHT)
                    .depth(1)
                    .selected(self.selected == Some(ix))
                    .start_slot(
                        Icon::new(IconName::FileCode)
                            .size(IconSize::Small)
                            .color(Color::Accent),
                    )
                    .child(self.highlighted(hit.name.clone(), matched.clone(), cx))
                    .child(
                        Label::new(hit.folder.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder)
                            .truncate(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.open_row(ix, cx)))
                    .context_menu(move |menu, _, _| saved_menu(menu, &target))
                    .into_any_element()
            }
        }
    }

    fn render_group(&self, ix: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let Row::Group {
            key,
            label,
            driver,
            count,
            collapsed,
        } = row.clone()
        else {
            return div().into_any_element();
        };
        let weak = cx.entity().downgrade();
        let menu_label = label.clone();
        ListItem::new(("search-group", ix))
            .height(ROW_HEIGHT)
            .toggle(Some(!collapsed))
            .start_slot(match driver {
                Some(driver) => {
                    domain_ui::driver_mark(driver, DriverMarkSize::Small).into_any_element()
                }
                None => Icon::new(IconName::Bookmark)
                    .size(IconSize::Small)
                    .color(Color::Accent)
                    .into_any_element(),
            })
            .child(Label::new(label).size(LabelSize::Small).medium().truncate())
            .end_slot(CountBadge::new(count).color(Color::Muted))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(key, cx)))
            .context_menu(move |menu, _, _| {
                let toggle = weak.clone();
                let menu = menu.header(menu_label.clone()).entry(
                    if collapsed {
                        "Expand group"
                    } else {
                        "Collapse group"
                    },
                    Some(if collapsed {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    }),
                    move |_, cx| {
                        toggle
                            .update(cx, |this, cx| this.toggle_group(key, cx))
                            .ok();
                    },
                );
                match key {
                    GroupKey::Connection(id) => {
                        let only = weak.clone();
                        let name = menu_label.clone();
                        menu.entry(
                            "Search only this connection",
                            Some(IconName::ListFilter),
                            move |_, cx| {
                                only.update(cx, |this, cx| this.set_connection(Some(id), cx))
                                    .ok();
                            },
                        )
                        .entry(
                            "Copy connection name",
                            Some(IconName::Copy),
                            move |_, cx| copy_text("Name copied", name.clone(), cx),
                        )
                    }
                    GroupKey::Saved => {
                        let hide = weak.clone();
                        menu.entry(
                            "Hide saved queries",
                            Some(IconName::EyeOff),
                            move |_, cx| {
                                hide.update(cx, |this, cx| this.toggle_scope(Scope::Saved, cx))
                                    .ok();
                            },
                        )
                    }
                }
            })
            .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        SectionHeader::new("SEARCH CATALOG")
            .action(
                IconButton::new("search-reset", IconName::RotateCcw)
                    .size(ButtonSize::Compact)
                    .disabled(self.filters.is_default())
                    .tooltip("Reset filters")
                    .on_click(cx.listener(|this, _, _, cx| this.reset_filters(cx))),
            )
            .action(
                IconButton::new("search-clear-recent", IconName::Trash)
                    .size(ButtonSize::Compact)
                    .tooltip("Clear recent searches")
                    .on_click(move |_, _, cx| {
                        weak.update(cx, |this, cx| {
                            this.recent.clear();
                            cx.notify();
                        })
                        .ok();
                        session::notify(
                            cx,
                            NotificationLevel::Info,
                            "Recent searches cleared",
                            "Your search history in this panel was emptied.",
                        );
                    }),
            )
    }

    fn render_filters(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let session = self.session.read(cx);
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
                SelectOption::new(SharedString::from(&connection.name))
                    .detail(connection.driver.name())
                    .selected(self.filters.connection == Some(id))
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| this.set_connection(Some(id), cx))
                            .ok();
                    })
            }))
            .collect();

        let chips = Scope::ALL.into_iter().enumerate().map(|(ix, scope)| {
            let on = self.filters.has(scope);
            let weak = weak.clone();
            div()
                .id(("search-scope-wrap", ix))
                .child(
                    Chip::new(("search-scope", ix), scope.label())
                        .icon(scope.icon())
                        .color(if on {
                            Color::Accent
                        } else {
                            Color::Placeholder
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_scope(scope, cx))),
                )
                .context_menu(move |menu, _, _| {
                    let only = weak.clone();
                    let all = weak.clone();
                    menu.header(scope.label())
                        .entry(
                            format!("Only {}", scope.label().to_lowercase()),
                            Some(scope.icon()),
                            move |_, cx| {
                                only.update(cx, |this, cx| this.only_scope(scope, cx)).ok();
                            },
                        )
                        .entry("All scopes", Some(IconName::RotateCcw), move |_, cx| {
                            all.update(cx, |this, cx| this.reset_filters(cx)).ok();
                        })
                })
        });

        let input = self.input.clone();
        v_flex()
            .flex_none()
            .px_2()
            .pb_2()
            .gap_2()
            .child(
                div()
                    .id("search-input")
                    .child(self.input.clone())
                    .context_menu(move |menu, _, cx| {
                        let text = SharedString::from(input.read(cx).text().to_string());
                        let clear = input.clone();
                        menu.header("Search")
                            .entry("Clear search", Some(IconName::Close), move |_, cx| {
                                clear.update(cx, |input, cx| input.clear(cx))
                            })
                            .entry("Copy search text", Some(IconName::Copy), move |_, cx| {
                                copy_text("Search copied", text.clone(), cx)
                            })
                    }),
            )
            .child(h_flex().flex_wrap().gap_1().children(chips))
            .child(
                Select::new("search-connection", current)
                    .icon(IconName::Database)
                    .size(ButtonSize::Compact)
                    .full_width()
                    .options(options),
            )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let recent = self.recent.iter().cloned().enumerate().map(|(ix, text)| {
            let weak = cx.entity().downgrade();
            let menu_text = text.clone();
            let open_text = text.clone();
            ListItem::new(("search-recent", ix))
                .start_slot(
                    Icon::new(IconName::Clock)
                        .size(IconSize::Small)
                        .color(Color::IconMuted),
                )
                .child(Label::new(text).size(LabelSize::Small).truncate())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_query(open_text.clone(), window, cx)
                }))
                .context_menu(move |menu, _, _| {
                    let run = weak.clone();
                    let remove = weak.clone();
                    let run_text = menu_text.clone();
                    let remove_text = menu_text.clone();
                    menu.header(menu_text.clone())
                        .entry("Search again", Some(IconName::Search), move |window, cx| {
                            run.update(cx, |this, cx| this.set_query(run_text.clone(), window, cx))
                                .ok();
                        })
                        .entry(
                            "Remove from recents",
                            Some(IconName::Close),
                            move |_, cx| {
                                remove
                                    .update(cx, |this, cx| {
                                        this.recent.retain(|recent| recent != &remove_text);
                                        cx.notify();
                                    })
                                    .ok();
                            },
                        )
                })
        });

        let tips = TIPS.iter().enumerate().map(|(ix, tip)| {
            h_flex()
                .id(("search-tip", ix))
                .w_full()
                .px_2()
                .py_1p5()
                .gap_2()
                .child(
                    div().flex_none().child(
                        Icon::new(tip.icon)
                            .size(IconSize::Small)
                            .color(Color::Accent),
                    ),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(tip.text)
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .truncate(),
                    ),
                )
                .child(div().flex_none().child(Kbd::new(tip.keys)))
                .context_menu(move |menu, _, _| {
                    menu.header(tip.text).entry(
                        "Copy shortcut",
                        Some(IconName::Copy),
                        move |_, cx| copy_text("Shortcut copied", SharedString::from(tip.keys), cx),
                    )
                })
        });

        v_flex()
            .id("search-empty")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_1p5()
            .gap_1()
            .when(!self.recent.is_empty(), |this| {
                this.child(
                    div().px_2().pt_1().pb_1().child(
                        Label::new("RECENT SEARCHES")
                            .size(LabelSize::XSmall)
                            .semibold()
                            .color(Color::Placeholder),
                    ),
                )
                .children(recent)
            })
            .child(
                div().px_2().pt_3().pb_1().child(
                    Label::new("TIPS")
                        .size(LabelSize::XSmall)
                        .semibold()
                        .color(Color::Placeholder),
                ),
            )
            .children(tips)
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.filters.query.is_empty() {
            return self.render_empty(cx);
        }
        if self.rows.is_empty() {
            let description = format!(
                "Nothing matches \u{201c}{}\u{201d} in the selected scopes.",
                self.filters.query
            );
            return div()
                .flex_1()
                .p_4()
                .child(EmptyState::new(IconName::Search, "No matches", description))
                .into_any_element();
        }
        uniform_list(
            "search-rows",
            self.rows.len(),
            cx.processor(|this, range: Range<usize>, _window, cx| this.render_rows(range, cx)),
        )
        .track_scroll(self.scroll.clone())
        .flex_1()
        .px_1p5()
        .into_any_element()
    }

    fn render_footer(&self, cx: &App) -> impl IntoElement + use<> {
        let text = if self.filters.query.is_empty() {
            format!("{} recent searches", self.recent.len())
        } else {
            format!(
                "{} results in {} {}",
                self.total,
                self.groups,
                if self.groups == 1 { "group" } else { "groups" }
            )
        };
        h_flex()
            .w_full()
            .flex_none()
            .h(px(30.))
            .px_3()
            .gap_3()
            .justify_between()
            .border_t_1()
            .border_color(cx.theme().colors.border_variant)
            .child(
                div().flex_1().min_w_0().child(
                    Label::new(text)
                        .size(LabelSize::XSmall)
                        .color(Color::Placeholder)
                        .truncate(),
                ),
            )
            .child(
                div().flex_none().child(
                    Label::new(format!(
                        "{} of {} scopes",
                        self.filters.scopes.len(),
                        Scope::ALL.len()
                    ))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
                ),
            )
    }
}

impl Render for SearchPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("SearchPanel")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::cancel))
            .size_full()
            .child(self.render_header(cx))
            .child(self.render_filters(cx))
            .child(self.render_list(cx))
            .child(self.render_footer(cx))
    }
}
