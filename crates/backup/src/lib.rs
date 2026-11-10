mod item;

pub use item::BackupItem;

use actions::workspace::BackupDatabase;
use gpui::{App, AppContext};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, action: &BackupDatabase, window, cx| {
            let connection = action
                .connection
                .or_else(|| session::Session::global(cx).read(cx).active_id());
            let item = cx.new(|cx| BackupItem::new(connection, cx));
            workspace.add_item(item, window, cx);
        });
    })
    .detach();
}
