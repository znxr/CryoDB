mod ai_complete;
mod ai_fix;
mod code_view;
mod completion;
mod desktop;
mod document;
mod editing;
mod execution;
mod find;
mod guard;
mod history;
mod input;
mod params;
mod query_item;
mod result_edits;
mod semantic;
mod split;
mod sql;
mod target;
mod toolbar;
mod transaction;
mod vim;
mod workspace_actions;

pub use guard::confirmation_reason;
pub use query_item::QueryItem;
pub use workspace_actions::{init, open_default_documents};

pub(crate) fn editor_settings(cx: &gpui::App) -> settings::EditorSettings {
    cx.try_global::<settings::Settings>()
        .map(|settings| settings.editor.clone())
        .unwrap_or_default()
}
