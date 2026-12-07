mod item;
mod render;
mod run;

pub use item::TransferItem;

use actions::workspace::{ImportData, TransferData};
use gpui::{App, AppContext};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, action: &TransferData, window, cx| {
            let item = cx.new(|cx| TransferItem::new(action.connection, action.table.clone(), cx));
            workspace.add_item(item, window, cx);
        });
        workspace.register_action(|workspace, action: &ImportData, window, cx| {
            let connection = action
                .connection
                .or_else(|| session::Session::global(cx).read(cx).active_id());
            let item = cx.new(|cx| TransferItem::for_import(connection, action.table.clone(), cx));
            workspace.add_item(item, window, cx);
        });
    })
    .detach();
}
