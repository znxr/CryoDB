mod activity_bar;
mod builtin_actions;
mod caption_buttons;
mod diagram_tools;
mod dock;
mod dock_view;
mod item;
mod layout;
mod modal_layer;
mod pane;
mod pane_view;
mod panel;
mod render;
mod status_bar;
mod tab_rename;
mod title_bar;
mod window_frame;
mod workspace;

pub use diagram_tools::{DiagramToolCall, DiagramToolHandler, diagram_tools, set_diagram_tools};
pub use item::{Item, ItemEvent, ItemHandle, ItemState, ItemStatus, StateIndicator, TabContent};
pub use layout::PANEL_FOOTER_HEIGHT;
pub use modal_layer::ModalPlacement;
pub use panel::{DockPosition, Panel, PanelEvent, PanelHandle};
pub use workspace::{StatusSide, Workspace};

use actions::workspace::Quit;
use gpui::App;

pub fn ai_enabled(cx: &App) -> bool {
    cx.try_global::<settings::Settings>()
        .is_none_or(|settings| settings.assistant.enabled)
}

pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
}
