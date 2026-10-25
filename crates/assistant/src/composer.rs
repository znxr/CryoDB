use domain::{NotificationLevel, fixtures};
use gpui::{
    BoxShadow, EntityId, FontWeight, MouseButton, WeakEntity, canvas, linear_color_stop,
    linear_gradient, point,
};
use ui::{ContextMenu, deploy_context_menu, prelude::*};

use crate::{
    header::model_select,
    motion::{Motion, lerp},
    panel::{AssistantPanel, COLUMN_WIDTH, Mode, ellipsis},
    thread::category_icon,
};

const FADE_HEIGHT: Pixels = px(40.);
const FADE_TAIL: Pixels = px(14.);
const PILL_HEIGHT: Pixels = px(28.);
const PILL_TOP: f32 = 2.;
const STRIP_HEIGHT: Pixels = px(18.);
const COMPACT_HEIGHT: f32 = 40.;
const SEND_SIZE: f32 = 28.;
const SEND_INSET: f32 = 6.;

fn announce_attachments(cx: &mut App) {
    session::notify(
        cx,
        NotificationLevel::Info,
        "Attachments are coming soon",
        "For now, add tables or results with @ Add context.",
    );
}

fn more_menu(menu: ContextMenu, panel: WeakEntity<AssistantPanel>, cx: &App) -> ContextMenu {
    let menu = menu
        .entry("Attach a file", Some(IconName::Paperclip), |_, cx| {
            announce_attachments(cx)
        })
        .separator();
    let ask = panel
        .upgrade()
        .is_none_or(|entity| entity.read(cx).mode == Mode::Ask);
    if ask {
        return menu.item(
            ContextMenuItem::new("Tools are only used in Agent mode")
                .icon(IconName::Wrench)
                .disabled(true),
        );
    }
    tools_menu(menu, panel, cx)
}

fn tools_menu(menu: ContextMenu, panel: WeakEntity<AssistantPanel>, cx: &App) -> ContextMenu {
    let Some(entity) = panel.upgrade() else {
        return menu;
    };
    let enabled = entity.read(cx).enabled_tools.clone();
    let menu = fixtures::assistant_tools().iter().fold(
        menu.header("Tools Cryo AI may use").min_width(px(300.)),
        |menu, tool| {
            let panel = panel.clone();
            let name = tool.name;
            menu.item(
                ContextMenuItem::new(tool.title)
                    .icon(if tool.requires_approval {
                        IconName::Shield
                    } else {
                        category_icon(tool.category)
                    })
                    .detail(if tool.requires_approval {
                        SharedString::from(format!("{name} · approval"))
                    } else {
                        SharedString::from(name)
                    })
                    .checked(enabled.contains(name))
                    .on_click(move |_, cx| {
                        panel.update(cx, |this, cx| this.toggle_tool(name, cx)).ok();
                    }),
            )
        },
    );
    let all = panel.clone();
    let defaults = panel.clone();
    menu.separator()
        .entry(
            "Enable all tools",
            Some(IconName::CheckCircle),
            move |_, cx| {
                all.update(cx, |this, cx| {
                    this.enabled_tools = fixtures::assistant_tools()
                        .iter()
                        .map(|tool| tool.name)
                        .collect();
                    cx.notify();
                })
                .ok();
            },
        )
        .entry(
            "Reset to defaults",
            Some(IconName::RotateCcw),
            move |_, cx| {
                defaults
                    .update(cx, |this, cx| {
                        this.enabled_tools = fixtures::assistant_tools()
                            .iter()
                            .filter(|tool| tool.enabled_by_default)
                            .map(|tool| tool.name)
                            .collect();
                        cx.notify();
                    })
                    .ok();
            },
        )
}

fn separator(color: Hsla) -> Div {
    div().flex_none().size(px(3.)).rounded_full().bg(color)
}

impl AssistantPanel {
    fn composer_menu(
        &self,
        weak: WeakEntity<AssistantPanel>,
    ) -> impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static {
        move |menu, _, _| {
            let clear = weak.clone();
            let paste = weak.clone();
            menu.entry("Paste", Some(IconName::Copy), move |_, cx| {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                paste
                    .update(cx, |this, cx| {
                        this.composer.update(cx, |input, cx| {
                            let combined = format!("{}{}", input.text(), text);
                            input.set_text(combined, cx);
                        });
                        cx.notify();
                    })
                    .ok();
            })
            .entry("Clear", Some(IconName::Close), move |_, cx| {
                clear
                    .update(cx, |this, cx| {
                        this.composer.update(cx, |input, cx| input.clear(cx));
                    })
                    .ok();
            })
        }
    }

