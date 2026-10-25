use gpui::{ClipboardItem, WeakEntity};
use ui::prelude::*;

use crate::{
    ResultsView,
    column_ops::{RowFormat, read_only},
    columns::SortDirection,
    filters::FilterOp,
    format::thousands,
};

type View = WeakEntity<ResultsView>;

fn act(
    view: &View,
    f: impl Fn(&mut ResultsView, &mut Context<ResultsView>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let view = view.clone();
    move |_, cx| {
        view.update(cx, |this, cx| f(this, cx)).ok();
    }
}

fn copy_formats(menu: ContextMenu, view: &View, row: usize) -> ContextMenu {
    menu.entry(
        "Copy row as JSON",
        Some(IconName::Braces),
        act(view, move |this, cx| {
            this.copy_row(row, RowFormat::Json, cx)
        }),
    )
    .entry(
        "Copy row as CSV",
        Some(IconName::FileText),
        act(view, move |this, cx| this.copy_row(row, RowFormat::Csv, cx)),
    )
    .entry(
        "Copy as SQL INSERT",
        Some(IconName::Database),
        act(view, move |this, cx| {
            this.copy_row(row, RowFormat::Insert, cx)
        }),
    )
}

pub(crate) fn cell_menu(
    view: View,
    row: usize,
    col: usize,
) -> impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static {
    move |menu, _, cx| {
        let Some(entity) = view.upgrade() else {
            return menu;
        };
        entity.update(cx, |this, cx| this.ensure_selected(row, col, cx));
        let Some(info) = entity.read(cx).cell_info(row, col) else {
            return menu;
        };
        let column = info.data;
        let value = info.value.clone();
        let op = if value.is_some() {
            FilterOp::Eq
        } else {
            FilterOp::IsNull
        };
        let menu = menu
            .header(format!("{} · row {}", info.column, thousands(info.row + 1)))
            .item(
                ContextMenuItem::new("Copy")
                    .icon(IconName::Copy)
                    .key("Ctrl C")
                    .on_click(act(&view, |this, cx| this.copy_selection(cx))),
            );
        copy_formats(menu, &view, row)
            .separator()
            .entry(
                "Filter by this value",
                Some(IconName::ListFilter),
                act(&view, move |this, cx| {
                    this.add_filter(column, op, value.clone(), cx);
                }),
            )
            .separator()
            .item(
                ContextMenuItem::new("Set to NULL")
                    .icon(IconName::XCircle)
                    .danger()
                    .on_click(|_, cx| read_only(cx)),
            )
            .item(
                ContextMenuItem::new("Delete row")
                    .icon(IconName::Trash)
                    .danger()
                    .key("Del")
                    .on_click(|_, cx| read_only(cx)),
            )
    }
}

pub(crate) fn row_menu(
    view: View,
    row: usize,
) -> impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static {
    move |menu, _, cx| {
        let Some(entity) = view.upgrade() else {
            return menu;
        };
        entity.update(cx, |this, cx| {
            if !this
                .selection
                .as_ref()
                .is_some_and(|selection| selection.row_selected(row))
            {
                this.select_row(row, cx);
            }
        });
        let data_row = entity.read(cx).data_row(row);
        let menu = menu
            .header(format!("Row {}", thousands(data_row + 1)))
            .entry(
                "Select row",
                Some(IconName::List),
                act(&view, move |this, cx| this.select_row(row, cx)),
            )
            .entry(
                "Copy row",
                Some(IconName::Copy),
                act(&view, move |this, cx| {
                    this.copy_row(row, RowFormat::Tsv, cx)
                }),
            );
        copy_formats(menu, &view, row).separator().item(
            ContextMenuItem::new("Delete row")
                .icon(IconName::Trash)
                .danger()
                .on_click(|_, cx| read_only(cx)),
        )
    }
}

pub(crate) fn header_menu(
    view: View,
    display: usize,
) -> impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static {
    move |menu, _, cx| {
        let Some(info) = view
            .upgrade()
            .and_then(|entity| entity.read(cx).column_info(display))
        else {
            return menu;
        };
        let data = info.data;
        let name = info.name.clone();
        let filter_view = view.clone();
        let menu = menu
            .header(info.name.clone())
            .item(
                ContextMenuItem::new("Sort ascending")
                    .icon(IconName::SortAsc)
                    .checked(info.sort == Some(SortDirection::Ascending))
                    .on_click(act(&view, move |this, cx| {
                        this.set_sort(data, Some(SortDirection::Ascending), cx)
                    })),
            )
            .item(
                ContextMenuItem::new("Sort descending")
                    .icon(IconName::SortDesc)
                    .checked(info.sort == Some(SortDirection::Descending))
                    .on_click(act(&view, move |this, cx| {
                        this.set_sort(data, Some(SortDirection::Descending), cx)
                    })),
            );
        let menu = if info.sort.is_some() {
            menu.entry(
                "Clear sort",
                Some(IconName::ArrowUpDown),
                act(&view, move |this, cx| this.set_sort(data, None, cx)),
            )
        } else {
            menu
        };
        menu.separator()
            .entry(
                "Hide column",
                Some(IconName::EyeOff),
                act(&view, move |this, cx| this.hide_column(data, cx)),
            )
            .item(
                ContextMenuItem::new("Show all columns")
                    .icon(IconName::Eye)
                    .detail(format!("{} hidden", info.hidden))
                    .disabled(info.hidden == 0)
                    .on_click(act(&view, |this, cx| this.show_all_columns(cx))),
            )
            .entry(
                "Auto-fit width",
                Some(IconName::Columns2),
                act(&view, move |this, cx| this.auto_fit(data, cx)),
            )
            .item(
                ContextMenuItem::new("Freeze column")
                    .icon(IconName::Pin)
                    .checked(info.frozen)
                    .on_click(act(&view, move |this, cx| this.toggle_freeze(data, cx))),
            )
            .separator()
            .entry(
                "Filter by this column…",
                Some(IconName::ListFilter),
                move |window, cx| {
                    filter_view
                        .update(cx, |this, cx| this.add_filter_and_edit(data, window, cx))
                        .ok();
                },
            )
            .entry("Copy column name", Some(IconName::Copy), move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(name.to_string()));
                session::notify(
                    cx,
                    domain::NotificationLevel::Success,
                    "Copied to clipboard",
                    format!("Column name \"{name}\" copied."),
                );
            })
    }
}

pub(crate) fn corner_menu(
    view: View,
) -> impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static {
    move |menu, _, _| {
        menu.header("Grid")
            .item(
                ContextMenuItem::new("Select all")
                    .icon(IconName::Table)
                    .key("Ctrl A")
                    .on_click(act(&view, |this, cx| this.select_all(cx))),
            )
            .item(
                ContextMenuItem::new("Clear selection")
                    .icon(IconName::Close)
                    .key("Esc")
                    .on_click(act(&view, |this, cx| this.clear_selection(cx))),
            )
            .separator()
            .entry(
                "Show all columns",
                Some(IconName::Eye),
                act(&view, |this, cx| this.show_all_columns(cx)),
            )
            .entry(
                "Auto-fit all columns",
                Some(IconName::Columns2),
                act(&view, |this, cx| this.auto_fit_all(cx)),
            )
    }
}
