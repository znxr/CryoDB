use ui::prelude::*;

use crate::{
    connect_screen::ConnectScreen,
    form::{hint, label, note},
};

const KEY_WIDTH: Pixels = px(180.);

pub(crate) fn parameter_count(count: usize) -> SharedString {
    match count {
        0 => SharedString::new_static(t("None")),
        1 => SharedString::new_static(t("1 parameter")),
        count => ui::tf("{} parameters", &[&count]).into(),
    }
}

impl ConnectScreen {
    pub(crate) fn advanced_summary(&self, cx: &App) -> SharedString {
        parameter_count(self.param_pairs(cx).len())
    }

    fn add_param(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = Self::param_row("", "", window, cx);
        row.key.read(cx).focus(window);
        self.params.push(row);
        cx.notify();
    }

    fn remove_param(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.params.len() {
            self.params.remove(ix);
            cx.notify();
        }
    }

    pub(crate) fn render_advanced(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let rows: Vec<AnyElement> = self
            .params
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                h_flex()
                    .gap_2()
                    .child(v_flex().w(KEY_WIDTH).flex_none().child(row.key.clone()))
                    .child(v_flex().flex_1().min_w_0().child(row.value.clone()))
                    .child(
                        IconButton::new(("connect-param-remove", ix), IconName::Trash)
                            .tooltip(t("Remove parameter"))
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_param(ix, cx))),
                    )
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        v_flex()
            .gap_2()
            .when(!empty, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .pb_0p5()
                        .border_b_1()
                        .border_color(colors.border_variant)
                        .child(
                            div()
                                .w(KEY_WIDTH)
                                .flex_none()
                                .child(label(t("Parameter"), cx)),
                        )
                        .child(div().flex_1().child(label(t("Value"), cx)))
                        .child(div().w(ButtonSize::Default.height()).flex_none()),
                )
            })
            .children(rows)
            .when(empty, |this| {
                this.child(note(
                    IconName::Wrench,
                    t("No driver parameters. The driver uses its defaults."),
                    cx,
                ))
            })
            .child(
                h_flex()
                    .pt_1()
                    .justify_between()
                    .child(
                        Button::new("connect-param-add", t("Add parameter"))
                            .icon(IconName::Plus)
                            .style(ButtonStyle::Ghost)
                            .size(ButtonSize::Compact)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_param(window, cx)),
                            ),
                    )
                    .child(hint(
                        t("Appended to the connection URL as query parameters."),
                        cx,
                    )),
            )
            .into_any_element()
    }
}
