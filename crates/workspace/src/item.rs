use domain::ConnectionId;
use gpui::SharedString;
use gpui::{AnyView, App, Entity, EntityId, EventEmitter, FocusHandle, Focusable, Render};
use ui::{Color, IconName};

#[derive(Clone, PartialEq, Debug, Default)]
pub struct TabContent {
    pub label: SharedString,
    pub icon: Option<(IconName, Color)>,
    pub dirty: bool,
    pub tooltip: Option<SharedString>,
}

impl TabContent {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    pub fn icon(mut self, icon: IconName, color: Color) -> Self {
        self.icon = Some((icon, color));
        self
    }

    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum StateIndicator {
    Spinner,
    Dot(Color),
}

#[derive(Clone, PartialEq, Debug)]
pub struct ItemState {
    pub label: SharedString,
    pub indicator: Option<StateIndicator>,
    pub color: Color,
    pub detail: Option<SharedString>,
}

impl ItemState {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            indicator: None,
            color: Color::Muted,
            detail: None,
        }
    }

    pub fn busy(label: impl Into<SharedString>) -> Self {
        Self::new(label).indicator(StateIndicator::Spinner)
    }

    pub fn unsaved(label: impl Into<SharedString>) -> Self {
        Self::new(label).indicator(StateIndicator::Dot(Color::Warning))
    }

    pub fn indicator(mut self, indicator: StateIndicator) -> Self {
        self.indicator = Some(indicator);
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct ItemStatus {
    pub cursor: Option<(usize, usize)>,
    pub language: Option<SharedString>,
    pub rows: Option<usize>,
    pub selection: Option<SharedString>,
    pub state: Option<ItemState>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemEvent {
    UpdateTab,
    Close,
}

pub trait Item: Render + Focusable + EventEmitter<ItemEvent> {
    fn tab_content(&self, cx: &App) -> TabContent;

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        None
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        None
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus::default()
    }

    fn can_rename(&self, _cx: &App) -> bool {
        false
    }

    fn runs_queries(&self, _cx: &App) -> bool {
        false
    }

    fn rename(&mut self, _title: SharedString, _cx: &mut gpui::Context<Self>) {}
}

pub trait ItemHandle: 'static {
    fn item_id(&self) -> EntityId;
    fn to_any(&self) -> AnyView;
    fn tab_content(&self, cx: &App) -> TabContent;
    fn dedup_key(&self, cx: &App) -> Option<SharedString>;
    fn connection(&self, cx: &App) -> Option<ConnectionId>;
    fn status(&self, cx: &App) -> ItemStatus;
    fn can_rename(&self, cx: &App) -> bool;
    fn runs_queries(&self, cx: &App) -> bool;
    fn rename(&self, title: SharedString, cx: &mut App);
    fn focus_handle(&self, cx: &App) -> FocusHandle;
    fn boxed_clone(&self) -> Box<dyn ItemHandle>;
}

impl<T: Item> ItemHandle for Entity<T> {
    fn item_id(&self) -> EntityId {
        self.entity_id()
    }

    fn to_any(&self) -> AnyView {
        self.clone().into()
    }

    fn tab_content(&self, cx: &App) -> TabContent {
        self.read(cx).tab_content(cx)
    }

    fn dedup_key(&self, cx: &App) -> Option<SharedString> {
        self.read(cx).dedup_key(cx)
    }

    fn connection(&self, cx: &App) -> Option<ConnectionId> {
        self.read(cx).connection(cx)
    }

    fn status(&self, cx: &App) -> ItemStatus {
        self.read(cx).status(cx)
    }

    fn can_rename(&self, cx: &App) -> bool {
        self.read(cx).can_rename(cx)
    }

    fn runs_queries(&self, cx: &App) -> bool {
        self.read(cx).runs_queries(cx)
    }

    fn rename(&self, title: SharedString, cx: &mut App) {
        self.update(cx, |item, cx| item.rename(title, cx));
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }

    fn boxed_clone(&self) -> Box<dyn ItemHandle> {
        Box::new(self.clone())
    }
}

impl dyn ItemHandle {
    pub fn downcast<T: Item>(&self) -> Option<Entity<T>> {
        self.to_any().downcast::<T>().ok()
    }

    pub fn is<T: Item>(&self) -> bool {
        self.downcast::<T>().is_some()
    }
}
