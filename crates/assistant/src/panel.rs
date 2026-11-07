use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use actions::{
    assistant::{SendMessage, ToggleAssistant},
    menu::Cancel,
};
use domain::{ConnectionId, ToolOutput};
use gpui::{
    Action, Animation, AnimationExt, AnyWindowHandle, EventEmitter, FocusHandle, Focusable,
    ListAlignment, ListOffset, ListState, Subscription, Task, Timer, UniformListScrollHandle,
    WeakEntity, ease_out_quint,
};
use session::{Session, db::CancelToken, storage::Storage};
use settings::{AiStore, ModelList, Settings};
use ui::prelude::*;
use workspace::{DockPosition, Panel, PanelEvent, Workspace};

use crate::{
    context::ContextState,
    motion::{Glide, MOTION_DURATION, Motion},
    store::StoredConversation,
    thread::Thread,
    tools,
};

pub(crate) const ASSISTANT_NAME: &str = "Cryo AI";
pub(crate) const COLUMN_WIDTH: Pixels = px(820.);
pub(crate) const SIDEBAR_WIDTH: Pixels = px(240.);
pub(crate) const COMPOSER_ESTIMATE: Pixels = px(150.);
pub(crate) const COLLAPSE_AFTER: Pixels = px(120.);
pub(crate) const EXPAND_WITHIN: Pixels = px(40.);
pub(crate) const FADE_OVERLAP: Pixels = px(16.);

