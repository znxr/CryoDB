use gpui::{Action, AnyView, App, Entity, EntityId, EventEmitter, FocusHandle, Focusable, Render};
use gpui::{Pixels, SharedString};
use ui::IconName;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DockPosition {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelEvent {
    Close,
    ToggleZoom,
}

pub trait Panel: Render + Focusable + EventEmitter<PanelEvent> {
    fn position(&self) -> DockPosition;
    fn title(&self) -> SharedString;
    fn icon(&self) -> IconName;
    fn order(&self) -> u32;
    fn default_width(&self) -> Pixels;

    fn focus_action(&self) -> Option<Box<dyn Action>> {
        None
    }

    fn badge(&self, _cx: &App) -> Option<usize> {
        None
    }
}

pub trait PanelHandle: 'static {
    fn panel_id(&self) -> EntityId;
    fn to_any(&self) -> AnyView;
    fn position(&self, cx: &App) -> DockPosition;
    fn title(&self, cx: &App) -> SharedString;
    fn icon(&self, cx: &App) -> IconName;
    fn order(&self, cx: &App) -> u32;
    fn default_width(&self, cx: &App) -> Pixels;
    fn key_hint(&self, cx: &App) -> Option<SharedString>;
    fn badge(&self, cx: &App) -> Option<usize>;
    fn focus_handle(&self, cx: &App) -> FocusHandle;
}

impl<P: Panel> PanelHandle for Entity<P> {
    fn panel_id(&self) -> EntityId {
        self.entity_id()
    }

    fn to_any(&self) -> AnyView {
        self.clone().into()
    }

    fn position(&self, cx: &App) -> DockPosition {
        self.read(cx).position()
    }

    fn title(&self, cx: &App) -> SharedString {
        self.read(cx).title()
    }

    fn icon(&self, cx: &App) -> IconName {
        self.read(cx).icon()
    }

    fn order(&self, cx: &App) -> u32 {
        self.read(cx).order()
    }

    fn default_width(&self, cx: &App) -> Pixels {
        self.read(cx).default_width()
    }

    fn key_hint(&self, cx: &App) -> Option<SharedString> {
        self.read(cx)
            .focus_action()
            .and_then(|action| ui::action_key(action.as_ref(), cx))
    }

    fn badge(&self, cx: &App) -> Option<usize> {
        self.read(cx).badge(cx)
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }
}

impl dyn PanelHandle {
    pub fn downcast<P: Panel>(&self) -> Option<Entity<P>> {
        self.to_any().downcast::<P>().ok()
    }
}
