mod accent;
mod accent_tokens;
mod colors;
mod contrast;
mod density;
mod fonts;
mod registry;
mod setters;
mod syntax;
mod themes;

pub use accent::Accent;
pub use colors::ThemeColors;
pub use density::Density;
pub use fonts::{
    BASE_REM_SIZE, DEFAULT_FONT_SIZE, DEFAULT_MONO_FONT, DEFAULT_UI_FONT, ThemeFonts, font_scale,
    rem_size_for, scaled_px,
};
pub use registry::{ThemeMeta, ThemePreview, ThemeRegistry};
pub use setters::{
    MAX_FONT_SIZE, MIN_FONT_SIZE, active_accent, set_accent, set_density, set_mono_font_family,
    set_mono_font_size, set_theme, set_ui_font_size, themes,
};
pub use syntax::SyntaxColors;

use gpui::{App, Global, Hsla, SharedString, rgb, rgba};

pub const DEFAULT_THEME: &str = "Midnight";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Appearance {
    Light,
    Dark,
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: SharedString,
    pub appearance: Appearance,
    pub accent: Accent,
    pub colors: ThemeColors,
    pub syntax: SyntaxColors,
    pub fonts: ThemeFonts,
    pub density: Density,
}

impl Global for Theme {}

impl Theme {
    pub fn midnight() -> Self {
        themes::midnight()
    }

    pub fn apply_accent(&mut self, accent: Accent) {
        self.accent = accent;
        self.colors.apply_accent(accent, self.appearance);
    }
}

pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}

pub fn init(cx: &mut App) {
    cx.set_global(ThemeRegistry::new());
    cx.set_global(Theme::midnight());
}

pub(crate) fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

pub(crate) fn hexa(value: u32) -> Hsla {
    rgba(value).into()
}
