use std::{rc::Rc, sync::Arc};

use actions::menu::Cancel;
use domain::NotificationLevel;
use gpui::{
    EventEmitter, FocusHandle, Focusable, ListAlignment, ListState, Subscription, WeakEntity, list,
};
use session::{SavedQueryStore, Session};
use ui::{DriverMarkSize, EmptyState, SectionHeader, prelude::*};
use workspace::PanelEvent;

use crate::{
    menu::{query_menu, section_menu},
    model::{self, QueryRow, Row, SectionKey, Sort},
    ops::{self, copy_text},
};

const SECTION_HEIGHT: Pixels = px(28.);
const MAX_TAGS: usize = 3;

pub struct SavedQueriesPanel {
    store: Entity<SavedQueryStore>,
    session: Entity<Session>,
    input: Entity<TextInput>,
    needle: String,
    sort: Sort,
    collapsed: Vec<SectionKey>,
    extra_folders: Vec<Arc<str>>,
    folders: Vec<Arc<str>>,
    rows: Rc<[Row]>,
    matched: usize,
    selected: Option<u32>,
    list: ListState,
    focus_handle: FocusHandle,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<PanelEvent> for SavedQueriesPanel {}

impl Focusable for SavedQueriesPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SavedQueriesPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let store = SavedQueryStore::global(cx);
        let session = Session::global(cx);
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Filter by name, description or #tag…")
                .icon(IconName::ListFilter)
                .compact()
        });
        let observe_store = cx.observe(&store, |this, _, cx| this.rebuild(true, cx));
        let observe_session = cx.observe(&session, |this, _, cx| this.rebuild(true, cx));
        let subscribe_input = cx.subscribe(&input, |this, input, event, cx| match event {
            TextInputEvent::Changed => {
                this.needle = input.read(cx).text().trim().to_lowercase();
                this.rebuild(false, cx);
            }
            TextInputEvent::Submitted => this.open_first(cx),
        });
        let list = ListState::new(0, ListAlignment::Top, px(240.));
        let mut panel = Self {
            store,
            session,
            input,
            needle: String::new(),
            sort: Sort::default(),
            collapsed: Vec::new(),
            extra_folders: Vec::new(),
            folders: Vec::new(),
            rows: Rc::from([]),
            matched: 0,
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
        let store = self.store.read(cx);
        self.folders = model::ordered_folders(store.folders(), &self.extra_folders);
        let built = model::build(
            store.queries(),
            self.session.read(cx).connections(),
            &self.folders,
            &self.needle,
            self.sort,
            &self.collapsed,
        );
        let top = self.list.logical_scroll_top();
        self.matched = built.matched;
        self.rows = built.rows.into();
        self.list.reset(self.rows.len());
        if keep_scroll && top.item_ix < self.rows.len() {
            self.list.scroll_to(top);
        }
        cx.notify();
    }

    pub(crate) fn select(&mut self, id: u32, cx: &mut Context<Self>) {
        self.selected = Some(id);
        cx.notify();
    }

    pub(crate) fn toggle_section(&mut self, key: SectionKey, cx: &mut Context<Self>) {
        if let Some(ix) = self.collapsed.iter().position(|current| *current == key) {
            self.collapsed.remove(ix);
        } else {
            self.collapsed.push(key);
        }
        self.rebuild(true, cx);
    }

    pub(crate) fn set_all_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        self.collapsed = if collapsed {
            std::iter::once(SectionKey::Starred)
                .chain(self.folders.iter().cloned().map(SectionKey::Folder))
                .collect()
        } else {
            Vec::new()
        };
        self.rebuild(false, cx);
    }

    pub(crate) fn focus_folder(&mut self, folder: Arc<str>, cx: &mut Context<Self>) {
        self.collapsed = std::iter::once(SectionKey::Starred)
            .chain(
                self.folders
                    .iter()
                    .filter(|current| **current != folder)
                    .cloned()
                    .map(SectionKey::Folder),
            )
            .collect();
        self.rebuild(false, cx);
    }

    fn set_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.sort = sort;
        self.rebuild(false, cx);
    }

    fn set_filter(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_text(text.clone(), cx));
        self.needle = text.trim().to_lowercase();
        self.input.read(cx).focus(window);
        self.rebuild(false, cx);
    }

    fn new_folder(&mut self, cx: &mut Context<Self>) {
        let existing = model::ordered_folders(self.store.read(cx).folders(), &self.extra_folders);
        let name = (1..)
            .map(|ix| {
                if ix == 1 {
                    String::from("New folder")
                } else {
                    format!("New folder {ix}")
                }
            })
            .find(|name| !existing.iter().any(|folder| **folder == **name))
            .unwrap_or_default();
        self.extra_folders.push(Arc::from(name.as_str()));
        self.rebuild(true, cx);
        session::notify(
            cx,
            NotificationLevel::Success,
            "Folder created",
            format!("\u{201c}{name}\u{201d} is ready. Right-click a query and use Move to."),
        );
    }

    fn open_first(&mut self, cx: &mut Context<Self>) {
        let first = self.rows.iter().find_map(|row| match row {
            Row::Query(row) => Some(row.clone()),
            _ => None,
        });
        if let Some(row) = first {
            self.selected = Some(row.query.id);
            let action = ops::open_action(&row.query, row.name());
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

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        let options = Sort::ALL.into_iter().map(|sort| {
            let weak = weak.clone();
            SelectOption::new(sort.label())
                .icon(sort.icon())
                .selected(sort == self.sort)
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| this.set_sort(sort, cx)).ok();
                })
        });
        SectionHeader::new("SAVED QUERIES")
            .action(
                Select::new("saved-sort", self.sort.label())
                    .icon(self.sort.icon())
                    .size(ButtonSize::Compact)
                    .tooltip("Sort queries")
                    .options(options),
            )
            .action(
                IconButton::new("saved-new-folder", IconName::FolderPlus)
                    .size(ButtonSize::Compact)
                    .tooltip("New folder")
                    .on_click(cx.listener(|this, _, _, cx| this.new_folder(cx))),
            )
    }

    fn render_filter(&self) -> impl IntoElement + use<> {
        let input = self.input.clone();
        div().flex_none().px_2().pb_2().child(
            div()
                .id("saved-input")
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
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.rows.is_empty() {
            if self.needle.is_empty() {
                return div()
                    .flex_1()
                    .p_4()
                    .child(EmptyState::new(
                        IconName::Bookmark,
                        "No saved queries",
                        "Save a statement from the editor with Ctrl S.",
                    ))
                    .into_any_element();
            }
            let description = format!(
                "Nothing matches \u{201c}{}\u{201d} in names, descriptions or tags.",
                self.needle
            );
            return div()
                .flex_1()
                .p_4()
                .child(
                    EmptyState::new(IconName::Bookmark, "No saved queries", description).action(
                        Button::new("saved-empty-clear", "Clear filter")
                            .icon(IconName::Close)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Outlined)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.input.update(cx, |input, cx| input.clear(cx))
                            })),
                    ),
                )
                .into_any_element();
        }
        let rows = self.rows.clone();
        let weak = cx.entity().downgrade();
        let selected = self.selected;
        list(self.list.clone(), move |ix, _window, cx| {
            match rows.get(ix) {
                Some(Row::Section {
                    key,
                    label,
                    count,
                    collapsed,
                }) => render_section(ix, key, label, *count, *collapsed, &weak, cx),
                Some(Row::Query(row)) => render_query(ix, row, selected, &weak, cx),
                Some(Row::Empty(text)) => div()
                    .w_full()
                    .pl(px(34.))
                    .py_1()
                    .child(
                        Label::new(text.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder)
                            .italic(),
                    )
                    .into_any_element(),
                None => div().into_any_element(),
            }
        })
        .flex_1()
        .min_h_0()
        .into_any_element()
    }

    fn render_footer(&self, cx: &App) -> impl IntoElement + use<> {
        let queries = self.store.read(cx).queries();
        let starred = queries.iter().filter(|query| query.starred).count();
        let shared = queries.iter().filter(|query| query.shared).count();
        let text = if self.needle.is_empty() {
            format!(
                "{} queries \u{b7} {} folders",
                queries.len(),
                self.folders.len()
            )
        } else {
            format!("{} of {} queries", self.matched, queries.len())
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
                    Label::new(format!("{starred} starred \u{b7} {shared} shared"))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                ),
            )
    }
}

