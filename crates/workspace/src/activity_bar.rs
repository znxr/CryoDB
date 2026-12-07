use actions::workspace::{OpenConsole, OpenSettings, SignOut};
use gpui::{Action, EntityId, WeakEntity};
use ui::{CountBadge, prelude::*};

use crate::{DockPosition, Workspace, layout::ACTIVITY_BAR_WIDTH};

struct ActivityEntry {
    id: EntityId,
    title: SharedString,
    icon: IconName,
    key_hint: Option<SharedString>,
    badge: Option<usize>,
    active: bool,
}

impl Workspace {
    fn activity_entries(&self, cx: &App) -> Vec<ActivityEntry> {
        let dock = &self.left_dock;
        let active = (dock.open && !self.right_dock.is_zoomed())
            .then(|| dock.active_panel_id())
            .flatten();
        dock.panels
            .iter()
            .map(|panel| {
                let handle = panel.handle.as_ref();
                let id = handle.panel_id();
                ActivityEntry {
                    id,
                    title: handle.title(cx),
                    icon: handle.icon(cx),
                    key_hint: handle.key_hint(cx),
                    badge: handle.badge(cx),
                    active: active == Some(id),
                }
            })
            .collect()
    }

    fn click_activity(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self.exit_zoom() {
            self.activate_panel_by_id(id, window, cx);
            return;
        }
        let dock = &self.left_dock;
        if dock.open && dock.active_panel_id() == Some(id) {
            self.close_dock(DockPosition::Left, window, cx);
        } else {
            self.activate_panel_by_id(id, window, cx);
        }
    }

    pub(crate) fn render_activity_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = self.weak_handle();
        let entries: Vec<AnyElement> = self
            .activity_entries(cx)
            .into_iter()
            .map(|entry| self.render_activity_entry(entry, cx))
            .collect();

        v_flex()
            .flex_none()
            .w(ACTIVITY_BAR_WIDTH)
            .h_full()
            .py_2()
            .gap_1()
            .items_center()
            .bg(ui::chrome_background(cx))
            .border_r_1()
            .border_color(colors.border_variant)
            .children(entries)
            .child(div().flex_1())
            .child(activity_action(
                weak.clone(),
                "activity-console",
                IconName::Terminal,
                t("Console"),
                &OpenConsole,
                cx,
            ))
            .child(activity_action(
                weak.clone(),
                "activity-settings",
                IconName::Settings,
                t("Settings"),
                &OpenSettings,
                cx,
            ))
            .child(activity_action(
                weak.clone(),
                "activity-disconnect",
                IconName::Unplug,
                t("Disconnect"),
                &SignOut,
                cx,
            ))
    }

    fn render_activity_entry(&self, entry: ActivityEntry, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let id = entry.id;
        let button = IconButton::new(
            SharedString::from(format!("activity-{}", entry.title)),
            entry.icon,
        )
        .size(ButtonSize::Large)
        .icon_size(IconSize::Medium)
        .icon_color(if entry.active {
            Color::Default
        } else {
            Color::IconMuted
        })
        .map(|button| match entry.key_hint.clone() {
            Some(key) => button.tooltip_with_key(entry.title.clone(), key),
            None => button.tooltip(entry.title.clone()),
        })
        .on_click(cx.listener(move |this, _, window, cx| this.click_activity(id, window, cx)));

        div()
            .id(SharedString::from(format!("activity-slot-{}", entry.title)))
            .relative()
            .w_full()
            .flex()
            .justify_center()
            .when(entry.active, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(2.))
                        .rounded_r_sm()
                        .bg(colors.accent),
                )
            })
            .child(button)
            .when_some(entry.badge.filter(|count| *count > 0), |this, count| {
                this.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .right(px(6.))
                        .child(CountBadge::new(count)),
                )
            })
            .into_any_element()
    }
}

fn activity_action(
    workspace: WeakEntity<Workspace>,
    id: &'static str,
    icon: IconName,
    title: &'static str,
    action: &dyn Action,
    cx: &App,
) -> IconButton {
    let dispatch = action.boxed_clone();
    IconButton::new(id, icon)
        .size(ButtonSize::Large)
        .icon_size(IconSize::Medium)
        .icon_color(Color::IconMuted)
        .tooltip_with_action(title, action, cx)
        .on_click(move |_, window, cx| {
            workspace
                .update(cx, |this, cx| {
                    if this.exit_zoom() {
                        cx.notify();
                    }
                })
                .ok();
            window.dispatch_action(dispatch.boxed_clone(), cx)
        })
}
