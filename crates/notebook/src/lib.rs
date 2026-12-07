mod item;
mod model;

pub use item::NotebookItem;

use actions::workspace::{NewNotebook, OpenNotebook};
use gpui::App;
use session::Session;
use workspace::Workspace;

use crate::model::Notebooks;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, _: &NewNotebook, window, cx| {
            let session = Session::global(cx).read(cx);
            let connection = session.active_id().map(|id| id.0);
            let storage = session.storage().clone();
            let mut all = storage.load_notebooks::<Notebooks>().value;
            let notebook = all.create(connection, session::now_unix());
            if let Err(error) = storage.save_notebooks(&all) {
                session::notify(
                    cx,
                    domain::NotificationLevel::Error,
                    ui::t("Couldn't save the notebook"),
                    error.to_string(),
                );
            }
            let id = notebook.id;
            workspace.open_or_activate(NotebookItem::key(id), window, cx, move |window, cx| {
                NotebookItem::new(notebook, window, cx)
            });
        });
        workspace.register_action(|workspace, action: &OpenNotebook, window, cx| {
            let storage = Session::global(cx).read(cx).storage().clone();
            let all = storage.load_notebooks::<Notebooks>().value;
            let found = match action.id {
                Some(id) => all.notebooks.iter().find(|notebook| notebook.id == id),
                None => all.recent().into_iter().next(),
            };
            let Some(notebook) = found.cloned() else {
                session::notify(
                    cx,
                    domain::NotificationLevel::Info,
                    ui::t("No notebooks yet"),
                    ui::t("Create one with New notebook in the command palette."),
                );
                return;
            };
            let id = notebook.id;
            workspace.open_or_activate(NotebookItem::key(id), window, cx, move |window, cx| {
                NotebookItem::new(notebook, window, cx)
            });
        });
    })
    .detach();
}
