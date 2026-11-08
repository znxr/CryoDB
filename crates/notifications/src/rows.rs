use domain_ui::notification_icon;
use gpui::{MouseButton, MouseDownEvent, list};
use session::Notification;
use ui::prelude::*;

use crate::{
    menu,
    popover::{Group, NotificationPopover, PopRow},
};

impl NotificationPopover {
    pub(crate) fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        list(
            self.list.clone(),
            cx.processor(|this, ix: usize, _window, cx| this.render_row(ix, cx)),
        )
        .flex_1()
        .min_h_0()
        .w_full()
        .into_any_element()
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        match self.rows.get(ix).cloned() {
            Some(PopRow::Header { group, count }) => self.render_group_header(group, count, cx),
            Some(PopRow::Item(notification)) => self.render_item(ix, notification, cx),
            None => div().into_any_element(),
        }
    }

    fn render_group_header(
        &self,
        group: Group,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let popover = cx.entity().downgrade();
        let action = (group == Group::Earlier).then(|| {
            Button::new("notifications-group-clear", t("Clear"))
                .style(ButtonStyle::Ghost)
                .size(ButtonSize::Compact)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_earlier(cx)))
        });
        h_flex()
            .id(SharedString::from(format!(
                "notifications-group-{}",
                group.title()
            )))
            .w_full()
            .h(rems_from_px(30.))
            .pl_3()
            .pr_1p5()
            .pt_1()
            .gap_1p5()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let popover = popover.clone();
                    this.deploy_menu(
                        event.position,
                        move |menu, _, _| menu::group_menu(menu, group, &popover),
                        window,
                        cx,
                    );
                }),
            )
            .child(
                Label::new(group.title())
                    .size(LabelSize::XSmall)
                    .semibold()
                    .color(Color::Muted),
            )
            .child(
                div().px(px(5.)).rounded(px(4.)).bg(colors.element).child(
                    Label::new(count.to_string())
                        .size(LabelSize::XSmall)
                        .color(Color::Placeholder),
                ),
            )
            .child(div().flex_1())
            .children(action)
            .into_any_element()
    }

    fn render_item(
        &self,
        ix: usize,
        notification: Notification,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let id = notification.id;
        let unread = !notification.read;
        let muted = notification.muted;
        let emphasized = notification.counts_as_unread();
        let selected = self.selected == Some(ix);
        let (icon, color) = notification_icon(notification.level);
        let tint = color.hsla(cx);
        let group = SharedString::from(format!("notification-{}", id.0));
        let popover = cx.entity().downgrade();
        let menu_item = notification.clone();
        let meta = format!(
            "{} \u{b7} {}",
            notification.source,
            notification.age_label()
        );

        let actions = h_flex()
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .gap_0p5()
            .p(px(2.))
            .rounded_md()
            .bg(colors.elevated)
            .border_1()
            .border_color(colors.border_variant)
            .invisible()
            .group_hover(group.clone(), |style| style.visible())
            .child(
                IconButton::new(
                    ("notification-read", id.0 as usize),
                    if unread {
                        IconName::Check
                    } else {
                        IconName::RotateCcw
                    },
                )
                .size(ButtonSize::Compact)
                .icon_size(IconSize::XSmall)
                .tooltip(if unread {
                    t("Mark as read")
                } else {
                    t("Mark as unread")
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.toggle_read(id, cx);
                })),
            )
            .child(
                IconButton::new(("notification-dismiss", id.0 as usize), IconName::Close)
                    .size(ButtonSize::Compact)
                    .icon_size(IconSize::XSmall)
                    .tooltip(t("Dismiss"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.dismiss_item(id, cx);
                    })),
            );

        div()
            .w_full()
            .px_1p5()
            .pb_0p5()
            .child(
                h_flex()
                    .id(("notification", id.0 as usize))
                    .group(group.clone())
                    .relative()
                    .w_full()
                    .items_start()
                    .gap_2p5()
                    .px_2()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .map(|this| {
                        if selected {
                            this.bg(colors.element_selected)
                        } else {
                            this.hover(|style| style.bg(colors.element_hover))
                        }
                    })
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.mark_read(id, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let popover = popover.clone();
                            let item = menu_item.clone();
                            this.deploy_menu(
                                event.position,
                                move |menu, _, _| {
                                    menu::item_menu(menu, &item, unread, muted, &popover)
                                },
                                window,
                                cx,
                            );
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(rems_from_px(26.))
                            .rounded_md()
                            .bg(tint.opacity(0.14))
                            .child(Icon::new(icon).size(IconSize::Small).color(color)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .ellipsis()
                                            .text_size(LabelSize::Default.px())
                                            .font_weight(if emphasized {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if emphasized {
                                                colors.text
                                            } else {
                                                colors.text_muted
                                            })
                                            .child(notification.title.clone()),
                                    )
                                    .when(emphasized, |this| {
                                        this.child(
                                            div()
                                                .flex_none()
                                                .size(rems_from_px(7.))
                                                .rounded_full()
                                                .bg(colors.accent)
                                                .group_hover(group.clone(), |style| {
                                                    style.invisible()
                                                }),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(LabelSize::Small.px())
                                    .text_color(colors.text_muted)
                                    .line_clamp(2)
                                    .child(notification.body.clone()),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .when(muted, |this| {
                                        this.child(
                                            Icon::new(IconName::BellOff)
                                                .size(IconSize::XSmall)
                                                .color(Color::Placeholder),
                                        )
                                    })
                                    .child(
                                        Label::new(meta)
                                            .size(LabelSize::XSmall)
                                            .color(Color::Placeholder),
                                    ),
                            ),
                    )
                    .child(actions),
            )
            .into_any_element()
    }
}
