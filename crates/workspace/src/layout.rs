use gpui::{App, Pixels, Rems, px};
use ui::{density_rems, rems_from_px};

pub(crate) const ACTIVITY_BAR_WIDTH: Rems = rems_from_px(48.);
pub(crate) const RESIZE_EDGE: Pixels = px(6.);
pub(crate) const DEFAULT_DOCK_WIDTH: Pixels = px(280.);
pub(crate) const FLOATING_MARGIN: Rems = rems_from_px(12.);
pub(crate) const LEFT_DOCK_MIN_WIDTH: Pixels = px(220.);
pub(crate) const LEFT_DOCK_MAX_WIDTH: Pixels = px(520.);
pub(crate) const RIGHT_DOCK_MIN_WIDTH: Pixels = px(320.);
pub(crate) const RIGHT_DOCK_MAX_WIDTH: Pixels = px(720.);
pub(crate) const TITLE_BAR_PADDING: Pixels = px(12.);
pub(crate) const TRAFFIC_LIGHT_PADDING: Pixels = px(78.);
pub(crate) const CAPTION_BUTTON_WIDTH: Pixels = px(46.);
pub(crate) const CAPTION_ICON_SIZE: Pixels = px(10.);
pub(crate) const CAPTION_CLOSE_HOVER: u32 = 0xc42b1c;
pub(crate) const CAPTION_RESIZE_INSET: Pixels = px(4.);
pub const PANEL_FOOTER_HEIGHT: Rems = rems_from_px(30.);

pub(crate) fn title_bar_height(cx: &App) -> Rems {
    density_rems(40., 34., cx)
}

pub(crate) fn dock_header_height(cx: &App) -> Rems {
    density_rems(32., 28., cx)
}
