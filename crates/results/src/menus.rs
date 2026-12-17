use gpui::WeakEntity;
use session::CellInput;
use ui::prelude::*;

use crate::{
    ResultsView,
    clipboard::copy_to_clipboard,
    column_ops::RowFormat,
    columns::{ColumnLayout, SortDirection},
    filters::FilterOp,
    format::thousands,
};

type View = WeakEntity<ResultsView>;

const READ_ONLY: &str = "Read-only";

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
        t("Copy row as JSON"),
        Some(IconName::Braces),
        act(view, move |this, cx| {
            this.copy_row(row, RowFormat::Json, cx)
        }),
    )
    .entry(
        t("Copy row as CSV"),
        Some(IconName::FileText),
        act(view, move |this, cx| this.copy_row(row, RowFormat::Csv, cx)),
    )
    .entry(
        t("Copy row as SQL INSERT"),
        Some(IconName::Database),
        act(view, move |this, cx| {
            this.copy_row(row, RowFormat::Insert, cx)
        }),
    )
}

fn read_only_item(label: &'static str, icon: IconName) -> ContextMenuItem {
    ContextMenuItem::new(label)
        .icon(icon)
        .detail(t(READ_ONLY))
        .disabled(true)
}

struct EditMenu {
    ready: bool,
    column: bool,
    nullable: bool,
    defaults: bool,
    changed: bool,
    deleted: bool,
}

fn edit_menu(view: &ResultsView, data_col: Option<usize>) -> EditMenu {
    let source = view.ready_source();
    EditMenu {
        ready: source.is_some(),
        column: data_col
            .is_some_and(|col| source.as_ref().is_some_and(|source| source.can_edit(col))),
        nullable: data_col
            .is_some_and(|col| source.as_ref().is_some_and(|source| source.can_null(col))),
        defaults: source.as_ref().is_some_and(|source| source.can_default()),
        changed: view.selection_has_changes(),
        deleted: view.selection_deleted(),
    }
}

fn delete_item(view: &View, state: &EditMenu) -> ContextMenuItem {
    let (label, icon) = if state.deleted {
        (t("Restore row"), IconName::RotateCcw)
    } else {
        (t("Delete row"), IconName::Trash)
    };
    ContextMenuItem::new(label)
        .icon(icon)
        .key("Del")
        .on_click(act(view, |this, cx| this.toggle_delete_rows(cx)))
}

fn row_items(menu: ContextMenu, view: &View, cx: &App) -> ContextMenu {
    let add = view.clone();
    let duplicate = view.clone();
    menu.item(
        ContextMenuItem::new(t("Add row"))
            .icon(IconName::Plus)
            .key(t("Insert"))
            .on_click(move |window, cx| {
                add.update(cx, |this, cx| this.add_row(window, cx)).ok();
            }),
    )
    .item(
        ContextMenuItem::new(t("Duplicate row"))
            .icon(IconName::Copy)
            .key(ui::action_key(&actions::grid::DuplicateRows, cx).unwrap_or_default())
            .on_click(move |window, cx| {
                duplicate
                    .update(cx, |this, cx| this.duplicate_rows(window, cx))
                    .ok();
            }),
    )
}

