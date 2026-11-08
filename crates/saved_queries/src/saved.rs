use std::{rc::Rc, sync::Arc};

use actions::{menu::Cancel, query::SaveQuery, workspace::OpenSavedQuery};
use gpui::{
    Action, EventEmitter, FocusHandle, Focusable, ListAlignment, ListOffset, ListState,
    Subscription, WeakEntity, list,
};
use session::{SavedQueryStore, Session};
use ui::{DriverMarkSize, EmptyState, SectionHeader, prelude::*};
use workspace::PanelEvent;

use crate::{
    menu::{query_menu, section_menu},
    model::{self, QueryRow, RenameTarget, Row, SectionKey, Sort},
    ops,
};

const SECTION_HEIGHT: Rems = rems_from_px(28.);
const MAX_TAGS: usize = 3;

struct Rename {
    target: RenameTarget,
    input: Entity<TextInput>,
    _subscriptions: [Subscription; 2],
}

pub struct SavedQueriesPanel {
    store: Entity<SavedQueryStore>,
    session: Entity<Session>,
    pub(crate) input: Entity<TextInput>,
    needle: String,
    sort: Sort,
    collapsed: Vec<SectionKey>,
    extra_folders: Vec<Arc<str>>,
    folders: Vec<Arc<str>>,
    rows: Rc<[Row]>,
    matched: usize,
    selected: Option<u32>,
    renaming: Option<Rename>,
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
                .placeholder(t("Filter by name, description or #tag…"))
                .icon(IconName::ListFilter)
                .compact()
        });
        let observe_store = cx.observe(&store, |this, _, cx| this.rebuild(true, cx));
        let observe_session = cx.observe(&session, |this, _, cx| this.rebuild(true, cx));
        let subscribe_input = cx.subscribe(&input, |this, input, event, cx| match event {
            TextInputEvent::Changed => {
                let needle = input.read(cx).text().trim().to_lowercase();
                if needle != this.needle {
                    this.needle = needle;
                    this.rebuild(false, cx);
                }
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
            renaming: None,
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

    pub(crate) fn reveal(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(query) = ops::query(id, cx) else {
            return;
        };
        if !model::matches(&query, &self.needle) {
            self.needle.clear();
            self.input.update(cx, |input, cx| input.clear(cx));
        }
        let key = SectionKey::Folder(query.folder.clone());
        self.collapsed.retain(|current| *current != key);
        self.selected = Some(id);
        self.rebuild(false, cx);
        self.scroll_to_section(&key);
    }

    fn scroll_to_section(&self, key: &SectionKey) {
        let section = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Section { key: current, .. } if current == key));
        if let Some(item_ix) = section {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
        }
    }

    pub(crate) fn start_rename(
        &mut self,
        target: RenameTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = match &target {
            RenameTarget::Query(id) => match ops::query(*id, cx) {
                Some(query) => query.name.to_string(),
                None => return,
            },
            RenameTarget::Folder(folder) => folder.to_string(),
        };
        let input = cx.new(|cx| TextInput::new(cx).with_text(text).compact());
        let submit = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if let TextInputEvent::Submitted = event {
                this.commit_rename(cx);
                window.focus(&this.focus_handle);
            }
        });
        let blur = cx.on_blur(&input.focus_handle(cx), window, |this, _, cx| {
            this.commit_rename(cx)
        });
        input.read(cx).focus(window);
        if let RenameTarget::Folder(folder) = &target {
            self.collapsed
                .retain(|current| *current != SectionKey::Folder(folder.clone()));
        }
        self.renaming = Some(Rename {
            target,
            input,
            _subscriptions: [submit, blur],
        });
        self.rebuild(true, cx);
    }

    fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.renaming.take() else {
            return;
        };
        let name: Arc<str> = Arc::from(rename.input.read(cx).text().trim());
        match rename.target {
            RenameTarget::Query(id) => {
                let unchanged = ops::query(id, cx).is_none_or(|query| query.name == name);
                if !name.is_empty() && !unchanged {
                    ops::rename(id, name, cx);
                }
            }
            RenameTarget::Folder(from) => {
                let taken = self.folders.iter().any(|folder| **folder == *name);
                if !name.is_empty() && !taken {
                    ops::rename_folder(&from, name.clone(), cx);
                    for folder in &mut self.extra_folders {
                        if *folder == from {
                            *folder = name.clone();
                        }
                    }
                    for key in &mut self.collapsed {
                        if *key == SectionKey::Folder(from.clone()) {
                            *key = SectionKey::Folder(name.clone());
                        }
                    }
                }
            }
        }
        self.rebuild(true, cx);
    }

    fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        window.focus(&self.focus_handle);
        self.rebuild(true, cx);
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

    fn all_collapsed(&self) -> bool {
        self.folders
            .iter()
            .all(|folder| self.collapsed.contains(&SectionKey::Folder(folder.clone())))
    }

    fn set_filter(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_text(text.clone(), cx));
        self.needle = text.trim().to_lowercase();
        self.input.read(cx).focus(window);
        self.rebuild(false, cx);
    }

    fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let existing = model::ordered_folders(self.store.read(cx).folders(), &self.extra_folders);
        let name = (1..)
            .map(|ix| {
                if ix == 1 {
                    String::from(t("New folder"))
                } else {
                    tf("New folder {}", &[&ix])
                }
            })
            .find(|name| !existing.iter().any(|folder| **folder == **name))
            .unwrap_or_default();
        let folder: Arc<str> = Arc::from(name.as_str());
        self.extra_folders.push(folder.clone());
        if !self.needle.is_empty() {
            self.needle.clear();
            self.input.update(cx, |input, cx| input.clear(cx));
        }
        self.start_rename(RenameTarget::Folder(folder.clone()), window, cx);
        self.scroll_to_section(&SectionKey::Folder(folder));
    }

    fn open_first(&mut self, cx: &mut Context<Self>) {
        let first = self.rows.iter().find_map(|row| match row {
            Row::Query(row) => Some(row.clone()),
            _ => None,
        });
        if let Some(row) = first {
            let id = row.query.id;
            self.selected = Some(id);
            cx.defer(move |cx| cx.dispatch_action(&OpenSavedQuery { id }));
            cx.notify();
        }
    }

    fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            self.cancel_rename(window, cx);
            return;
        }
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
        let all_collapsed = self.all_collapsed();
        SectionHeader::new(t("SAVED QUERIES"))
            .action(
                IconButton::new(
                    "saved-collapse-all",
                    if all_collapsed {
                        IconName::Maximize2
                    } else {
                        IconName::Minimize2
                    },
                )
                .size(ButtonSize::Compact)
                .tooltip(if all_collapsed {
                    t("Expand all folders")
                } else {
                    t("Collapse all folders")
                })
                .on_click(
                    cx.listener(move |this, _, _, cx| this.set_all_collapsed(!all_collapsed, cx)),
                ),
            )
            .action(
                Select::new("saved-sort", self.sort.label())
                    .icon(self.sort.icon())
                    .size(ButtonSize::Compact)
                    .tooltip(t("Sort queries"))
                    .options(options),
            )
            .action(
                IconButton::new("saved-new-folder", IconName::FolderPlus)
                    .size(ButtonSize::Compact)
                    .tooltip(t("New folder"))
                    .on_click(cx.listener(|this, _, window, cx| this.new_folder(window, cx))),
            )
    }

    fn render_filter(&self) -> impl IntoElement + use<> {
        div().flex_none().px_2().pb_2().child(self.input.clone())
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.rows.is_empty() {
            if self.needle.is_empty() {
                let description = match ui::action_key(&SaveQuery, cx) {
                    Some(keys) => ui::tf(
                        "Save a statement from the editor with {}.",
                        &[&keys.split_whitespace().collect::<Vec<_>>().join("+")],
                    ),
                    None => String::from(t("Save a statement from the editor.")),
                };
                return div()
                    .flex_1()
                    .p_4()
                    .child(EmptyState::new(
                        IconName::Bookmark,
                        t("No saved queries"),
                        description,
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
                    EmptyState::new(IconName::Bookmark, t("No matches"), description).action(
                        Button::new("saved-empty-clear", t("Clear filter"))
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
        let editor = self.renaming.as_ref().and_then(|rename| {
            let ix = self
                .rows
                .iter()
                .position(|row| match (row, &rename.target) {
                    (Row::Query(row), RenameTarget::Query(id)) => row.query.id == *id,
                    (Row::Section { key, .. }, RenameTarget::Folder(folder)) => {
                        *key == SectionKey::Folder(folder.clone())
                    }
                    _ => false,
                })?;
            Some((ix, rename.input.clone()))
        });
        list(self.list.clone(), move |ix, _window, cx| {
            let editor = editor
                .as_ref()
                .filter(|(editor_ix, _)| *editor_ix == ix)
                .map(|(_, input)| input.clone());
            match rows.get(ix) {
                Some(Row::Section {
                    key,
                    count,
                    collapsed,
                }) => render_section(ix, key, *count, *collapsed, editor, &weak, cx),
                Some(Row::Query(row)) => render_query(ix, row, selected, editor, &weak, cx),
                Some(Row::Empty) => div()
                    .w_full()
                    .pl(px(34.))
                    .py_1()
                    .child(
                        Label::new(t("Empty folder"))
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
        let text = if self.needle.is_empty() {
            format!(
                "{} queries \u{b7} {} folders",
                queries.len(),
                self.folders.len()
            )
        } else {
            tf("{} of {} queries", &[&self.matched, &queries.len()])
        };
        h_flex()
            .w_full()
            .flex_none()
            .h(ui::panel_footer_height(cx))
            .px_3()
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
    }
}

fn render_section(
    ix: usize,
    key: &SectionKey,
    count: usize,
    collapsed: bool,
    editor: Option<Entity<TextInput>>,
    panel: &WeakEntity<SavedQueriesPanel>,
    cx: &App,
) -> AnyElement {
    let colors = &cx.theme().colors;
    let editing = editor.is_some();
    let (icon, color) = match key {
        SectionKey::Starred => (IconName::Star, Color::Warning),
        SectionKey::Folder(_) if collapsed => (IconName::Folder, Color::IconMuted),
        SectionKey::Folder(_) => (IconName::FolderOpen, Color::IconMuted),
    };
    let toggle = panel.clone();
    let toggle_key = key.clone();
    let menu_panel = panel.clone();
    let menu_key = key.clone();
    let label = key.label();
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
        .child(div().flex_1().min_w_0().map(|this| {
            match editor {
                Some(input) => this.child(input),
                None => this.child(
                    Label::new(label.clone())
                        .size(LabelSize::Small)
                        .medium()
                        .truncate(),
                ),
            }
        }))
        .child(
            div()
                .flex_none()
                .child(CountBadge::new(count).color(Color::Muted)),
        )
        .when(!editing, |this| {
            this.on_click(move |_, _, cx| {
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
            })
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
    editor: Option<Entity<TextInput>>,
    panel: &WeakEntity<SavedQueriesPanel>,
    cx: &App,
) -> AnyElement {
    let colors = &cx.theme().colors;
    let query = &row.query;
    let id = query.id;
    let is_selected = selected == Some(id);
    let editing = editor.is_some();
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
                    .child(div().flex_1().min_w_0().map(|this| {
                        match editor {
                            Some(input) => this.child(input),
                            None => this.child(
                                Label::new(row.name())
                                    .size(LabelSize::Small)
                                    .medium()
                                    .truncate(),
                            ),
                        }
                    }))
                    .when(query.starred && !row.in_starred, |this| {
                        this.child(
                            Icon::new(IconName::Star)
                                .size(IconSize::XSmall)
                                .color(Color::Warning),
                        )
                    }),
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
            .when(!editing, |this| {
                this.on_click(move |_, window, cx| {
                    click_panel.update(cx, |this, cx| this.select(id, cx)).ok();
                    window.dispatch_action(OpenSavedQuery { id }.boxed_clone(), cx);
                })
                .context_menu(move |menu, _, _| query_menu(menu, &menu_row, menu_panel.clone()))
            });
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
