use domain::NotificationLevel;
use gpui::ClipboardItem;
use ui::prelude::*;

use crate::{
    ResultsView,
    clipboard::{self, COPY_CAP},
    columns::{self, MIN_WIDTH, SortDirection},
    format::thousands,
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
    pub row: usize,
    pub column: SharedString,
    pub value: Option<SharedString>,
}

pub(crate) struct ColumnInfo {
    pub data: usize,
    pub name: SharedString,
    pub sort: Option<SortDirection>,
    pub frozen: bool,
    pub hidden: usize,
}

pub(crate) fn read_only(cx: &mut App) {
    session::notify(
        cx,
        NotificationLevel::Warning,
        "Result set is read-only",
        "Open the table in the data editor to change or delete rows.",
    );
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
            frozen: layout.frozen.get(data).copied().unwrap_or(false),
            hidden: layout.hidden_count(),
        })
    }

    pub(crate) fn cell_info(&self, row: usize, col: usize) -> Option<CellInfo> {
        let result = self.result.as_ref()?;
        let layout = self.layout.as_ref()?;
        let data = layout.data_column(col)?;
        let column = result.columns().get(data)?;
        let data_row = self.data_row(row);
        let value = crate::format::plain(result.value(data_row, data));
        Some(CellInfo {
            data,
            row: data_row,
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
        self.page = 0;
        self.reset_view(cx);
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
        let hidden = self
            .layout
            .as_mut()
            .is_some_and(|layout| layout.hide(column));
        if hidden {
            self.set_selection(None, cx);
        } else {
            session::notify(
                cx,
                NotificationLevel::Info,
                "Column kept visible",
                "At least one column must stay visible.",
            );
        }
    }

    pub(crate) fn show_all_columns(&mut self, cx: &mut Context<Self>) {
        if let Some(layout) = self.layout.as_mut() {
            layout.show_all();
        }
        self.set_selection(None, cx);
    }

    pub(crate) fn toggle_freeze(&mut self, column: usize, cx: &mut Context<Self>) {
        if let Some(frozen) = self
            .layout
            .as_mut()
            .and_then(|layout| layout.frozen.get_mut(column))
        {
            *frozen = !*frozen;
        }
        cx.notify();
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
        let left = layout.left_of(display);
        let Some(column) = layout.data_column(display) else {
            return;
        };
        if let Some(width) = layout.widths.get_mut(column) {
            *width = (offset - left).max(MIN_WIDTH);
            cx.notify();
        }
    }

    pub(crate) fn copy_text(&self, text: String, title: &str, body: String, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        session::notify(cx, NotificationLevel::Success, title.to_owned(), body);
    }

    pub(crate) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let (Some(result), Some(layout), Some(selection)) = (
            self.result.as_ref(),
            self.layout.as_ref(),
            self.selection.as_ref(),
        ) else {
            session::notify(
                cx,
                NotificationLevel::Info,
                "Nothing selected",
                "Click a cell, a row number or a column header first.",
            );
            return;
        };
        let copied = clipboard::tsv(result.as_ref(), layout, &self.rows(), selection);
        let body = if copied.cells < copied.total {
            format!(
                "Copied the first {} of {} cells (limit {}).",
                thousands(copied.cells),
                thousands(copied.total),
                thousands(COPY_CAP)
            )
        } else {
            format!("{} cells copied as TSV.", thousands(copied.cells))
        };
        self.copy_text(copied.text, "Copied to clipboard", body, cx);
    }

    pub(crate) fn copy_row(&mut self, row: usize, format: RowFormat, cx: &mut Context<Self>) {
        let (Some(result), Some(layout)) = (self.result.as_ref(), self.layout.as_ref()) else {
            return;
        };
        let rows = self.rows();
        let data_row = rows.data_row(row);
        let (text, label) = match format {
            RowFormat::Tsv => {
                let selection = crate::selection::Selection::new(
                    crate::selection::CellPos::new(row, 0),
                    crate::selection::CellPos::new(row, layout.visible.len().saturating_sub(1)),
                );
                (
                    clipboard::tsv(result.as_ref(), layout, &rows, &selection).text,
                    "TSV",
                )
            }
            RowFormat::Json => (
                clipboard::row_json(result.as_ref(), layout, data_row),
                "JSON",
            ),
            RowFormat::Csv => (clipboard::row_csv(result.as_ref(), layout, data_row), "CSV"),
            RowFormat::Insert => (
                clipboard::row_insert(result.as_ref(), layout, data_row),
                "SQL INSERT",
            ),
        };
        let body = format!("Row {} copied as {label}.", thousands(data_row + 1));
        self.copy_text(text, "Copied to clipboard", body, cx);
    }
}
