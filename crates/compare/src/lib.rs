mod item;
mod render;

pub use item::TableCompareItem;

use actions::workspace::CompareTable;
use gpui::{App, AppContext};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, action: &CompareTable, window, cx| {
            let item = cx.new(|cx| {
                TableCompareItem::new(action.connection, action.name.clone(), window, cx)
            });
            workspace.add_item(item, window, cx);
        });
    })
    .detach();
}
