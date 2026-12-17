use domain::ChatRole;
use gpui::list;
use ui::prelude::*;

use crate::{
    ops::copy,
    panel::{ASSISTANT_NAME, AssistantPanel, COLUMN_WIDTH},
    parts::{OPEN_ICON, OPEN_IN_EDITOR, PartCx, open_sql, render_part},
    thread::{Feedback, Message, Part, format_duration, format_tokens},
};

fn usage(message: &Message) -> Option<(SharedString, SharedString)> {
    let usage = message
        .usage
        .filter(|usage| usage.input + usage.output > 0)?;
    Some((
        SharedString::from(ui::tf(
            "{} tokens",
            &[&format_tokens(usage.input + usage.output)],
        )),
        SharedString::from(ui::tf(
            "{} input · {} output",
            &[&format_tokens(usage.input), &format_tokens(usage.output)],
        )),
    ))
}

fn working_label(message: &Message) -> SharedString {
    match message.parts.last() {
        Some(Part::Thinking(thinking)) if thinking.is_active() => t("Thinking…").into(),
        Some(Part::Tool(tool)) if tool.call.status == domain::ToolStatus::Running => {
            SharedString::from(ui::tf("Running {}…", &[&tool.call.tool]))
        }
        Some(Part::Text(_)) | Some(Part::Code(_)) => t("Writing…").into(),
        _ => t("Working…").into(),
    }
}

fn summary(message: &Message) -> Option<SharedString> {
    let (count, total) = message.tool_summary()?;
    Some(SharedString::from(if count == 1 {
        ui::tf("Used 1 tool · {}", &[&format_duration(total)])
    } else {
        ui::tf("Used {} tools · {}", &[&count, &format_duration(total)])
    }))
}

