use gpui::{
    BoxShadow, ClickEvent, EntityId, FontWeight, MouseButton, WeakEntity, canvas,
    linear_color_stop, linear_gradient, point,
};
use ui::{ContextMenu, deploy_context_menu, input_actions, prelude::*};

use settings::{ChatMode, Settings};

use crate::{
    header::model_select,
    motion::{Motion, lerp},
    panel::{AssistantPanel, COLUMN_WIDTH, Mode, ellipsis},
    tools::{catalog, default_tools, tool_icon, tool_info},
};

const FADE_HEIGHT: Pixels = px(40.);
const FADE_TAIL: Pixels = px(14.);
const PILL_HEIGHT: Rems = rems_from_px(28.);
const PILL_TOP: f32 = 2.;
const STRIP_HEIGHT: Rems = rems_from_px(18.);
const COMPACT_HEIGHT: f32 = 40.;
const SEND_SIZE: f32 = 28.;
const SEND_INSET: f32 = 6.;
const SEND_RESERVE: f32 = SEND_INSET + SEND_SIZE + 6.;

fn more_menu(menu: ContextMenu, panel: WeakEntity<AssistantPanel>, cx: &App) -> ContextMenu {
    let attach = panel.clone();
    let menu = menu
        .entry(
            t("Attach files…"),
            Some(IconName::Paperclip),
            move |_, cx| {
                attach.update(cx, |this, cx| this.attach_files(cx)).ok();
            },
        )
        .separator();
    let ask = panel
        .upgrade()
        .is_none_or(|entity| entity.read(cx).mode == Mode::Ask);
    if ask {
        return menu.item(
            ContextMenuItem::new(t("Tools are only used in Agent mode"))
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
    let menu = catalog()
        .iter()
        .fold(menu.header(t("Tools")).min_width(px(420.)), |menu, tool| {
            let panel = panel.clone();
            let name = tool.name;
            menu.item(
                ContextMenuItem::new(tool.title)
                    .icon(if tool.requires_approval {
                        IconName::Shield
                    } else {
                        tool_icon(tool.name, tool.category)
                    })
                    .detail(if tool.requires_approval {
                        SharedString::from(format!("{} · approval", tool.description))
                    } else {
                        SharedString::from(tool.description)
                    })
                    .checked(enabled.contains(name))
                    .on_click(move |_, cx| {
                        panel.update(cx, |this, cx| this.toggle_tool(name, cx)).ok();
                    }),
            )
        });
    let all = panel.clone();
    let defaults = panel.clone();
    menu.separator()
        .entry(
            t("Enable all tools"),
            Some(IconName::CheckCircle),
            move |_, cx| {
                all.update(cx, |this, cx| {
                    this.enabled_tools = catalog().iter().map(|tool| tool.name).collect();
                    cx.notify();
                })
                .ok();
            },
        )
        .entry(
            t("Reset to defaults"),
            Some(IconName::RotateCcw),
            move |_, cx| {
                defaults
                    .update(cx, |this, cx| {
                        this.enabled_tools = default_tools();
                        cx.notify();
                    })
                    .ok();
            },
        )
}

fn sql_mode_menu(menu: ContextMenu, cx: &App) -> ContextMenu {
    let current = Settings::get(cx).assistant.chat_mode;
    ChatMode::ALL.into_iter().fold(
        menu.header(t("SQL in replies")).min_width(px(440.)),
        |menu, mode| {
            menu.item(
                ContextMenuItem::new(mode.label())
                    .icon(sql_mode_icon(mode))
                    .detail(mode.description())
                    .checked(mode == current)
                    .on_click(move |_, cx| {
                        Settings::update(cx, |settings| settings.assistant.chat_mode = mode);
                    }),
            )
        },
    )
}

fn sql_mode_icon(mode: ChatMode) -> IconName {
    match mode {
        ChatMode::Ask => IconName::MessageSquare,
        ChatMode::Draft => IconName::FilePlus,
        ChatMode::RunReadOnly => IconName::Play,
    }
}

fn sql_mode_button(id: &'static str, compact: bool, cx: &App) -> AnyElement {
    let mode = Settings::get(cx).assistant.chat_mode;
    let open = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
        deploy_context_menu(
            event.position() + point(px(0.), px(-8.)),
            window,
            cx,
            |menu, _, cx| sql_mode_menu(menu, cx),
        );
    };
    let tooltip = format!("SQL in replies: {}", mode.label());
    if compact {
        IconButton::new(id, sql_mode_icon(mode))
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .tooltip(tooltip)
            .on_click(open)
            .into_any_element()
    } else {
        Button::new(
            id,
            match mode {
                ChatMode::Ask => t("SQL: reply"),
                ChatMode::Draft => t("SQL: draft"),
                ChatMode::RunReadOnly => t("SQL: auto-run"),
            },
        )
        .icon(sql_mode_icon(mode))
        .style(ButtonStyle::Ghost)
        .size(ButtonSize::Compact)
        .tooltip(tooltip)
        .on_click(open)
        .into_any_element()
    }
}

impl AssistantPanel {
    fn composer_menu(
        &self,
        weak: WeakEntity<AssistantPanel>,
    ) -> impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static {
        move |menu, _, cx| {
            let clear = weak.clone();
            let paste = weak.clone();
            let empty = weak
                .upgrade()
                .is_none_or(|entity| entity.read(cx).composer.read(cx).is_empty());
            menu.entry(t("Paste"), None, move |window, cx| {
                paste
                    .update(cx, |this, cx| this.focus_composer(window, cx))
                    .ok();
                window.dispatch_action(Box::new(input_actions::Paste), cx);
            })
            .item(
                ContextMenuItem::new(t("Clear"))
                    .icon(IconName::Close)
                    .disabled(empty)
                    .on_click(move |_, cx| {
                        clear
                            .update(cx, |this, cx| {
                                this.composer.update(cx, |input, cx| input.clear(cx));
                            })
                            .ok();
                    }),
            )
        }
    }

    fn send_button(&self, weak: WeakEntity<AssistantPanel>, cx: &App) -> IconButton {
        let empty = self.composer.read(cx).is_empty();
        let ready = self.is_ready(cx);
        if self.is_generating() {
            IconButton::new("assistant-stop", IconName::Stop)
                .style(ButtonStyle::Subtle)
                .icon_color(Color::Danger)
                .tooltip(t("Stop generating"))
                .on_click(move |_, _, cx| {
                    weak.update(cx, |this, cx| this.stop(cx)).ok();
                })
        } else {
            IconButton::new("assistant-send", IconName::ArrowUp)
                .style(ButtonStyle::Filled)
                .icon_color(Color::OnAccent)
                .disabled(empty || !ready)
                .tooltip_with_key(
                    if ready {
                        t("Send")
                    } else {
                        t("Set up a model in Settings first")
                    },
                    "Enter",
                )
                .on_click(move |_, _, cx| {
                    weak.update(cx, |this, cx| this.send(cx)).ok();
                })
        }
    }

    fn policy(&self, cx: &App) -> (IconName, &'static str) {
        let assistant = &Settings::get(cx).assistant;
        if !self.is_ready(cx) {
            return (IconName::Plug, t("Set up a model in Settings"));
        }
        match self.mode {
            Mode::Ask => (IconName::MessageSquare, t("Ask mode doesn't call tools")),
            Mode::Agent if !assistant.allow_tools => {
                (IconName::Wrench, t("Tools are turned off in Settings"))
            }
            Mode::Agent if self.enabled_tools.is_empty() => {
                (IconName::Wrench, t("No tools enabled"))
            }
            Mode::Agent if !assistant.require_approval_for_writes => (
                IconName::AlertTriangle,
                t("Writes run without approval except on production"),
            ),
            Mode::Agent
                if self
                    .enabled_tools
                    .iter()
                    .any(|name| tool_info(name).is_some_and(|tool| tool.requires_approval)) =>
            {
                (IconName::Shield, t("Write tools wait for your approval"))
            }
            Mode::Agent => (IconName::Shield, t("Read-only tools")),
        }
    }

    fn context_strip(&self, motion: Motion, cx: &App) -> Div {
        let colors = cx.theme().colors;
        let (icon, policy) = self.policy(cx);
        let hint = (!motion.resting_at(0.)).then(|| {
            motion.animate(
                "assistant-composer-hint",
                div().flex_none().child(t("Shift Enter for a new line")),
                |this, progress| this.opacity(progress),
            )
        });
        h_flex()
            .w_full()
            .min_w_0()
            .h(STRIP_HEIGHT)
            .px_2()
            .gap_1()
            .overflow_hidden()
            .text_size(rems_from_px(11.))
            .text_color(colors.text_placeholder)
            .child(
                Icon::new(icon)
                    .size(IconSize::XSmall)
                    .color(Color::Placeholder),
            )
            .child(ellipsis(policy).flex_1())
            .children(hint)
    }

    fn toolbar(
        &self,
        weak: &WeakEntity<AssistantPanel>,
        entity: EntityId,
        measure: bool,
        cx: &App,
    ) -> Div {
        let tool_count = self.enabled_tools.len();
        let mode_weak = weak.clone();
        let mode = SegmentedControl::new("assistant-mode")
            .option(t("Ask"), Some(IconName::MessageSquare))
            .option(t("Agent"), Some(IconName::Bot))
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
                t("Tools are only used in Agent mode")
            } else {
                t("Choose which tools Cryo AI may call")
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

        let attach_weak = weak.clone();
        let attach = IconButton::new("assistant-attach", IconName::Paperclip)
            .size(ButtonSize::Compact)
            .tooltip(t("Attach files"))
            .on_click(move |_, _, cx| {
                attach_weak
                    .update(cx, |this, cx| this.attach_files(cx))
                    .ok();
            });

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
            .pr(rems_from_px(SEND_RESERVE))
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
                    .child(sql_mode_button("assistant-sql-mode", false, cx))
                    .child(attach)
                    .child(model_select("assistant-composer-model", weak.clone(), cx)),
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
            Mode::Ask => t("Switch to Agent mode"),
            Mode::Agent => t("Switch to Ask mode"),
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
            .tooltip(t("Tools and attachments"))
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
            .child(model_select("assistant-compact-model", weak.clone(), cx))
            .child(mode)
            .child(sql_mode_button("assistant-compact-sql-mode", true, cx))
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
            .text_size(rems_from_px(12.))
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
                t("New messages")
            } else {
                t("Scroll to end")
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
        let scale = cx.theme().fonts.ui_scale();
        let reserve = (SEND_RESERVE + 8.) * scale + f32::from(self.cluster_width.get());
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
            .pr(px(lerp(reserve, 12. * scale, progress)))
            .pt(px(lerp(4., 8., progress)))
            .pb(px(lerp(4., 0., progress)))
            .min_h(rems_from_px(lerp(COMPACT_HEIGHT, row_height, progress)))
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
                    .child(self.toolbar(&weak, cx.entity_id(), expanded_rest, cx)),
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
                    .bottom(rems_from_px((COMPACT_HEIGHT - 22.) / 2.))
                    .child(self.compact_cluster(&weak, cx)),
                move |this, progress| {
                    this.right(px((SEND_RESERVE - 8. * progress) * scale))
                        .opacity(1. - progress)
                },
            )
        });

        let send = motion.animate(
            "assistant-composer-send",
            div().absolute().child(self.send_button(weak.clone(), cx)),
            move |this, progress| {
                this.right(px(lerp(SEND_INSET, 8., progress) * scale))
                    .bottom(px(lerp(SEND_INSET, 8., progress) * scale))
            },
        );

        let has_chips = !self.context.chips.is_empty();
        let chips = (!compact_rest || has_chips).then(|| self.render_context_bar(cx));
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
            .children(chips)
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
                v_flex()
                    .id("assistant-composer-dock")
                    .w_full()
                    .items_center()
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
