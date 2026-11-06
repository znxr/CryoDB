use gpui::{App, Pixels, Rems, Window, px};
use theme::{ActiveTheme, BASE_REM_SIZE, Density, scaled_px};

const BASE_REM_PX: f32 = 16.;

pub const fn rems_from_px(px: f32) -> Rems {
    Rems(px / BASE_REM_PX)
}

pub fn chrome_background(cx: &App) -> gpui::Hsla {
    let theme = cx.theme();
    if theme.glass.is_some() {
        gpui::transparent_black()
    } else {
        theme.colors.background
    }
}

pub fn apply_ui_scale(window: &mut Window, cx: &App) {
    let rem_size = cx.theme().fonts.rem_size();
    if window.rem_size() != rem_size {
        window.set_rem_size(rem_size);
    }
}

pub fn ui_scale(window: &Window) -> f32 {
    window.rem_size() / BASE_REM_SIZE
}

pub fn density(cx: &App) -> Density {
    cx.theme().density
}

pub fn density_rems(comfortable: f32, compact: f32, cx: &App) -> Rems {
    rems_from_px(density(cx).pick(comfortable, compact))
}

pub fn density_spacing(design: f32, cx: &App) -> Rems {
    rems_from_px((design * density(cx).spacing()).round())
}

pub fn list_row_height(cx: &App) -> Rems {
    density_rems(26., 22., cx)
}

pub(crate) fn menu_row_px(cx: &App) -> f32 {
    density(cx).pick(28., 24.)
}

pub fn menu_row_height(cx: &App) -> Rems {
    rems_from_px(menu_row_px(cx))
}

pub fn toolbar_height(cx: &App) -> Rems {
    density_rems(36., 30., cx)
}

pub fn status_bar_height(cx: &App) -> Rems {
    density_rems(26., 22., cx)
}

pub fn panel_footer_height(cx: &App) -> Rems {
    density_rems(30., 26., cx)
}

pub fn mono_scaled(design: f32, cx: &App) -> Pixels {
    scaled_px(design, cx.theme().fonts.mono_size)
}

pub fn mono_text_size(cx: &App) -> Pixels {
    cx.theme().fonts.mono_size
}

pub fn mono_line_height(cx: &App) -> Pixels {
    cx.theme().fonts.mono_line_height()
}

pub fn grid_text_size(cx: &App) -> Pixels {
    let size = cx.theme().fonts.mono_size;
    px(f32::from(size) - 0.5)
}

pub fn grid_row_height(cx: &App) -> Pixels {
    let theme = cx.theme();
    scaled_px(theme.density.pick(26., 22.), theme.fonts.mono_size)
}

pub fn grid_header_height(cx: &App) -> Pixels {
    let theme = cx.theme();
    scaled_px(theme.density.pick(34., 28.), theme.fonts.ui_size)
}

#[cfg(test)]
mod tests {
    use gpui::{Rems, px};

    use super::rems_from_px;

    #[test]
    fn rems_from_px_uses_base_rem() {
        assert!(rems_from_px(16.) == Rems(1.));
        assert!(rems_from_px(26.) == Rems(1.625));
        assert_eq!(rems_from_px(13.).to_pixels(px(16.)), px(13.));
        assert_eq!(rems_from_px(13.).to_pixels(px(32.)), px(26.));
    }
}
