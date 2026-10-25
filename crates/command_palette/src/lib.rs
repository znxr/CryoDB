mod commands;
mod entry;
mod menu;
mod mode;
mod palette;
mod recent;
mod render;
mod sources;

pub use palette::CommandPalette;

use actions::workspace::ToggleCommandPalette;
use gpui::App;
use workspace::{ModalPlacement, Workspace};

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _window, _cx| {
        workspace.register_action(|workspace, _: &ToggleCommandPalette, window, cx| {
            let handle = workspace.weak_handle();
            workspace.toggle_modal_placed(ModalPlacement::Top, window, cx, move |window, cx| {
                CommandPalette::new(handle, window, cx)
            });
        });
    })
    .detach();
}