pub(crate) fn ellipsis(text: impl Into<SharedString>) -> Div {
    div().min_w_0().ellipsis().child(text.into())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Mode {
    Ask,
    #[default]
    Agent,
}

pub(crate) struct Run {
    pub thread: u32,
    pub message: u32,
    pub handle: Option<ai::AgentHandle>,
    pub cancel: CancelToken,
    pub tool_ids: HashMap<String, u32>,
    pub outputs: HashMap<String, ToolOutput>,
    pub config: Option<ai::AiConfig>,
    pub status: Option<SharedString>,
    pub stopping: bool,
    pub _tasks: Vec<Task<()>>,
}

impl Run {
    pub fn new(thread: u32, message: u32) -> Self {
        Self {
            thread,
            message,
            handle: None,
            cancel: CancelToken::new(),
            tool_ids: HashMap::new(),
            outputs: HashMap::new(),
            config: None,
            status: None,
            stopping: false,
            _tasks: Vec::new(),
        }
    }

    pub fn tool_key(&self, id: u32) -> Option<&str> {
        self.tool_ids
            .iter()
            .find(|(_, value)| **value == id)
            .map(|(key, _)| key.as_str())
    }
}

pub(crate) struct Rename {
    pub thread: u32,
    pub input: Entity<TextInput>,
    pub _subscription: Subscription,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct WorkspaceSnapshot {
    pub zoomed: bool,
    pub connection: Option<(ConnectionId, SharedString)>,
    pub tab: Option<SharedString>,
    pub rows: Option<usize>,
}

pub struct AssistantPanel {
    pub(crate) workspace: WeakEntity<Workspace>,
    pub(crate) threads: Vec<Thread>,
    pub(crate) active: usize,
    pub(crate) enabled_tools: HashSet<&'static str>,
    pub(crate) mode: Mode,
    pub(crate) composer: Entity<TextInput>,
    pub(crate) search: Entity<TextInput>,
    pub(crate) search_query: String,
    pub(crate) renaming: Option<Rename>,
    pub(crate) list: ListState,
    pub(crate) sidebar_scroll: UniformListScrollHandle,
    pub(crate) runs: Vec<Run>,
    pub(crate) drafts: HashMap<Option<ConnectionId>, String>,
    pub(crate) snapshot: WorkspaceSnapshot,
    pub(crate) context: ContextState,
    pub(crate) layout_epoch: usize,
    pub(crate) composer_height: Rc<Cell<Pixels>>,
    pub(crate) toolbar_height: Rc<Cell<Pixels>>,
    pub(crate) cluster_width: Rc<Cell<Pixels>>,
    pub(crate) compact: bool,
    pub(crate) composer_motion: Motion,
    pub(crate) pill_motion: Motion,
    pub(crate) unseen: bool,
    pub(crate) glide: Option<Glide>,
    pub(crate) window: AnyWindowHandle,
    pub(crate) storage: Storage,
    pub(crate) feedback: crate::feedback::FeedbackMemory,
    pub(crate) title_tasks: HashMap<u32, Task<()>>,
    pub(crate) pending_draft: Option<crate::agent::SqlDraft>,
    user_scrolled: Rc<Cell<bool>>,
    settle: Option<Task<()>>,
    next_id: u32,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for AssistantPanel {}

impl Focusable for AssistantPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.composer.focus_handle(cx)
    }
}

impl AssistantPanel {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let storage = Session::global(cx).read(cx).storage().clone();
        let composer = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(t("Ask Cryo AI about your data…"))
                .multiline(6)
                .borderless()
        });
        let search = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(t("Search chats…"))
                .icon(IconName::Search)
                .compact()
        });
        let composer_focus = composer.focus_handle(cx);
        let mut subscriptions = vec![
            cx.on_focus(&composer_focus, window, |this, _, cx| {
                this.warm_models(cx);
                cx.notify();
            }),
            cx.on_blur(&composer_focus, window, |_, _, cx| cx.notify()),
            cx.observe(&workspace, |this, _, cx| this.sync_workspace(cx)),
            cx.observe(&Session::global(cx), |this, _, cx| this.sync_workspace(cx)),
            cx.observe_global::<Settings>(|_, cx| cx.notify()),
            cx.subscribe(
                &composer,
                |this, _, event: &TextInputEvent, cx| match event {
                    TextInputEvent::Changed => cx.notify(),
                    TextInputEvent::Submitted => this.send(cx),
                },
            ),
            cx.subscribe(&search, |this, input, event: &TextInputEvent, cx| {
                if let TextInputEvent::Changed = event {
                    this.search_query = input.read(cx).text().trim().to_lowercase();
                    cx.notify();
                }
            }),
        ];
        if let Some(store) = AiStore::global(cx) {
            subscriptions.push(cx.observe(&store, |_, _, cx| cx.notify()));
        }
        let loaded = storage.load_conversation_index();
        if let Some(issue) = loaded.issue {
            eprintln!("cryo: {issue}");
        }
        let mut next_id = 1;
        let mut threads = vec![Thread::empty(next_id, None)];
        for meta in loaded.value.conversations() {
            next_id += 1;
            threads.push(Thread::from_meta(next_id, meta));
        }
        let list = ListState::new(0, ListAlignment::Bottom, px(600.));
        let user_scrolled = Rc::new(Cell::new(false));
        let scrolled = user_scrolled.clone();
        list.set_scroll_handler(move |_, _, _| scrolled.set(true));
        let weak = cx.entity().downgrade();
        cx.defer(move |cx| {
            weak.update(cx, |this, cx| this.sync_workspace(cx)).ok();
        });
        Self {
            workspace: workspace.downgrade(),
            threads,
            active: 0,
            enabled_tools: tools::default_tools(),
            mode: Mode::default(),
            composer,
            search,
            search_query: String::new(),
            renaming: None,
            list,
            sidebar_scroll: UniformListScrollHandle::new(),
            runs: Vec::new(),
            drafts: HashMap::new(),
            snapshot: WorkspaceSnapshot::default(),
            context: ContextState::default(),
            layout_epoch: 0,
            composer_height: Rc::new(Cell::new(COMPOSER_ESTIMATE)),
            toolbar_height: Rc::new(Cell::new(px(40.))),
            cluster_width: Rc::new(Cell::new(px(160.))),
            compact: false,
            composer_motion: Motion::new(1.),
            pill_motion: Motion::new(0.),
            unseen: false,
            glide: None,
            window: window.window_handle(),
            feedback: crate::feedback::FeedbackMemory::load(&storage),
            storage,
            title_tasks: HashMap::new(),
            pending_draft: None,
            user_scrolled,
            settle: None,
            next_id: next_id + 100,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn is_enabled(&self, cx: &App) -> bool {
        cx.try_global::<Settings>()
            .is_none_or(|settings| settings.assistant.enabled)
    }

    pub(crate) fn is_ready(&self, cx: &App) -> bool {
        AiStore::global(cx).is_some_and(|store| store.read(cx).is_ready())
    }

    fn warm_models(&self, cx: &mut Context<Self>) {
        let Some(store) = AiStore::global(cx) else {
            return;
        };
        let state = store.read(cx);
        if state.is_ready() && state.models() == ModelList::Idle {
            store.update(cx, |store, cx| store.refresh_models(cx));
        }
    }

    pub(crate) fn ensure_loaded(&mut self, index: usize) {
        let Some(thread) = self.threads.get(index) else {
            return;
        };
        if thread.loaded {
            return;
        }
        let key = thread.key.clone();
        let loaded = self.storage.load_conversation::<StoredConversation>(&key);
        if let Some(issue) = loaded.issue {
            eprintln!("cryo: {issue}");
        }
        let mut next = self.next_id;
        let messages = loaded.value.into_messages(|| {
            next += 1;
            next
        });
        self.next_id = next;
        if let Some(thread) = self.threads.get_mut(index) {
            thread.messages = messages;
            thread.loaded = true;
        }
    }

    pub(crate) fn persist(&self, thread_id: u32, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.iter().find(|thread| thread.id == thread_id) else {
            return;
        };
        if !thread.loaded || thread.messages.is_empty() {
            return;
        }
        let meta = thread.meta();
        let body = StoredConversation::from_messages(&thread.messages);
        let storage = self.storage.clone();
        cx.background_spawn(async move {
            if let Err(error) = storage.save_conversation(&meta, &body) {
                eprintln!("cryo: failed to save the chat: {error}");
            }
        })
        .detach();
    }

    pub(crate) fn next_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    pub(crate) fn sync_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let snapshot = {
            let workspace = workspace.read(cx);
            let session = workspace.session().read(cx);
            let connection = workspace.active_connection_id(cx).and_then(|id| {
                session
                    .connection(id)
                    .map(|found| (id, SharedString::from(found.name.clone())))
            });
            let item = workspace.active_item();
            WorkspaceSnapshot {
                zoomed: workspace.is_zoomed(DockPosition::Right),
                connection,
                tab: item.as_ref().map(|item| item.tab_content(cx).label),
                rows: item.as_ref().and_then(|item| item.status(cx).rows),
            }
        };
        if snapshot == self.snapshot {
            return;
        }
        if snapshot.zoomed != self.snapshot.zoomed {
            self.layout_epoch += 1;
        }
        let previous = self.snapshot.connection.as_ref().map(|(id, _)| *id);
        let next = snapshot.connection.as_ref().map(|(id, _)| *id);
        self.snapshot = snapshot;
        if previous != next && previous.is_some() {
            self.switch_connection(previous, next, cx);
        }
        cx.notify();
    }

    pub(crate) fn focus_composer(&self, window: &mut Window, cx: &App) {
        self.composer.read(cx).focus(window);
    }

    pub(crate) fn run_of_message(&self, message: u32) -> Option<&Run> {
        self.runs.iter().find(|run| run.message == message)
    }

    pub(crate) fn run_of_message_mut(&mut self, message: u32) -> Option<&mut Run> {
        self.runs.iter_mut().find(|run| run.message == message)
    }

    pub(crate) fn run_of_thread(&self, thread: u32) -> Option<&Run> {
        self.runs.iter().find(|run| run.thread == thread)
    }

    fn switch_connection(
        &mut self,
        previous: Option<ConnectionId>,
        next: Option<ConnectionId>,
        cx: &mut Context<Self>,
    ) {
        let draft = self.composer.read(cx).text().to_string();
        if draft.trim().is_empty() {
            self.drafts.remove(&previous);
        } else {
            self.drafts.insert(previous, draft);
        }
        let restored = self.drafts.remove(&next).unwrap_or_default();
        self.composer
            .update(cx, |input, cx| input.set_text(restored, cx));
        let Some(next) = next else {
            return;
        };
        let current = self.active_thread().and_then(|thread| thread.connection);
        if current.is_none_or(|id| id == next) {
            return;
        }
        let target = self
            .threads
            .iter()
            .position(|thread| thread.connection == Some(next));
        let index = match target {
            Some(index) => index,
            None => {
                let id = self.next_id();
                self.threads
                    .retain(|thread| !(thread.loaded && thread.messages.is_empty()));
                self.threads.insert(0, Thread::empty(id, Some(next)));
                0
            }
        };
        self.ensure_loaded(index);
        self.active = index;
        self.context.clear();
        self.reset_list();
        self.scroll_to_end();
    }

    pub(crate) fn active_thread(&self) -> Option<&Thread> {
        self.threads.get(self.active)
    }

    pub(crate) fn thread_index(&self, id: u32) -> Option<usize> {
        self.threads.iter().position(|thread| thread.id == id)
    }

    pub(crate) fn list_padding(&self) -> Pixels {
        (self.composer_height.get() - FADE_OVERLAP).max(px(0.))
    }

    pub(crate) fn distance_from_end(&self) -> Pixels {
        let count = self.list.item_count();
        if count == 0 || self.list.logical_scroll_top().item_ix >= count {
            return px(0.);
        }
        let padding = self.list_padding();
        let max = self.list.max_offset_for_scrollbar().height;
        if max > px(0.) {
            let top = -self.list.scroll_px_offset_for_scrollbar().y;
            return (max + padding - top).max(px(0.));
        }
        let viewport = self.list.viewport_bounds();
        self.list
            .bounds_for_item(count - 1)
            .map_or(px(0.), |bounds| {
                (bounds.bottom() + padding - viewport.bottom()).max(px(0.))
            })
    }

    pub(crate) fn scroll_to_end(&mut self) {
        self.glide = None;
        self.list.scroll_to(ListOffset {
            item_ix: self.list.item_count(),
            offset_in_item: px(0.),
        });
    }

    pub(crate) fn glide_to_end(&mut self, cx: &mut Context<Self>) {
        let distance = self.distance_from_end();
        let limit = (self.list.viewport_bounds().size.height * 0.9).max(px(240.));
        if distance > limit {
            self.list.scroll_by(distance - limit);
        }
        self.glide = Some(Glide::new(f32::from(distance.min(limit))));
        self.unseen = false;
        cx.notify();
    }

    pub(crate) fn reset_list(&self) {
        let count = self
            .active_thread()
            .map_or(0, |thread| thread.messages.len());
        self.list.reset(count);
    }

    pub(crate) fn remeasure(&mut self, thread_id: u32, message_id: u32, follow: bool) {
        let Some(thread) = self.active_thread().filter(|thread| thread.id == thread_id) else {
            return;
        };
        let near_end = self.distance_from_end() <= EXPAND_WITHIN;
        let count = thread.messages.len();
        let old = self.list.item_count();
        if count < old {
            self.list.reset(count);
        } else {
            if let Some(ix) = thread.message_index(message_id).filter(|ix| *ix < old) {
                self.list.splice(ix..ix + 1, 1);
            }
            if count > old {
                self.list.splice(old..old, count - old);
            }
        }
        if follow && near_end {
            self.scroll_to_end();
        } else if follow {
            self.unseen = true;
        }
    }

    fn sync_motion(&mut self, has_messages: bool, window: &mut Window, cx: &mut Context<Self>) {
        let scrolled = self.user_scrolled.replace(false);
        if scrolled {
            self.glide = None;
        }
        if let Some(glide) = self.glide {
            match glide.remaining() {
                Some(remaining) => {
                    let distance = self.distance_from_end();
                    if distance > px(remaining) {
                        self.list.scroll_by(distance - px(remaining));
                    }
                    window.request_animation_frame();
                }
                None => self.scroll_to_end(),
            }
        }
        let distance = if has_messages {
            self.distance_from_end()
        } else {
            px(0.)
        };
        let composer = self.composer.read(cx);
        let engaged = composer.is_focused(window) || !composer.is_empty();
        if engaged || distance <= EXPAND_WITHIN {
            self.compact = false;
        } else if scrolled && distance > COLLAPSE_AFTER {
            self.compact = true;
        }
        if distance <= EXPAND_WITHIN {
            self.unseen = false;
        }
        let pill = if self.glide.is_some() || distance <= EXPAND_WITHIN {
            false
        } else if distance > COLLAPSE_AFTER || self.unseen {
            true
        } else {
            self.pill_motion.target() > 0.
        };
        let composer_changed = self.composer_motion.set(if self.compact { 0. } else { 1. });
        let pill_changed = self.pill_motion.set(if pill { 1. } else { 0. });
        if composer_changed || pill_changed {
            self.settle = Some(cx.spawn(async move |this, cx| {
                Timer::after(MOTION_DURATION + Duration::from_millis(32)).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            }));
        }
    }

    pub(crate) fn connection_name(&self, cx: &App) -> Option<SharedString> {
        let thread_connection = self.active_thread().and_then(|thread| thread.connection);
        match (thread_connection, &self.snapshot.connection) {
            (Some(id), _) => Session::global(cx)
                .read(cx)
                .connection(id)
                .map(|found| SharedString::from(found.name.clone())),
            (None, Some((_, name))) => Some(name.clone()),
            (None, None) => None,
        }
    }

    pub(crate) fn sql_connection(&self) -> Option<ConnectionId> {
        self.active_thread()
            .and_then(|thread| thread.connection)
            .or(self.snapshot.connection.as_ref().map(|(id, _)| *id))
    }
}

