use gpui::{DragMoveEvent, Focusable};
use settings::Settings;
use ui::{DraggedResize, prelude::*};

use crate::{
    DockPosition, Workspace,
    layout::{ACTIVITY_BAR_WIDTH, FLOATING_MARGIN},
    window_frame::window_frame,
};

impl Workspace {
    fn resize_dock(
        &mut self,
        event: &DragMoveEvent<DraggedResize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let activity_bar_width = ACTIVITY_BAR_WIDTH.to_pixels(window.rem_size());
        let position = event.event.position;
        let bounds = event.bounds;
        match event.drag(cx).id.as_ref() {
            id if id == DockPosition::Left.resize_id() => self
                .left_dock
                .set_width(position.x - bounds.left() - activity_bar_width),
            id if id == DockPosition::Right.resize_id() => {
                self.right_dock.set_width(bounds.right() - position.x)
            }
            _ => return,
        }
        cx.notify();
    }

    fn render_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let gated = self.gate.is_some();
        let left_zoomed = !gated && self.left_dock.is_zoomed();
        let right_zoomed = self.right_dock.is_zoomed();
        let left_open = !gated && self.left_dock.open;
        let right_open = self.right_dock.open;

        let content: Vec<AnyElement> = if right_zoomed {
            vec![self.render_dock(DockPosition::Right, true, cx)]
        } else if left_zoomed {
            vec![self.render_dock(DockPosition::Left, true, cx)]
        } else {
            let mut children = Vec::with_capacity(5);
            if left_open {
                children.push(self.render_dock(DockPosition::Left, false, cx));
                children.push(self.render_dock_handle(DockPosition::Left));
            }
            children.push(self.render_center(window, cx));
            if right_open {
                children.push(self.render_dock_handle(DockPosition::Right));
                children.push(self.render_dock(DockPosition::Right, false, cx));
            }
            children
        };

        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_start()
            .on_drag_move(cx.listener(Self::resize_dock))
            .when(!gated, |this| this.child(self.render_activity_bar(cx)))
            .children(content)
    }

    fn render_center(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.gate.as_mut().filter(|gate| !gate.shows_pane) {
            Some(gate) => {
                gate.presented = true;
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(gate.view.clone())
                    .into_any_element()
            }
            None => self.render_pane(window, cx).into_any_element(),
        }
    }

    fn render_floating_views(&self, cx: &App) -> Option<AnyElement> {
        if self.floating_views.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .absolute()
                .right(FLOATING_MARGIN)
                .bottom(ui::status_bar_height(cx) + FLOATING_MARGIN)
                .gap_2()
                .items_end()
                .children(self.floating_views.iter().cloned())
                .into_any_element(),
        )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::apply_ui_scale(window, cx);
        let glass = cx.theme().glass.is_some();
        if self.glass_applied != Some(glass) {
            window.set_background_appearance(if glass && cfg!(target_os = "macos") {
                gpui::WindowBackgroundAppearance::Blurred
            } else if glass {
                gpui::WindowBackgroundAppearance::Transparent
            } else {
                gpui::WindowBackgroundAppearance::Opaque
            });
            self.glass_applied = Some(glass);
        }
        let colors = cx.theme().colors;
        let show_status_bar = Settings::get(cx).appearance.show_status_bar;
        let focus_handle = self.focus_handle(cx);

        let root = div().key_context("Workspace").track_focus(&focus_handle);
        let root = self.apply_action_registrations(root, window, cx);

        let title_bar = self.render_title_bar(window, cx);
        let gated = self.is_gated();
        let body = self.render_body(window, cx);
        let status_bar = (show_status_bar && !gated).then(|| self.render_status_bar(cx));
        let floating = self.render_floating_views(cx);
        let modal = self.render_modal_layer(window, cx);

        let shell = root
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_ui(cx)
            .bg(colors.background)
            .text_color(colors.text)
            .child(title_bar)
            .child(body)
            .children(status_bar)
            .children(floating)
            .children(modal)
            .children(ui::overlay_layer(window, cx));

        window_frame(shell, window)
    }
}
