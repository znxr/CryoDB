use std::{ops::Range, sync::Arc};

use gpui::{ScrollStrategy, UniformListScrollHandle};
use ui::prelude::*;

use crate::ResultsView;

pub(crate) const PAGE_SIZES: [usize; 4] = [100, 500, 1000, 5000];
pub(crate) const DEFAULT_PAGE_SIZE: usize = PAGE_SIZES[1];

#[derive(Clone, Debug, Default)]
pub(crate) struct RowView {
    order: Option<Arc<[u32]>>,
    pub start: usize,
    pub len: usize,
}

impl RowView {
    pub fn all(len: usize) -> Self {
        Self {
            order: None,
            start: 0,
            len,
        }
    }

    pub fn data_row(&self, visible: usize) -> usize {
        let ix = self.start + visible;
        match self.order.as_ref() {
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
        match self.order.as_ref() {
            Some(rows) => rows.len(),
            None => self.source_rows(),
        }
    }

    pub(crate) fn is_filtered(&self) -> bool {
        self.order.is_some() && !self.filters.is_empty()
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

    fn row_view(&self, range: Range<usize>) -> RowView {
        RowView {
            order: self.order.clone(),
            start: range.start,
            len: range.len(),
        }
    }

    pub(crate) fn rows(&self) -> RowView {
        self.row_view(self.page_range())
    }

    pub(crate) fn all_rows(&self) -> RowView {
        self.row_view(0..self.filtered_rows())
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
