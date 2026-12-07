use std::rc::Rc;

use domain::ConnectionId;
use gpui::{Action, AnyView, Div, EntityId, FocusHandle, Focusable, Subscription, WeakEntity};
use session::{NotificationCenter, Session};
use ui::prelude::*;

use crate::{
    DockPosition, Item, ItemEvent, ItemHandle, Panel, PanelEvent, builtin_actions,
    dock::{Dock, DockedPanel},
    modal_layer::ActiveModal,
    pane::{Pane, PaneItem},
};

type ActionRegistration = Box<dyn Fn(Div, &mut Window, &mut Context<Workspace>) -> Div>;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum StatusSide {
    Left,
    Right,
}

pub(crate) struct Gate {
    pub view: AnyView,
    pub focus: FocusHandle,
    pub shows_pane: bool,
    pub presented: bool,
    pub sidebar_open: bool,
    pub items: Vec<EntityId>,
}

impl Gate {
    fn hides(gate: &Option<Gate>, item_id: EntityId) -> bool {
        gate.as_ref()
            .is_some_and(|gate| !gate.items.contains(&item_id))
    }
}

pub struct Workspace {
    pub(crate) glass_applied: Option<bool>,
    pub(crate) weak_self: WeakEntity<Self>,
    pub(crate) session: Entity<Session>,
    pub(crate) notifications: Entity<NotificationCenter>,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) left_dock: Dock,
    pub(crate) right_dock: Dock,
    pub(crate) pane: Pane,
    pub(crate) modal: Option<ActiveModal>,
    pub(crate) left_status_items: Vec<AnyView>,
    pub(crate) right_status_items: Vec<AnyView>,
    pub(crate) floating_views: Vec<AnyView>,
    pub(crate) action_registrations: Vec<ActionRegistration>,
    pub(crate) title_bar_should_move: bool,
    pub(crate) gate: Option<Gate>,
    pub(crate) renaming: Option<crate::tab_rename::TabRename>,
    pub(crate) tab_menu: Option<EntityId>,
    pub(crate) tab_drop: Option<crate::pane_view::TabDrop>,
    reset_hooks: Vec<ResetHook>,
    enter_hooks: Vec<ResetHook>,
    _subscriptions: Vec<Subscription>,
}

