use std::{cell::Cell, collections::HashSet, rc::Rc};

use gpui::{EntityId, ScrollHandle, Subscription, px};

use crate::ItemHandle;

pub(crate) struct PaneItem {
    pub handle: Box<dyn ItemHandle>,
    pub _subscriptions: [Subscription; 2],
}

#[derive(Default)]
pub(crate) struct Pane {
    pub items: Vec<PaneItem>,
    pub active: usize,
    pub tab_scroll: ScrollHandle,
    pub revealed_tab: Cell<Option<EntityId>>,
    pub pinned: HashSet<EntityId>,
    pub hidden_tabs: Rc<Cell<usize>>,
}

pub(crate) fn hidden_tabs(scroll: &ScrollHandle) -> usize {
    if scroll.max_offset().width <= px(0.5) {
        return 0;
    }
    let view = scroll.bounds();
    let mut hidden = 0;
    let mut ix = 0;
    while let Some(bounds) = scroll.bounds_for_item(ix) {
        if bounds.left() < view.left() - px(1.) || bounds.right() > view.right() + px(1.) {
            hidden += 1;
        }
        ix += 1;
    }
    hidden
}

impl Pane {
    pub fn position(&self, id: EntityId) -> Option<usize> {
        self.items
            .iter()
            .position(|item| item.handle.item_id() == id)
    }

    pub fn reveal_active_tab(&self, visible_ix: usize) {
        let active = self.active_handle().map(|item| item.item_id());
        if active != self.revealed_tab.get() {
            self.revealed_tab.set(active);
            self.tab_scroll.scroll_to_item(visible_ix);
        }
    }

    pub fn pinned_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| self.pinned.contains(&item.handle.item_id()))
            .count()
    }

    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        if from >= self.items.len() {
            return false;
        }
        let id = self.items[from].handle.item_id();
        let pinned = self.pinned.contains(&id);
        let boundary = self.pinned_count();
        let to = if pinned {
            to.min(boundary.saturating_sub(1))
        } else {
            to.clamp(boundary, self.items.len().saturating_sub(1))
        };
        if from == to {
            return false;
        }
        let active = self.active_handle().map(|item| item.item_id());
        let item = self.items.remove(from);
        self.items.insert(to, item);
        if let Some(index) = active.and_then(|id| self.position(id)) {
            self.active = index;
        }
        true
    }

    pub fn drop_index(&self, from: usize, target: usize, after: bool) -> Option<usize> {
        let id = self.items.get(from)?.handle.item_id();
        let mut to = target + usize::from(after);
        if to > from {
            to -= 1;
        }
        let boundary = self.pinned_count();
        let allowed = if self.pinned.contains(&id) {
            to < boundary
        } else {
            to >= boundary && to < self.items.len()
        };
        (allowed && to != from).then_some(to)
    }

    pub fn set_pinned(&mut self, id: EntityId, pinned: bool) {
        let Some(from) = self.position(id) else {
            return;
        };
        if pinned == self.pinned.contains(&id) {
            return;
        }
        let active = self.active_handle().map(|item| item.item_id());
        let item = self.items.remove(from);
        if pinned {
            self.pinned.insert(id);
        } else {
            self.pinned.remove(&id);
        }
        let to = self.pinned_count();
        self.items.insert(to, item);
        if let Some(index) = active.and_then(|id| self.position(id)) {
            self.active = index;
        }
    }

    pub fn active_handle(&self) -> Option<&dyn ItemHandle> {
        self.items.get(self.active).map(|item| item.handle.as_ref())
    }
}
