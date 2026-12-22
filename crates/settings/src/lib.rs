mod ai;
mod appearance;
mod assistant;
mod connections;
mod editor;
mod persist;
mod results;
mod store;
mod updates;

pub use ai::{
    AiStore, CliDetection, KeyStatus, ModelList, provider_from_slug, provider_slug,
    reasoning_from_slug, short_model_label,
};
pub use appearance::{AppearanceSettings, Density, glass_supported};
pub use assistant::AssistantSettings;
pub use connections::ConnectionSettings;
pub use editor::EditorSettings;
pub use persist::{
    accent_from_slug, accent_slug, density_from_slug, density_slug, export_text, import_text,
};
pub use results::ResultsSettings;
pub use store::Settings;
pub use updates::UpdateSettings;

use gpui::App;
use storage::{LoadIssue, Storage};

pub fn init(cx: &mut App) {
    cx.set_global(Settings::default());
    Settings::init_system_appearance(cx);
    Settings::apply_appearance(cx);
}

pub fn init_with_storage(storage: Storage, cx: &mut App) -> Option<LoadIssue> {
    let (settings, issue) = persist::load(&storage);
    cx.set_global(settings);
    cx.set_global(persist::SettingsStorage(storage.clone()));
    AiStore::init(storage, cx);
    Settings::init_system_appearance(cx);
    Settings::apply_appearance(cx);
    issue
}
