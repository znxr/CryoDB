mod catalog;
mod dialog;
mod driver_list;
mod fields;
mod form;

pub use dialog::ConnectionDialog;

use actions::workspace::{EditConnection, NewConnection};
use gpui::App;
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &NewConnection, window, cx| {
            workspace.toggle_modal(window, cx, ConnectionDialog::new);
        });
        workspace.register_action(|workspace, action: &EditConnection, window, cx| {
            let id = action.connection;
            workspace.hide_modal(window, cx);
            workspace.toggle_modal(window, cx, move |window, cx| {
                ConnectionDialog::edit(id, window, cx)
            });
        });
    })
    .detach();
}