fn owner_color(owner: &str, cx: &App) -> Hsla {
    let colors = &cx.theme().colors;
    if owner == "You" {
        return colors.accent;
    }
    let palette = [colors.info, colors.success, colors.warning, colors.danger];
    let hash = owner.bytes().fold(0usize, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(byte as usize)
    });
    palette[hash % palette.len()]
}

fn render_section(
    ix: usize,
    key: &SectionKey,
    label: &SharedString,
    count: usize,
    collapsed: bool,
    panel: &WeakEntity<SavedQueriesPanel>,
    cx: &App,
) -> AnyElement {
    let colors = &cx.theme().colors;
    let (icon, color) = match key {
        SectionKey::Starred => (IconName::Star, Color::Warning),
        SectionKey::Folder(_) if collapsed => (IconName::Folder, Color::IconMuted),
        SectionKey::Folder(_) => (IconName::FolderOpen, Color::IconMuted),
    };
    let toggle = panel.clone();
    let toggle_key = key.clone();
    let menu_panel = panel.clone();
    let menu_key = key.clone();
    let menu_label = label.clone();
    let header = h_flex()
        .id(("saved-section", ix))
        .w_full()
        .h(SECTION_HEIGHT)
        .px_2()
        .gap_1p5()
        .rounded_md()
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
        .child(Icon::new(icon).size(IconSize::Small).color(color))
        .child(
            div().flex_1().min_w_0().child(
                Label::new(label.clone())
                    .size(LabelSize::Small)
                    .medium()
                    .truncate(),
            ),
        )
        .child(
            div()
                .flex_none()
                .child(CountBadge::new(count).color(Color::Muted)),
        )
        .on_click(move |_, _, cx| {
            toggle
                .update(cx, |this, cx| this.toggle_section(toggle_key.clone(), cx))
                .ok();
        })
        .context_menu(move |menu, _, _| {
            section_menu(
                menu,
                menu_key.clone(),
                menu_label.clone(),
                collapsed,
                menu_panel.clone(),
            )
        });
    div()
        .w_full()
        .px_1p5()
        .pt(if ix == 0 { px(0.) } else { px(4.) })
        .child(header)
        .into_any_element()
}

