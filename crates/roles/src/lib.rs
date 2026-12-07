mod item;

pub use item::RolesItem;

use actions::workspace::ManageRoles;
use gpui::App;
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, action: &ManageRoles, window, cx| {
            let connection = action.connection;
            workspace.open_or_activate(
                RolesItem::key(connection),
                window,
                cx,
                move |window, cx| RolesItem::new(connection, window, cx),
            );
        });
    })
    .detach();
}
