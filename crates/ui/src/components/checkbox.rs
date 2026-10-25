use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use theme::ActiveTheme;

use super::ClickHandler;
use super::label::wrapping_label;
use crate::{Color, Icon, IconName, IconSize, h_flex};

#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    indeterminate: bool,
    disabled: bool,
    label: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            indeterminate: false,
            disabled: false,
            label: None,
            on_click: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn indeterminate(mut self, indeterminate: bool) -> Self {
        self.indeterminate = indeterminate;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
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

impl RenderOnce for Checkbox {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        let filled = self.checked || self.indeterminate;
        let mark = if self.indeterminate {
            IconName::Minus
        } else {
            IconName::Check
        };
        let interactive = !self.disabled;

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
            .when(interactive, |this| this.cursor_pointer())
            .when(self.disabled, |this| this.opacity(0.45))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(14.))
                    .when(labeled, |this| this.mt(px(1.)))
                    .rounded(px(3.))
                    .border_1()
                    .map(|this| {
                        if filled {
                            this.bg(colors.accent).border_color(colors.accent)
                        } else {
                            this.bg(colors.input)
                                .border_color(colors.border)
                                .hover(|style| style.border_color(colors.text_disabled))
                        }
                    })
                    .when(filled, |this| {
                        this.child(
                            Icon::new(mark)
                                .size(IconSize::XSmall)
                                .color(Color::OnAccent),
                        )
                    }),
            )
            .when_some(self.label, |this, label| {
                this.child(wrapping_label(label, cx))
            })
            .when_some(self.on_click.filter(|_| interactive), |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}
