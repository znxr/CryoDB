mod daylight;
mod midnight;
mod obsidian;

use gpui::px;

use crate::{Theme, ThemeFonts};

pub(crate) use midnight::midnight;

pub(crate) fn all() -> Vec<Theme> {
    vec![midnight(), obsidian::obsidian(), daylight::daylight()]
}

fn default_fonts() -> ThemeFonts {
    ThemeFonts {
        ui: "Geist".into(),
        mono: "Geist Mono".into(),
        ui_size: px(13.),
        mono_size: px(13.),
    }
}
