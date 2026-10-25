use std::sync::Arc;

use domain::fixtures;
use gpui::img;
use ui::prelude::*;

use crate::{ops::copy, panel::AssistantPanel};

const SUGGESTION_COUNT: usize = 4;
const SUGGESTIONS_WIDTH: Pixels = px(640.);

impl AssistantPanel {
    pub(crate) fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let zoomed = self.snapshot.zoomed;
        let greeting = match self.connection_name(cx) {
            Some(name) => SharedString::from(format!(
                "Ask about schema, data, performance or SQL on {name}."
            )),
            None => SharedString::from("Connect to a database to ask about its schema and data."),
        };

        let cards = fixtures::assistant_suggestions()
            .iter()
            .take(SUGGESTION_COUNT)
            .enumerate()
            .map(|(ix, suggestion)| {
                let weak = weak.clone();
                let text: Arc<str> = Arc::from(*suggestion);
                let menu_text = text.clone();
                let menu_weak = weak.clone();
                h_flex()
                    .id(("assistant-suggestion", ix))
                    .flex_1()
                    .min_w_0()
                    .when(!zoomed, |this| this.w_full())
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(colors.border_variant)
                    .bg(colors.element)
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.element_hover).border_color(colors.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(colors.text)
                            .child(SharedString::from(*suggestion)),
                    )
                    .child(
                        Icon::new(IconName::ArrowRight)
                            .size(IconSize::XSmall)
                            .color(Color::Placeholder),
                    )
                    .on_click(move |_, _, cx| {
                        let text = text.clone();
                        weak.update(cx, |this, cx| this.submit(text, cx)).ok();
                    })
                    .context_menu(move |menu, _, _| {
                        let send = menu_text.clone();
                        let edit = menu_text.clone();
                        let copy_text = menu_text.clone();
                        let send_weak = menu_weak.clone();
                        let edit_weak = menu_weak.clone();
                        menu.entry("Send", Some(IconName::Send), move |_, cx| {
                            let text = send.clone();
                            send_weak.update(cx, |this, cx| this.submit(text, cx)).ok();
                        })
                        .entry(
                            "Edit before sending",
                            Some(IconName::Pencil),
                            move |window, cx| {
                                let text = edit.to_string();
                                edit_weak
                                    .update(cx, |this, cx| {
                                        this.composer
                                            .update(cx, |input, cx| input.set_text(text, cx));
                                        this.focus_composer(window, cx);
                                        cx.notify();
                                    })
                                    .ok();
                            },
                        )
                        .entry(
                            "Copy prompt",
                            Some(IconName::Copy),
                            move |_, cx| copy(copy_text.to_string(), cx),
                        )
                    })
            })
            .collect::<Vec<_>>();

        let columns = if zoomed { 2 } else { 1 };
        let mut cards = cards.into_iter();
        let mut rows = Vec::new();
        loop {
            let row: Vec<_> = cards.by_ref().take(columns).collect();
            if row.is_empty() {
                break;
            }
            rows.push(div().flex().flex_row().w_full().gap_2().children(row));
        }

        div()
            .id("assistant-empty")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .px_4()
                    .pt_8()
                    .pb(self.composer_height.get() + px(16.))
                    .gap_4()
                    .child(
                        div()
                            .p_2()
                            .rounded_xl()
                            .bg(colors.accent_muted)
                            .child(img("images/logo.png").size(px(if zoomed { 56. } else { 44. }))),
                    )
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Label::new("How can Cryo AI help?")
                                    .size(if zoomed {
                                        LabelSize::Title
                                    } else {
                                        LabelSize::Large
                                    })
                                    .semibold(),
                            )
                            .child(
                                div()
                                    .text_center()
                                    .text_size(px(13.))
                                    .text_color(colors.text_muted)
                                    .child(greeting),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_none()
                            .w_full()
                            .when(zoomed, |this| this.max_w(SUGGESTIONS_WIDTH))
                            .gap_2()
                            .children(rows),
                    ),
            )
    }
}
