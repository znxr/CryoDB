use actions::menu::Cancel;
use gpui::{
    AnyView, DismissEvent, FocusHandle, Focusable, MouseButton, MouseDownEvent, Subscription,
};
use ui::{ManagedView, prelude::*};

use crate::{Workspace, layout::title_bar_height};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ModalPlacement {
    #[default]
    Center,
    Top,
}

pub(crate) struct ActiveModal {
    view: AnyView,
    placement: ModalPlacement,
    previous_focus: Option<FocusHandle>,
    _dismiss_subscription: Subscription,
}

impl Workspace {
    pub fn toggle_modal<V: ManagedView>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) {
        self.toggle_modal_placed(ModalPlacement::Center, window, cx, build);
    }

    pub fn toggle_modal_placed<V: ManagedView>(
        &mut self,
        placement: ModalPlacement,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) {
        let was_same_kind = self.active_modal::<V>().is_some();
        self.hide_modal(window, cx);
        if was_same_kind {
            return;
        }

        ui::dismiss_overlay(window, cx);
        let previous_focus = window.focused(cx);
        let view = cx.new(|cx| build(window, cx));
        let dismiss_subscription =
            cx.subscribe_in(&view, window, |this, _, _: &DismissEvent, window, cx| {
                this.hide_modal(window, cx);
            });
        let focus_handle = view.focus_handle(cx);
        self.modal = Some(ActiveModal {
            view: view.into(),
            placement,
            previous_focus,
            _dismiss_subscription: dismiss_subscription,
        });
        window.focus(&focus_handle);
        cx.notify();
    }

    pub fn hide_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(modal) = self.modal.take() else {
            return false;
        };
        let gate = self
            .gate
            .as_ref()
            .filter(|gate| !gate.shows_pane)
            .map(|gate| gate.focus.clone());
        match (modal.previous_focus, gate) {
            (Some(previous), Some(gate)) if previous == self.focus_handle => window.focus(&gate),
            (None, Some(gate)) => window.focus(&gate),
            (Some(previous), _) => window.focus(&previous),
            (None, None) => window.focus(&self.focus_handle),
        }
        cx.notify();
        true
    }

    pub fn active_modal<V: ManagedView>(&self) -> Option<Entity<V>> {
        self.modal
            .as_ref()
            .and_then(|modal| modal.view.clone().downcast::<V>().ok())
    }

    pub fn has_active_modal(&self) -> bool {
        self.modal.is_some()
    }

    pub(crate) fn render_modal_layer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let modal = self.modal.as_ref()?;
        let colors = cx.theme().colors;
        let title_bar = title_bar_height(cx);
        let drag_strip = div()
            .id("modal-title-strip")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(title_bar);
        let drag_strip = self.with_window_drag(drag_strip, window, cx);
        Some(
            div()
                .id("modal-layer")
                .key_context("Modal")
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .p_4()
                .bg(colors.overlay)
                .occlude()
                .map(|this| match modal.placement {
                    ModalPlacement::Center => this.justify_center(),
                    ModalPlacement::Top => this.pt(relative(0.12)),
                })
                .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                    this.hide_modal(window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        if event.position.y > title_bar.to_pixels(window.rem_size()) {
                            this.hide_modal(window, cx);
                        }
                    }),
                )
                .child(drag_strip)
                .child(
                    div()
                        .flex()
                        .max_w_full()
                        .max_h_full()
                        .occlude()
                        .child(modal.view.clone()),
                )
                .into_any_element(),
        )
    }
}
