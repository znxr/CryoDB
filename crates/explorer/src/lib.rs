mod explorer;
mod keyboard;
mod ops;
mod panel;
mod row_menu;
mod toolbar;
mod tree;

pub use explorer::Explorer;
pub use tree::NodeKey;

use actions::{menu::Cancel, workspace::FocusExplorer};
use gpui::{App, AppContext, KeyBinding};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Cancel, Some("Explorer"))]);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        let explorer = cx.new(Explorer::new);
        workspace.add_panel(explorer, window, cx);
        workspace.register_action(|_, action: &actions::workspace::GenerateData, window, cx| {
            ops::generate_data(action.clone(), window, cx);
        });
        workspace.register_action(|_, _: &actions::workspace::OpenDemo, window, cx| {
            if let Some(connection) = ops::load_demo(cx) {
                window.dispatch_action(
                    Box::new(actions::workspace::ActivateConnection { connection }),
                    cx,
                );
            }
        });
        workspace.register_action(|_, _: &actions::workspace::ImportConnections, _, cx| {
            ops::import_connections(None, cx);
        });
        workspace.register_action(
            |_, _: &actions::workspace::ImportConnectionsFile, window, cx| {
                let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(gpui::SharedString::from(ui::t("Import"))),
                });
                cx.spawn_in(window, async move |_, cx| {
                    let Ok(Ok(Some(paths))) = picked.await else {
                        return;
                    };
                    if let Some(path) = paths.into_iter().next() {
                        cx.update(|_, cx| ops::import_connections(Some(path), cx))
                            .ok();
                    }
                })
                .detach();
            },
        );
        workspace.register_action(|workspace, _: &FocusExplorer, window, cx| {
            workspace.activate_panel::<Explorer>(window, cx);
            if let Some(explorer) = workspace.panel::<Explorer>(cx) {
                let filter = gpui::Focusable::focus_handle(&explorer.read(cx).filter, cx);
                window.focus(&filter);
            }
        });
    })
    .detach();
}
