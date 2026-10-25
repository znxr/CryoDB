use actions::workspace::{OpenConsole, OpenSettings, SignOut, ToggleLeftDock};
use domain::NotificationLevel;
use gpui::{Action, EntityId, MouseButton};
use ui::{ContextMenu, CountBadge, deploy_context_menu, prelude::*};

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
        let active = dock.open.then(|| dock.active_panel_id()).flatten();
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
        let dock = &self.left_dock;
        if dock.open && dock.active_panel_id() == Some(id) {
            self.close_dock(DockPosition::Left, window, cx);
        } else {
            self.activate_panel_by_id(id, window, cx);
        }
    }

    pub(crate) fn render_activity_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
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
            .bg(colors.background)
            .border_r_1()
            .border_color(colors.border_variant)
            .children(entries)
            .child(div().flex_1())
            .child(
                IconButton::new("activity-console", IconName::Terminal)
                    .size(ButtonSize::Large)
                    .icon_size(IconSize::Medium)
                    .icon_color(Color::IconMuted)
                    .tooltip_with_key("Console", "Ctrl `")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(OpenConsole.boxed_clone(), cx)
                    }),
            )
            .child(
                IconButton::new("activity-settings", IconName::Settings)
                    .size(ButtonSize::Large)
                    .icon_size(IconSize::Medium)
                    .icon_color(Color::IconMuted)
                    .tooltip_with_key("Settings", "Ctrl ,")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(OpenSettings.boxed_clone(), cx)
                    }),
            )
            .child(render_account_button())
    }

    fn render_activity_entry(&self, entry: ActivityEntry, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let id = entry.id;
        let title = entry.title.clone();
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

        let weak = self.weak_handle();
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
            .context_menu(move |menu, _, _| {
                let open = weak.clone();
                menu.header(title.clone())
                    .entry(
                        format!("Open {title}"),
                        Some(entry.icon),
                        move |window, cx| {
                            open.update(cx, |workspace, cx| {
                                workspace.activate_panel_by_id(id, window, cx)
                            })
                            .ok();
                        },
                    )
                    .action(
                        "Hide sidebar",
                        Some(IconName::PanelLeft),
                        ToggleLeftDock.boxed_clone(),
                    )
                    .separator()
                    .entry("Move to right dock", Some(IconName::PanelRight), |_, cx| {
                        session::notify(
                            cx,
                            NotificationLevel::Info,
                            "Panel layout",
                            "Moving panels between docks is coming soon.",
                        )
                    })
            })
            .into_any_element()
    }
}

fn account_menu(menu: ContextMenu) -> ContextMenu {
    let placeholder = |title: &'static str, body: &'static str| {
        move |_: &mut Window, cx: &mut App| {
            session::notify(cx, NotificationLevel::Info, title, body);
        }
    };
    menu.header("Mauricio Orquin")
        .entry(
            "Profile",
            Some(IconName::User),
            placeholder(
                "Profile",
                "Profile settings are not available in this preview.",
            ),
        )
        .entry(
            "Team",
            Some(IconName::Users),
            placeholder("Team", "Cryo Labs · 6 members · Pro plan."),
        )
        .entry(
            "Keyboard shortcuts",
            Some(IconName::Keyboard),
            placeholder(
                "Keyboard shortcuts",
                "Press Ctrl K and type a command name to see its binding.",
            ),
        )
        .separator()
        .item(
            ui::ContextMenuItem::new("Disconnect / Switch connection")
                .icon(IconName::Unplug)
                .danger()
                .action(SignOut.boxed_clone()),
        )
}

fn render_account_button() -> impl IntoElement {
    div()
        .id("activity-account")
        .mt_1()
        .rounded_full()
        .cursor_pointer()
        .child(Avatar::new("MO").size(px(28.)))
        .tooltip(ui::Tooltip::text("Mauricio Orquin"))
        .on_mouse_down(MouseButton::Left, |event, window, cx| {
            cx.stop_propagation();
            deploy_context_menu(event.position, window, cx, |menu, _, _| account_menu(menu));
        })
        .context_menu(|menu, _, _| account_menu(menu))
}
