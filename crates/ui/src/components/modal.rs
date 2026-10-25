use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, Pixels,
    RenderOnce, SharedString, Styled, Window, div, prelude::FluentBuilder, px,
};
use smallvec::SmallVec;
use theme::ActiveTheme;

use super::ClickHandler;
use crate::{Color, IconButton, IconName, Label, LabelSize, StyledExt, h_flex, v_flex};

#[derive(IntoElement)]
pub struct Modal {
    id: ElementId,
    title: SharedString,
    subtitle: Option<SharedString>,
    width: Pixels,
    height: Option<Pixels>,
    children: SmallVec<[AnyElement; 2]>,
    footer: Option<AnyElement>,
    on_close: Option<ClickHandler>,
}

impl Modal {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            width: px(640.),
            height: None,
            children: SmallVec::new(),
            footer: None,
            on_close: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Box::new(handler));
        self
    }
}

impl ParentElement for Modal {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Modal {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        v_flex()
            .id(self.id)
            .w(self.width)
            .max_w_full()
            .when_some(self.height, |this, height| this.h(height))
            .overflow_hidden()
            .elevation_3(cx)
            .child(
                h_flex()
                    .flex_none()
                    .w_full()
                    .justify_between()
                    .items_start()
                    .gap_3()
                    .px_5()
                    .pt_4()
                    .pb_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(Label::new(self.title).size(LabelSize::Large).semibold())
                            .when_some(self.subtitle, |this, subtitle| {
                                this.child(
                                    div()
                                        .text_size(LabelSize::Small.px())
                                        .text_color(Color::Muted.hsla(cx))
                                        .child(subtitle),
                                )
                            }),
                    )
                    .when_some(self.on_close, |this, handler| {
                        this.child(
                            div().flex_none().child(
                                IconButton::new("modal-close", IconName::Close)
                                    .tooltip_with_key("Close", "Esc")
                                    .on_click(move |event, window, cx| handler(event, window, cx)),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .h(px(1.))
                    .w_full()
                    .flex_none()
                    .bg(colors.border_variant),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children(self.children),
            )
            .when_some(self.footer, |this, footer| {
                this.child(
                    h_flex()
                        .flex_none()
                        .w_full()
                        .px_5()
                        .py_3()
                        .gap_2()
                        .border_t_1()
                        .border_color(colors.border_variant)
                        .bg(colors.surface)
                        .child(footer),
                )
            })
    }
}
