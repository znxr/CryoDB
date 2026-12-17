use gpui::{MouseButton, MouseDownEvent};
use ui::{EmptyState, prelude::*};

use crate::{filter::Filter, menu, popover::NotificationPopover, state};

impl NotificationPopover {
    pub(crate) fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let unread = self.counts.unread;
        let total = self.counts.all;
        let popover = cx.entity().downgrade();
        h_flex()
            .id("notification-center-header")
            .w_full()
            .flex_none()
            .h(rems_from_px(44.))
            .pl_3()
            .pr_1p5()
            .gap_2()
            .border_b_1()
            .border_color(colors.border_variant)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let popover = popover.clone();
                    this.deploy_menu(
                        event.position,
                        move |menu, _, cx| menu::header_menu(menu, unread, total, &popover, cx),
                        window,
                        cx,
                    );
                }),
            )
            .child(Label::new(t("Notifications")).semibold())
            .child(CountBadge::new(unread))
            .child(div().flex_1())
            .child(
                IconButton::new("notifications-mark-all", IconName::Check)
                    .size(ButtonSize::Compact)
                    .disabled(unread == 0)
                    .tooltip(t("Mark all as read"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.mark_all_read(cx))),
            )
            .child(
                IconButton::new("notifications-clear-all", IconName::Trash)
                    .size(ButtonSize::Compact)
                    .disabled(total == 0)
                    .tooltip(t("Clear all"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_all(cx))),
            )
            .into_any_element()
    }

    pub(crate) fn render_filters(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let popover = cx.entity().downgrade();
        let control = Filter::ALL.iter().fold(
            SegmentedControl::new("notifications-filter")
                .size(ButtonSize::Compact)
                .full_width()
                .selected(self.filter.index()),
            |control, filter| {
                let count = self.counts.get(*filter);
                let label = if count > 0 && *filter != Filter::All {
                    format!("{} {count}", filter.label())
                } else {
                    filter.label().to_string()
                };
                control.option(label, None)
            },
        );
        div()
            .flex_none()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(control.on_select(move |ix, _, cx| {
                popover
                    .update(cx, |this, cx| this.set_filter(Filter::from_index(ix), cx))
                    .ok();
            }))
            .into_any_element()
    }

    pub(crate) fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, description) = match self.filter {
            Filter::All => (
                t("No notifications"),
                t("Query, connection and Cryo AI alerts appear here."),
            ),
            Filter::Unread => (t("No unread notifications"), ""),
            Filter::Errors => (
                t("No errors"),
                t("Failed queries and connection problems appear here."),
            ),
        };
        let show_all = (self.filter != Filter::All && self.counts.all > 0).then(|| {
            Button::new("notifications-show-all", t("Show all"))
                .icon(IconName::List)
                .style(ButtonStyle::Outlined)
                .size(ButtonSize::Compact)
                .on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.set_filter(Filter::All, cx)),
                )
        });
        let empty = EmptyState::new(IconName::BellOff, title, description);
        div()
            .flex_1()
            .min_h_0()
            .child(match show_all {
                Some(button) => empty.action(button),
                None => empty,
            })
            .into_any_element()
    }

    pub(crate) fn render_footer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let muted = state::muted_count(cx);
        if muted == 0 {
            return None;
        }
        let colors = cx.theme().colors;
        let label = if muted == 1 {
            t("1 source muted").to_string()
        } else {
            tf("{} sources muted", &[&muted])
        };
        Some(
            h_flex()
                .w_full()
                .flex_none()
                .h(rems_from_px(32.))
                .px_3()
                .gap_1p5()
                .border_t_1()
                .border_color(colors.border_variant)
                .bg(colors.surface)
                .child(
                    Icon::new(IconName::BellOff)
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                )
                .child(
                    Label::new(label)
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .child(div().flex_1())
                .child(
                    Button::new("notifications-unmute-all", t("Unmute all"))
                        .style(ButtonStyle::Ghost)
                        .size(ButtonSize::Compact)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.unmute_all(cx))),
                )
                .into_any_element(),
        )
    }
}