type ResetHook = std::rc::Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Workspace {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = Session::global(cx);
        let notifications = NotificationCenter::global(cx);
        let subscriptions = vec![
            cx.observe(&session, |_, _, cx| cx.notify()),
            cx.observe(&notifications, |_, _, cx| cx.notify()),
        ];

        let mut this = Self {
            glass_applied: None,
            weak_self: cx.entity().downgrade(),
            session,
            notifications,
            focus_handle: cx.focus_handle(),
            left_dock: Dock::new(DockPosition::Left, true),
            right_dock: Dock::new(DockPosition::Right, false),
            pane: Pane::default(),
            modal: None,
            left_status_items: Vec::new(),
            right_status_items: Vec::new(),
            floating_views: Vec::new(),
            action_registrations: Vec::new(),
            title_bar_should_move: false,
            gate: None,
            renaming: None,
            tab_menu: None,
            tab_drop: None,
            reset_hooks: Vec::new(),
            enter_hooks: Vec::new(),
            _subscriptions: subscriptions,
        };
        builtin_actions::register(&mut this);
        this
    }

    pub fn set_gate<V: Render + Focusable>(&mut self, view: Entity<V>, cx: &mut Context<Self>) {
        let focus = view.focus_handle(cx);
        self.gate = Some(Gate {
            view: view.into(),
            focus,
            shows_pane: false,
            presented: false,
            sidebar_open: true,
            items: Vec::new(),
        });
        self.modal = None;
        cx.notify();
    }

    pub fn clear_gate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gate.take().is_some() {
            window.focus(&self.focus_handle);
            for hook in self.enter_hooks.clone() {
                hook(self, window, cx);
            }
            cx.notify();
        }
    }

    pub fn is_gated(&self) -> bool {
        self.gate.is_some()
    }

    pub fn gate_view<V: 'static>(&self) -> Option<Entity<V>> {
        self.gate.as_ref()?.view.clone().downcast::<V>().ok()
    }

    pub fn is_gate_sidebar_open(&self) -> bool {
        self.gate.as_ref().is_some_and(|gate| gate.sidebar_open)
    }

    pub fn set_gate_sidebar_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if let Some(gate) = self.gate.as_mut() {
            gate.sidebar_open = open;
            cx.notify();
        }
    }

    pub fn is_gate_pane_visible(&self) -> bool {
        self.gate.as_ref().is_some_and(|gate| gate.shows_pane)
    }

    pub fn show_gate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gate) = self.gate.as_mut() else {
            return;
        };
        gate.shows_pane = false;
        window.focus(&gate.focus);
        cx.notify();
    }

    pub(crate) fn pane_visible(&self) -> bool {
        self.gate.as_ref().is_none_or(|gate| gate.shows_pane)
    }

    pub fn open_dock_width(&self, position: DockPosition, cx: &App) -> Option<Pixels> {
        let dock = self.dock(position);
        dock.open.then(|| dock.width(cx))
    }

    pub fn session(&self) -> &Entity<Session> {
        &self.session
    }

    pub fn notifications(&self) -> &Entity<NotificationCenter> {
        &self.notifications
    }

    pub fn weak_handle(&self) -> WeakEntity<Self> {
        self.weak_self.clone()
    }

    pub fn register_action<A: Action>(
        &mut self,
        callback: impl Fn(&mut Workspace, &A, &mut Window, &mut Context<Workspace>) + 'static,
    ) -> &mut Self {
        let callback = Rc::new(callback);
        self.action_registrations
            .push(Box::new(move |root: Div, _window, cx| {
                let callback = callback.clone();
                root.on_action(cx.listener(move |workspace, action: &A, window, cx| {
                    callback(workspace, action, window, cx)
                }))
            }));
        self
    }

    pub(crate) fn apply_action_registrations(
        &self,
        root: Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.action_registrations
            .iter()
            .fold(root, |root, registration| registration(root, window, cx))
    }

    pub fn active_connection_id(&self, cx: &App) -> Option<ConnectionId> {
        self.pane
            .active_handle()
            .and_then(|item| item.connection(cx))
            .or_else(|| self.session.read(cx).active_id())
    }

    pub(crate) fn dock(&self, position: DockPosition) -> &Dock {
        match position {
            DockPosition::Left => &self.left_dock,
            DockPosition::Right => &self.right_dock,
        }
    }

    pub(crate) fn dock_mut(&mut self, position: DockPosition) -> &mut Dock {
        match position {
            DockPosition::Left => &mut self.left_dock,
            DockPosition::Right => &mut self.right_dock,
        }
    }

    pub fn add_panel<P: Panel>(
        &mut self,
        panel: Entity<P>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = panel.read(cx).position();
        let subscriptions = [
            cx.subscribe_in(
                &panel,
                window,
                move |this, _, event: &PanelEvent, window, cx| match event {
                    PanelEvent::Close => this.close_dock(position, window, cx),
                    PanelEvent::ToggleZoom => this.toggle_zoom(position, window, cx),
                },
            ),
            cx.observe(&panel, |_, _, cx| cx.notify()),
        ];
        let docked = DockedPanel {
            handle: Box::new(panel),
            _subscriptions: subscriptions,
        };
        match position {
            DockPosition::Left => self.left_dock.insert(docked, cx),
            DockPosition::Right => self.right_dock.insert(docked, cx),
        }
        cx.notify();
    }

    pub fn panel<P: Panel>(&self, _cx: &App) -> Option<Entity<P>> {
        self.left_dock
            .panels
            .iter()
            .chain(self.right_dock.panels.iter())
            .find_map(|panel| panel.handle.downcast::<P>())
    }

    pub fn activate_panel<P: Panel>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<P>> {
        let panel = self.panel::<P>(cx)?;
        self.activate_panel_by_id(panel.entity_id(), window, cx);
        Some(panel)
    }

    pub fn toggle_panel<P: Panel>(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.panel::<P>(cx) else {
            return;
        };
        let position = panel.read(cx).position();
        let dock = self.dock(position);
        if dock.open && dock.active_panel_id() == Some(panel.entity_id()) {
            self.close_dock(position, window, cx);
        } else {
            self.activate_panel_by_id(panel.entity_id(), window, cx);
        }
    }

    pub fn is_panel_active<P: Panel>(&self, cx: &App) -> bool {
        let Some(panel) = self.panel::<P>(cx) else {
            return false;
        };
        let dock = self.dock(panel.read(cx).position());
        dock.open && dock.active_panel_id() == Some(panel.entity_id())
    }

    pub(crate) fn activate_panel_by_id(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = if self.left_dock.contains(id) {
            DockPosition::Left
        } else if self.right_dock.contains(id) {
            DockPosition::Right
        } else {
            return;
        };
        if !self.dock(position).is_zoomed() {
            self.exit_zoom();
        }
        let dock = self.dock_mut(position);
        dock.active = Some(id);
        dock.open = true;
        self.focus_dock(position, window, cx);
        cx.notify();
    }

    pub fn toggle_dock(
        &mut self,
        position: DockPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dock(position).open {
            self.close_dock(position, window, cx);
        } else {
            self.open_dock(position, window, cx);
        }
    }

    pub fn open_dock(
        &mut self,
        position: DockPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dock_mut(position).open = true;
        self.focus_dock(position, window, cx);
        cx.notify();
    }

    pub fn close_dock(
        &mut self,
        position: DockPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dock = self.dock_mut(position);
        if !dock.open {
            return;
        }
        dock.open = false;
        dock.zoomed = false;
        self.focus_active_item(window, cx);
        cx.notify();
    }

    pub fn is_dock_open(&self, position: DockPosition) -> bool {
        self.dock(position).open
    }

    pub fn toggle_zoom(
        &mut self,
        position: DockPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zoom = !self.dock(position).is_zoomed();
        self.left_dock.zoomed = false;
        self.right_dock.zoomed = false;
        let dock = self.dock_mut(position);
        dock.zoomed = zoom;
        dock.open = true;
        self.focus_dock(position, window, cx);
        cx.notify();
    }

    pub fn on_reset(
        &mut self,
        hook: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    ) {
        self.reset_hooks.push(std::rc::Rc::new(hook));
    }

    pub fn on_enter(
        &mut self,
        hook: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    ) {
        self.enter_hooks.push(std::rc::Rc::new(hook));
    }

    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        self.modal = None;
        self.exit_zoom();
        self.pane.pinned.clear();
        self.retain_items(|_, _| false, None, window, cx);
        let panels: Vec<_> = self
            .left_dock
            .panels
            .iter()
            .chain(self.right_dock.panels.iter())
            .map(|panel| panel.handle.boxed_clone())
            .collect();
        for panel in panels {
            panel.reset(window, cx);
        }
        for hook in self.reset_hooks.clone() {
            hook(self, window, cx);
        }
        cx.notify();
    }

    pub fn any_zoomed(&self) -> bool {
        self.left_dock.zoomed || self.right_dock.zoomed
    }

    pub fn exit_zoom(&mut self) -> bool {
        let zoomed = self.left_dock.zoomed || self.right_dock.zoomed;
        self.left_dock.zoomed = false;
        self.right_dock.zoomed = false;
        zoomed
    }

    pub fn is_zoomed(&self, position: DockPosition) -> bool {
        self.dock(position).is_zoomed()
    }

    fn focus_dock(&self, position: DockPosition, window: &mut Window, cx: &App) {
        if let Some(panel) = self.dock(position).active_panel() {
            window.focus(&panel.focus_handle(cx));
        }
    }

    pub(crate) fn focus_active_item(&self, window: &mut Window, cx: &App) {
        if let Some(gate) = self.gate.as_ref().filter(|gate| !gate.shows_pane) {
            window.focus(&gate.focus);
            return;
        }
        match self.pane.active_handle() {
            Some(item) => window.focus(&item.focus_handle(cx)),
            None => window.focus(&self.focus_handle),
        }
    }

    pub fn add_item<T: Item>(
        &mut self,
        item: Entity<T>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item_id = item.entity_id();
        if let Some(ix) = self.pane.position(item_id) {
            self.activate_item(ix, window, cx);
            return;
        }
        let subscriptions = [
            cx.subscribe_in(
                &item,
                window,
                move |this, _, event: &ItemEvent, window, cx| match event {
                    ItemEvent::UpdateTab => cx.notify(),
                    ItemEvent::Close => this.close_item(item_id, window, cx),
                },
            ),
            cx.observe(&item, |_, _, cx| cx.notify()),
        ];
        let ix = if self.pane.items.is_empty() {
            0
        } else {
            (self.pane.active + 1).max(self.pane.pinned_count())
        };
        self.pane.items.insert(
            ix,
            PaneItem {
                handle: Box::new(item),
                _subscriptions: subscriptions,
            },
        );
        self.activate_item(ix, window, cx);
    }

    pub fn open_or_activate<T: Item>(
        &mut self,
        key: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(&mut Window, &mut Context<T>) -> T,
    ) -> Entity<T> {
        let existing = self.pane.items.iter().enumerate().find_map(|(ix, item)| {
            let entity = item.handle.downcast::<T>()?;
            (item.handle.dedup_key(cx).as_ref() == Some(&key)).then_some((ix, entity))
        });
        if let Some((ix, entity)) = existing {
            self.activate_item(ix, window, cx);
            return entity;
        }
        let entity = cx.new(|cx| build(window, cx));
        self.add_item(entity.clone(), window, cx);
        entity
    }

    pub fn items(&self) -> impl Iterator<Item = &dyn ItemHandle> {
        self.pane.items.iter().map(|item| item.handle.as_ref())
    }

    pub fn item_count(&self) -> usize {
        self.pane.items.len()
    }

    pub fn active_item_index(&self) -> Option<usize> {
        (!self.pane.items.is_empty()).then_some(self.pane.active)
    }

    pub fn active_item(&self) -> Option<Box<dyn ItemHandle>> {
        self.visible_active_handle().map(|item| item.boxed_clone())
    }

    pub fn active_item_as<T: Item>(&self) -> Option<Entity<T>> {
        self.visible_active_handle()?.downcast::<T>()
    }

    fn visible_active_handle(&self) -> Option<&dyn ItemHandle> {
        self.pane
            .active_handle()
            .filter(|item| self.is_item_visible(item.item_id()))
    }

    pub fn items_of_type<T: Item>(&self) -> impl Iterator<Item = Entity<T>> + '_ {
        self.pane
            .items
            .iter()
            .filter_map(|item| item.handle.downcast::<T>())
    }

    pub fn activate_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item_id) = self.pane.items.get(index).map(|item| item.handle.item_id()) else {
            return;
        };
        if let Some(gate) = self.gate.as_mut().filter(|gate| gate.presented) {
            gate.shows_pane = true;
            if !gate.items.contains(&item_id) {
                gate.items.push(item_id);
            }
        }
        self.select_item(index, window, cx);
    }

    fn select_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.pane.items.get(index) else {
            return;
        };
        let focus = item.handle.focus_handle(cx);
        let connection = item.handle.connection(cx);
        self.pane.active = index;
        if self.pane_visible() {
            window.focus(&focus);
        }
        if let Some(connection) = connection {
            self.session
                .update(cx, |session, cx| session.activate(connection, cx));
        }
        cx.notify();
    }

    pub(crate) fn is_item_visible(&self, item_id: EntityId) -> bool {
        !Gate::hides(&self.gate, item_id)
    }

    fn visible_indices(&self) -> Vec<usize> {
        self.pane
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| self.is_item_visible(item.handle.item_id()))
            .map(|(ix, _)| ix)
            .collect()
    }

    pub fn activate_item_by_id(
        &mut self,
        item_id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ix) = self.pane.position(item_id) {
            self.activate_item(ix, window, cx);
        }
    }

    pub fn activate_next_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activate_relative(1, window, cx);
    }

    pub fn activate_previous_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activate_relative(-1, window, cx);
    }

    fn activate_relative(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            return;
        }
        let len = visible.len() as isize;
        let current = visible
            .iter()
            .position(|ix| *ix == self.pane.active)
            .unwrap_or(0) as isize;
        let next = visible[(current + delta).rem_euclid(len) as usize];
        self.activate_item(next, window, cx);
    }

    pub fn close_item(&mut self, item_id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.pane.position(item_id) else {
            return;
        };
        let was_active = ix == self.pane.active;
        self.pane.items.remove(ix);
        self.prune_gate_items();
        if ix < self.pane.active {
            self.pane.active -= 1;
        }
        self.settle_after_close(ix, was_active, window, cx);
    }

    pub fn is_pinned(&self, item_id: EntityId) -> bool {
        self.pane.pinned.contains(&item_id)
    }

    pub fn set_pinned(&mut self, item_id: EntityId, pinned: bool, cx: &mut Context<Self>) {
        self.pane.set_pinned(item_id, pinned);
        cx.notify();
    }

    pub fn move_item(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if self.pane.move_item(from, to) {
            cx.notify();
        }
    }

    pub fn close_active_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.pane.active_handle() {
            let id = item.item_id();
            self.close_item(id, window, cx);
        }
    }

    pub fn close_other_items(
        &mut self,
        keep: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pinned = self.pane.pinned.clone();
        self.retain_items(
            move |_, id| id == keep || pinned.contains(&id),
            Some(keep),
            window,
            cx,
        );
    }

    pub fn close_items_to_the_right(
        &mut self,
        of: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = self.pane.position(of) else {
            return;
        };
        let pinned = self.pane.pinned.clone();
        self.retain_items(
            move |ix, id| ix <= last || pinned.contains(&id),
            Some(of),
            window,
            cx,
        );
    }

    pub fn close_all_items(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pinned = self.pane.pinned.clone();
        self.retain_items(move |_, id| pinned.contains(&id), None, window, cx);
    }

    fn retain_items(
        &mut self,
        keep: impl Fn(usize, EntityId) -> bool,
        preferred: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.pane.active_handle().map(|item| item.item_id());
        let gate = &self.gate;
        let mut ix = 0;
        self.pane.items.retain(|item| {
            let id = item.handle.item_id();
            let retained = Gate::hides(gate, id) || keep(ix, id);
            ix += 1;
            retained
        });
        self.prune_gate_items();
        let target = active
            .and_then(|id| self.pane.position(id))
            .or_else(|| preferred.and_then(|id| self.pane.position(id)))
            .unwrap_or(0);
        self.pane.active = target;
        self.settle_after_close(target, true, window, cx);
    }

    fn prune_gate_items(&mut self) {
        let ids: std::collections::HashSet<EntityId> = self
            .pane
            .items
            .iter()
            .map(|item| item.handle.item_id())
            .collect();
        self.pane.pinned.retain(|id| ids.contains(id));
        let pane = &self.pane;
        if let Some(gate) = self.gate.as_mut() {
            gate.items.retain(|id| pane.position(*id).is_some());
        }
    }

    fn settle_after_close(
        &mut self,
        preferred: usize,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane.active = self
            .pane
            .active
            .min(self.pane.items.len().saturating_sub(1));
        let visible = self.visible_indices();
        let Some(last) = visible.last().copied() else {
            self.focus_empty(window, cx);
            return;
        };
        if !refocus && visible.contains(&self.pane.active) {
            cx.notify();
            return;
        }
        let next = visible
            .iter()
            .copied()
            .find(|ix| *ix >= preferred)
            .unwrap_or(last);
        self.select_item(next, window, cx);
    }

    fn focus_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.gate.as_mut() {
            Some(gate) => {
                if gate.shows_pane {
                    gate.shows_pane = false;
                    window.focus(&gate.focus);
                }
            }
            None => window.focus(&self.focus_handle),
        }
        cx.notify();
    }

    pub fn add_status_item(&mut self, side: StatusSide, view: AnyView, cx: &mut Context<Self>) {
        match side {
            StatusSide::Left => self.left_status_items.push(view),
            StatusSide::Right => self.right_status_items.push(view),
        }
        cx.notify();
    }

    pub fn add_floating_view(&mut self, view: AnyView, cx: &mut Context<Self>) {
        self.floating_views.push(view);
        cx.notify();
    }

    pub fn remove_floating_view(&mut self, view_id: EntityId, cx: &mut Context<Self>) {
        self.floating_views
            .retain(|view| view.entity_id() != view_id);
        cx.notify();
    }
}
