use gpui::{BoxShadow, point};
use ui::prelude::*;

use crate::{connect_screen::ConnectScreen, model::Section};

const PANEL_WIDTH: Pixels = px(520.);

impl ConnectScreen {
    fn advanced_hint(&self) -> String {
        let mut sections = self.visible_sections();
        sections.sort_by_key(|section| section.hint_rank());
        let named: Vec<&str> = sections
            .iter()
            .take(2)
            .map(|section| section.short())
            .collect();
        let rest = sections.len().saturating_sub(named.len());
        let mut hint = named.join(" · ");
        if rest > 0 {
            hint.push_str(&format!(" · {rest} more"));
        }
        hint
    }

    pub(crate) fn render_advanced_link(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let has_error = self.errors.iter().any(|(field, _)| !field.in_card());
        v_flex()
            .gap_2p5()
            .child(
                h_flex()
                    .id("connect-advanced")
                    .group("connect-advanced")
                    .gap_1p5()
                    .cursor_pointer()
                    .child(Icon::new(IconName::Settings).size(IconSize::XSmall).color(
                        if has_error {
                            Color::Danger
                        } else {
                            Color::IconMuted
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if has_error {
                                colors.danger
                            } else {
                                colors.text_muted
                            })
                            .group_hover("connect-advanced", |style| style.text_color(colors.text))
                            .child("Advanced options"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.text_placeholder)
                            .child(self.advanced_hint()),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size(IconSize::XSmall)
                            .color(Color::Placeholder),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.open_advanced(None, cx))),
            )
            .children(self.render_advanced_chips(cx))
            .into_any_element()
    }

    fn render_section(
        &self,
        section: Section,
        summary: SharedString,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let open = !self.collapsed.contains(&section);
        let has_error = self
            .errors
            .iter()
            .any(|(field, _)| !field.in_card() && field.section() == section);
        v_flex()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                h_flex()
                    .id(section.key())
                    .w_full()
                    .h(px(48.))
                    .gap_3()
                    .cursor_pointer()
                    .child(Icon::new(section.icon()).color(if has_error {
                        Color::Danger
                    } else if open {
                        Color::Accent
                    } else {
                        Color::IconMuted
                    }))
                    .child(
                        div()
                            .flex_none()
                            .child(Label::new(section.title()).medium()),
                    )
                    .child(
                        h_flex().flex_1().min_w_0().justify_end().child(
                            Label::new(summary)
                                .size(LabelSize::Small)
                                .color(if has_error {
                                    Color::Danger
                                } else {
                                    Color::Placeholder
                                })
                                .truncate(),
                        ),
                    )
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(IconSize::XSmall)
                        .color(Color::IconMuted),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(section, cx))),
            )
            .when(open, |this| {
                this.child(v_flex().pl(px(26.)).pb_5().pt_1().child(content))
            })
            .into_any_element()
    }

    fn render_sections(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.visible_sections()
            .into_iter()
            .map(|section| {
                let (summary, content) = match section {
                    Section::Connection => {
                        (self.connection_summary(cx), self.render_connection(cx))
                    }
                    Section::Authentication => (self.auth_summary(cx), self.render_auth(cx)),
                    Section::Security => (self.security_summary(), self.render_security(cx)),
                    Section::Ssh => (self.ssh_summary(cx), self.render_ssh(cx)),
                    Section::Options => (self.options_summary(cx), self.render_options(cx)),
                    Section::Advanced => (self.advanced_summary(cx), self.render_advanced(cx)),
                    Section::General => (self.general_summary(), self.render_general(cx)),
                };
                self.render_section(section, summary, content, cx)
            })
            .collect()
    }

    fn render_panel_header(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.theme().colors;
        let expanded = self.all_expanded();
        let subtitle = format!("{} · {}", self.form.driver.name(), self.connection_name(cx));
        h_flex()
            .flex_none()
            .w_full()
            .gap_3()
            .px_5()
            .py_4()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        Label::new("Advanced options")
                            .size(LabelSize::Large)
                            .semibold(),
                    )
                    .child(
                        Label::new(subtitle)
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .truncate(),
                    ),
            )
            .child(
                IconButton::new(
                    "connect-toggle-sections",
                    if expanded {
                        IconName::Minimize2
                    } else {
                        IconName::Maximize2
                    },
                )
                .tooltip_with_key(
                    if expanded {
                        "Collapse all"
                    } else {
                        "Expand all"
                    },
                    "Ctrl Alt E",
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_all_sections(cx))),
            )
            .child(
                IconButton::new("connect-panel-close", IconName::Close)
                    .tooltip_with_key("Close", "Esc")
                    .on_click(cx.listener(|this, _, window, cx| this.close_advanced(window, cx))),
            )
    }

    fn render_panel_footer(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.theme().colors;
        v_flex()
            .flex_none()
            .gap_3()
            .px_5()
            .pt_3()
            .pb_4()
            .border_t_1()
            .border_color(colors.border_variant)
            .child(self.render_url_preview(cx))
    }

    pub(crate) fn render_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.advanced_open {
            return None;
        }
        let colors = cx.theme().colors;
        let backdrop = div()
            .id("connect-panel-backdrop")
            .absolute()
            .inset_0()
            .bg(colors.overlay.opacity(0.6))
            .on_click(cx.listener(|this, _, window, cx| this.close_advanced(window, cx)));
        let panel = v_flex()
            .id("connect-panel")
            .occlude()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(PANEL_WIDTH)
            .bg(colors.surface)
            .border_l_1()
            .border_color(colors.border)
            .shadow(vec![BoxShadow {
                color: colors.shadow,
                offset: point(px(-12.), px(0.)),
                blur_radius: px(48.),
                spread_radius: px(0.),
            }])
            .child(self.render_panel_header(cx))
            .child(
                v_flex()
                    .id("connect-panel-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px_5()
                    .pb_4()
                    .children(self.render_sections(cx)),
            )
            .child(self.render_panel_footer(cx));
        Some(
            div()
                .absolute()
                .inset_0()
                .child(backdrop)
                .child(panel)
                .into_any_element(),
        )
    }
}
