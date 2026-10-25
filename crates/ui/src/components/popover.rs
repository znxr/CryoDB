use gpui::{
    AnyElement, App, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window,
    div, prelude::FluentBuilder, px,
};
use smallvec::SmallVec;
use theme::ActiveTheme;

use crate::{Label, LabelSize, StyledExt, h_flex, v_flex};

#[derive(IntoElement)]
pub struct Popover {
    title: Option<SharedString>,
    end_slot: Option<AnyElement>,
    width: Option<Pixels>,
    padded: bool,
    children: SmallVec<[AnyElement; 2]>,
}

impl Popover {
    pub fn new() -> Self {
        Self {
            title: None,
            end_slot: None,
            width: None,
            padded: true,
            children: SmallVec::new(),
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn end_slot(mut self, element: impl IntoElement) -> Self {
        self.end_slot = Some(element.into_any_element());
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn flush(mut self) -> Self {
        self.padded = false;
        self
    }
}

impl Default for Popover {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for Popover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Popover {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        let has_header = self.title.is_some() || self.end_slot.is_some();

        v_flex()
            .font_ui(cx)
            .elevation_1(cx)
            .overflow_hidden()
            .when_some(self.width, |this, width| this.w(width))
            .when(has_header, |this| {
                this.child(
                    h_flex()
                        .flex_none()
                        .h(px(36.))
                        .pl_3()
                        .pr_1p5()
                        .gap_2()
                        .justify_between()
                        .border_b_1()
                        .border_color(colors.border_variant)
                        .child(
                            Label::new(self.title.unwrap_or_default())
                                .size(LabelSize::Small)
                                .semibold(),
                        )
                        .child(h_flex().gap_0p5().children(self.end_slot)),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .when(self.padded, |this| this.p_3())
                    .children(self.children),
            )
    }
}