    fn send_button(&self, weak: WeakEntity<AssistantPanel>, cx: &App) -> IconButton {
        let empty = self.composer.read(cx).is_empty();
        if self.is_generating() {
            IconButton::new("assistant-stop", IconName::Stop)
                .style(ButtonStyle::Subtle)
                .icon_color(Color::Danger)
                .tooltip("Stop generating")
                .on_click(move |_, _, cx| {
                    weak.update(cx, |this, cx| this.stop(cx)).ok();
                })
        } else {
            IconButton::new("assistant-send", IconName::ArrowUp)
                .style(ButtonStyle::Filled)
                .icon_color(Color::OnAccent)
                .disabled(empty)
                .tooltip_with_key("Send", "Enter")
                .on_click(move |_, _, cx| {
                    weak.update(cx, |this, cx| this.send(cx)).ok();
                })
        }
    }

    fn context_strip(&self, motion: Motion, cx: &App) -> Div {
        let colors = cx.theme().colors;
        let connection = self
            .connection_name(cx)
            .unwrap_or_else(|| SharedString::from("No connection"));
        let tools = match self.mode {
            Mode::Ask => SharedString::from("Ask mode · no tools"),
            Mode::Agent => SharedString::from(format!("{} tools", self.enabled_tools.len())),
        };
        let items: Vec<(IconName, SharedString)> = vec![
            (IconName::Database, connection),
            (IconName::Shield, SharedString::from("Read-only")),
            (IconName::Wrench, tools),
        ];
        let count = items.len();
        let hint = (!motion.resting_at(0.)).then(|| {
            motion.animate(
                "assistant-composer-hint",
                div().flex_none().child("Shift+Enter for newline"),
                |this, progress| this.opacity(progress),
            )
        });
        h_flex()
            .w_full()
            .min_w_0()
            .h(STRIP_HEIGHT)
            .px_2()
            .gap_1p5()
            .overflow_hidden()
            .text_size(px(11.))
            .text_color(colors.text_placeholder)
            .children(
                items
                    .into_iter()
                    .enumerate()
                    .flat_map(|(ix, (icon, label))| {
                        let item = h_flex()
                            .min_w_0()
                            .when(ix > 0, |this| this.flex_shrink_0())
                            .gap_1()
                            .child(
                                Icon::new(icon)
                                    .size(IconSize::XSmall)
                                    .color(Color::Placeholder),
                            )
                            .child(ellipsis(label))
                            .into_any_element();
                        let dot =
                            (ix + 1 < count).then(|| separator(colors.border).into_any_element());
                        std::iter::once(item).chain(dot)
                    }),
            )
            .child(div().flex_1())
            .children(hint)
    }

