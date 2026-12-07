use gpui::{
    App, FontWeight, Hsla, IntoElement, ParentElement, Pixels, Rems, RenderOnce, SharedString,
    Styled, Window, div, px, svg,
};

use crate::{IconName, StyledExt, rems_from_px};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum DriverMarkSize {
    Small,
    #[default]
    Medium,
    Large,
    XLarge,
}

struct Metrics {
    side: Rems,
    text: Rems,
    radius: Pixels,
    glyph: Rems,
}

impl DriverMarkSize {
    fn metrics(self) -> Metrics {
        let (side, text, radius, glyph) = match self {
            Self::Small => (16., 8., 4., 15.),
            Self::Medium => (22., 9.5, 5., 20.),
            Self::Large => (36., 13., 8., 32.),
            Self::XLarge => (44., 15., 10., 40.),
        };
        Metrics {
            side: rems_from_px(side),
            text: rems_from_px(text),
            radius: px(radius),
            glyph: rems_from_px(glyph),
        }
    }
}

#[derive(IntoElement)]
pub struct DriverMark {
    initials: SharedString,
    icon: Option<IconName>,
    color: Hsla,
    size: DriverMarkSize,
}

impl DriverMark {
    pub fn new(initials: impl Into<SharedString>, color: impl Into<Hsla>) -> Self {
        Self {
            initials: initials.into(),
            icon: None,
            color: color.into(),
            size: DriverMarkSize::default(),
        }
    }

    pub fn icon(mut self, icon: impl Into<Option<IconName>>) -> Self {
        self.icon = icon.into();
        self
    }

    pub fn size(mut self, size: DriverMarkSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for DriverMark {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let metrics = self.size.metrics();
        let base = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(metrics.side);
        match self.icon {
            Some(icon) => base.child(
                svg()
                    .path(icon.path())
                    .size(metrics.glyph)
                    .flex_none()
                    .text_color(self.color),
            ),
            None => base
                .rounded(metrics.radius)
                .bg(self.color.opacity(0.14))
                .border_1()
                .border_color(self.color.opacity(0.34))
                .font_mono(cx)
                .text_size(metrics.text)
                .font_weight(FontWeight::BOLD)
                .text_color(self.color)
                .child(self.initials),
        }
    }
}
