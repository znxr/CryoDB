mod menu;
mod model;
mod ops;
mod panel;
mod saved;

pub use saved::SavedQueriesPanel;

use actions::{menu::Cancel, workspace::FocusSavedQueries};
use gpui::{App, AppContext, KeyBinding};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Cancel, Some("SavedQueriesPanel"))]);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        let panel = cx.new(SavedQueriesPanel::new);
        workspace.add_panel(panel, window, cx);
        workspace.register_action(|workspace, _: &FocusSavedQueries, window, cx| {
            if let Some(panel) = workspace.activate_panel::<SavedQueriesPanel>(window, cx) {
                panel.read(cx).focus_input(window, cx);
            }
        });
    })
    .detach();
}
