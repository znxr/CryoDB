use gpui::{Pixels, SharedString, px};

pub const DEFAULT_UI_FONT: &str = "Geist";
pub const DEFAULT_MONO_FONT: &str = "Geist Mono";
pub const DEFAULT_FONT_SIZE: Pixels = px(13.);

#[derive(Clone, Debug)]
pub struct ThemeFonts {
    pub ui: SharedString,
    pub mono: SharedString,
    pub ui_size: Pixels,
    pub mono_size: Pixels,
}

impl Default for ThemeFonts {
    fn default() -> Self {
        Self {
            ui: SharedString::new_static(DEFAULT_UI_FONT),
            mono: SharedString::new_static(DEFAULT_MONO_FONT),
            ui_size: DEFAULT_FONT_SIZE,
            mono_size: DEFAULT_FONT_SIZE,
        }
    }
}
