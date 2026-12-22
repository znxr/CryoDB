use actions::{
    assistant::ToggleAssistant,
    workspace::{OpenSettings, ToggleCommandPalette, ToggleLeftDock},
};
use gpui::{Action, Decorations, MouseButton, WindowControlArea};
use settings::Settings;
use ui::prelude::*;

use crate::{
    DockPosition, Workspace,
    caption_buttons::CaptionButtons,
    layout::{CAPTION_RESIZE_INSET, TITLE_BAR_PADDING, TRAFFIC_LIGHT_PADDING, title_bar_height},
};

impl Workspace {
    fn render_brand(&self, lights: bool, cx: &App) -> impl IntoElement + use<> {
        h_flex()
            .gap_2()
            .when(lights, |this| {
                this.child(
                    div()
                        .flex_none()
                        .mr_1()
                        .w(px(1.))
                        .h(rems_from_px(16.))
                        .bg(cx.theme().colors.border_variant),
                )
            })
            .child(ui::logo(22, cx).flex_none())
    }

    fn render_search(&self, gated: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let palette_key = ui::action_key(&ToggleCommandPalette, cx);
        h_flex()
            .id("title-search")
            .occlude()
            .w(rems_from_px(420.))
            .min_w(rems_from_px(160.))
            .flex_shrink()
            .h(ButtonSize::Default.height())
            .px_2p5()
            .gap_2()
            .rounded_md()
            .bg(colors.input)
            .border_1()
            .border_color(colors.border_variant)
            .cursor_pointer()
            .hover(|style| style.border_color(colors.border))
            .child(
                Icon::new(IconName::Search)
                    .size(IconSize::Small)
                    .color(Color::Placeholder),
            )
            .child(
                div().flex_1().min_w_0().overflow_hidden().child(
                    Label::new(if gated {
                        t("Go to a connection or command…")
                    } else {
                        t("Go to a table, query or command…")
                    })
                    .size(LabelSize::Small)
                    .color(Color::Placeholder)
                    .truncate(),
                ),
            )
            .children(palette_key.map(Kbd::new))
            .tooltip(ui::Tooltip::text(t("Command palette")))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, window, cx| {
                window.dispatch_action(ToggleCommandPalette.boxed_clone(), cx)
            })
    }

    fn render_dock_toggles(&self, cx: &App) -> impl IntoElement + use<> {
        let gated = self.is_gated();
        let sidebar_open = if gated {
            self.is_gate_sidebar_open()
        } else {
            self.is_dock_open(DockPosition::Left)
        };
        let assistant_open = self.is_dock_open(DockPosition::Right);
        h_flex()
            .id("title-dock-toggles")
            .gap_0p5()
            .occlude()
            .child(
                IconButton::new("toggle-left-dock", IconName::PanelLeft)
                    .selected(sidebar_open)
                    .tooltip_with_action(t("Toggle sidebar"), &ToggleLeftDock, cx)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(ToggleLeftDock.boxed_clone(), cx)
                    }),
            )
            .when(Settings::get(cx).assistant.enabled, |this| {
                this.child(
                    IconButton::new("toggle-assistant", IconName::Sparkles)
                        .selected(assistant_open)
                        .icon_color(Color::Default)
                        .tooltip_with_action(t("Cryo AI"), &ToggleAssistant, cx)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(ToggleAssistant.boxed_clone(), cx)
                        }),
                )
            })
            .when(gated, |this| {
                this.child(
                    IconButton::new("title-open-settings", IconName::Settings)
                        .tooltip_with_action(t("Settings"), &OpenSettings, cx)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(OpenSettings.boxed_clone(), cx)
                        }),
                )
            })
    }

    fn with_window_drag(
        &self,
        bar: Stateful<Div>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if cfg!(target_os = "windows") {
            let inset = if window.is_maximized() {
                px(0.)
            } else {
                CAPTION_RESIZE_INSET
            };
            return bar.child(
                div()
                    .id("title-drag-area")
                    .absolute()
                    .top(inset)
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .window_control_area(WindowControlArea::Drag),
            );
        }
        if cfg!(target_os = "macos") {
            return bar.on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            });
        }
        if !matches!(window.window_decorations(), Decorations::Client { .. }) {
            return bar;
        }
        bar.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, _| this.title_bar_should_move = true),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, _| this.title_bar_should_move = false),
        )
        .on_mouse_move(cx.listener(|this, _, window, _| {
            if this.title_bar_should_move {
                this.title_bar_should_move = false;
                window.start_window_move();
            }
        }))
        .on_click(|event, window, _| {
            if event.click_count() == 2 {
                window.zoom_window();
            }
        })
    }

    pub(crate) fn render_title_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let gated = self.is_gated();
        let caption_buttons = CaptionButtons::for_window(window);
        let lights = cfg!(target_os = "macos") && !window.is_fullscreen();
        let leading = if lights {
            TRAFFIC_LIGHT_PADDING
        } else {
            TITLE_BAR_PADDING
        };
        let trailing = if caption_buttons.is_some() {
            px(0.)
        } else {
            px(8.)
        };

        let bar = h_flex()
            .id("title-bar")
            .relative()
            .flex_none()
            .h(title_bar_height(cx))
            .w_full()
            .pl(leading)
            .pr(trailing)
            .gap_3()
            .bg(ui::chrome_background(cx))
            .border_b_1()
            .border_color(colors.border_variant);

        self.with_window_drag(bar, window, cx)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .child(self.render_brand(lights, cx)),
            )
            .child(self.render_search(gated, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .justify_end()
                    .child(self.render_dock_toggles(cx)),
            )
            .children(caption_buttons)
    }
}