fn revert_item(view: &View, state: &EditMenu) -> ContextMenuItem {
    ContextMenuItem::new(t("Revert changes"))
        .icon(IconName::RotateCcw)
        .disabled(!state.changed)
        .on_click(act(view, |this, cx| this.revert_selection(cx)))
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
        let (op, exclude) = if value.is_some() {
            (FilterOp::Eq, FilterOp::Ne)
        } else {
            (FilterOp::IsNull, FilterOp::IsNotNull)
        };
        let exclude_value = value.clone();
        let filter_column = view.clone();
        let data_row = info.data_row;
        let (vector, similar) = {
            let view = entity.read(cx);
            (
                view.can_inspect(data_row, column, cx),
                view.can_find_similar(data_row, column, cx),
            )
        };
        let inspect_view = view.clone();
        let similar_view = view.clone();
        let menu = menu
            .header(ui::tf(
                "{} · row {}",
                &[&info.column, &thousands(info.row + 1)],
            ))
            .item(
                ContextMenuItem::new(t("Copy"))
                    .icon(IconName::Copy)
                    .key(ui::action_key(&actions::grid::CopySelection, cx).unwrap_or_default())
                    .on_click(act(&view, |this, cx| this.copy_selection(cx))),
            );
        let menu = copy_formats(menu, &view, row);
        let viewer_view = view.clone();
        let menu = menu.item(
            ContextMenuItem::new(t("View value…"))
                .icon(IconName::Maximize2)
                .key(ui::action_key(&actions::grid::ViewCell, cx).unwrap_or_default())
                .on_click(move |window, cx| {
                    if let Some(view) = viewer_view.upgrade() {
                        crate::cell_viewer::view_cell(&view, data_row, column, true, window, cx);
                    }
                }),
        );
        let menu = if vector {
            menu.separator()
                .entry(
                    t("Inspect vector…"),
                    Some(IconName::BarChart),
                    move |window, cx| {
                        if let Some(view) = inspect_view.upgrade() {
                            crate::vectors::inspect_vector(&view, data_row, column, window, cx);
                        }
                    },
                )
                .item(
                    ContextMenuItem::new(t("Find similar rows"))
                        .icon(IconName::Search)
                        .disabled(!similar)
                        .on_click(move |window, cx| {
                            if let Some(view) = similar_view.upgrade() {
                                crate::vectors::find_similar(&view, data_row, column, window, cx);
                            }
                        }),
                )
        } else {
            menu
        };
        let follow = entity
            .read(cx)
            .follow_target(column)
            .filter(|_| info.value.is_some());
        let menu = match follow {
            Some(target) => {
                let follow_view = view.clone();
                menu.separator().item(
                    ContextMenuItem::new(format!(
                        "{} {}",
                        t("Open referenced row in"),
                        target.label()
                    ))
                    .icon(IconName::ArrowUpRight)
                    .key(ui::action_key(&actions::grid::OpenReferencedRow, cx).unwrap_or_default())
                    .on_click(move |window, cx| {
                        let action = follow_view.upgrade().and_then(|view| {
                            view.read(cx).foreign_key_action(data_row, column, cx)
                        });
                        if let Some(action) = action {
                            window.dispatch_action(Box::new(action), cx);
                        }
                    }),
                )
            }
            None => menu,
        };
        let menu = menu
            .separator()
            .entry(
                t("Filter by this value"),
                Some(IconName::Filter),
                act(&view, move |this, cx| {
                    this.add_filter(column, op, value.clone(), cx);
                }),
            )
            .entry(
                t("Exclude this value"),
                Some(IconName::FilterX),
                act(&view, move |this, cx| {
                    this.add_filter(column, exclude, exclude_value.clone(), cx);
                }),
            )
            .entry(
                ui::tf("Filter {}…", &[&info.column]),
                Some(IconName::ListFilter),
                move |window, cx| {
                    filter_column
                        .update(cx, |this, cx| this.add_filter_and_edit(column, window, cx))
                        .ok();
                },
            )
            .separator();
        let state = edit_menu(entity.read(cx), Some(column));
        if !state.ready {
            return menu
                .item(read_only_item(t("Edit cell"), IconName::Pencil))
                .item(read_only_item(t("Delete row"), IconName::Trash));
        }
        let edit_view = view.clone();
        let cell_editable = state.column && !state.deleted;
        let menu = menu
            .item(
                ContextMenuItem::new(t("Edit cell"))
                    .icon(IconName::Pencil)
                    .key("Enter")
                    .disabled(!cell_editable)
                    .on_click(move |window, cx| {
                        edit_view
                            .update(cx, |this, cx| this.start_edit(row, col, None, window, cx))
                            .ok();
                    }),
            )
            .item(
                ContextMenuItem::new(t("Set to NULL"))
                    .icon(IconName::XCircle)
                    .key(t("Shift Del"))
                    .disabled(!cell_editable || !state.nullable)
                    .on_click(act(&view, |this, cx| {
                        this.set_selection_input(CellInput::Null, cx)
                    })),
            );
        let menu = if state.defaults {
            menu.item(
                ContextMenuItem::new(t("Set to DEFAULT"))
                    .icon(IconName::RotateCcw)
                    .disabled(!cell_editable)
                    .on_click(act(&view, |this, cx| {
                        this.set_selection_input(CellInput::Default, cx)
                    })),
            )
        } else {
            menu
        };
        row_items(menu.item(revert_item(&view, &state)).separator(), &view, cx)
            .item(delete_item(&view, &state))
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
            .header(ui::tf(
                "Row {}",
                &[&thousands(entity.read(cx).absolute_row(data_row) + 1)],
            ))
            .entry(
                t("Copy row"),
                Some(IconName::Copy),
                act(&view, move |this, cx| {
                    this.copy_row(row, RowFormat::Tsv, cx)
                }),
            );
        let menu = copy_formats(menu, &view, row).separator();
        let state = edit_menu(entity.read(cx), None);
        if !state.ready {
            return menu.item(read_only_item(t("Delete row"), IconName::Trash));
        }
        row_items(menu.item(revert_item(&view, &state)), &view, cx).item(delete_item(&view, &state))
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
                ContextMenuItem::new(t("Sort ascending"))
                    .icon(IconName::SortAsc)
                    .checked(info.sort == Some(SortDirection::Ascending))
                    .on_click(act(&view, move |this, cx| {
                        this.set_sort(data, Some(SortDirection::Ascending), cx)
                    })),
            )
            .item(
                ContextMenuItem::new(t("Sort descending"))
                    .icon(IconName::SortDesc)
                    .checked(info.sort == Some(SortDirection::Descending))
                    .on_click(act(&view, move |this, cx| {
                        this.set_sort(data, Some(SortDirection::Descending), cx)
                    })),
            );
        let menu = if info.sort.is_some() {
            menu.entry(
                t("Clear sort"),
                Some(IconName::ArrowUpDown),
                act(&view, move |this, cx| this.set_sort(data, None, cx)),
            )
        } else {
            menu
        };
        menu.separator()
            .item(
                ContextMenuItem::new(t("Hide column"))
                    .icon(IconName::EyeOff)
                    .disabled(!info.can_hide)
                    .on_click(act(&view, move |this, cx| this.hide_column(data, cx))),
            )
            .item(
                ContextMenuItem::new(t("Show all columns"))
                    .icon(IconName::Eye)
                    .detail(format!("{} hidden", info.hidden))
                    .disabled(info.hidden == 0)
                    .on_click(act(&view, |this, cx| this.show_all_columns(cx))),
            )
            .entry(
                t("Auto-fit width"),
                Some(IconName::Columns2),
                act(&view, move |this, cx| this.auto_fit(data, cx)),
            )
            .item(
                ContextMenuItem::new(t("Pin to start"))
                    .icon(IconName::Pin)
                    .checked(info.pinned)
                    .on_click(act(&view, move |this, cx| this.toggle_pin(data, cx))),
            )
            .separator()
            .entry(
                t("Filter by this column…"),
                Some(IconName::Filter),
                move |window, cx| {
                    filter_view
                        .update(cx, |this, cx| this.add_filter_and_edit(data, window, cx))
                        .ok();
                },
            )
            .entry(t("Copy column name"), Some(IconName::Copy), move |_, cx| {
                copy_to_clipboard(cx, name.to_string());
            })
    }
}

