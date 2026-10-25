use std::rc::Rc;

use actions::{
    menu::{Cancel, Confirm, SelectFirst, SelectLast, SelectNext, SelectPrevious},
    workspace::OpenSettings,
};
use domain::NotificationLevel;
use gpui::{
    Action, DismissEvent, EventEmitter, FocusHandle, Focusable, ListAlignment, ListState,
    Subscription, point,
};
use session::{Notification, NotificationCenter, NotificationId};
use settings::Settings;
use ui::prelude::*;

use crate::{
    filter::{Counts, Filter},
    state,
};

pub(crate) const WIDTH: Pixels = px(380.);
pub(crate) const HEIGHT: Pixels = px(480.);
const STATUS_BAR_HEIGHT: Pixels = px(26.);
const EDGE_GAP: Pixels = px(6.);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Group {
    New,
    Earlier,
}

impl Group {
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Group::New => "New",
            Group::Earlier => "Earlier",
        }
    }
}

#[derive(Clone)]
pub(crate) enum PopRow {
    Header { group: Group, count: usize },
    Item(Notification),
}

pub(crate) struct OpenMenu {
    pub menu: Entity<ContextMenu>,
    pub position: Point<Pixels>,
    _subscription: Subscription,
}

pub struct NotificationPopover {
    focus_handle: FocusHandle,
    pub(crate) filter: Filter,
    pub(crate) rows: Rc<[PopRow]>,
    pub(crate) counts: Counts,
    pub(crate) selected: Option<usize>,
    pub(crate) list: ListState,
    pub(crate) menu: Option<OpenMenu>,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for NotificationPopover {}

impl Focusable for NotificationPopover {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

pub(crate) fn toggle(window: &mut Window, cx: &mut App) {
    if state::is_popover_open(cx) {
        ui::dismiss_overlay(window, cx);
        return;
    }
    if state::dismissed_just_now(cx) {
        return;
    }
    open(None, window, cx);
}

pub(crate) fn open(focus: Option<NotificationId>, window: &mut Window, cx: &mut App) {
    let popover = cx.new(|cx| NotificationPopover::new(focus, cx));
    state::set_popover(popover.downgrade(), cx);
    let position = anchor(window, cx);
    ui::show_overlay(popover, position, Corner::BottomRight, window, cx);
}

fn anchor(window: &Window, cx: &App) -> Point<Pixels> {
    let size = window.viewport_size();
    let status = if Settings::get(cx).appearance.show_status_bar {
        STATUS_BAR_HEIGHT
    } else {
        px(0.)
    };
    point(size.width - px(8.), size.height - status - EDGE_GAP)
}

impl NotificationPopover {
    fn new(focus: Option<NotificationId>, cx: &mut Context<Self>) -> Self {
        let center = NotificationCenter::global(cx);
        let subscription = cx.observe(&center, |this, _, cx| this.rebuild(cx));
        let mut popover = Self {
            focus_handle: cx.focus_handle(),
            filter: Filter::All,
            rows: Rc::from(Vec::new()),
            counts: Counts::default(),
            selected: None,
            list: ListState::new(0, ListAlignment::Top, px(240.)),
            menu: None,
            _subscription: subscription,
        };
        popover.rebuild(cx);
        if let Some(id) = focus {
            popover.selected = popover.row_of(id);
            if let Some(ix) = popover.selected {
                popover.list.scroll_to_reveal_item(ix);
            }
        }
        popover
    }

    pub(crate) fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected_id = self.selected_id();
        let center = NotificationCenter::global(cx);
        let items = center.read(cx).items();
        let mut counts = Counts {
            all: items.len(),
            ..Counts::default()
        };
        let mut fresh = Vec::new();
        let mut earlier = Vec::new();
        for notification in items {
            let unread = state::counts_as_unread(notification);
            if unread {
                counts.unread += 1;
            }
            if notification.level == NotificationLevel::Error {
                counts.errors += 1;
            }
            if !self.filter.matches(notification, unread) {
                continue;
            }
            if unread {
                fresh.push(notification.clone());
            } else {
                earlier.push(notification.clone());
            }
        }
        let mut rows = Vec::with_capacity(fresh.len() + earlier.len() + 2);
        for (group, items) in [(Group::New, fresh), (Group::Earlier, earlier)] {
            if items.is_empty() {
                continue;
            }
            rows.push(PopRow::Header {
                group,
                count: items.len(),
            });
            rows.extend(items.into_iter().map(PopRow::Item));
        }
        let previous = self.list.item_count();
        self.rows = rows.into();
        self.counts = counts;
        self.list.splice(0..previous, self.rows.len());
        self.selected = selected_id.and_then(|id| self.row_of(id));
        cx.notify();
    }

