use gpui::{App, Pixels, SharedString, px};

use crate::{Accent, ActiveTheme, Density, Theme, ThemeMeta, ThemeRegistry};

pub const MIN_FONT_SIZE: Pixels = px(10.);
pub const MAX_FONT_SIZE: Pixels = px(22.);

pub fn themes(cx: &App) -> Vec<ThemeMeta> {
    ThemeRegistry::global(cx).metas(active_accent(cx))
}

pub fn active_accent(cx: &App) -> Accent {
    cx.theme().accent
}

pub fn set_theme(name: &str, cx: &mut App) {
    let current = cx.theme();
    if current.name == name {
        return;
    }
    let Some(base) = ThemeRegistry::global(cx).theme(name) else {
        return;
    };
    let mut next = base.clone();
    next.fonts = current.fonts.clone();
    next.density = current.density;
    next.glass = current.glass;
    next.apply_accent(current.accent);
    if let Some(opacity) = next.glass {
        next.apply_glass(opacity);
    }
    cx.set_global(next);
    cx.refresh_windows();
}

pub fn set_accent(accent: Accent, cx: &mut App) {
    if cx.theme().accent == accent {
        return;
    }
    cx.global_mut::<Theme>().apply_accent(accent);
    rebuild_glass(cx);
    cx.refresh_windows();
}

fn rebuild_glass(cx: &mut App) {
    let current = cx.theme();
    let Some(opacity) = current.glass else {
        return;
    };
    let Some(base) = ThemeRegistry::global(cx).theme(&current.name) else {
        return;
    };
    let mut next = base.clone();
    next.fonts = current.fonts.clone();
    next.density = current.density;
    next.glass = Some(opacity);
    next.apply_accent(current.accent);
    next.apply_glass(opacity);
    cx.set_global(next);
}

pub fn set_glass(glass: Option<f32>, cx: &mut App) {
    if cx.theme().glass == glass {
        return;
    }
    let current = cx.theme();
    let Some(base) = ThemeRegistry::global(cx).theme(&current.name) else {
        return;
    };
    let mut next = base.clone();
    next.fonts = current.fonts.clone();
    next.density = current.density;
    next.glass = glass;
    next.apply_accent(current.accent);
    if let Some(opacity) = glass {
        next.apply_glass(opacity);
    }
    cx.set_global(next);
    cx.refresh_windows();
}

pub fn set_ui_font_size(size: Pixels, cx: &mut App) {
    let size = size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
    if cx.theme().fonts.ui_size == size {
        return;
    }
    cx.global_mut::<Theme>().fonts.ui_size = size;
    cx.refresh_windows();
}

pub fn set_mono_font_size(size: Pixels, cx: &mut App) {
    let size = size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
    if cx.theme().fonts.mono_size == size {
        return;
    }
    cx.global_mut::<Theme>().fonts.mono_size = size;
    cx.refresh_windows();
}

pub fn set_mono_font_family(family: SharedString, cx: &mut App) {
    if family.trim().is_empty() || cx.theme().fonts.mono == family {
        return;
    }
    cx.global_mut::<Theme>().fonts.mono = family;
    cx.refresh_windows();
}

pub fn set_density(density: Density, cx: &mut App) {
    if cx.theme().density == density {
        return;
    }
    cx.global_mut::<Theme>().density = density;
    cx.refresh_windows();
}
