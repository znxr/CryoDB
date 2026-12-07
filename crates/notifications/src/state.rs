use std::time::{Duration, Instant};

use gpui::{App, Global, WeakEntity};
use session::{NotificationCenter, NotificationId};
use ui::prelude::*;

use crate::popover::NotificationPopover;

const REOPEN_GUARD: Duration = Duration::from_millis(300);

#[derive(Default)]
struct PopoverState {
    popover: Option<WeakEntity<NotificationPopover>>,
    dismissed_at: Option<Instant>,
}

impl Global for PopoverState {}

fn popover_state_mut(cx: &mut App) -> &mut PopoverState {
    cx.default_global::<PopoverState>()
}

pub(crate) fn muted_count(cx: &App) -> usize {
    NotificationCenter::try_global(cx).map_or(0, |center| center.read(cx).muted_count())
}

pub(crate) fn set_muted(source: SharedString, muted: bool, cx: &mut App) {
    NotificationCenter::global(cx).update(cx, |center, cx| center.set_muted(source, muted, cx));
}

pub(crate) fn unmute_all(cx: &mut App) {
    NotificationCenter::global(cx).update(cx, |center, cx| center.unmute_all(cx));
}

pub(crate) fn mark_read(id: NotificationId, cx: &mut App) {
    NotificationCenter::global(cx).update(cx, |center, cx| center.mark_read(id, cx));
}

pub(crate) fn mark_unread(id: NotificationId, cx: &mut App) {
    NotificationCenter::global(cx).update(cx, |center, cx| center.mark_unread(id, cx));
}

pub(crate) fn mark_all_read(cx: &mut App) {
    NotificationCenter::global(cx).update(cx, |center, cx| center.mark_all_read(cx));
}

pub(crate) fn dismiss(id: NotificationId, cx: &mut App) {
    NotificationCenter::global(cx).update(cx, |center, cx| center.dismiss(id, cx));
}

pub(crate) fn clear_all(cx: &mut App) {
    NotificationCenter::global(cx).update(cx, |center, cx| center.clear(cx));
}

pub(crate) fn popover(cx: &App) -> Option<WeakEntity<NotificationPopover>> {
    cx.try_global::<PopoverState>()?.popover.clone()
}

pub(crate) fn set_popover(popover: WeakEntity<NotificationPopover>, cx: &mut App) {
    popover_state_mut(cx).popover = Some(popover);
}

pub(crate) fn is_popover_open(cx: &App) -> bool {
    popover(cx)
        .and_then(|popover| popover.upgrade())
        .is_some_and(|popover| ui::is_overlay_view_open(popover.entity_id(), cx))
}

pub(crate) fn note_outside_dismiss(cx: &mut App) {
    popover_state_mut(cx).dismissed_at = Some(Instant::now());
}

pub(crate) fn dismissed_just_now(cx: &App) -> bool {
    cx.try_global::<PopoverState>()
        .and_then(|prefs| prefs.dismissed_at)
        .is_some_and(|at| at.elapsed() < REOPEN_GUARD)
}
