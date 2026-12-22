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
mod updates;

pub use appearance::{accent_swatches, language_select, theme_cards};
pub use item::SettingsItem;

use actions::{
    menu::Cancel,
    workspace::{CheckForUpdates, OpenAbout, OpenAiSettings, OpenSettings},
};
use gpui::{App, Context, KeyBinding, SharedString, Window};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    updates::init(cx);
    cx.bind_keys([KeyBinding::new("escape", Cancel, Some("SettingsItem"))]);
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|_, _: &actions::workspace::ExportSettings, window, cx| {
            let home = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_default();
            let picked = cx.prompt_for_new_path(&home, Some("cryo-settings.json"));
            let text = settings::export_text(settings::Settings::get(cx));
            cx.spawn_in(window, async move |_, cx| {
                let Ok(Ok(Some(path))) = picked.await else {
                    return;
                };
                let target = path.clone();
                let written = cx
                    .background_executor()
                    .spawn(async move { std::fs::write(&target, text) })
                    .await;
                cx.update(|_, cx| match written {
                    Ok(()) => session::notify(
                        cx,
                        domain::NotificationLevel::Success,
                        ui::t("Settings exported"),
                        path.display().to_string(),
                    ),
                    Err(error) => session::notify(
                        cx,
                        domain::NotificationLevel::Error,
                        ui::t("Couldn't export the settings"),
                        error.to_string(),
                    ),
                })
                .ok();
            })
            .detach();
        });
        workspace.register_action(|_, _: &actions::workspace::ImportSettings, window, cx| {
            let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(SharedString::from(ui::t("Import"))),
            });
            cx.spawn_in(window, async move |_, cx| {
                let Ok(Ok(Some(paths))) = picked.await else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let read = cx
                    .background_executor()
                    .spawn(async move {
                        let size = std::fs::metadata(&path).map_err(|error| error.to_string())?;
                        if size.len() > 1024 * 1024 {
                            return Err(String::from(ui::t(
                                "The file is too large to be a settings file.",
                            )));
                        }
                        let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
                        settings::import_text(&text)
                    })
                    .await;
                cx.update(|_, cx| match read {
                    Ok(imported) => {
                        settings::Settings::update(cx, |settings| *settings = imported);
                        session::notify(
                            cx,
                            domain::NotificationLevel::Success,
                            ui::t("Settings imported"),
                            ui::t("Appearance, editor, results, connection and Cryo AI preferences were replaced."),
                        );
                    }
                    Err(error) => session::notify(
                        cx,
                        domain::NotificationLevel::Error,
                        ui::t("Couldn't import the settings"),
                        error,
                    ),
                })
                .ok();
            })
            .detach();
        });
        workspace.register_action(|workspace, _: &OpenAiSettings, window, cx| {
            open_section(workspace, section::Section::Assistant, window, cx);
        });
        workspace.register_action(|workspace, _: &OpenAbout, window, cx| {
            open_section(workspace, section::Section::About, window, cx);
        });
        workspace.register_action(|workspace, _: &CheckForUpdates, window, cx| {
            open_section(workspace, section::Section::About, window, cx);
            updates::check(true, cx);
        });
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

fn open_section(
    workspace: &mut Workspace,
    section: section::Section,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    workspace.exit_zoom();
    let item = workspace.open_or_activate(
        SharedString::from(SettingsItem::KEY),
        window,
        cx,
        SettingsItem::new,
    );
    item.update(cx, |item, cx| item.select(section, window, cx));
}
