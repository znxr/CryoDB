use std::{ops::Range, rc::Rc};

use actions::menu::Cancel;
use domain::NotificationLevel;
use gpui::{
    AnyElement, EventEmitter, FocusHandle, Focusable, ScrollHandle, Subscription,
    UniformListScrollHandle, point, uniform_list,
};
use settings::{AiStore, Settings};
use ui::{EmptyState, prelude::*};
use workspace::{Item, ItemEvent, TabContent};

use crate::{
    about,
    ai::AiField,
    fields::Field,
    nav,
    row::SettingRow,
    section::Section,
    sections,
    shortcuts::{self, Shortcut},
};

pub struct SettingsItem {
    section: Section,
    query: String,
    search: Entity<TextInput>,
    inputs: Vec<Entity<TextInput>>,
    ai_inputs: Vec<Entity<TextInput>>,
    ai_snapshot: Vec<(String, SharedString)>,
    shortcuts: Rc<[Shortcut]>,
    visible_shortcuts: Rc<[usize]>,
    shortcut_scroll: UniformListScrollHandle,
    recording: Option<usize>,
    content_scroll: ScrollHandle,
    last_settings: Settings,
    pub(crate) command: Option<engine::command_line::CommandState>,
    pub(crate) command_busy: bool,
    pub(crate) command_error: Option<SharedString>,
    pub(crate) legacy: crate::about::LegacyCryoDb,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ItemEvent> for SettingsItem {}

impl Focusable for SettingsItem {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsItem {
    pub const KEY: &'static str = "settings";

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::get(cx).clone();
        let search = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(t("Search settings"))
                .icon(IconName::Search)
                .compact()
        });
        let mut subscriptions = vec![
            cx.subscribe(&search, |this, input, event, cx| match event {
                TextInputEvent::Changed => {
                    let query = input.read(cx).text().trim().to_lowercase();
                    this.set_query(query, cx);
                }
                TextInputEvent::Submitted => this.jump_to_first_match(cx),
            }),
            cx.observe_global::<Settings>(|this, cx| this.sync_inputs(cx)),
            cx.observe(&session::HistoryStore::global(cx), |_, _, cx| cx.notify()),
        ];
        let inputs = Field::ALL
            .into_iter()
            .map(|field| {
                let input = cx.new(|cx| {
                    let input = TextInput::new(cx)
                        .placeholder(field.placeholder())
                        .with_text(field.current(&settings))
                        .compact();
                    if field.mono() { input.mono() } else { input }
                });
                subscriptions.push(cx.subscribe(&input, move |this, input, event, cx| {
                    if let TextInputEvent::Submitted = event {
                        this.apply_field(field, input, cx);
                    }
                }));
                let blurred = input.clone();
                subscriptions.push(cx.on_blur(
                    &input.focus_handle(cx),
                    window,
                    move |this, _, cx| this.apply_field(field, blurred.clone(), cx),
                ));
                input
            })
            .collect();
        let ai_store = AiStore::global(cx);
        let ai_snapshot: Vec<(String, SharedString)> = AiField::ALL
            .into_iter()
            .map(|field| field.snapshot(ai_store.as_ref().map(|store| store.read(cx))))
            .collect();
        let ai_inputs = AiField::ALL
            .into_iter()
            .zip(ai_snapshot.iter().cloned())
            .map(|(field, (text, placeholder))| {
                let input = cx.new(|cx| field.build(text, placeholder, cx));
                subscriptions.push(cx.subscribe(&input, move |this, input, event, cx| {
                    if let TextInputEvent::Submitted = event {
                        this.apply_ai_field(field, input, cx);
                    }
                }));
                let blurred = input.clone();
                subscriptions.push(cx.on_blur(
                    &input.focus_handle(cx),
                    window,
                    move |this, _, cx| this.apply_ai_field(field, blurred.clone(), cx),
                ));
                input
            })
            .collect();
        if let Some(store) = ai_store.as_ref() {
            subscriptions.push(cx.observe(store, |this, _, cx| this.sync_ai_inputs(cx)));
        }
        let shortcuts = shortcuts::collect(cx);
        let visible_shortcuts = (0..shortcuts.len()).collect();
        Self {
            section: Section::default(),
            query: String::new(),
            search,
            inputs,
            ai_inputs,
            ai_snapshot,
            shortcuts,
            visible_shortcuts,
            shortcut_scroll: UniformListScrollHandle::new(),
            recording: None,
            content_scroll: ScrollHandle::new(),
            last_settings: settings,
            command: None,
            command_busy: false,
            command_error: None,
            legacy: Default::default(),
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn select(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        if section == Section::Assistant
            && let Some(store) = AiStore::global(cx)
            && store.read(cx).models() == settings::ModelList::Idle
        {
            store.update(cx, |store, cx| store.refresh_models(cx));
        }
        self.content_scroll.set_offset(point(px(0.), px(0.)));
        if !self.query.is_empty() {
            self.search.update(cx, |search, cx| search.clear(cx));
        }
        window.focus(&self.focus_handle);
        cx.notify();
    }

    pub(crate) fn start_recording(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording = Some(ix);
        window.focus(&self.focus_handle);
        cx.notify();
    }

    fn record_key(&mut self, event: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.recording else {
            return;
        };
        cx.stop_propagation();
        let keystroke = &event.keystroke;
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.recording = None;
            cx.notify();
            return;
        }
        let Some(shortcut) = self.shortcuts.get(ix) else {
            self.recording = None;
            return;
        };
        let keys = keystroke.unparse();
        let (name, contexts, current) = (
            shortcut.name.to_string(),
            shortcut.contexts.clone(),
            shortcut.raw_keys.clone(),
        );
        self.recording = None;
        if keys != current && !crate::keymap::rebind(&name, &contexts, &current, Some(&keys), cx) {
            session::notify(
                cx,
                domain::NotificationLevel::Warning,
                t("Could not use that shortcut"),
                keys,
            );
        }
        self.refresh_shortcuts(cx);
    }

