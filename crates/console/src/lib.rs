mod filter;
mod item;
mod repl;
mod rows;
mod toolbar;

pub use item::ConsoleItem;

use actions::workspace::OpenConsole;
use gpui::{App, SharedString};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, _: &OpenConsole, window, cx| {
            workspace.exit_zoom();
            workspace.open_or_activate(
                SharedString::from(ConsoleItem::KEY),
                window,
                cx,
                ConsoleItem::new,
            );
        });
    })
    .detach();
}
