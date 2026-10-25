use gpui::{Modifiers, MouseButton, MouseMoveEvent};
use ui::prelude::*;

use crate::{
    ResultsView, aggregate,
    selection::{CellPos, DragMode, Selection},
};

fn toggles(modifiers: &Modifiers) -> bool {
    modifiers.control || modifiers.platform
}

impl ResultsView {
    pub(crate) fn dims(&self) -> Option<(usize, usize)> {
        self.result.as_ref()?;
        let rows = self.page_range().len();
        let cols = self.layout.as_ref()?.visible.len();
        (rows > 0 && cols > 0).then_some((rows, cols))
    }

    pub(crate) fn refresh_summary(&mut self) {
        self.summary = match (
            self.result.as_ref(),
            self.layout.as_ref(),
            self.selection.as_ref(),
        ) {
            (Some(result), Some(layout), Some(selection)) => Some(aggregate::summarize(
                result.as_ref(),
                layout,
                &self.rows(),
                selection,
            )),
            _ => None,
        };
    }

    pub(crate) fn set_selection(&mut self, selection: Option<Selection>, cx: &mut Context<Self>) {
        self.selection = selection;
        self.refresh_summary();
        cx.notify();
    }

    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some((rows, cols)) = self.dims() else {
            return;
        };
        self.set_selection(
            Some(Selection::new(
                CellPos::new(0, 0),
                CellPos::new(rows - 1, cols - 1),
            )),
            cx,
        );
    }

    pub(crate) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.dragging = None;
        self.set_selection(None, cx);
    }

    pub(crate) fn select_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some((_, cols)) = self.dims() else {
            return;
        };
        self.set_selection(
            Some(Selection::new(
                CellPos::new(row, 0),
                CellPos::new(row, cols - 1),
            )),
            cx,
        );
    }

    pub(crate) fn ensure_selected(&mut self, row: usize, col: usize, cx: &mut Context<Self>) {
        if !self
            .selection
            .as_ref()
            .is_some_and(|selection| selection.contains(row, col))
        {
            self.set_selection(Some(Selection::cell(CellPos::new(row, col))), cx);
        }
    }

    pub(crate) fn cell_mouse_down(
        &mut self,
        row: usize,
        col: usize,
        modifiers: &Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        let pos = CellPos::new(row, col);
        let selection = match self.selection.take() {
            Some(mut selection) if modifiers.shift => {
                selection.head = pos;
                selection
            }
            Some(mut selection) if toggles(modifiers) => {
                selection.toggle_row(row);
                selection
            }
            _ => Selection::cell(pos),
        };
        self.dragging = (!toggles(modifiers)).then_some(DragMode::Cells);
        self.set_selection(Some(selection), cx);
    }

    pub(crate) fn row_mouse_down(
        &mut self,
        row: usize,
        modifiers: &Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        let Some((_, cols)) = self.dims() else {
            return;
        };
        let head = CellPos::new(row, cols - 1);
        let selection = match self.selection.take() {
            Some(mut selection) if modifiers.shift => {
                selection.active.col = 0;
                selection.head = head;
                selection
            }
            Some(mut selection) if toggles(modifiers) => {
                selection.toggle_row(row);
                selection
            }
            _ => Selection::new(CellPos::new(row, 0), head),
        };
        self.dragging = (!toggles(modifiers)).then_some(DragMode::Rows);
        self.set_selection(Some(selection), cx);
    }

    pub(crate) fn column_mouse_down(
        &mut self,
        col: usize,
        modifiers: &Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        let Some((rows, _)) = self.dims() else {
            return;
        };
        let anchor = match self.selection.as_ref() {
            Some(selection) if modifiers.shift => selection.active.col,
            _ => col,
        };
        self.dragging = None;
        self.set_selection(
            Some(Selection::new(
                CellPos::new(0, anchor),
                CellPos::new(rows - 1, col),
            )),
            cx,
        );
    }

    pub(crate) fn drag_over(
        &mut self,
        row: usize,
        col: Option<usize>,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(mode) = self.dragging else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = None;
            return;
        }
        let Some((_, cols)) = self.dims() else {
            return;
        };
        let Some(selection) = self.selection.as_mut() else {
            return;
        };
        let head = match mode {
            DragMode::Cells => CellPos::new(row, col.unwrap_or(selection.head.col)),
            DragMode::Rows => CellPos::new(row, cols - 1),
        };
        if selection.head != head {
            selection.head = head;
            self.refresh_summary();
            cx.notify();
        }
    }
}
