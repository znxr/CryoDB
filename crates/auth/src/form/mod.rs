mod advanced;
mod auth;
mod card;
mod chips;
mod connection;
mod driver;
mod essentials;
mod footer;
mod general;
mod header;
mod options;
mod panel;
mod security;
mod ssh;

use domain::NotificationLevel;
use ui::{Switch, prelude::*};

use crate::{connect_screen::ConnectScreen, model::Field};

pub(crate) const CARD_WIDTH: Pixels = px(560.);
pub(crate) const CARD_GUTTER: Pixels = px(64.);
pub(crate) const CARD_HEIGHT: Pixels = px(720.);
pub(crate) const PORT_WIDTH: Pixels = px(110.);

pub(crate) fn label(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().colors.text_muted)
        .child(text.into())
}

pub(crate) fn row() -> Div {
    h_flex().gap_3().items_start()
}

pub(crate) fn control(text: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1p5()
        .child(label(text, cx))
        .child(control)
}

pub(crate) fn fixed(width: Pixels, element: impl IntoElement) -> Div {
    div().w(width).flex_none().child(element)
}

pub(crate) fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .min_w_0()
        .text_size(LabelSize::XSmall.px())
        .line_height(px(15.))
        .text_color(Color::Placeholder.hsla(cx))
        .child(text.into())
}

pub(crate) fn toggle_row(
    switch: Switch,
    title: &'static str,
    description: &'static str,
    cx: &App,
) -> Div {
    let colors = cx.theme().colors;
    h_flex()
        .w_full()
        .gap_6()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_size(LabelSize::Default.px())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colors.text)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(LabelSize::Small.px())
                        .line_height(px(16.))
                        .text_color(colors.text_muted)
                        .child(description),
                ),
        )
        .child(div().flex_none().child(switch))
}

pub(crate) fn checks() -> Div {
    h_flex().flex_wrap().gap_x_5().gap_y_2()
}

pub(crate) fn note(icon: IconName, text: impl Into<SharedString>, cx: &App) -> Div {
    let colors = cx.theme().colors;
    h_flex()
        .gap_2()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(colors.element)
        .border_1()
        .border_color(colors.border_variant)
        .child(
            div()
                .flex_none()
                .child(Icon::new(icon).size(IconSize::Small).color(Color::Muted)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(LabelSize::Small.px())
                .text_color(colors.text_muted)
                .child(text.into()),
        )
}

impl ConnectScreen {
    fn error_label(&self, field: Field, cx: &App) -> Option<Div> {
        self.error(field).map(|error| {
            h_flex()
                .items_start()
                .gap_1()
                .child(
                    div().flex_none().mt(px(1.)).child(
                        Icon::new(IconName::AlertCircle)
                            .size(IconSize::XSmall)
                            .color(Color::Danger),
                    ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(LabelSize::XSmall.px())
                        .text_color(Color::Danger.hsla(cx))
                        .child(error),
                )
        })
    }

    pub(crate) fn field_full(
        &self,
        text: impl Into<SharedString>,
        field: Field,
        trailing: Option<AnyElement>,
        accessory: Option<AnyElement>,
        cx: &App,
    ) -> Div {
        let input = v_flex().flex_1().min_w_0().child(self.input(field).clone());
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1p5()
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(label(text, cx))
                    .children(accessory),
            )
            .child(match trailing {
                Some(trailing) => h_flex()
                    .gap_2()
                    .child(input)
                    .child(div().flex_none().child(trailing)),
                None => input,
            })
            .children(self.error_label(field, cx))
    }

    pub(crate) fn field(&self, text: impl Into<SharedString>, field: Field, cx: &App) -> Div {
        self.field_full(text, field, None, None, cx)
    }

    pub(crate) fn field_with(
        &self,
        text: impl Into<SharedString>,
        field: Field,
        trailing: impl IntoElement,
        cx: &App,
    ) -> Div {
        self.field_full(text, field, Some(trailing.into_any_element()), None, cx)
    }

    pub(crate) fn browse(&self, id: &'static str, field: Field, path: impl Into<String>) -> Button {
        let input = self.input(field).clone();
        let path = path.into();
        Button::new(id, "Browse…")
            .icon(IconName::FolderOpen)
            .on_click(move |_, window, cx| {
                let path = path.clone();
                input.update(cx, |input, cx| {
                    input.clear(cx);
                    input.set_text(path.clone(), cx);
                    input.focus(window);
                });
                session::notify(
                    cx,
                    NotificationLevel::Info,
                    "File selected",
                    format!("{path} (the native file picker is simulated in this preview)"),
                );
            })
    }
}
