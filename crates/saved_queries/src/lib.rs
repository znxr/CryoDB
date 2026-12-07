mod menu;
mod model;
mod ops;
mod panel;
mod saved;

pub use saved::SavedQueriesPanel;

use actions::workspace::{FocusSavedQueries, OpenSavedQuery, RevealSavedQuery};
use gpui::{App, AppContext};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        let panel = cx.new(SavedQueriesPanel::new);
        workspace.add_panel(panel, window, cx);
        workspace
            .register_action(|workspace, _: &FocusSavedQueries, window, cx| {
                if let Some(panel) = workspace.activate_panel::<SavedQueriesPanel>(window, cx) {
                    panel.read(cx).focus_input(window, cx);
                }
            })
            .register_action(|workspace, action: &OpenSavedQuery, window, cx| {
                let Some(query) = ops::query(action.id, cx) else {
                    return;
                };
                ops::open(workspace, &query, window, cx);
                if let Some(panel) = workspace.panel::<SavedQueriesPanel>(cx) {
                    panel.update(cx, |panel, cx| panel.select(action.id, cx));
                }
            })
            .register_action(|workspace, action: &RevealSavedQuery, window, cx| {
                if let Some(panel) = workspace.activate_panel::<SavedQueriesPanel>(window, cx) {
                    panel.update(cx, |panel, cx| panel.reveal(action.id, cx));
                }
            });
    })
    .detach();
}
