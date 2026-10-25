use gpui::{BoxShadow, point};
use ui::prelude::*;

use crate::connect_screen::ConnectScreen;

impl ConnectScreen {
    fn render_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        v_flex()
            .flex_none()
            .w(self.card_width)
            .overflow_hidden()
            .rounded_xl()
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border_variant)
            .shadow(vec![BoxShadow {
                color: colors.shadow.opacity(0.35),
                offset: point(px(0.), px(8.)),
                blur_radius: px(32.),
                spread_radius: px(-8.),
            }])
            .child(
                v_flex()
                    .p_5()
                    .gap_5()
                    .children(self.render_driver(cx))
                    .child(self.render_essentials(cx))
                    .child(self.render_advanced_link(cx)),
            )
            .child(self.render_card_footer(cx))
            .into_any_element()
    }

    pub(crate) fn render_main(&self, cx: &mut Context<Self>) -> Div {
        v_flex().flex_1().min_w_0().h_full().child(
            v_flex()
                .id("connect-form")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .track_scroll(&self.card_scroll)
                .items_center()
                .px_8()
                .child(
                    v_flex()
                        .pt(self.card_top)
                        .pb_10()
                        .gap_5()
                        .child(self.render_header(cx))
                        .child(self.render_card(cx)),
                ),
        )
    }
}
