mod about;
mod ai;
mod appearance;
mod controls;
mod fields;
mod item;
pub mod keymap;
mod nav;
mod row;
mod section;
mod sections;
mod shortcuts;

pub use appearance::{accent_swatches, language_select, theme_cards};
pub use item::SettingsItem;

use actions::{menu::Cancel, workspace::OpenSettings};
use gpui::{App, KeyBinding, SharedString};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Cancel, Some("SettingsItem"))]);
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, _: &OpenSettings, window, cx| {
            workspace.exit_zoom();
            workspace.open_or_activate(
                SharedString::from(SettingsItem::KEY),
                window,
                cx,
                SettingsItem::new,
            );
        });
    })
    .detach();
}
