use gpui::{App, Global, WindowAppearance, px};
use theme::ActiveTheme;

use crate::{
    AppearanceSettings, AssistantSettings, ConnectionSettings, EditorSettings, ResultsSettings,
    UpdateSettings,
};

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Settings {
    pub appearance: AppearanceSettings,
    pub editor: EditorSettings,
    pub results: ResultsSettings,
    pub connections: ConnectionSettings,
    pub assistant: AssistantSettings,
    pub updates: UpdateSettings,
}

impl Global for Settings {}

struct SystemAppearance(WindowAppearance);

impl Global for SystemAppearance {}

impl Settings {
    pub fn get(cx: &App) -> &Settings {
        cx.global::<Settings>()
    }

    pub fn update(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        let settings = cx.global_mut::<Settings>();
        f(settings);
        settings.appearance.clamp_font_sizes();
        Self::apply_appearance(cx);
        crate::persist::save(cx);
        cx.refresh_windows();
    }

    pub(crate) fn apply_appearance(cx: &mut App) {
        let settings = Self::get(cx);
        let follows_system = settings.appearance.follows_system();
        let theme_name = settings
            .appearance
            .resolved_theme(Self::system_appearance(cx))
            .clone();
        let accent = settings.appearance.accent;
        let ui_font_size = px(settings.appearance.ui_font_size);
        let mono_font_size = px(settings.appearance.mono_font_size);
        let mono_font_family = settings.editor.font_family.clone();
        let density = settings.appearance.density;
        let language = settings.appearance.resolved_language();
        if i18n::current().code != language {
            i18n::set_language(language);
            cx.refresh_windows();
        }

        theme::set_theme(&theme_name, cx);
        theme::set_accent(accent, cx);
        theme::set_ui_font_size(ui_font_size, cx);
        theme::set_mono_font_size(mono_font_size, cx);
        theme::set_mono_font_family(mono_font_family, cx);
        theme::set_density(density, cx);
        let glass = (settings_glass(cx)).filter(|_| crate::appearance::glass_supported());
        theme::set_glass(glass, cx);

        let active_theme = cx.theme().name.clone();
        if !follows_system && active_theme != theme_name {
            cx.global_mut::<Settings>().appearance.theme = active_theme;
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn init_system_appearance(cx: &mut App) {
        cx.set_global(SystemAppearance(cx.window_appearance()));
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn init_system_appearance(cx: &mut App) {
        use ashpd::desktop::settings::{ColorScheme, Settings as Portal};
        use futures::StreamExt;
        cx.set_global(SystemAppearance(WindowAppearance::Dark));
        let appearance = |scheme| match scheme {
            ColorScheme::PreferDark => WindowAppearance::Dark,
            ColorScheme::PreferLight | ColorScheme::NoPreference => WindowAppearance::Light,
        };
        cx.spawn(async move |cx| {
            let Ok(portal) = Portal::new().await else {
                return;
            };
            let Ok(changes) = portal.receive_color_scheme_changed().await else {
                return;
            };
            let current = portal.color_scheme().await.ok();
            let mut schemes = futures::stream::iter(current).chain(changes).boxed_local();
            while let Some(scheme) = schemes.next().await {
                let apply = |cx: &mut App| Self::system_appearance_changed(appearance(scheme), cx);
                if cx.update(apply).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn system_appearance(cx: &App) -> WindowAppearance {
        cx.try_global::<SystemAppearance>()
            .map_or(WindowAppearance::Dark, |system| system.0)
    }

    pub fn system_appearance_changed(appearance: WindowAppearance, cx: &mut App) {
        cx.set_global(SystemAppearance(appearance));
        let theme_name = Self::get(cx).appearance.resolved_theme(appearance).clone();
        theme::set_theme(&theme_name, cx);
    }
}

fn settings_glass(cx: &App) -> Option<f32> {
    let appearance = &Settings::get(cx).appearance;
    appearance.glass.then_some(appearance.glass_opacity)
}
