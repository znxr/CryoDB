use domain::ResultSet;
use ui::prelude::*;

use crate::{
    ResultsView,
    clipboard::copy_to_clipboard,
    format::{MONO_TEXT_SIZE, thousands},
};

struct Message {
    level: Color,
    text: SharedString,
}

impl ResultsView {
    pub(crate) fn render_messages(&self, result: &dyn ResultSet, cx: &App) -> AnyElement {
        let colors = cx.theme().colors;
        let rows = result.row_count();
        let messages = [
            Message {
                level: Color::Muted,
                text: SharedString::from(result.statement().to_owned()),
            },
            Message {
                level: Color::Success,
                text: format!(
                    "{} {} returned in {} ms",
                    thousands(rows),
                    if rows == 1 { "row" } else { "rows" },
                    result.elapsed().as_millis()
                )
                .into(),
            },
        ];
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
            .text_size(MONO_TEXT_SIZE)
            .children(messages.into_iter().enumerate().map(|(ix, message)| {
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
                        menu.entry("Copy message", Some(IconName::Copy), move |_, cx| {
                            copy_to_clipboard(cx, line.to_string());
                        })
                        .entry(
                            "Copy all messages",
                            Some(IconName::Copy),
                            move |_, cx| {
                                copy_to_clipboard(cx, all.clone());
                            },
                        )
                    })
                    .child(
                        div()
                            .w(px(3.))
                            .h(px(14.))
                            .flex_none()
                            .rounded_full()
                            .bg(message.level.hsla(cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(colors.text)
                            .child(message.text),
                    )
            }))
            .into_any_element()
    }
}