    pub(crate) fn reset_shortcut(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(shortcut) = self.shortcuts.get(ix) {
            let (name, contexts, current) = (
                shortcut.name.to_string(),
                shortcut.contexts.clone(),
                shortcut.raw_keys.clone(),
            );
            crate::keymap::reset(&name, &contexts, &current, cx);
        }
        self.refresh_shortcuts(cx);
    }

    pub(crate) fn remove_shortcut(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(shortcut) = self.shortcuts.get(ix) {
            let (name, contexts, current) = (
                shortcut.name.to_string(),
                shortcut.contexts.clone(),
                shortcut.raw_keys.clone(),
            );
            crate::keymap::rebind(&name, &contexts, &current, None, cx);
        }
        self.refresh_shortcuts(cx);
    }

    pub(crate) fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        crate::keymap::reset_all(cx);
        self.refresh_shortcuts(cx);
    }

    fn refresh_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.shortcuts = shortcuts::collect(cx);
        let query = self.query.clone();
        self.set_query(query, cx);
        cx.notify();
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.visible_shortcuts = self
            .shortcuts
            .iter()
            .enumerate()
            .filter(|(_, shortcut)| shortcut.matches(&self.query))
            .map(|(ix, _)| ix)
            .collect();
        self.content_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn jump_to_first_match(&mut self, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            return;
        }
        let counts = self.counts(cx);
        let Some(ix) = counts.iter().position(|count| *count > 0) else {
            return;
        };
        if let Some(section) = Section::ALL.get(ix) {
            self.section = *section;
        }
        self.search.update(cx, |search, cx| search.clear(cx));
    }

    fn cancel(&mut self, _: &Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            cx.propagate();
            return;
        }
        self.search.update(cx, |search, cx| search.clear(cx));
    }

    fn apply_field(&mut self, field: Field, input: Entity<TextInput>, cx: &mut Context<Self>) {
        let text = input.read(cx).text().to_string();
        if text == field.current(Settings::get(cx)) {
            return;
        }
        let mut next = Settings::get(cx).clone();
        match field.apply(&text, &mut next) {
            Ok(()) => Settings::update(cx, |settings| *settings = next),
            Err(message) => {
                let current = field.current(Settings::get(cx));
                input.update(cx, |input, cx| input.set_text(current, cx));
                session::notify(cx, NotificationLevel::Warning, t("Invalid value"), message);
            }
        }
    }

    fn apply_ai_field(&mut self, field: AiField, input: Entity<TextInput>, cx: &mut Context<Self>) {
        let Some(store) = AiStore::global(cx) else {
            return;
        };
        let text = input.read(cx).text().to_string();
        if text.trim() == field.current(store.read(cx)) {
            return;
        }
        field.apply(&text, &store, cx);
        if field == AiField::ApiKey {
            input.update(cx, |input, cx| input.clear(cx));
        }
    }

    fn sync_ai_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(store) = AiStore::global(cx) else {
            return;
        };
        for (ix, field) in AiField::ALL.into_iter().enumerate() {
            let next = field.snapshot(Some(store.read(cx)));
            if self.ai_snapshot.get(ix) == Some(&next) {
                continue;
            }
            if let Some(input) = self.ai_inputs.get(ix) {
                let (text, placeholder) = next.clone();
                input.update(cx, |input, cx| {
                    if field != AiField::ApiKey {
                        input.set_text(text, cx);
                    }
                    input.set_placeholder(placeholder, cx);
                });
            }
            if let Some(slot) = self.ai_snapshot.get_mut(ix) {
                *slot = next;
            }
        }
        cx.notify();
    }

    fn sync_inputs(&mut self, cx: &mut Context<Self>) {
        let settings = Settings::get(cx).clone();
        for field in Field::ALL {
            let next = field.current(&settings);
            if next == field.current(&self.last_settings) {
                continue;
            }
            if let Some(input) = self.inputs.get(field.index()) {
                input.update(cx, |input, cx| input.set_text(next, cx));
            }
        }
        self.last_settings = settings;
        cx.notify();
    }

    fn rows(&self, section: Section, settings: &Settings, cx: &App) -> Vec<SettingRow> {
        sections::rows(section, settings, &self.inputs, &self.ai_inputs, cx)
    }

    fn counts(&self, cx: &App) -> Vec<usize> {
        let settings = Settings::get(cx);
        Section::ALL
            .into_iter()
            .map(|section| match section {
                Section::Keyboard => self.visible_shortcuts.len(),
                Section::About => usize::from(about::matches(&self.query)),
                _ => self
                    .rows(section, settings, cx)
                    .iter()
                    .filter(|row| row.matches(&self.query))
                    .count(),
            })
            .collect()
    }

    fn render_section_header(
        &self,
        section: Section,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let title = Label::new(section.label())
            .size(if compact {
                LabelSize::Large
            } else {
                LabelSize::Title
            })
            .semibold();
        h_flex()
            .gap_4()
            .pb_2()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Icon::new(section.icon()).color(Color::Accent))
                            .child(title),
                    )
                    .when(!compact, |this| {
                        this.child(
                            div()
                                .text_size(LabelSize::Small.px())
                                .text_color(cx.theme().colors.text_muted)
                                .child(section.description()),
                        )
                    }),
            )
            .when(section.resettable(), |this| {
                this.child(
                    div().flex_none().child(
                        Button::new(
                            SharedString::from(format!("reset-{}", section.key())),
                            t("Reset to defaults"),
                        )
                        .icon(IconName::RotateCcw)
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Outlined)
                        .on_click(cx.listener(move |_, _, _, cx| sections::reset(section, cx))),
                    ),
                )
            })
    }

    fn render_keyboard(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let header = self
            .render_section_header(Section::Keyboard, false, cx)
            .child(
                div().flex_none().child(
                    Button::new("reset-shortcuts", t("Reset all shortcuts"))
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Outlined)
                        .disabled(!self.shortcuts.iter().any(|shortcut| shortcut.customized))
                        .on_click(cx.listener(|this, _, _, cx| this.reset_all_shortcuts(cx))),
                ),
            );
        let table = if self.visible_shortcuts.is_empty() {
            div()
                .flex_1()
                .child(EmptyState::new(
                    IconName::Keyboard,
                    t("No shortcuts"),
                    t("The active keymap has no bindings."),
                ))
                .into_any_element()
        } else {
            uniform_list(
                "settings-shortcuts",
                self.visible_shortcuts.len(),
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    let shortcuts = this.shortcuts.clone();
                    let visible = this.visible_shortcuts.clone();
                    shortcuts::render_rows(&shortcuts, &visible, range, this.recording, cx)
                }),
            )
            .track_scroll(self.shortcut_scroll.clone())
            .flex_1()
            .into_any_element()
        };
        v_flex()
            .size_full()
            .px_8()
            .pt_6()
            .pb_4()
            .gap_3()
            .child(header)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .rounded_md()
                    .border_1()
                    .border_color(colors.border_variant)
                    .overflow_hidden()
                    .child(shortcuts::header(cx))
                    .child(table),
            )
            .into_any_element()
    }

    fn render_section(&self, settings: &Settings, cx: &mut Context<Self>) -> AnyElement {
        let section = self.section;
        let header = self.render_section_header(section, false, cx);
        let body = if section == Section::About {
            about::render(self, cx).into_any_element()
        } else {
            v_flex()
                .children(
                    self.rows(section, settings, cx)
                        .into_iter()
                        .map(|row| row.render(cx)),
                )
                .into_any_element()
        };
        self.scroll_container(v_flex().gap_2().child(header).child(body))
    }

    fn render_search(&self, settings: &Settings, cx: &mut Context<Self>) -> AnyElement {
        let mut blocks: Vec<AnyElement> = Vec::new();
        for section in Section::ALL {
            let block = match section {
                Section::Keyboard => {
                    if self.visible_shortcuts.is_empty() {
                        continue;
                    }
                    let all = self.shortcuts.clone();
                    let recording = self.recording;
                    let shown = self
                        .visible_shortcuts
                        .iter()
                        .filter_map(|ix| all.get(*ix).map(|shortcut| (*ix, shortcut)))
                        .map(|(ix, shortcut)| {
                            shortcuts::render(
                                SharedString::from(format!("shortcut-hit-{ix}")),
                                ix,
                                shortcut,
                                recording == Some(ix),
                                cx,
                            )
                        })
                        .collect::<Vec<_>>();
                    v_flex().children(shown).into_any_element()
                }
                Section::About => {
                    if !about::matches(&self.query) {
                        continue;
                    }
                    SettingRow::new(
                        "about",
                        t("About Cryo"),
                        t("Version, build and licenses."),
                        Button::new("open-about", t("Open"))
                            .end_icon(IconName::ArrowRight)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Outlined)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select(Section::About, window, cx)
                            })),
                    )
                    .render(cx)
                }
                _ => {
                    let rows = self
                        .rows(section, settings, cx)
                        .into_iter()
                        .filter(|row| row.matches(&self.query))
                        .map(|row| row.render(cx))
                        .collect::<Vec<_>>();
                    if rows.is_empty() {
                        continue;
                    }
                    v_flex().children(rows).into_any_element()
                }
            };
            let header = self.render_section_header(section, true, cx);
            blocks.push(
                v_flex()
                    .gap_1()
                    .child(header)
                    .child(block)
                    .into_any_element(),
            );
        }
        if blocks.is_empty() {
            return div()
                .size_full()
                .child(EmptyState::new(
                    IconName::Search,
                    t("No matching settings"),
                    ui::tf("Nothing matches “{}”.", &[&self.query]),
                ))
                .into_any_element();
        }
        self.scroll_container(v_flex().gap_8().children(blocks))
    }

    fn scroll_container(&self, content: Div) -> AnyElement {
        div()
            .id("settings-content")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.content_scroll)
            .child(
                div()
                    .w_full()
                    .px_8()
                    .pt_6()
                    .pb_12()
                    .child(div().max_w(px(820.)).child(content)),
            )
            .into_any_element()
    }
}

impl Item for SettingsItem {
    fn tab_content(&self, _cx: &App) -> TabContent {
        TabContent::new(t("Settings")).icon(IconName::Settings, Color::Muted)
    }

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        Some(SharedString::from(Self::KEY))
    }
}

impl Render for SettingsItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.section == Section::About || !self.query.is_empty() {
            self.load_command(cx);
            self.load_legacy(cx);
        }
        let colors = cx.theme().colors;
        let settings = Settings::get(cx).clone();
        let counts = if self.query.is_empty() {
            None
        } else {
            Some(self.counts(cx))
        };
        let nav = nav::render(self.section, counts.as_deref(), &self.search, cx);
        let content = if !self.query.is_empty() {
            self.render_search(&settings, cx)
        } else if self.section == Section::Keyboard {
            self.render_keyboard(cx)
        } else {
            self.render_section(&settings, cx)
        };
        h_flex()
            .key_context("SettingsItem")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::record_key))
            .on_action(cx.listener(Self::cancel))
            .size_full()
            .bg(colors.editor)
            .font_ui(cx)
            .child(nav)
            .child(div().flex_1().min_w_0().h_full().child(content))
    }
}
