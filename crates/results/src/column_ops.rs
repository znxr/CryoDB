use ui::prelude::*;

use crate::{
    ResultsView,
    clipboard::{self, COPY_CAP, copy_to_clipboard},
    columns::{self, MIN_WIDTH, SortDirection},
    format::{self, thousands},
    selection::{CellPos, Selection},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RowFormat {
    Tsv,
    Json,
    Csv,
    Insert,
}

pub(crate) struct CellInfo {
    pub data: usize,
    pub data_row: usize,
    pub row: usize,
    pub column: SharedString,
    pub value: Option<SharedString>,
}

pub(crate) struct ColumnInfo {
    pub data: usize,
    pub name: SharedString,
    pub sort: Option<SortDirection>,
    pub pinned: bool,
    pub hidden: usize,
    pub can_hide: bool,
}

impl ResultsView {
    pub(crate) fn column_info(&self, display: usize) -> Option<ColumnInfo> {
        let layout = self.layout.as_ref()?;
        let data = layout.data_column(display)?;
        let column = self.result.as_ref()?.columns().get(data)?;
        Some(ColumnInfo {
            data,
            name: SharedString::from(column.name.to_string()),
            sort: layout
                .sort
                .filter(|(col, _)| *col == data)
                .map(|(_, direction)| direction),
            pinned: layout.is_pinned(data),
            hidden: layout.hidden_count(),
            can_hide: layout.visible.len() > 1,
        })
    }

    pub(crate) fn cell_info(&self, row: usize, col: usize) -> Option<CellInfo> {
        let result = self.result.as_ref()?;
        let layout = self.layout.as_ref()?;
        let data = layout.data_column(col)?;
        let column = result.columns().get(data)?;
        let data_row = self.data_row(row);
        let value = format::plain(result.value(data_row, data));
        Some(CellInfo {
            data,
            data_row,
            row: self.absolute_row(data_row),
            column: SharedString::from(column.name.to_string()),
            value: value.map(SharedString::from),
        })
    }

    pub(crate) fn set_sort(
        &mut self,
        column: usize,
        direction: Option<SortDirection>,
        cx: &mut Context<Self>,
    ) {
        if let Some(layout) = self.layout.as_mut() {
            layout.sort = direction.map(|direction| (column, direction));
        }
        self.apply_view_query(cx);
    }

    pub(crate) fn cycle_sort(&mut self, column: usize, cx: &mut Context<Self>) {
        let current = self
            .layout
            .as_ref()
            .and_then(|layout| layout.sort)
            .filter(|(col, _)| *col == column)
            .map(|(_, direction)| direction);
        let next = match current {
            None => Some(SortDirection::Ascending),
            Some(SortDirection::Ascending) => Some(SortDirection::Descending),
            Some(SortDirection::Descending) => None,
        };
        self.set_sort(column, next, cx);
    }

    pub(crate) fn hide_column(&mut self, column: usize, cx: &mut Context<Self>) {
        if self
            .layout
            .as_mut()
            .is_some_and(|layout| layout.hide(column))
        {
            self.set_selection(None, cx);
        }
    }

    pub(crate) fn show_all_columns(&mut self, cx: &mut Context<Self>) {
        if let Some(layout) = self.layout.as_mut() {
            layout.show_all();
        }
        self.set_selection(None, cx);
    }

    pub(crate) fn toggle_pin(&mut self, column: usize, cx: &mut Context<Self>) {
        if let Some(layout) = self.layout.as_mut() {
            layout.toggle_pin(column);
        }
        self.set_selection(None, cx);
    }

    pub(crate) fn auto_fit(&mut self, column: usize, cx: &mut Context<Self>) {
        let Some(result) = self.result.clone() else {
            return;
        };
        let width = columns::fit_width(result.as_ref(), column);
        if let Some(slot) = self
            .layout
            .as_mut()
            .and_then(|layout| layout.widths.get_mut(column))
        {
            *slot = width;
        }
        cx.notify();
    }

    pub(crate) fn auto_fit_all(&mut self, cx: &mut Context<Self>) {
        let Some(result) = self.result.clone() else {
            return;
        };
        if let Some(layout) = self.layout.as_mut() {
            for (ix, width) in layout.widths.iter_mut().enumerate() {
                *width = columns::fit_width(result.as_ref(), ix);
            }
        }
        cx.notify();
    }

    pub(crate) fn resize_column(&mut self, display: usize, offset: Pixels, cx: &mut Context<Self>) {
        let Some(layout) = self.layout.as_mut() else {
            return;
        };
        let scale = cx.theme().fonts.mono_scale();
        let left = layout.left_of(display, scale);
        let Some(column) = layout.data_column(display) else {
            return;
        };
        if let Some(width) = layout.widths.get_mut(column) {
            *width = ((offset - left) / scale).max(MIN_WIDTH);
            cx.notify();
        }
    }

    pub(crate) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let (Some(result), Some(layout), Some(selection)) = (
            self.result.as_ref(),
            self.layout.as_ref(),
            self.selection.as_ref(),
        ) else {
            return;
        };
        let copied = clipboard::tsv(result.as_ref(), layout, &self.rows(), selection);
        if copied.cells < copied.total {
            session::notify(
                cx,
                domain::NotificationLevel::Warning,
                t("Copy truncated"),
                format!(
                    "Only the first {} of {} cells were copied.",
                    thousands(COPY_CAP),
                    thousands(copied.total)
                ),
            );
        }
        copy_to_clipboard(cx, copied.text);
    }

    pub(crate) fn copy_row(&mut self, row: usize, format: RowFormat, cx: &mut Context<Self>) {
        let (Some(result), Some(layout)) = (self.result.as_ref(), self.layout.as_ref()) else {
            return;
        };
        let driver = self.driver(cx).map(|(_, driver)| driver);
        let rows = self.rows();
        let data_row = rows.data_row(row);
        let result = result.as_ref();
        let cols = &layout.visible;
        let text = match format {
            RowFormat::Tsv => {
                let selection = Selection::new(
                    CellPos::new(row, 0),
                    CellPos::new(row, cols.len().saturating_sub(1)),
                );
                clipboard::tsv(result, layout, &rows, &selection).text
            }
            RowFormat::Json => clipboard::row_json(result, cols, data_row),
            RowFormat::Csv => clipboard::row_csv(result, cols, data_row),
            RowFormat::Insert => clipboard::row_insert(result, cols, data_row, driver),
        };
        copy_to_clipboard(cx, text);
    }
}
