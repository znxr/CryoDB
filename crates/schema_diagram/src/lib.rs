mod agent;
mod annotations;
mod edit;
mod item;
mod model;

pub use item::SchemaDiagram;

use actions::workspace::{OpenActiveDiagram, OpenDiagram};
use gpui::App;
use workspace::Workspace;

pub fn init(cx: &mut App) {
    agent::register(cx);
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, _: &OpenActiveDiagram, window, cx| {
            let Some(connection) = workspace.active_connection_id(cx) else {
                return;
            };
            let sql = workspace
                .session()
                .read(cx)
                .connection(connection)
                .is_some_and(|found| found.driver.info().language == domain::QueryLanguage::Sql);
            if !sql {
                return;
            }
            workspace.open_or_activate(
                SchemaDiagram::key(connection, None),
                window,
                cx,
                move |window, cx| SchemaDiagram::new(connection, None, window, cx),
            );
        });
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