pub(crate) fn corner_menu(
    view: View,
) -> impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static {
    move |menu, _, cx| {
        let hidden = view
            .upgrade()
            .and_then(|entity| {
                entity
                    .read(cx)
                    .layout
                    .as_ref()
                    .map(ColumnLayout::hidden_count)
            })
            .unwrap_or(0);
        menu.header(t("Grid"))
            .item(
                ContextMenuItem::new(t("Select all"))
                    .icon(IconName::Table)
                    .key(ui::action_key(&actions::grid::SelectAll, cx).unwrap_or_default())
                    .on_click(act(&view, |this, cx| this.select_all(cx))),
            )
            .item(
                ContextMenuItem::new(t("Clear selection"))
                    .icon(IconName::Close)
                    .key("Esc")
                    .on_click(act(&view, |this, cx| this.clear_selection(cx))),
            )
            .separator()
            .item(
                ContextMenuItem::new(t("Show all columns"))
                    .icon(IconName::Eye)
                    .detail(ui::tf("{} hidden", &[&hidden]))
                    .disabled(hidden == 0)
                    .on_click(act(&view, |this, cx| this.show_all_columns(cx))),
            )
            .entry(
                t("Auto-fit all columns"),
                Some(IconName::Columns2),
                act(&view, |this, cx| this.auto_fit_all(cx)),
            )
    }
}
