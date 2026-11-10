use std::ops::Range;

use domain::{ConnectionId, ConsoleLine};
use gpui::{
    EventEmitter, FocusHandle, Focusable, ScrollStrategy, Subscription, Task,
    UniformListScrollHandle, uniform_list,
};
use session::{ConsoleStore, Session, StoreEvent};
use ui::prelude::*;
use workspace::{Item, ItemEvent, ItemStatus, TabContent};

use crate::filter::LevelFilter;

pub struct ConsoleItem {
    pub(crate) store: Entity<ConsoleStore>,
    pub(crate) level: LevelFilter,
    pub(crate) source: Option<SharedString>,
    pub(crate) query: String,
    pub(crate) visible: Vec<usize>,
    pub(crate) counts: [usize; LevelFilter::ALL.len()],
    pub(crate) sources: Vec<SharedString>,
    pub(crate) processed: usize,
    pub(crate) paused: bool,
    pub(crate) wrap: bool,
    pub(crate) selected: Option<usize>,
    pub(crate) search: Entity<TextInput>,
    pub(crate) prompt: Entity<TextInput>,
    pub(crate) repl_connection: Option<ConnectionId>,
    pub(crate) scroll: UniformListScrollHandle,
    pub(crate) running: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    pub(crate) repl_confirm: Option<(domain::ConnectionId, String)>,
}

impl EventEmitter<ItemEvent> for ConsoleItem {}

impl Focusable for ConsoleItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.prompt.focus_handle(cx)
    }
}

