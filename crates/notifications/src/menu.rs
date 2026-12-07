use gpui::{ClipboardItem, WeakEntity};
use session::{Notification, NotificationId};
use ui::prelude::*;

use crate::{
    popover::{self, Group, NotificationPopover},
    state,
    toasts::ToastStack,
};

fn with_popover(
    popover: &WeakEntity<NotificationPopover>,
    f: impl Fn(&mut NotificationPopover, &mut Context<NotificationPopover>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let popover = popover.clone();
    move |_, cx| {
        popover.update(cx, |this, cx| f(this, cx)).ok();
    }
}

pub(crate) fn copy_notification(notification: &Notification, cx: &mut App) {
    let text = format!("{}\n{}", notification.title, notification.body);
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

pub(crate) fn item_menu(
    menu: ContextMenu,
    notification: &Notification,
    unread: bool,
    muted: bool,
    popover: &WeakEntity<NotificationPopover>,
) -> ContextMenu {
    let id = notification.id;
    let source = notification.source.clone();
    let menu = menu.header(notification.title.clone());
    let menu = if unread {
        menu.entry(
            t("Mark as read"),
            Some(IconName::Check),
            with_popover(popover, move |this, cx| this.mark_read(id, cx)),
        )
    } else {
        menu.entry(
            t("Mark as unread"),
            Some(IconName::RotateCcw),
            with_popover(popover, move |this, cx| this.mark_unread(id, cx)),
        )
    };
    let copied = notification.clone();
    let mute_source = source.clone();
    let dismiss_source = source.clone();
    menu.entry(
        t("Dismiss"),
        Some(IconName::Close),
        with_popover(popover, move |this, cx| this.dismiss_item(id, cx)),
    )
    .separator()
    .entry(t("Copy text"), Some(IconName::Copy), move |_, cx| {
        copy_notification(&copied, cx)
    })
    .separator()
    .entry(
        if muted {
            tf("Unmute {}", &[&source])
        } else {
            tf("Mute {}", &[&source])
        },
        Some(if muted {
            IconName::Bell
        } else {
            IconName::BellOff
        }),
        with_popover(popover, move |this, cx| {
            this.set_muted(mute_source.clone(), !muted, cx)
        }),
    )
    .item(
        ContextMenuItem::new(tf("Dismiss all from {}", &[&source]))
            .icon(IconName::Trash)
            .danger()
            .on_click(with_popover(popover, move |this, cx| {
                this.dismiss_source(dismiss_source.clone(), cx)
            })),
    )
}

pub(crate) fn group_menu(
    menu: ContextMenu,
    group: Group,
    popover: &WeakEntity<NotificationPopover>,
) -> ContextMenu {
    let menu = menu.header(group.title());
    match group {
        Group::New => menu.entry(
            t("Mark all as read"),
            Some(IconName::Check),
            with_popover(popover, |this, cx| this.mark_all_read(cx)),
        ),
        Group::Earlier => menu.item(
            ContextMenuItem::new(t("Clear earlier notifications"))
                .icon(IconName::Trash)
                .danger()
                .on_click(with_popover(popover, |this, cx| this.clear_earlier(cx))),
        ),
    }
}

pub(crate) fn header_menu(
    menu: ContextMenu,
    unread: usize,
    total: usize,
    popover: &WeakEntity<NotificationPopover>,
    cx: &App,
) -> ContextMenu {
    let menu = menu
        .header(t("Notifications"))
        .item(
            ContextMenuItem::new(t("Mark all as read"))
                .icon(IconName::Check)
                .disabled(unread == 0)
                .on_click(with_popover(popover, |this, cx| this.mark_all_read(cx))),
        )
        .item(
            ContextMenuItem::new(t("Clear all"))
                .icon(IconName::Trash)
                .danger()
                .disabled(total == 0)
                .on_click(with_popover(popover, |this, cx| this.clear_all(cx))),
        );
    if state::muted_count(cx) > 0 {
        menu.entry(
            t("Unmute all sources"),
            Some(IconName::Bell),
            with_popover(popover, |this, cx| this.unmute_all(cx)),
        )
    } else {
        menu
    }
}

pub(crate) fn toast_menu(
    menu: ContextMenu,
    notification: &Notification,
    toasts: &WeakEntity<ToastStack>,
) -> ContextMenu {
    let id: NotificationId = notification.id;
    let source = notification.source.clone();
    let copied = notification.clone();
    let open_toasts = toasts.clone();
    let read_toasts = toasts.clone();
    let close_toasts = toasts.clone();
    let mute_toasts = toasts.clone();
    menu.header(notification.title.clone())
        .entry(
            t("Open in notification center"),
            Some(IconName::ExternalLink),
            move |window, cx| {
                open_toasts.update(cx, |this, cx| this.remove(id, cx)).ok();
                state::mark_read(id, cx);
                popover::open(Some(id), window, cx);
            },
        )
        .entry(t("Mark as read"), Some(IconName::Check), move |_, cx| {
            state::mark_read(id, cx);
            read_toasts.update(cx, |this, cx| this.remove(id, cx)).ok();
        })
        .entry(t("Close"), Some(IconName::Close), move |_, cx| {
            close_toasts.update(cx, |this, cx| this.remove(id, cx)).ok();
        })
        .separator()
        .entry(t("Copy text"), Some(IconName::Copy), move |_, cx| {
            copy_notification(&copied, cx)
        })
        .entry(
            tf("Mute {}", &[&source]),
            Some(IconName::BellOff),
            move |_, cx| {
                state::set_muted(source.clone(), true, cx);
                mute_toasts
                    .update(cx, |this, cx| this.remove_source(&source, cx))
                    .ok();
            },
        )
}
