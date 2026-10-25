mod chrome;
mod filter;
mod menu;
mod popover;
mod rows;
mod state;
mod toasts;

pub use popover::NotificationPopover;
pub use toasts::ToastStack;

use actions::workspace::ToggleNotifications;
use gpui::{App, AppContext};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        if window.is_none() {
            return;
        }
        let toasts = cx.new(ToastStack::new);
        workspace.add_floating_view(toasts.into(), cx);
        workspace.register_action(|_, _: &ToggleNotifications, window, cx| {
            popover::toggle(window, cx);
        });
    })
    .detach();
}
