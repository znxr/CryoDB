use domain::{NotificationLevel, ResultSet};
use gpui::ClipboardItem;
use ui::prelude::*;

use crate::{ResultsView, format::thousands};

struct Message {
    time: &'static str,
    level: Color,
    text: SharedString,
}

impl ResultsView {
    pub(crate) fn render_messages(&self, result: &dyn ResultSet, cx: &App) -> AnyElement {
        let colors = cx.theme().colors;
        let elapsed = result.elapsed().as_millis();
        let messages = [
            Message {
                time: "09:30:00.118",
                level: Color::Info,
                text: "Session opened · read-only transaction".into(),
            },
            Message {
                time: "09:30:00.121",
                level: Color::Muted,
                text: SharedString::from(result.statement().to_owned()),
            },
            Message {
                time: "09:30:00.159",
                level: Color::Success,
                text: format!(
                    "{} rows returned in {elapsed} ms · execution #{}",
                    thousands(result.row_count()),
                    self.executions
                )
                .into(),
            },
        ];
        let all: String = messages
            .iter()
            .map(|message| format!("{}  {}", message.time, message.text))
            .collect::<Vec<_>>()
            .join("\n");

        v_flex()
            .id("results-messages")
            .size_full()
            .overflow_y_scroll()
            .p_3()
            .gap_1()
            .font_mono(cx)
            .text_size(px(12.5))
            .children(messages.into_iter().enumerate().map(|(ix, message)| {
                let line = format!("{}  {}", message.time, message.text);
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
                            cx.write_to_clipboard(ClipboardItem::new_string(line.clone()));
                            session::notify(
                                cx,
                                NotificationLevel::Success,
                                "Copied to clipboard",
                                "Message copied.",
                            );
                        })
                        .entry(
                            "Copy all messages",
                            Some(IconName::FileText),
                            move |_, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(all.clone()));
                                session::notify(
                                    cx,
                                    NotificationLevel::Success,
                                    "Copied to clipboard",
                                    "All messages copied.",
                                );
                            },
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .text_color(colors.text_placeholder)
                            .child(message.time),
                    )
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
