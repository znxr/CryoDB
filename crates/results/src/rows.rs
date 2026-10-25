use std::{ops::Range, sync::Arc};

use gpui::{ScrollStrategy, UniformListScrollHandle};
use ui::prelude::*;

use crate::ResultsView;

pub(crate) const PAGE_SIZES: [usize; 4] = [100, 500, 1000, 5000];

#[derive(Clone, Debug, Default)]
pub(crate) struct RowView {
    filtered: Option<Arc<[u32]>>,
    descending: bool,
    pub total: usize,
    pub start: usize,
    pub len: usize,
}

impl RowView {
    pub fn data_row(&self, visible: usize) -> usize {
        let ordered = self.start + visible;
        let ix = if self.descending {
            self.total.saturating_sub(ordered + 1)
        } else {
            ordered
        };
        match self.filtered.as_ref() {
            Some(rows) => rows.get(ix).map_or(ix, |row| *row as usize),
            None => ix,
        }
    }
}

impl ResultsView {
    pub(crate) fn source_rows(&self) -> usize {
        self.result.as_ref().map_or(0, |result| result.row_count())
    }

    pub(crate) fn filtered_rows(&self) -> usize {
        match self.filtered.as_ref() {
            Some(rows) => rows.len(),
            None => self.source_rows(),
        }
    }

    pub(crate) fn is_filtered(&self) -> bool {
        self.filtered.is_some()
    }

    pub(crate) fn page_count(&self) -> usize {
        match self.page_size {
            Some(size) => self.filtered_rows().div_ceil(size.max(1)).max(1),
            None => 1,
        }
    }

    pub(crate) fn page_range(&self) -> Range<usize> {
        let total = self.filtered_rows();
        match self.page_size {
            Some(size) => {
                let start = self.page.saturating_mul(size).min(total);
                start..start.saturating_add(size).min(total)
            }
            None => 0..total,
        }
    }

    pub(crate) fn rows(&self) -> RowView {
        let range = self.page_range();
        RowView {
            filtered: self.filtered.clone(),
            descending: self
                .layout
                .as_ref()
                .is_some_and(|layout| layout.descending()),
            total: self.filtered_rows(),
            start: range.start,
            len: range.len(),
        }
    }

    pub(crate) fn data_row(&self, visible: usize) -> usize {
        self.rows().data_row(visible)
    }

    pub(crate) fn reset_view(&mut self, cx: &mut Context<Self>) {
        self.page = self.page.min(self.page_count() - 1);
        self.selection = None;
        self.dragging = None;
        self.summary = None;
        self.scroll = UniformListScrollHandle::new();
        cx.notify();
    }

    pub(crate) fn set_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let page = page.min(self.page_count() - 1);
        if page == self.page {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
            return;
        }
        self.page = page;
        self.reset_view(cx);
    }

    pub(crate) fn set_page_size(&mut self, size: Option<usize>, cx: &mut Context<Self>) {
        let first = self.page_range().start;
        self.page_size = size.map(|size| size.max(1));
        self.page = self.page_size.map_or(0, |size| first / size);
        self.reset_view(cx);
        if self.page_size.is_none() && first > 0 {
            self.scroll.scroll_to_item(first, ScrollStrategy::Top);
        }
    }
}
