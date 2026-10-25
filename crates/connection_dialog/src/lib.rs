use actions::workspace::{EditConnection, NewConnection};
use gpui::App;
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace
            .register_action(|workspace, _: &NewConnection, window, cx| {
                auth::open_editor(workspace, None, window, cx);
            })
            .register_action(|workspace, action: &EditConnection, window, cx| {
                auth::open_editor(workspace, Some(action.connection), window, cx);
            });
    })
    .detach();
}
