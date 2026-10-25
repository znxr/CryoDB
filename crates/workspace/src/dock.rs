use gpui::{App, EntityId, Pixels, Subscription};

use crate::{
    DockPosition, PanelHandle,
    layout::{
        DEFAULT_DOCK_WIDTH, LEFT_DOCK_MAX_WIDTH, LEFT_DOCK_MIN_WIDTH, RIGHT_DOCK_MAX_WIDTH,
        RIGHT_DOCK_MIN_WIDTH,
    },
};

pub(crate) struct DockedPanel {
    pub handle: Box<dyn PanelHandle>,
    pub _subscriptions: [Subscription; 2],
}

pub(crate) struct Dock {
    pub position: DockPosition,
    pub panels: Vec<DockedPanel>,
    pub active: Option<EntityId>,
    pub open: bool,
    pub zoomed: bool,
    pub width: Option<Pixels>,
}

impl DockPosition {
    pub(crate) fn width_bounds(self) -> (Pixels, Pixels) {
        match self {
            Self::Left => (LEFT_DOCK_MIN_WIDTH, LEFT_DOCK_MAX_WIDTH),
            Self::Right => (RIGHT_DOCK_MIN_WIDTH, RIGHT_DOCK_MAX_WIDTH),
        }
    }

    pub(crate) fn resize_id(self) -> &'static str {
        match self {
            Self::Left => "left-dock",
            Self::Right => "right-dock",
        }
    }
}

impl Dock {
    pub fn new(position: DockPosition, open: bool) -> Self {
        Self {
            position,
            panels: Vec::new(),
            active: None,
            open,
            zoomed: false,
            width: None,
        }
    }

    pub fn active_panel(&self) -> Option<&dyn PanelHandle> {
        self.active
            .and_then(|id| self.panel_by_id(id))
            .or_else(|| self.panels.first().map(|panel| panel.handle.as_ref()))
    }

    pub fn active_panel_id(&self) -> Option<EntityId> {
        self.active_panel().map(|panel| panel.panel_id())
    }

    pub fn panel_by_id(&self, id: EntityId) -> Option<&dyn PanelHandle> {
        self.panels
            .iter()
            .find(|panel| panel.handle.panel_id() == id)
            .map(|panel| panel.handle.as_ref())
    }

    pub fn contains(&self, id: EntityId) -> bool {
        self.panel_by_id(id).is_some()
    }

    pub fn insert(&mut self, panel: DockedPanel, cx: &App) {
        let order = panel.handle.order(cx);
        let ix = self
            .panels
            .iter()
            .position(|existing| existing.handle.order(cx) > order)
            .unwrap_or(self.panels.len());
        self.panels.insert(ix, panel);
    }

    pub fn is_zoomed(&self) -> bool {
        self.open && self.zoomed
    }

    pub fn width(&self, cx: &App) -> Pixels {
        let (min, max) = self.position.width_bounds();
        let fallback = self
            .active_panel()
            .map_or(DEFAULT_DOCK_WIDTH, |panel| panel.default_width(cx));
        self.width.unwrap_or(fallback).clamp(min, max)
    }

    pub fn set_width(&mut self, width: Pixels) {
        let (min, max) = self.position.width_bounds();
        self.width = Some(width.clamp(min, max));
    }
}
