use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use theme::ActiveTheme;

use super::ClickHandler;
use super::label::wrapping_label;
use crate::{h_flex, rems_from_px};

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    label: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, on: bool) -> Self {
        Self {
            id: id.into(),
            on,
            label: None,
            on_click: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        let track = if self.on {
            colors.accent
        } else {
            colors.element
        };
        let thumb = if self.on {
            colors.text_on_accent
        } else {
            colors.text_muted
        };

        let labeled = self.label.is_some();

        h_flex()
            .id(self.id)
            .map(|this| {
                if labeled {
                    this.min_w_0().items_start()
                } else {
                    this.flex_none()
                }
            })
            .gap_3()
            .cursor_pointer()
            .child(
                h_flex()
                    .flex_none()
                    .w(rems_from_px(28.))
                    .h(rems_from_px(16.))
                    .px(rems_from_px(2.))
                    .rounded_full()
                    .bg(track)
                    .border_1()
                    .border_color(if self.on {
                        colors.accent
                    } else {
                        colors.border
                    })
                    .when(self.on, |this| this.justify_end())
                    .child(div().size(rems_from_px(10.)).rounded_full().bg(thumb)),
            )
            .when_some(self.label, |this, label| {
                this.child(wrapping_label(label, cx))
            })
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}
