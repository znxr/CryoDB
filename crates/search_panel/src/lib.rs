mod menu;
mod panel;
mod results;
mod search;

pub use search::SearchPanel;

use actions::workspace::FocusSearch;
use gpui::{App, AppContext};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        let panel = cx.new(SearchPanel::new);
        workspace.add_panel(panel, window, cx);
        workspace.register_action(|workspace, _: &FocusSearch, window, cx| {
            if let Some(panel) = workspace.activate_panel::<SearchPanel>(window, cx) {
                panel.read(cx).focus_input(window, cx);
            }
        });
    })
    .detach();
}
