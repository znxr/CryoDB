use gpui::SharedString;
use theme::{Accent, DEFAULT_FONT_SIZE, DEFAULT_THEME, MAX_FONT_SIZE, MIN_FONT_SIZE};

pub use theme::Density;

#[derive(Clone, PartialEq, Debug)]
pub struct AppearanceSettings {
    pub theme: SharedString,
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
        hyprland && omarchy
    })
}