    fn row_of(&self, id: NotificationId) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| matches!(row, PopRow::Item(item) if item.id == id))
    }

    fn selected_id(&self) -> Option<NotificationId> {
        match self.rows.get(self.selected?)? {
            PopRow::Item(item) => Some(item.id),
            PopRow::Header { .. } => None,
        }
    }

    pub(crate) fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if self.filter != filter {
            self.filter = filter;
            self.list.scroll_to_reveal_item(0);
            self.rebuild(cx);
        }
    }

    pub(crate) fn mark_read(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        state::mark_read(id, cx);
        self.rebuild(cx);
    }

    pub(crate) fn mark_unread(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        state::mark_unread(id, cx);
        self.rebuild(cx);
    }

    pub(crate) fn toggle_read(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        let unread = NotificationCenter::global(cx)
            .read(cx)
            .get(id)
            .is_some_and(|notification| state::is_unread(notification, cx));
        if unread {
            self.mark_read(id, cx);
        } else {
            self.mark_unread(id, cx);
        }
    }

    pub(crate) fn dismiss_item(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        state::dismiss(id, cx);
        self.rebuild(cx);
    }

    pub(crate) fn mark_all_read(&mut self, cx: &mut Context<Self>) {
        state::mark_all_read(cx);
        self.rebuild(cx);
    }

    pub(crate) fn clear_all(&mut self, cx: &mut Context<Self>) {
        state::clear_all(cx);
        self.rebuild(cx);
    }

    pub(crate) fn clear_earlier(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<NotificationId> = self
            .rows
            .iter()
            .filter_map(|row| match row {
                PopRow::Item(item) if !state::counts_as_unread(item) => Some(item.id),
                _ => None,
            })
            .collect();
        for id in ids {
            state::dismiss(id, cx);
        }
        self.rebuild(cx);
    }

    pub(crate) fn dismiss_source(&mut self, source: SharedString, cx: &mut Context<Self>) {
        let ids: Vec<NotificationId> = NotificationCenter::global(cx)
            .read(cx)
            .items()
            .iter()
            .filter(|item| item.source == source)
            .map(|item| item.id)
            .collect();
        for id in ids {
            state::dismiss(id, cx);
        }
        self.rebuild(cx);
    }

    pub(crate) fn set_muted(&mut self, source: SharedString, muted: bool, cx: &mut Context<Self>) {
        state::set_muted(source.clone(), muted, cx);
        let (title, body) = if muted {
            (
                format!("Muted {source}"),
                format!(
                    "Toasts from {source} are hidden. They still appear in the notification center."
                ),
            )
        } else {
            (
                format!("Unmuted {source}"),
                format!("Toasts from {source} will pop up again."),
            )
        };
        session::notify(cx, NotificationLevel::Info, title, body);
        self.rebuild(cx);
    }

    pub(crate) fn unmute_all(&mut self, cx: &mut Context<Self>) {
        state::unmute_all(cx);
        session::notify(
            cx,
            NotificationLevel::Info,
            "All sources unmuted",
            "Every source can show toasts again.",
        );
        self.rebuild(cx);
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ui::dismiss_overlay(window, cx);
        window.dispatch_action(OpenSettings.boxed_clone(), cx);
    }

    pub(crate) fn deploy_menu(
        &mut self,
        position: Point<Pixels>,
        build: impl FnOnce(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu = ContextMenu::build(window, cx, build);
        let subscription =
            cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
                this.menu = None;
                window.focus(&this.focus_handle);
                cx.notify();
            });
        window.focus(&menu.focus_handle(cx));
        self.menu = Some(OpenMenu {
            menu,
            position,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn item_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(ix, row)| matches!(row, PopRow::Item(_)).then_some(ix))
    }

    fn select(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected = ix;
        if let Some(ix) = ix {
            self.list.scroll_to_reveal_item(ix);
        }
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let next = match self.selected {
            Some(current) => self
                .item_rows()
                .find(|ix| *ix > current)
                .or_else(|| self.item_rows().next()),
            None => self.item_rows().next(),
        };
        self.select(next, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let previous = match self.selected {
            Some(current) => self
                .item_rows()
                .filter(|ix| *ix < current)
                .last()
                .or_else(|| self.item_rows().last()),
            None => self.item_rows().last(),
        };
        self.select(previous, cx);
    }

    fn select_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        let first = self.item_rows().next();
        self.select(first, cx);
    }

    fn select_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.item_rows().last();
        self.select(last, cx);
    }

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            self.toggle_read(id, cx);
        }
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl Render for NotificationPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.rows.is_empty() {
            self.render_empty(cx)
        } else {
            self.render_list(cx)
        };
        let menu = self.menu.as_ref().map(|open| {
            gpui::anchored()
                .position(open.position)
                .anchor(Corner::TopLeft)
                .snap_to_window_with_margin(px(8.))
                .child(open.menu.clone())
        });
        v_flex()
            .id("notification-center")
            .key_context("Picker")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.menu.is_some() {
                    return;
                }
                state::note_outside_dismiss(cx);
                cx.emit(DismissEvent);
            }))
            .occlude()
            .w(WIDTH)
            .h(HEIGHT)
            .font_ui(cx)
            .elevation_3(cx)
            .overflow_hidden()
            .child(self.render_header(cx))
            .child(self.render_filters(cx))
            .child(body)
            .children(self.render_footer(cx))
            .children(menu)
    }
}
