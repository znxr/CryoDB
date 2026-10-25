mod history;
mod menu;
mod ops;
mod panel;
mod rows;

pub use history::HistoryPanel;

use actions::{menu::Cancel, workspace::FocusHistory};
use gpui::{App, AppContext, KeyBinding};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Cancel, Some("HistoryPanel"))]);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        let panel = cx.new(HistoryPanel::new);
        workspace.add_panel(panel, window, cx);
        workspace.register_action(|workspace, _: &FocusHistory, window, cx| {
            if let Some(panel) = workspace.activate_panel::<HistoryPanel>(window, cx) {
                panel.read(cx).focus_input(window, cx);
            }
        });
    })
    .detach();
}
