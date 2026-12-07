mod alter;
mod columns;
mod constraints;
mod ddl;
mod diagram;
mod header;
mod indexes;
mod item;
mod relations;
mod stats;
mod triggers;
mod util;

pub use item::TableStructureItem;

use actions::workspace::{OpenStructure, OpenStructureAt};
use gpui::App;
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, action: &OpenStructure, window, cx| {
            let connection = action.connection;
            let name = action.name.clone();
            let key = TableStructureItem::key(connection, &name);
            workspace.open_or_activate(key, window, cx, move |_, cx| {
                TableStructureItem::new(connection, name, cx)
            });
        });
        workspace.register_action(|workspace, action: &OpenStructureAt, window, cx| {
            let connection = action.connection;
            let name = action.name.clone();
            let key = TableStructureItem::key(connection, &name);
            let item = workspace.open_or_activate(key, window, cx, move |_, cx| {
                TableStructureItem::new(connection, name, cx)
            });
            let focus = action.focus.clone();
            item.update(cx, |item, cx| item.focus_on(focus, cx));
        });
    })
    .detach();
}
