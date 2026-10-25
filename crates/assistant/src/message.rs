use domain::ChatRole;
use gpui::list;
use ui::prelude::*;

use crate::{
    ops::copy,
    panel::{AssistantPanel, COLUMN_WIDTH},
    parts::{PartCx, open_sql, render_part},
    thread::{Feedback, Message, Part},
};

fn summary(message: &Message) -> Option<SharedString> {
    let (count, total) = message.tool_summary()?;
    let noun = if count == 1 { "tool" } else { "tools" };
    Some(SharedString::from(format!(
        "Used {count} {noun} · {:.1}s",
        total as f32 / 1000.
    )))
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
        h_flex()
            .w_full()
            .justify_center()
            .px(if zoomed { px(24.) } else { px(12.) })
            .pt_3()
            .when(last, |this| this.pb_4())
            .child(
                div()
                    .w_full()
                    .when(zoomed, |this| this.max_w(COLUMN_WIDTH))
                    .child(inner),
            )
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
                .entry("Copy", Some(IconName::Copy), move |_, cx| {
                    copy(text.clone(), "Message", cx)
                })
                .entry(
                    "Copy as Markdown",
                    Some(IconName::FileText),
                    move |_, cx| copy(markdown.clone(), "Message as Markdown", cx),
                );
            let menu = match code.clone() {
                Some(code) => menu.entry(
                    "Insert into editor",
                    Some(IconName::CornerDownLeft),
                    move |window, cx| {
                        open_sql(
                            connection,
                            SharedString::from(code.to_string()),
                            false,
                            zoomed,
                            window,
                            cx,
                        )
                    },
                ),
                None => menu.item(
                    ContextMenuItem::new("Insert into editor")
                        .icon(IconName::CornerDownLeft)
                        .disabled(true),
                ),
            };
            let menu = if is_assistant {
                menu.entry("Retry", Some(IconName::RotateCcw), move |_, cx| {
                    retry.update(cx, |this, cx| this.retry(id, cx)).ok();
                })
            } else {
                menu
            };
            menu.separator().item(
                ContextMenuItem::new("Delete message")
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
                            .tooltip("Copy")
                            .on_click(move |_, _, cx| copy(text.clone(), "Message", cx)),
                    )
                    .child(
                        IconButton::new(("user-edit", id as usize), IconName::Pencil)
                            .size(ButtonSize::Compact)
                            .icon_size(IconSize::XSmall)
                            .tooltip("Edit in composer")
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
        let generating = self.run.as_ref().is_some_and(|run| run.message == id);
        let text = message.plain_text();
        let feedback = message.feedback;

        let actions = if generating {
            let panel = pcx.panel.clone();
            h_flex()
                .gap_2()
                .child(
                    Spinner::new()
                        .id(("assistant-generating", id as usize))
                        .size(IconSize::XSmall),
                )
                .child(
                    Label::new("Working…")
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .child(
                    Button::new(("assistant-stop", id as usize), "Stop")
                        .icon(IconName::Stop)
                        .style(ButtonStyle::Ghost)
                        .size(ButtonSize::Compact)
                        .on_click(move |_, _, cx| {
                            panel.update(cx, |this, cx| this.stop(cx)).ok();
                        }),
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
                        .tooltip("Copy")
                        .on_click(move |_, _, cx| copy(text.clone(), "Answer", cx)),
                )
                .child(
                    IconButton::new(("assistant-retry", id as usize), IconName::RotateCcw)
                        .size(ButtonSize::Compact)
                        .icon_size(IconSize::XSmall)
                        .tooltip("Retry")
                        .on_click(move |_, _, cx| {
                            retry.update(cx, |this, cx| this.retry(id, cx)).ok();
                        }),
                )
                .child(
                    IconButton::new(("assistant-up", id as usize), IconName::ThumbsUp)
                        .size(ButtonSize::Compact)
                        .icon_size(IconSize::XSmall)
                        .selected(feedback == Some(Feedback::Up))
                        .tooltip("Good answer")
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
                        .tooltip("Bad answer")
                        .on_click(move |_, _, cx| {
                            down.update(cx, |this, cx| this.set_feedback(id, Feedback::Down, cx))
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
                            .child(Label::new("Cryo AI").size(LabelSize::Small).semibold())
                            .child(
                                Label::new(message.time.clone())
                                    .size(LabelSize::XSmall)
                                    .color(Color::Placeholder),
                            )
                            .children(summary(message).filter(|_| !generating).map(|summary| {
                                h_flex()
                                    .gap_1()
                                    .px_1p5()
                                    .h(px(18.))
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
