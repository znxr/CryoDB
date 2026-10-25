use std::cell::Cell;

use gpui::{EntityId, ScrollHandle, Subscription};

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

    pub fn active_handle(&self) -> Option<&dyn ItemHandle> {
        self.items.get(self.active).map(|item| item.handle.as_ref())
    }
}
