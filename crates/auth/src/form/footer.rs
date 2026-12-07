use std::time::Duration;

use gpui::{ClipboardItem, Stateful, Timer};
use ui::prelude::*;

use crate::{
    connect_screen::{ConnectScreen, Pending},
    form::hint,
    url::MASK,
};

const COPIED_FEEDBACK: Duration = Duration::from_millis(1500);

fn busy(id: &'static str, label: &'static str, filled: bool, cx: &App) -> Stateful<Div> {
    let colors = cx.theme().colors;
    h_flex()
        .id(id)
        .flex_none()
        .h(ButtonSize::Default.height())
        .px_2p5()
        .gap_1p5()
        .rounded_md()
        .text_size(rems_from_px(13.))
        .font_weight(FontWeight::MEDIUM)
        .map(|this| {
            if filled {
                this.bg(colors.accent.opacity(0.82))
                    .text_color(colors.text_on_accent)
            } else {
                this.border_1()
                    .border_color(colors.border)
                    .text_color(colors.text_muted)
            }
        })
        .child(
            Spinner::new()
                .id(SharedString::from(format!("{id}-spinner")))
                .size(IconSize::Small)
                .color(if filled {
                    Color::OnAccent
                } else {
                    Color::Accent
                }),
        )
        .child(label)
}

impl ConnectScreen {
    fn copy_preview_url(&mut self, url: &str, cx: &mut Context<Self>) {
        let url = url.replace(&format!(":{MASK}@"), "@");
        cx.write_to_clipboard(ClipboardItem::new_string(url));
        self.url_copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            Timer::after(COPIED_FEEDBACK).await;
            this.update(cx, |this, cx| {
                this.url_copied = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn render_url_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let url = SharedString::from(self.current_url(cx));
        let masked = url.contains(MASK);
        let copied = url.clone();
        v_flex()
            .flex_none()
            .w_full()
            .gap_1p5()
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        Label::new(t("Connection URL"))
                            .size(LabelSize::Small)
                            .medium()
                            .color(Color::Muted),
                    )
                    .when(masked, |this| this.child(hint(t("Password hidden"), cx))),
            )
            .child(
                h_flex()
                    .id("connect-url-preview")
                    .h(rems_from_px(34.))
                    .pl_3()
                    .pr_1()
                    .gap_2()
                    .rounded_md()
                    .bg(colors.input)
                    .border_1()
                    .border_color(colors.border_variant)
                    .child(Icon::new(IconName::Terminal).size(IconSize::XSmall))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ellipsis()
                            .font_mono(cx)
                            .text_size(rems_from_px(12.))
                            .text_color(cx.theme().syntax.string)
                            .child(url),
                    )
                    .child(
                        IconButton::new(
                            "connect-copy-url",
                            if self.url_copied {
                                IconName::Check
                            } else {
                                IconName::Copy
                            },
                        )
                        .size(ButtonSize::Compact)
                        .tooltip(if self.url_copied {
                            t("Copied")
                        } else if masked {
                            t("Copy URL without password")
                        } else {
                            t("Copy URL")
                        })
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.copy_preview_url(&copied, cx)),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_result(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let result = self.result.as_ref()?;
        let (icon, color) = if result.ok {
            (IconName::CheckCircle, Color::Success)
        } else {
            (IconName::XCircle, Color::Danger)
        };
        Some(
            h_flex()
                .id("connect-result")
                .min_w_0()
                .gap_1p5()
                .cursor_pointer()
                .child(Icon::new(icon).size(IconSize::XSmall).color(color))
                .child(
                    Label::new(result.title.clone())
                        .size(LabelSize::Small)
                        .medium()
                        .color(color)
                        .truncate(),
                )
                .tooltip(ui::Tooltip::text(result.detail.clone()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.result = None;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn render_card_footer(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.theme().colors;
        let busy_state = self.pending.is_some();
        let test = match self.pending {
            Some(Pending::Test) => {
                busy("connect-testing", t("Testing…"), false, cx).into_any_element()
            }
            _ => Button::new("connect-test", t("Test connection"))
                .icon(IconName::Plug)
                .style(ButtonStyle::Ghost)
                .disabled(busy_state)
                .tooltip("Ctrl T")
                .on_click(cx.listener(|this, _, window, cx| this.test(window, cx)))
                .into_any_element(),
        };
        let connect = match self.pending {
            Some(Pending::Connect(_)) => h_flex()
                .gap_2()
                .child(
                    Button::new("connect-cancel", t("Cancel"))
                        .style(ButtonStyle::Ghost)
                        .key_hint("Esc")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_pending(cx);
                        })),
                )
                .child(busy("connect-connecting", t("Connecting…"), true, cx))
                .into_any_element(),
            _ => Button::new("connect-go", t("Connect"))
                .style(ButtonStyle::Filled)
                .key_hint("Enter")
                .disabled(busy_state)
                .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx)))
                .into_any_element(),
        };
        let result = self.render_result(cx);
        let buttons = h_flex()
            .w_full()
            .gap_2()
            .child(test)
            .child(div().flex_1().min_w_0())
            .child(
                Button::new("connect-save", t("Save"))
                    .style(ButtonStyle::Ghost)
                    .disabled(busy_state)
                    .tooltip("Ctrl S")
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
            .child(connect);
        v_flex()
            .flex_none()
            .w_full()
            .gap_2()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(colors.border_variant)
            .bg(colors.background.opacity(0.35))
            .children(result)
            .child(buttons)
    }
}
