use domain::NotificationLevel;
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
    session::notify(
        cx,
        NotificationLevel::Success,
        "Copied to clipboard",
        format!("\u{201c}{}\u{201d}", notification.title),
    );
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
            "Mark as read",
            Some(IconName::Check),
            with_popover(popover, move |this, cx| this.mark_read(id, cx)),
        )
    } else {
        menu.entry(
            "Mark as unread",
            Some(IconName::RotateCcw),
            with_popover(popover, move |this, cx| this.mark_unread(id, cx)),
        )
    };
    let copied = notification.clone();
    let mute_source = source.clone();
    let dismiss_source = source.clone();
    menu.entry(
        "Dismiss",
        Some(IconName::Close),
        with_popover(popover, move |this, cx| this.dismiss_item(id, cx)),
    )
    .separator()
    .entry("Copy text", Some(IconName::Copy), move |_, cx| {
        copy_notification(&copied, cx)
    })
    .separator()
    .entry(
        if muted {
            format!("Unmute {source}")
        } else {
            format!("Mute {source}")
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
        ContextMenuItem::new(format!("Dismiss all from {source}"))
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
            "Mark all as read",
            Some(IconName::Check),
            with_popover(popover, |this, cx| this.mark_all_read(cx)),
        ),
        Group::Earlier => menu.item(
            ContextMenuItem::new("Clear earlier notifications")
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
    let weak = popover.clone();
    let menu = menu
        .header("Notifications")
        .item(
            ContextMenuItem::new("Mark all as read")
                .icon(IconName::Check)
                .disabled(unread == 0)
                .on_click(with_popover(popover, |this, cx| this.mark_all_read(cx))),
        )
        .item(
            ContextMenuItem::new("Clear all")
                .icon(IconName::Trash)
                .danger()
                .disabled(total == 0)
                .on_click(with_popover(popover, |this, cx| this.clear_all(cx))),
        );
    let menu = if state::muted_count(cx) > 0 {
        menu.entry(
            "Unmute all sources",
            Some(IconName::Bell),
            with_popover(popover, |this, cx| this.unmute_all(cx)),
        )
    } else {
        menu
    };
    menu.separator().entry(
        "Notification settings",
        Some(IconName::Settings),
        move |window, cx| {
            weak.update(cx, |this, cx| this.open_settings(window, cx))
                .ok();
        },
    )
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
            "Open in notification center",
            Some(IconName::ExternalLink),
            move |window, cx| {
                open_toasts
                    .update(cx, |this, cx| this.remove(id, cx))
                    .ok();
                state::mark_read(id, cx);
                popover::open(Some(id), window, cx);
            },
        )
        .entry("Mark as read", Some(IconName::Check), move |_, cx| {
            state::mark_read(id, cx);
            read_toasts.update(cx, |this, cx| this.remove(id, cx)).ok();
        })
        .entry("Close", Some(IconName::Close), move |_, cx| {
            close_toasts.update(cx, |this, cx| this.remove(id, cx)).ok();
        })
        .separator()
        .entry("Copy text", Some(IconName::Copy), move |_, cx| {
            copy_notification(&copied, cx)
        })
        .entry(
            format!("Mute {source}"),
            Some(IconName::BellOff),
            move |_, cx| {
                state::set_muted(source.clone(), true, cx);
                mute_toasts
                    .update(cx, |this, cx| this.remove_source(&source, cx))
                    .ok();
                session::notify(
                    cx,
                    NotificationLevel::Info,
                    format!("Muted {source}"),
                    format!("Toasts from {source} are hidden. They still appear in the notification center."),
                );
            },
        )
}
