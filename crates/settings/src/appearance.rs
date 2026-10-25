use gpui::SharedString;
use theme::{Accent, MAX_FONT_SIZE, MIN_FONT_SIZE};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Density {
    Compact,
    #[default]
    Comfortable,
}

impl Density {
    pub const ALL: [Density; 2] = [Density::Compact, Density::Comfortable];

    pub fn label(self) -> &'static str {
        match self {
            Density::Compact => "Compact",
            Density::Comfortable => "Comfortable",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct AppearanceSettings {
    pub theme: SharedString,
    pub accent: Accent,
    pub ui_font_size: f32,
    pub mono_font_size: f32,
    pub density: Density,
    pub show_status_bar: bool,
}

impl AppearanceSettings {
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
            theme: SharedString::new_static("Midnight"),
            accent: Accent::default(),
            ui_font_size: 13.0,
            mono_font_size: 13.0,
            density: Density::default(),
            show_status_bar: true,
        }
    }
}
