mod item;
mod render;
mod schemas;

pub use item::TableCompareItem;
pub use schemas::SchemaCompareItem;

use actions::workspace::{CompareSchemas, CompareTable};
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
        workspace.register_action(|workspace, action: &CompareSchemas, window, cx| {
            let source = action
                .connection
                .or_else(|| session::Session::global(cx).read(cx).active_id());
            let item = cx.new(|cx| SchemaCompareItem::new(source, cx));
            workspace.add_item(item, window, cx);
        });
    })
    .detach();
}
