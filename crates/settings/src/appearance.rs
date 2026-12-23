use gpui::{SharedString, WindowAppearance};
use theme::{
    Accent, DEFAULT_FONT_SIZE, DEFAULT_LIGHT_THEME, DEFAULT_THEME, MAX_FONT_SIZE, MIN_FONT_SIZE,
    SYSTEM_THEME,
};

pub use theme::Density;

#[derive(Clone, PartialEq, Debug)]
pub struct AppearanceSettings {
    pub theme: SharedString,
    pub light_theme: SharedString,
    pub dark_theme: SharedString,
    pub accent: Accent,
    pub ui_font_size: f32,
    pub mono_font_size: f32,
    pub density: Density,
    pub show_status_bar: bool,
    pub glass: bool,
    pub glass_opacity: f32,
    pub language: SharedString,
}

impl AppearanceSettings {
    pub fn follows_system(&self) -> bool {
        self.theme.as_ref() == SYSTEM_THEME
    }

    pub fn system_theme(&self, appearance: WindowAppearance) -> &SharedString {
        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => &self.light_theme,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => &self.dark_theme,
        }
    }

    pub fn resolved_theme(&self, appearance: WindowAppearance) -> &SharedString {
        if self.follows_system() {
            self.system_theme(appearance)
        } else {
            &self.theme
        }
    }

    pub fn resolved_language(&self) -> &'static str {
        if self.language.is_empty() || self.language.as_ref() == "system" {
            i18n::system_language()
        } else {
            i18n::LANGUAGES[i18n::language_index(&self.language)].code
        }
    }

    pub(crate) fn clamp_font_sizes(&mut self) {
        let min = f32::from(MIN_FONT_SIZE);
        let max = f32::from(MAX_FONT_SIZE);
        self.ui_font_size = self.ui_font_size.clamp(min, max);
        self.mono_font_size = self.mono_font_size.clamp(min, max);
    }
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: SharedString::new_static(DEFAULT_THEME),
            light_theme: SharedString::new_static(DEFAULT_LIGHT_THEME),
            dark_theme: SharedString::new_static(DEFAULT_THEME),
            accent: Accent::default(),
            ui_font_size: f32::from(DEFAULT_FONT_SIZE),
            mono_font_size: f32::from(DEFAULT_FONT_SIZE),
            density: Density::default(),
            show_status_bar: true,
            glass: false,
            glass_opacity: 0.82,
            language: SharedString::new_static("system"),
        }
    }
}

pub fn glass_supported() -> bool {
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        let hyprland = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
        let omarchy = std::env::var_os("OMARCHY_PATH").is_some()
            || std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .is_some_and(|home| home.join(".local/share/omarchy").is_dir());
        cfg!(target_os = "macos") || (hyprland && omarchy)
    })
}
