use domain::ResultSet;
use ui::prelude::*;

use crate::{
    ResultsView,
    clipboard::copy_to_clipboard,
    format::thousands,
    results_view::{MessageLevel, ResultMessage},
};

impl ResultsView {
    pub(crate) fn render_messages(&self, result: &dyn ResultSet, cx: &App) -> AnyElement {
        let rows = result.row_count();
        let messages = [
            ResultMessage::new(MessageLevel::Statement, result.statement().to_owned()),
            ResultMessage::new(
                MessageLevel::Success,
                if rows == 1 {
                    ui::tf("1 row returned in {} ms", &[&result.elapsed().as_millis()])
                } else {
                    ui::tf(
                        "{} rows returned in {} ms",
                        &[&thousands(rows), &result.elapsed().as_millis()],
                    )
                },
            ),
        ];
        self.render_message_list(&messages, cx)
    }

    pub(crate) fn render_message_list(&self, messages: &[ResultMessage], cx: &App) -> AnyElement {
        let colors = cx.theme().colors;
        let all: String = messages
            .iter()
            .map(|message| message.text.to_string())
            .collect::<Vec<_>>()
            .join("\n");

        v_flex()
            .id("results-messages")
            .size_full()
            .overflow_y_scroll()
            .p_3()
            .gap_1()
            .font_mono(cx)
            .text_size(ui::grid_text_size(cx))
            .children(messages.iter().enumerate().map(|(ix, message)| {
                let line = message.text.clone();
                let all = all.clone();
                h_flex()
                    .id(("message", ix))
                    .w_full()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(|style| style.bg(colors.element_hover))
                    .context_menu(move |menu, _, _| {
                        let (line, all) = (line.clone(), all.clone());
                        menu.entry(t("Copy message"), Some(IconName::Copy), move |_, cx| {
                            copy_to_clipboard(cx, line.to_string());
                        })
                        .entry(
                            t("Copy all messages"),
                            Some(IconName::Copy),
                            move |_, cx| {
                                copy_to_clipboard(cx, all.clone());
                            },
                        )
                    })
                    .child(
                        div()
                            .w(px(3.))
                            .h(rems_from_px(14.))
                            .flex_none()
                            .rounded_full()
                            .bg(message.level.color().hsla(cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(colors.text)
                            .child(message.text.clone()),
                    )
            }))
            .into_any_element()
    }
}