    fn toolbar(&self, weak: &WeakEntity<AssistantPanel>, entity: EntityId, measure: bool) -> Div {
        let tool_count = self.enabled_tools.len();
        let mode_weak = weak.clone();
        let mode = SegmentedControl::new("assistant-mode")
            .option("Ask", Some(IconName::MessageSquare))
            .option("Agent", Some(IconName::Bot))
            .selected(match self.mode {
                Mode::Ask => 0,
                Mode::Agent => 1,
            })
            .size(ButtonSize::Compact)
            .on_select(move |index, _, cx| {
                mode_weak
                    .update(cx, |this, cx| {
                        this.mode = if index == 0 { Mode::Ask } else { Mode::Agent };
                        cx.notify();
                    })
                    .ok();
            });

        let tools_weak = weak.clone();
        let tools = Button::new("assistant-tools", format!("Tools {tool_count}"))
            .icon(IconName::Wrench)
            .style(ButtonStyle::Ghost)
            .size(ButtonSize::Compact)
            .disabled(self.mode == Mode::Ask)
            .tooltip(if self.mode == Mode::Ask {
                "Tools are only used in Agent mode"
            } else {
                "Choose which tools Cryo AI may call"
            })
            .on_click(move |event, window, cx| {
                let panel = tools_weak.clone();
                deploy_context_menu(
                    event.position() + point(px(0.), px(-8.)),
                    window,
                    cx,
                    move |menu, _, cx| tools_menu(menu, panel, cx),
                );
            });

        let attach = IconButton::new("assistant-attach", IconName::Paperclip)
            .size(ButtonSize::Compact)
            .tooltip("Attach a file")
            .on_click(|_, _, cx| announce_attachments(cx));

        let height = self.toolbar_height.clone();
        let probe = canvas(
            move |bounds, _, cx| {
                if measure && (height.get() - bounds.size.height).abs() > px(0.5) {
                    height.set(bounds.size.height);
                    cx.notify(entity);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        h_flex()
            .relative()
            .flex_none()
            .w_full()
            .items_end()
            .pl_2()
            .pr(px(SEND_INSET + SEND_SIZE + 6.))
            .pt_1()
            .pb_2()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_1()
                    .child(mode)
                    .child(tools)
                    .child(attach)
                    .child(model_select(
                        "assistant-composer-model",
                        weak.clone(),
                        &self.model,
                    )),
            )
            .child(probe)
    }

    fn compact_cluster(&self, weak: &WeakEntity<AssistantPanel>, cx: &mut Context<Self>) -> Div {
        let mode_weak = weak.clone();
        let mode = IconButton::new(
            "assistant-compact-mode",
            match self.mode {
                Mode::Ask => IconName::MessageSquare,
                Mode::Agent => IconName::Bot,
            },
        )
        .size(ButtonSize::Compact)
        .style(ButtonStyle::Ghost)
        .tooltip(match self.mode {
            Mode::Ask => "Ask mode · click for Agent",
            Mode::Agent => "Agent mode · click for Ask",
        })
        .on_click(move |_, _, cx| {
            mode_weak
                .update(cx, |this, cx| {
                    this.mode = match this.mode {
                        Mode::Ask => Mode::Agent,
                        Mode::Agent => Mode::Ask,
                    };
                    cx.notify();
                })
                .ok();
        });

        let more_weak = weak.clone();
        let more = IconButton::new("assistant-compact-more", IconName::Ellipsis)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .tooltip("Tools and attachments")
            .on_click(move |event, window, cx| {
                let panel = more_weak.clone();
                deploy_context_menu(
                    event.position() + point(px(0.), px(-8.)),
                    window,
                    cx,
                    move |menu, _, cx| more_menu(menu, panel, cx),
                );
            });

        let width = self.cluster_width.clone();
        let entity = cx.entity_id();
        let probe = canvas(
            move |bounds, _, cx| {
                if (width.get() - bounds.size.width).abs() > px(0.5) {
                    width.set(bounds.size.width);
                    cx.notify(entity);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        h_flex()
            .relative()
            .gap_0p5()
            .child(model_select(
                "assistant-compact-model",
                weak.clone(),
                &self.model,
            ))
            .child(mode)
            .child(more)
            .child(probe)
    }

    fn scroll_pill(&self, weak: WeakEntity<AssistantPanel>, cx: &App) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let unseen = self.unseen;
        let interactive = self.pill_motion.target() > 0.;
        let button = h_flex()
            .id("assistant-scroll-end")
            .h(PILL_HEIGHT)
            .pl_2()
            .pr_3()
            .gap_1p5()
            .rounded_full()
            .border_1()
            .border_color(if unseen {
                colors.accent.opacity(0.55)
            } else {
                colors.border
            })
            .bg(colors.elevated)
            .shadow(vec![
                BoxShadow {
                    color: colors.shadow.opacity(0.45),
                    offset: point(px(0.), px(4.)),
                    blur_radius: px(14.),
                    spread_radius: px(-2.),
                },
                BoxShadow {
                    color: colors.surface,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(3.),
                },
            ])
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.text)
            .child(
                Icon::new(IconName::ArrowDown)
                    .size(IconSize::XSmall)
                    .color(if unseen {
                        Color::Accent
                    } else {
                        Color::Default
                    }),
            )
            .child(if unseen {
                "New messages"
            } else {
                "Scroll to end"
            })
            .when(interactive, |this| {
                this.cursor_pointer()
                    .hover(|style| style.bg(colors.elevated.blend(colors.element_hover)))
                    .on_click(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.glide_to_end(cx)).ok();
                    })
            });
        self.pill_motion.animate(
            "assistant-scroll-pill",
            h_flex()
                .absolute()
                .left_0()
                .right_0()
                .justify_center()
                .child(button),
            |this, progress| {
                this.top(px(lerp(PILL_TOP + 8., PILL_TOP, progress)))
                    .opacity(progress)
            },
        )
    }

    pub(crate) fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let zoomed = self.snapshot.zoomed;
        let motion = self.composer_motion;
        let expanded_rest = motion.resting_at(1.);
        let compact_rest = motion.resting_at(0.);
        let row_height = if zoomed { 64. } else { 56. };
        let toolbar_height = f32::from(self.toolbar_height.get());
        let reserve = SEND_INSET + SEND_SIZE + 6. + f32::from(self.cluster_width.get()) + 8.;
        let shadow = vec![BoxShadow {
            color: colors.shadow.opacity(0.35),
            offset: point(px(0.), px(6.)),
            blur_radius: px(18.),
            spread_radius: px(-4.),
        }];

        let progress = motion.value();
        let input = div()
            .id("assistant-composer-input")
            .w_full()
            .pl_3()
            .pr(px(lerp(reserve, 12., progress)))
            .pt(px(lerp(4., 8., progress)))
            .pb(px(lerp(4., 0., progress)))
            .min_h(px(lerp(COMPACT_HEIGHT, row_height, progress)))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_composer(window, cx);
                    cx.notify();
                }),
            )
            .child(self.composer.clone());

        let toolbar = (!compact_rest).then(|| {
            motion.animate(
                "assistant-composer-toolbar",
                v_flex()
                    .w_full()
                    .justify_end()
                    .overflow_hidden()
                    .child(self.toolbar(&weak, cx.entity_id(), expanded_rest)),
                move |this, progress| {
                    let this = this.opacity(progress * progress);
                    if progress >= 1. {
                        this
                    } else {
                        this.h(px(toolbar_height * progress))
                    }
                },
            )
        });

        let cluster = (!expanded_rest).then(|| {
            motion.animate(
                "assistant-composer-cluster",
                div()
                    .absolute()
                    .bottom(px((COMPACT_HEIGHT - 22.) / 2.))
                    .child(self.compact_cluster(&weak, cx)),
                |this, progress| {
                    this.right(px(SEND_INSET + SEND_SIZE + 6. - 8. * progress))
                        .opacity(1. - progress)
                },
            )
        });

        let send = motion.animate(
            "assistant-composer-send",
            div().absolute().child(self.send_button(weak.clone(), cx)),
            |this, progress| {
                this.right(px(lerp(SEND_INSET, 8., progress)))
                    .bottom(px(lerp(SEND_INSET, 8., progress)))
            },
        );

        let card = v_flex()
            .id("assistant-composer")
            .relative()
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(colors.border)
            .bg(colors.elevated)
            .shadow(shadow)
            .overflow_hidden()
            .context_menu(self.composer_menu(weak.clone()))
            .child(input)
            .children(toolbar)
            .children(cluster)
            .child(send);

        let pill = (!self.pill_motion.resting_at(0.)).then(|| self.scroll_pill(weak.clone(), cx));

        let height = self.composer_height.clone();
        let entity = cx.entity_id();
        let probe = canvas(
            move |bounds, _, cx| {
                if expanded_rest && (height.get() - bounds.size.height).abs() > px(0.5) {
                    height.set(bounds.size.height);
                    cx.notify(entity);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        v_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .child(
                v_flex()
                    .w_full()
                    .h(FADE_HEIGHT)
                    .child(div().w_full().flex_1().bg(linear_gradient(
                        180.,
                        linear_color_stop(colors.surface.opacity(0.), 0.),
                        linear_color_stop(colors.surface.opacity(0.6), 1.),
                    )))
                    .child(div().w_full().h(FADE_TAIL).bg(linear_gradient(
                        180.,
                        linear_color_stop(colors.surface.opacity(0.6), 0.),
                        linear_color_stop(colors.surface, 1.),
                    ))),
            )
            .child(
                h_flex()
                    .id("assistant-composer-dock")
                    .w_full()
                    .justify_center()
                    .px(if zoomed { px(24.) } else { px(12.) })
                    .pb_2()
                    .bg(colors.surface)
                    .block_mouse_except_scroll()
                    .child(
                        v_flex()
                            .w_full()
                            .when(zoomed, |this| this.max_w(COLUMN_WIDTH))
                            .gap_1()
                            .child(card)
                            .child(self.context_strip(motion, cx)),
                    ),
            )
            .child(probe)
            .children(pill)
    }
}
