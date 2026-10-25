use actions::{
    assistant::ToggleAssistant,
    workspace::{OpenSettings, ToggleCommandPalette, ToggleLeftDock, ToggleRightDock},
};
use gpui::{Action, Decorations, MouseButton, WindowControlArea, img};
use ui::{key_binding_text, prelude::*};

use crate::{
    DockPosition, Workspace,
    caption_buttons::CaptionButtons,
    layout::{CAPTION_RESIZE_INSET, TITLE_BAR_HEIGHT, TITLE_BAR_PADDING, TRAFFIC_LIGHT_PADDING},
};

fn action_key(action: &dyn Action, fallback: &'static str, window: &Window) -> SharedString {
    window
        .highest_precedence_binding_for_action(action)
        .map(|binding| key_binding_text(&binding))
        .unwrap_or_else(|| SharedString::from(fallback))
}

impl Workspace {
    fn render_brand(&self) -> impl IntoElement + use<> {
        h_flex()
            .gap_2()
            .child(
                img("images/logo.png")
                    .size(px(22.))
                    .flex_none()
                    .rounded_md(),
            )
            .child(Label::new("Cryo").semibold())
    }

    fn render_search(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let palette_key = action_key(&ToggleCommandPalette, "Ctrl K", window);
        h_flex()
            .id("title-search")
            .occlude()
            .w(px(420.))
            .min_w(px(160.))
            .flex_shrink()
            .h(px(28.))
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
                    Label::new("Go to a table, query or command…")
                        .size(LabelSize::Small)
                        .color(Color::Placeholder)
                        .truncate(),
                ),
            )
            .child(Kbd::new(palette_key))
            .tooltip(ui::Tooltip::text("Command palette"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, window, cx| {
                window.dispatch_action(ToggleCommandPalette.boxed_clone(), cx)
            })
    }

    fn render_dock_toggles(&self, window: &Window) -> impl IntoElement + use<> {
        let left_open = self.is_dock_open(DockPosition::Left);
        let right_open = self.is_dock_open(DockPosition::Right);
        let left_key = action_key(&ToggleLeftDock, "Ctrl B", window);
        let right_key = action_key(&ToggleRightDock, "Ctrl Alt B", window);
        h_flex()
            .id("title-dock-toggles")
            .gap_0p5()
            .occlude()
            .child(
                IconButton::new("toggle-left-dock", IconName::PanelLeft)
                    .selected(left_open)
                    .tooltip_with_key("Toggle sidebar", left_key)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(ToggleLeftDock.boxed_clone(), cx)
                    }),
            )
            .child(
                IconButton::new("toggle-right-dock", IconName::Sparkles)
                    .selected(right_open)
                    .icon_color(Color::Default)
                    .tooltip_with_key("Cryo AI", right_key)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(ToggleRightDock.boxed_clone(), cx)
                    }),
            )
    }

    fn render_gate_toggles(&self, window: &Window) -> impl IntoElement + use<> {
        let sidebar_open = self.is_gate_sidebar_open();
        let assistant_open = self.is_dock_open(DockPosition::Right);
        let sidebar_key = action_key(&ToggleLeftDock, "Ctrl B", window);
        let assistant_key = action_key(&ToggleAssistant, "Ctrl L", window);
        let settings_key = action_key(&OpenSettings, "Ctrl ,", window);
        h_flex()
            .id("title-gate-toggles")
            .gap_0p5()
            .occlude()
            .child(
                IconButton::new("toggle-connections-sidebar", IconName::PanelLeft)
                    .selected(sidebar_open)
                    .tooltip_with_key("Toggle connections sidebar", sidebar_key)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(ToggleLeftDock.boxed_clone(), cx)
                    }),
            )
            .child(
                IconButton::new("toggle-assistant", IconName::Sparkles)
                    .selected(assistant_open)
                    .icon_color(Color::Default)
                    .tooltip_with_key("Cryo AI", assistant_key)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(ToggleAssistant.boxed_clone(), cx)
                    }),
            )
            .child(
                IconButton::new("title-open-settings", IconName::Settings)
                    .tooltip_with_key("Settings", settings_key)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(OpenSettings.boxed_clone(), cx)
                    }),
            )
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
        let leading = if cfg!(target_os = "macos") && !window.is_fullscreen() {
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
            .h(TITLE_BAR_HEIGHT)
            .w_full()
            .pl(leading)
            .pr(trailing)
            .gap_3()
            .bg(colors.background)
            .border_b_1()
            .border_color(colors.border_variant);

        self.with_window_drag(bar, window, cx)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .child(self.render_brand()),
            )
            .map(|this| {
                if gated {
                    this.child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .justify_end()
                            .child(self.render_gate_toggles(window)),
                    )
                } else {
                    this.child(self.render_search(window, cx)).child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .justify_end()
                            .child(self.render_dock_toggles(window)),
                    )
                }
            })
            .children(caption_buttons)
    }
}
