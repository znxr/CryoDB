use actions::{
    assistant::ToggleAssistant,
    workspace::{OpenSettings, ToggleCommandPalette, ToggleLeftDock},
};
use gpui::{Action, DispatchPhase, MouseButton, MouseMoveEvent, WindowControlArea, canvas};
use settings::Settings;
use ui::prelude::*;

use crate::{
    DockPosition, Workspace,
    caption_buttons::CaptionButtons,
    layout::{CAPTION_RESIZE_INSET, TITLE_BAR_PADDING, TRAFFIC_LIGHT_PADDING, title_bar_height},
};

#[cfg(not(target_os = "macos"))]
fn move_window(window: &Window) {
    window.start_window_move();
}

#[cfg(target_os = "macos")]
fn move_window(window: &Window) {
    use objc2::{class, msg_send, runtime::AnyObject};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let view = handle.ns_view.as_ptr().cast::<AnyObject>();
    unsafe {
        let native: *mut AnyObject = msg_send![view, window];
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let event: *mut AnyObject = msg_send![app, currentEvent];
        if !native.is_null() && !event.is_null() {
            let _: () = msg_send![native, performWindowDragWithEvent: event];
        }
    }
}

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

    pub(crate) fn with_window_drag(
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
                    .occlude()
                    .window_control_area(WindowControlArea::Drag),
            );
        }
        if cfg!(target_os = "macos") {
            return self.with_move(bar, cx).on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            });
        }
        self.with_move(bar, cx).on_click(|event, window, _| {
            if event.click_count() == 2 {
                window.zoom_window();
            }
        })
    }

    fn with_move(&self, bar: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let workspace = cx.weak_entity();
        bar.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, _| this.title_bar_should_move = true),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        let started = phase == DispatchPhase::Capture
                            && workspace
                                .update(cx, |this, _| {
                                    std::mem::take(&mut this.title_bar_should_move)
                                })
                                .unwrap_or(false);
                        if started && event.dragging() {
                            move_window(window);
                        }
                    });
                },
            )
            .absolute()
            .size_0(),
        )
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
