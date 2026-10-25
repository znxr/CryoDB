use std::{ops::Range, rc::Rc, time::Duration};

use actions::menu::Cancel;
use domain::NotificationLevel;
use gpui::{
    AnyElement, EventEmitter, FocusHandle, Focusable, ScrollHandle, Subscription, Timer,
    UniformListScrollHandle, point, uniform_list,
};
use settings::Settings;
use ui::{EmptyState, prelude::*};
use workspace::{Item, ItemEvent, ItemStatus, TabContent};

use crate::{
    about,
    fields::Field,
    nav,
    row::SettingRow,
    section::Section,
    sections,
    shortcuts::{self, Shortcut},
};

const UPDATE_CHECK: Duration = Duration::from_millis(1100);

pub struct SettingsItem {
    section: Section,
    query: String,
    search: Entity<TextInput>,
    inputs: Vec<Entity<TextInput>>,
    shortcuts: Rc<[Shortcut]>,
    visible_shortcuts: Rc<[usize]>,
    shortcut_scroll: UniformListScrollHandle,
    content_scroll: ScrollHandle,
    checking_updates: bool,
    last_settings: Settings,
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

    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::get(cx).clone();
        let search = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Search settings")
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
                input
            })
            .collect();
        let shortcuts = shortcuts::collect(cx);
        let visible_shortcuts = (0..shortcuts.len()).collect();
        Self {
            section: Section::default(),
            query: String::new(),
            search,
            inputs,
            shortcuts,
            visible_shortcuts,
            shortcut_scroll: UniformListScrollHandle::new(),
            content_scroll: ScrollHandle::new(),
            checking_updates: false,
            last_settings: settings,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn select(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        self.content_scroll.set_offset(point(px(0.), px(0.)));
        if !self.query.is_empty() {
            self.search.update(cx, |search, cx| search.clear(cx));
        }
        window.focus(&self.focus_handle);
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
            session::notify(
                cx,
                NotificationLevel::Warning,
                "No matching settings",
                format!("Nothing matches \u{201c}{}\u{201d}.", self.query),
            );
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
        let mut next = Settings::get(cx).clone();
        match field.apply(&text, &mut next) {
            Ok(value) => {
                Settings::update(cx, |settings| *settings = next);
                session::notify(
                    cx,
                    NotificationLevel::Success,
                    "Setting updated",
                    format!("{} set to {value}.", field.label()),
                );
            }
            Err(message) => {
                let current = field.current(Settings::get(cx));
                input.update(cx, |input, cx| input.set_text(current, cx));
                session::notify(cx, NotificationLevel::Warning, "Invalid value", message);
            }
        }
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

    pub(crate) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.checking_updates {
            return;
        }
        self.checking_updates = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            Timer::after(UPDATE_CHECK).await;
            this.update(cx, |this, cx| {
                this.checking_updates = false;
                cx.notify();
                session::notify(
                    cx,
                    NotificationLevel::Success,
                    "Cryo is up to date",
                    format!("Version {} is the latest preview build.", about::VERSION),
                );
            })
            .ok();
        })
        .detach();
    }

    fn rows(&self, section: Section, settings: &Settings, cx: &App) -> Vec<SettingRow> {
        sections::rows(section, settings, &self.inputs, cx)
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
                            "Reset to defaults",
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
        let header = self.render_section_header(Section::Keyboard, false, cx);
        let table = if self.visible_shortcuts.is_empty() {
            div()
                .flex_1()
                .child(EmptyState::new(
                    IconName::Keyboard,
                    "No shortcuts",
                    "The active keymap has no bindings.",
                ))
                .into_any_element()
        } else {
            uniform_list(
                "settings-shortcuts",
                self.visible_shortcuts.len(),
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    shortcuts::render_rows(&this.shortcuts, &this.visible_shortcuts, range, cx)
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
            about::render(self.checking_updates, cx).into_any_element()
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
                    let shown = self
                        .visible_shortcuts
                        .iter()
                        .filter_map(|ix| self.shortcuts.get(*ix).map(|shortcut| (*ix, shortcut)))
                        .map(|(ix, shortcut)| {
                            shortcuts::render(
                                SharedString::from(format!("shortcut-hit-{ix}")),
                                shortcut,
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
                        "About Cryo",
                        "Version, build information, updates and licenses.",
                        Button::new("open-about", "Open")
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
                    "No matching settings",
                    format!(
                        "Nothing matches \u{201c}{}\u{201d}. Try another word.",
                        self.query
                    ),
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
        TabContent::new("Settings")
            .icon(IconName::Settings, Color::Muted)
            .tooltip("Cryo preferences")
    }

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        Some(SharedString::from(Self::KEY))
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus {
            language: Some(SharedString::from("Settings")),
            ..ItemStatus::default()
        }
    }
}

impl Render for SettingsItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .on_action(cx.listener(Self::cancel))
            .size_full()
            .bg(colors.editor)
            .font_ui(cx)
            .child(nav)
            .child(div().flex_1().min_w_0().h_full().child(content))
    }
}
