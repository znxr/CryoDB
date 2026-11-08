mod explorer;
mod keyboard;
mod ops;
mod panel;
mod row_menu;
mod toolbar;
mod tree;

pub use explorer::Explorer;
pub use tree::NodeKey;

use actions::{menu::Cancel, workspace::FocusExplorer};
use gpui::{App, AppContext, KeyBinding};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Cancel, Some("Explorer"))]);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        let explorer = cx.new(Explorer::new);
        workspace.add_panel(explorer, window, cx);
        workspace.register_action(|workspace, _: &FocusExplorer, window, cx| {
            workspace.activate_panel::<Explorer>(window, cx);
            if let Some(explorer) = workspace.panel::<Explorer>(cx) {
                let filter = gpui::Focusable::focus_handle(&explorer.read(cx).filter, cx);
                window.focus(&filter);
            }
        });
    })
    .detach();
}
