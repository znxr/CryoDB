use gpui::{
    AnyElement, App, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window,
    div, prelude::FluentBuilder, px,
};
use theme::ActiveTheme;

use crate::{Color, StyledExt, h_flex};

#[derive(IntoElement)]
pub struct KeyValueRow {
    key: SharedString,
    value: SharedString,
    key_width: Pixels,
    value_color: Color,
    mono: bool,
    end_slot: Option<AnyElement>,
}

impl KeyValueRow {
    pub fn new(key: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
            key_width: px(120.),
            value_color: Color::Default,
            mono: false,
            end_slot: None,
        }
    }

    pub fn key_width(mut self, width: Pixels) -> Self {
        self.key_width = width;
        self
    }

    pub fn value_color(mut self, color: impl Into<Color>) -> Self {
        self.value_color = color.into();
        self
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub fn end_slot(mut self, element: impl IntoElement) -> Self {
        self.end_slot = Some(element.into_any_element());
        self
    }
}

impl RenderOnce for KeyValueRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        h_flex()
            .w_full()
            .min_h(px(26.))
            .gap_3()
            .text_size(px(12.))
            .child(
                div()
                    .w(self.key_width)
                    .flex_none()
                    .ellipsis()
                    .text_color(colors.text_muted)
                    .child(self.key),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_color(self.value_color.hsla(cx))
                    .when(self.mono, |this| this.font_mono(cx))
                    .child(self.value),
            )
            .when_some(self.end_slot, |this, end| {
                this.child(h_flex().flex_none().gap_1().child(end))
            })
    }
}
