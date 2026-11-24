use gpui::{Img, Styled, img};

use crate::rems_from_px;

pub const LOGO_SIZES: [u32; 7] = [22, 36, 56, 60, 64, 72, 84];

pub fn logo(size: u32) -> Img {
    debug_assert!(LOGO_SIZES.contains(&size), "no logo drawn for {size} px");
    img(format!("images/logo/{size}.png")).size(rems_from_px(size as f32))
}