fn render_query(
    ix: usize,
    row: &Rc<QueryRow>,
    selected: Option<u32>,
    panel: &WeakEntity<SavedQueriesPanel>,
    cx: &App,
) -> AnyElement {
    let colors = &cx.theme().colors;
    let query = &row.query;
    let id = query.id;
    let is_selected = selected == Some(id);
    let open_row = row.clone();
    let menu_row = row.clone();
    let click_panel = panel.clone();
    let menu_panel = panel.clone();

    let tags = query
        .tags
        .iter()
        .take(MAX_TAGS)
        .enumerate()
        .map(|(tix, tag)| {
            let panel = panel.clone();
            let filter = format!("#{tag}");
            Chip::new(
                ElementId::NamedInteger(format!("saved-tag-{ix}").into(), tix as u64),
                SharedString::from(tag),
            )
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let filter = filter.clone();
                panel
                    .update(cx, |this, cx| this.set_filter(filter, window, cx))
                    .ok();
            })
        });
    let hidden_tags = query.tags.len().saturating_sub(MAX_TAGS);

    let body =
        v_flex()
            .id(("saved-query", ix))
            .w_full()
            .pl(px(26.))
            .pr_2()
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
                    .child(
                        Icon::new(if row.in_starred {
                            IconName::Star
                        } else {
                            IconName::FileCode
                        })
                        .size(IconSize::Small)
                        .color(if row.in_starred {
                            Color::Warning
                        } else {
                            Color::Accent
                        }),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(row.name())
                                .size(LabelSize::Small)
                                .medium()
                                .truncate(),
                        ),
                    )
                    .when(query.starred && !row.in_starred, |this| {
                        this.child(
                            Icon::new(IconName::Star)
                                .size(IconSize::XSmall)
                                .color(Color::Warning),
                        )
                    })
                    .when(query.shared, |this| {
                        this.child(
                            Icon::new(IconName::Users)
                                .size(IconSize::XSmall)
                                .color(Color::IconMuted),
                        )
                    })
                    .child(
                        div().flex_none().child(
                            Avatar::new(row.initials.clone())
                                .size(px(18.))
                                .color(owner_color(&query.owner, cx)),
                        ),
                    ),
            )
            .when(!query.description.is_empty(), |this| {
                this.child(
                    div().pl(px(20.)).min_w_0().child(
                        Label::new(SharedString::from(&query.description))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted)
                            .truncate(),
                    ),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .pl(px(20.))
                    .gap_2()
                    .items_start()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_1()
                            .children(tags)
                            .when(hidden_tags > 0, |this| {
                                this.child(
                                    Label::new(format!("+{hidden_tags}"))
                                        .size(LabelSize::XSmall)
                                        .color(Color::Placeholder),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .children(row.driver.map(|driver| {
                                domain_ui::driver_mark(driver, DriverMarkSize::Small)
                            }))
                            .child(
                                Label::new(SharedString::from(&query.updated))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Placeholder),
                            ),
                    ),
            )
            .tooltip(ui::Tooltip::text(row.connection_name.clone()))
            .on_click(move |_, window, cx| {
                click_panel.update(cx, |this, cx| this.select(id, cx)).ok();
                ops::open(&open_row.query, window, cx);
            })
            .context_menu(move |menu, _, _| query_menu(menu, &menu_row, menu_panel.clone()));
    div()
        .w_full()
        .px_1p5()
        .py_px()
        .child(body)
        .into_any_element()
}

impl Render for SavedQueriesPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("SavedQueriesPanel")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::cancel))
            .size_full()
            .child(self.render_header(cx))
            .child(self.render_filter())
            .child(self.render_list(cx))
            .child(self.render_footer(cx))
    }
}
