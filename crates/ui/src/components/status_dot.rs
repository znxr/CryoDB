use gpui::{App, IntoElement, RenderOnce, Styled, Window, div, px};

use crate::Color;

#[derive(IntoElement)]
pub struct StatusDot {
    color: Color,
}

impl StatusDot {
    pub fn new(color: impl Into<Color>) -> Self {
        Self {
            color: color.into(),
        }
    }
}

impl RenderOnce for StatusDot {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color.hsla(cx);
        div()
            .flex_none()
            .size(px(8.))
            .rounded_full()
            .bg(color)
            .border_2()
            .border_color(color.opacity(0.25))
    }
}
