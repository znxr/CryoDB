use gpui::{Pixels, SharedString};

#[derive(Clone, Debug)]
pub struct ThemeFonts {
    pub ui: SharedString,
    pub mono: SharedString,
    pub ui_size: Pixels,
    pub mono_size: Pixels,
}