impl ConsoleItem {
    pub const KEY: &'static str = "console";

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = ConsoleStore::global(cx);
        let search = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(t("Search messages…"))
                .icon(IconName::Search)
                .compact()
        });
        let prompt = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(t("Type a statement"))
                .mono()
                .compact()
                .borderless()
        });
        let subscriptions = vec![
            cx.subscribe(&store, |this, _, event: &StoreEvent, cx| {
                match event {
                    StoreEvent::Added if this.paused => {}
                    StoreEvent::Added => this.ingest(cx),
                    StoreEvent::Changed => this.refilter(cx),
                }
                cx.notify();
            }),
            cx.subscribe(&search, |this, input, event: &TextInputEvent, cx| {
                if let TextInputEvent::Changed = event {
                    this.query = input.read(cx).text().trim().to_lowercase();
                    this.refilter(cx);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&prompt, window, |this, _, event: &TextInputEvent, _, cx| {
                if let TextInputEvent::Submitted = event {
                    this.submit(cx);
                }
            }),
        ];
        let repl_connection = Session::global(cx).read(cx).active_id();
        let mut this = Self {
            store,
            level: LevelFilter::All,
            source: None,
            query: String::new(),
            visible: Vec::new(),
            counts: [0; LevelFilter::ALL.len()],
            sources: Vec::new(),
            processed: 0,
            paused: false,
            wrap: false,
            selected: None,
            search,
            prompt,
            repl_connection,
            scroll: UniformListScrollHandle::new(),
            running: None,
            repl_confirm: None,
            _subscriptions: subscriptions,
        };
        this.refilter(cx);
        this
    }

    fn passes_text(&self, line: &ConsoleLine) -> bool {
        if let Some(source) = &self.source
            && line.source.as_ref() != source.as_ref()
        {
            return false;
        }
        self.query.is_empty()
            || line.message.to_lowercase().contains(&self.query)
            || line.source.to_lowercase().contains(&self.query)
    }

    fn take_line(&mut self, ix: usize, line: &ConsoleLine) {
        if !self
            .sources
            .iter()
            .any(|source| source.as_ref() == line.source.as_ref())
        {
            self.sources
                .push(SharedString::from(line.source.to_string()));
        }
        if !self.passes_text(line) {
            return;
        }
        for (slot, filter) in LevelFilter::ALL.iter().enumerate() {
            if filter.matches(line.level) {
                self.counts[slot] += 1;
            }
        }
        if self.level.matches(line.level) {
            self.visible.push(ix);
        }
    }

    pub(crate) fn refilter(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let store = store.read(cx);
        self.visible.clear();
        self.counts = [0; LevelFilter::ALL.len()];
        self.sources = Session::global(cx)
            .read(cx)
            .connections()
            .iter()
            .map(|connection| SharedString::from(connection.name.to_string()))
            .collect();
        let total = store.lines().len();
        let limit = if self.paused {
            self.processed.min(total)
        } else {
            total
        };
        for (ix, line) in store.lines().iter().take(limit).enumerate() {
            self.take_line(ix, line);
        }
        self.processed = limit;
        if self.selected.is_some_and(|ix| ix >= self.processed) {
            self.selected = None;
        }
        self.scroll_to_end();
    }

    fn ingest(&mut self, cx: &mut Context<Self>) {
        if self.store.read(cx).lines().len() < self.processed {
            self.refilter(cx);
            return;
        }
        let store = self.store.clone();
        let lines = store.read(cx).lines();
        for (ix, line) in lines.iter().enumerate().skip(self.processed) {
            self.take_line(ix, line);
        }
        self.processed = lines.len();
        self.scroll_to_end();
    }

    pub(crate) fn scroll_to_end(&self) {
        if !self.paused && !self.visible.is_empty() {
            self.scroll
                .scroll_to_item(self.visible.len() - 1, ScrollStrategy::Bottom);
        }
    }

    pub(crate) fn pending(&self, cx: &App) -> usize {
        self.store
            .read(cx)
            .lines()
            .len()
            .saturating_sub(self.processed)
    }

    pub(crate) fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        if !paused {
            self.ingest(cx);
        }
        cx.notify();
    }

    pub(crate) fn visible_text(&self, cx: &App) -> String {
        let lines = self.store.read(cx).lines();
        self.visible
            .iter()
            .filter_map(|ix| lines.get(*ix))
            .map(line_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) fn set_level(&mut self, level: LevelFilter, cx: &mut Context<Self>) {
        self.level = level;
        self.refilter(cx);
        cx.notify();
    }

    pub(crate) fn set_source(&mut self, source: Option<SharedString>, cx: &mut Context<Self>) {
        self.source = source;
        self.refilter(cx);
        cx.notify();
    }

    pub(crate) fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.level = LevelFilter::All;
        self.source = None;
        self.query.clear();
        self.search.update(cx, |input, cx| input.set_text("", cx));
        self.refilter(cx);
        cx.notify();
    }

    pub(crate) fn has_filters(&self) -> bool {
        self.level != LevelFilter::All || self.source.is_some() || !self.query.is_empty()
    }

    pub(crate) fn connection_by_name(&self, name: &str, cx: &App) -> Option<ConnectionId> {
        Session::global(cx)
            .read(cx)
            .connections()
            .iter()
            .find(|connection| &*connection.name == name)
            .map(|connection| connection.id)
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        if self.visible.is_empty() {
            let has_filters = self.has_filters();
            return div()
                .flex_1()
                .min_h_0()
                .child(ui::EmptyState::new(
                    IconName::Terminal,
                    if has_filters {
                        t("No matching lines")
                    } else {
                        t("Console is empty")
                    },
                    if has_filters {
                        t("Try another level, source or search term.")
                    } else {
                        t("Run a statement below.")
                    },
                ))
                .into_any_element();
        }
        uniform_list(
            "console-lines",
            self.visible.len(),
            cx.processor(|this, range: Range<usize>, _window, cx| this.render_rows(range, cx)),
        )
        .track_scroll(self.scroll.clone())
        .flex_1()
        .min_h_0()
        .bg(colors.editor)
        .font_mono(cx)
        .into_any_element()
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let paused = self.paused;
        let pending = self.pending(cx);
        h_flex()
            .w_full()
            .flex_none()
            .h(rems_from_px(24.))
            .px_3()
            .gap_2()
            .border_t_1()
            .border_color(colors.border_variant)
            .bg(colors.surface)
            .child(div().size(rems_from_px(7.)).rounded_full().bg(if paused {
                colors.warning
            } else {
                colors.success
            }))
            .child(
                Label::new(if paused { t("Paused") } else { t("Live") })
                    .size(LabelSize::XSmall)
                    .color(if paused {
                        Color::Warning
                    } else {
                        Color::Success
                    }),
            )
            .child(
                Label::new(format!(
                    "{} of {} lines",
                    self.visible.len(),
                    self.processed
                ))
                .size(LabelSize::XSmall)
                .color(Color::Muted),
            )
            .when(paused && pending > 0, |this| {
                this.child(
                    Label::new(tf("{} new", &[&pending]))
                        .size(LabelSize::XSmall)
                        .color(Color::Accent),
                )
            })
            .when(self.has_filters(), |this| {
                this.child(div().flex_1()).child(
                    Button::new("console-clear-filters", t("Clear filters"))
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Ghost)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.clear_filters(cx)),
                        ),
                )
            })
    }
}

impl Item for ConsoleItem {
    fn tab_content(&self, _cx: &App) -> TabContent {
        TabContent::new(t("Console"))
            .icon(IconName::Terminal, Color::Success)
            .tooltip(t("Driver and query log"))
    }

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        Some(SharedString::from(Self::KEY))
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        self.repl_connection
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus {
            language: Some(SharedString::from(t("Log"))),
            rows: Some(self.visible.len()),
            ..ItemStatus::default()
        }
    }
}

impl Render for ConsoleItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let toolbar = self.render_toolbar(cx);
        let list = self.render_list(cx);
        let status = self.render_status(cx);
        let repl = self.render_repl(cx);
        v_flex()
            .key_context("Console")
            .size_full()
            .bg(colors.editor)
            .child(toolbar)
            .child(list)
            .child(status)
            .child(repl)
    }
}

pub(crate) fn line_text(line: &ConsoleLine) -> String {
    let duration = line
        .duration_ms
        .map(|ms| format!(" ({ms} ms)"))
        .unwrap_or_default();
    format!(
        "{} {} [{}] {}{duration}",
        line.time,
        line.level.label(),
        line.source,
        line.message
    )
}
