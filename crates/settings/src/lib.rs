mod appearance;
mod assistant;
mod connections;
mod editor;
mod results;
mod store;

pub use appearance::{AppearanceSettings, Density};
pub use assistant::AssistantSettings;
pub use connections::ConnectionSettings;
pub use editor::EditorSettings;
pub use results::ResultsSettings;
pub use store::Settings;

use gpui::App;

pub fn init(cx: &mut App) {
    cx.set_global(Settings::default());
    Settings::apply_appearance(cx);
}