impl Panel for AssistantPanel {
    fn position(&self) -> DockPosition {
        DockPosition::Right
    }

    fn title(&self) -> SharedString {
        SharedString::from(ASSISTANT_NAME)
    }

    fn icon(&self) -> IconName {
        IconName::Sparkles
    }

    fn order(&self) -> u32 {
        0
    }

    fn default_width(&self) -> Pixels {
        px(420.)
    }

    fn focus_action(&self) -> Option<Box<dyn Action>> {
        Some(Box::new(ToggleAssistant))
    }
}

impl Render for AssistantPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(draft) = self.pending_draft.take() {
            let zoomed = self.snapshot.zoomed;
            window.defer(cx, move |window, cx| {
                crate::parts::open_sql(
                    draft.connection,
                    draft.sql.into(),
                    if draft.run {
                        crate::parts::SqlRun::ReadOnly
                    } else {
                        crate::parts::SqlRun::No
                    },
                    zoomed,
                    window,
                    cx,
                );
            });
        }
        if !self.is_enabled(cx) {
            return self.render_disabled(cx).into_any_element();
        }
        let zoomed = self.snapshot.zoomed;
        let colors = cx.theme().colors;
        let epoch = self.layout_epoch;

        let has_messages = self
            .active_thread()
            .is_some_and(|thread| !thread.messages.is_empty());
        self.sync_motion(has_messages, window, cx);

        let body = if has_messages {
            self.render_messages(cx)
        } else {
            self.render_empty(cx).into_any_element()
        };

        let stage = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(body)
            .child(self.render_composer(cx));

        let main = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.render_header(cx))
            .child(stage)
            .with_animation(
                ("assistant-layout", epoch),
                Animation::new(MOTION_DURATION).with_easing(ease_out_quint()),
                |this, delta| this.opacity(0.3 + 0.7 * delta),
            );

        let sidebar = zoomed.then(|| {
            self.render_sidebar(cx).with_animation(
                ("assistant-sidebar", epoch),
                Animation::new(Duration::from_millis(240)).with_easing(ease_out_quint()),
                |this, delta| this.w(SIDEBAR_WIDTH * delta),
            )
        });

        h_flex()
            .size_full()
            .overflow_hidden()
            .bg(colors.surface)
            .font_ui(cx)
            .key_context("AssistantPanel")
            .on_action(cx.listener(|this, _: &SendMessage, _, cx| this.send(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                if this.renaming.is_some() {
                    this.cancel_rename(cx);
                } else if this.is_generating() {
                    this.stop(cx);
                } else {
                    cx.propagate();
                }
            }))
            .children(sidebar)
            .child(main)
            .into_any_element()
    }
}