impl AssistantPanel {
    pub(crate) fn render_messages(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                list(
                    self.list.clone(),
                    cx.processor(|this, ix: usize, _window, cx| this.render_message(ix, cx)),
                )
                .size_full()
                .pb(self.list_padding()),
            )
            .into_any_element()
    }

    fn render_message(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(message) = self
            .active_thread()
            .and_then(|thread| thread.messages.get(ix))
        else {
            return div().into_any_element();
        };
        let zoomed = self.snapshot.zoomed;
        let last = self
            .active_thread()
            .is_some_and(|thread| ix + 1 == thread.messages.len());
        let pcx = PartCx {
            panel: cx.entity().downgrade(),
            message: message.id,
            connection: self.sql_connection(),
            zoomed,
        };
        let inner = match message.role {
            ChatRole::User => self.render_user(message, &pcx, cx).into_any_element(),
            ChatRole::Assistant => self.render_assistant(message, &pcx, cx).into_any_element(),
        };
        let divider = self
            .active_thread()
            .and_then(|thread| thread.summary.as_ref())
            .filter(|summary| summary.covered == ix && ix > 0)
            .map(|summary| self.render_summary_divider(ix, summary, cx));
        h_flex()
            .w_full()
            .justify_center()
            .px(if zoomed { px(24.) } else { px(12.) })
            .pt_3()
            .when(last, |this| this.pb_4())
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .when(zoomed, |this| this.max_w(COLUMN_WIDTH))
                    .children(divider)
                    .child(inner),
            )
            .into_any_element()
    }

    fn render_summary_divider(
        &self,
        ix: usize,
        summary: &crate::thread::Compaction,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let open = self.summary_open;
        let line = || div().flex_1().h(px(1.)).bg(colors.border_variant);
        v_flex()
            .w_full()
            .gap_2()
            .py_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(line())
                    .child(
                        h_flex()
                            .id("summary-divider")
                            .gap_1p5()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|style| style.bg(colors.element_hover))
                            .child(
                                Icon::new(IconName::Sparkles)
                                    .size(IconSize::XSmall)
                                    .color(Color::Accent),
                            )
                            .child(
                                Label::new(ui::tf(
                                    "{} earlier messages summarized",
                                    &[&summary.covered],
                                ))
                                .size(LabelSize::XSmall)
                                .color(Color::Muted),
                            )
                            .child(
                                Icon::new(if open {
                                    IconName::ChevronUp
                                } else {
                                    IconName::ChevronDown
                                })
                                .size(IconSize::XSmall)
                                .color(Color::Placeholder),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.summary_open = !this.summary_open;
                                this.list.splice(ix..ix + 1, 1);
                                cx.notify();
                            })),
                    )
                    .child(line()),
            )
            .when(open, |this| {
                this.child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .p_3()
                        .rounded_lg()
                        .border_1()
                        .border_color(colors.border_variant)
                        .bg(colors.surface)
                        .child(
                            Label::new(t("What the model keeps from the messages above"))
                                .size(LabelSize::XSmall)
                                .color(Color::Placeholder),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_size(rems_from_px(12.5))
                                .text_color(colors.text_muted)
                                .child(crate::markdown::render_blocks(
                                    &crate::markdown::parse(&summary.text),
                                    cx,
                                )),
                        ),
                )
            })
            .into_any_element()
    }

    fn message_menu(
        &self,
        message: &Message,
        pcx: &PartCx,
    ) -> impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static {
        let text = message.plain_text();
        let markdown = message.markdown();
        let code = message.first_code();
        let panel = pcx.panel.clone();
        let id = message.id;
        let connection = pcx.connection;
        let zoomed = pcx.zoomed;
        let is_assistant = message.role == ChatRole::Assistant;
        move |menu, _, _| {
            let text = text.clone();
            let markdown = markdown.clone();
            let delete = panel.clone();
            let retry = panel.clone();
            let menu = menu
                .entry(t("Copy"), Some(IconName::Copy), move |_, cx| {
                    copy(text.clone(), cx)
                })
                .entry(
                    t("Copy as Markdown"),
                    Some(IconName::FileText),
                    move |_, cx| copy(markdown.clone(), cx),
                );
            let menu = match code.clone() {
                Some(code) => menu.entry(OPEN_IN_EDITOR, Some(OPEN_ICON), move |window, cx| {
                    open_sql(
                        connection,
                        SharedString::from(code.to_string()),
                        false,
                        zoomed,
                        window,
                        cx,
                    )
                }),
                None => menu,
            };
            let menu = if is_assistant {
                menu.entry(t("Retry"), Some(IconName::RotateCcw), move |_, cx| {
                    retry.update(cx, |this, cx| this.retry(id, cx)).ok();
                })
            } else {
                menu
            };
            menu.separator().item(
                ContextMenuItem::new(t("Delete message"))
                    .icon(IconName::Trash)
                    .danger()
                    .on_click(move |_, cx| {
                        delete
                            .update(cx, |this, cx| this.delete_message(id, cx))
                            .ok();
                    }),
            )
        }
    }

    fn render_user(&self, message: &Message, pcx: &PartCx, cx: &App) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let group = SharedString::from(format!("user-message-{}", message.id));
        let text = message.plain_text();
        let edit_text = text.clone();
        let panel = pcx.panel.clone();
        let id = message.id;

        v_flex()
            .id(("user-message", message.id as usize))
            .group(group.clone())
            .w_full()
            .items_end()
            .gap_1()
            .context_menu(self.message_menu(message, pcx))
            .when(!message.attachments.is_empty(), |this| {
                this.child(
                    h_flex()
                        .max_w(relative(0.85))
                        .justify_end()
                        .flex_wrap()
                        .gap_1()
                        .children(message.attachments.iter().map(|(kind, label)| {
                            h_flex()
                                .gap_1()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .border_1()
                                .border_color(colors.border_variant)
                                .bg(colors.element)
                                .child(
                                    Icon::new(kind.icon())
                                        .size(IconSize::XSmall)
                                        .color(kind.color()),
                                )
                                .child(
                                    Label::new(label.clone())
                                        .size(LabelSize::XSmall)
                                        .color(Color::Muted)
                                        .truncate(),
                                )
                        })),
                )
            })
            .child(
                div()
                    .max_w(relative(0.85))
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(colors.bubble_user)
                    .children(
                        message
                            .parts
                            .iter()
                            .enumerate()
                            .map(|(ix, part)| render_part(part, ix, pcx, cx)),
                    ),
            )
            .child(
                h_flex()
                    .gap_0p5()
                    .invisible()
                    .group_hover(group, |style| style.visible())
                    .child(
                        Label::new(message.time.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder),
                    )
                    .child(
                        IconButton::new(("user-copy", id as usize), IconName::Copy)
                            .size(ButtonSize::Compact)
                            .icon_size(IconSize::XSmall)
                            .tooltip(t("Copy"))
                            .on_click(move |_, _, cx| copy(text.clone(), cx)),
                    )
                    .child(
                        IconButton::new(("user-edit", id as usize), IconName::Pencil)
                            .size(ButtonSize::Compact)
                            .icon_size(IconSize::XSmall)
                            .tooltip(t("Edit in composer"))
                            .on_click(move |_, window, cx| {
                                let text = edit_text.clone();
                                panel
                                    .update(cx, |this, cx| {
                                        this.composer
                                            .update(cx, |input, cx| input.set_text(text, cx));
                                        this.focus_composer(window, cx);
                                        cx.notify();
                                    })
                                    .ok();
                            }),
                    ),
            )
    }

    fn render_assistant(
        &self,
        message: &Message,
        pcx: &PartCx,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let id = message.id;
        let group = SharedString::from(format!("assistant-message-{id}"));
        let run = self.run_of_message(id);
        let generating = run.is_some();
        let status = run
            .and_then(|run| run.status.clone())
            .unwrap_or_else(|| working_label(message));
        let text = message.plain_text();
        let feedback = message.feedback;

        let actions = if generating {
            h_flex()
                .gap_2()
                .child(
                    Spinner::new()
                        .id(("assistant-generating", id as usize))
                        .size(IconSize::XSmall),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(LabelSize::XSmall.px())
                        .text_color(colors.text_muted)
                        .child(status),
                )
                .into_any_element()
        } else {
            let retry = pcx.panel.clone();
            let up = pcx.panel.clone();
            let down = pcx.panel.clone();
            h_flex()
                .gap_0p5()
                .invisible()
                .group_hover(group.clone(), |style| style.visible())
                .child(
                    IconButton::new(("assistant-copy", id as usize), IconName::Copy)
                        .size(ButtonSize::Compact)
                        .icon_size(IconSize::XSmall)
                        .tooltip(t("Copy"))
                        .on_click(move |_, _, cx| copy(text.clone(), cx)),
                )
                .child(
                    IconButton::new(("assistant-retry", id as usize), IconName::RotateCcw)
                        .size(ButtonSize::Compact)
                        .icon_size(IconSize::XSmall)
                        .tooltip(t("Retry"))
                        .on_click(move |_, _, cx| {
                            retry.update(cx, |this, cx| this.retry(id, cx)).ok();
                        }),
                )
                .child(
                    IconButton::new(("assistant-up", id as usize), IconName::ThumbsUp)
                        .size(ButtonSize::Compact)
                        .icon_size(IconSize::XSmall)
                        .selected(feedback == Some(Feedback::Up))
                        .tooltip(t("Good answer"))
                        .on_click(move |_, _, cx| {
                            up.update(cx, |this, cx| this.set_feedback(id, Feedback::Up, cx))
                                .ok();
                        }),
                )
                .child(
                    IconButton::new(("assistant-down", id as usize), IconName::ThumbsDown)
                        .size(ButtonSize::Compact)
                        .icon_size(IconSize::XSmall)
                        .selected(feedback == Some(Feedback::Down))
                        .tooltip(t("Bad answer"))
                        .on_click(move |_, window, cx| {
                            down.update(cx, |this, cx| {
                                this.set_feedback(id, Feedback::Down, cx);
                                if this.message_feedback(id) == Some(Feedback::Down) {
                                    this.ask_feedback_reason(id, window, cx);
                                }
                            })
                            .ok();
                        }),
                )
                .into_any_element()
        };

        let has_thinking_only = message
            .parts
            .iter()
            .all(|part| matches!(part, Part::Thinking(_)));

        h_flex()
            .id(("assistant-message", id as usize))
            .group(group)
            .w_full()
            .items_start()
            .gap_2p5()
            .context_menu(self.message_menu(message, pcx))
            .child(
                div()
                    .mt(px(1.))
                    .child(Avatar::icon(IconName::Sparkles).size(px(22.))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_x_2()
                            .gap_y_1()
                            .child(Label::new(ASSISTANT_NAME).size(LabelSize::Small).semibold())
                            .child(
                                Label::new(message.time.clone())
                                    .size(LabelSize::XSmall)
                                    .color(Color::Placeholder),
                            )
                            .children(usage(message).filter(|_| !generating).map(
                                |(label, detail)| {
                                    div()
                                        .id(("assistant-usage", id as usize))
                                        .tooltip(Tooltip::text(detail))
                                        .child(
                                            Label::new(label)
                                                .size(LabelSize::XSmall)
                                                .color(Color::Placeholder),
                                        )
                                },
                            ))
                            .children(summary(message).filter(|_| !generating).map(|summary| {
                                h_flex()
                                    .gap_1()
                                    .px_1p5()
                                    .h(rems_from_px(18.))
                                    .rounded(px(4.))
                                    .bg(colors.element)
                                    .child(
                                        Icon::new(IconName::Wrench)
                                            .size(IconSize::XSmall)
                                            .color(Color::Muted),
                                    )
                                    .child(
                                        Label::new(summary)
                                            .size(LabelSize::XSmall)
                                            .color(Color::Muted),
                                    )
                            })),
                    )
                    .children(
                        message
                            .parts
                            .iter()
                            .enumerate()
                            .map(|(ix, part)| render_part(part, ix, pcx, cx)),
                    )
                    .when(!has_thinking_only || generating, |this| this.child(actions)),
            )
    }
}
