mod agent;
mod annotations;
mod edit;
mod item;
mod model;

pub use item::SchemaDiagram;

use actions::workspace::OpenDiagram;
use gpui::App;
use workspace::Workspace;

pub fn init(cx: &mut App) {
    agent::register(cx);
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, action: &OpenDiagram, window, cx| {
            let connection = action.connection;
            let schema = action.schema.as_ref().map(|schema| schema.to_string());
            workspace.open_or_activate(
                SchemaDiagram::key(connection, schema.as_deref()),
                window,
                cx,
                move |window, cx| SchemaDiagram::new(connection, schema, window, cx),
            );
        });
    })
    .detach();
}
