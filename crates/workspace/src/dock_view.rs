use ui::{EmptyState, ResizeHandle, prelude::*};

use crate::{DockPosition, Workspace};

impl Workspace {
    pub(crate) fn render_dock(
        &self,
        position: DockPosition,
        zoomed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let dock = self.dock(position);
        let width = dock.width(cx);
        let content = match dock.active_panel() {
            Some(panel) => panel.to_any().into_any_element(),
            None => empty_dock(position).into_any_element(),
        };

        v_flex()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .bg(colors.surface)
            .map(|this| {
                if zoomed {
                    this.flex_1()
                } else {
                    this.flex_none().w(width)
                }
            })
            .when(
                dock.panels.len() > 1 && position == DockPosition::Right,
                |this| this.child(self.render_dock_switcher(position, cx)),
            )
            .child(v_flex().flex_1().min_h_0().w_full().child(content))
            .into_any_element()
    }

    pub(crate) fn render_dock_handle(&self, position: DockPosition) -> AnyElement {
        let weak = self.weak_handle();
        ResizeHandle::vertical(position.resize_id())
            .on_reset(move |_, cx| {
                weak.update(cx, |workspace, cx| {
                    workspace.dock_mut(position).width = None;
                    cx.notify();
                })
                .ok();
            })
            .into_any_element()
    }

    fn render_dock_switcher(&self, position: DockPosition, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let dock = self.dock(position);
        let active = dock.active_panel_id();
        let buttons: Vec<AnyElement> =
            dock.panels
                .iter()
                .map(|panel| {
                    let id = panel.handle.panel_id();
                    IconButton::new(
                        SharedString::from(format!("dock-switch-{id:?}")),
                        panel.handle.icon(cx),
                    )
                    .size(ButtonSize::Compact)
                    .selected(active == Some(id))
                    .tooltip(panel.handle.title(cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_panel_by_id(id, window, cx)
                    }))
                    .into_any_element()
                })
                .collect();

        h_flex()
            .flex_none()
            .h(px(32.))
            .px_1p5()
            .gap_0p5()
            .border_b_1()
            .border_color(colors.border_variant)
            .children(buttons)
            .into_any_element()
    }
}

fn empty_dock(position: DockPosition) -> EmptyState {
    match position {
        DockPosition::Left => EmptyState::new(
            IconName::PanelLeft,
            "No panels",
            "Panels registered on the left dock appear here.",
        ),
        DockPosition::Right => EmptyState::new(
            IconName::Sparkles,
            "Assistant",
            "The AI assistant and other right-side panels will appear here.",
        ),
    }
}
