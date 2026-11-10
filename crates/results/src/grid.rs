use std::ops::Range;

use domain::{ResultSet, Value};
use gpui::{AnyElement, DragMoveEvent, MouseButton, MouseDownEvent, MouseMoveEvent, uniform_list};
use ui::prelude::*;

use actions::grid::{CancelCellEdit, CommitCellEdit, NextCell, PreviousCell};

use crate::{
    ResultsView,
    columns::{ColumnLayout, GUTTER, SortDirection},
    format::CellTone,
    menus,
    selection::CellPos,
};

const COLUMN_MARGIN: Pixels = px(480.);

fn restrict_axis<E: Styled>(mut element: E) -> E {
    element.style().restrict_scroll_to_axis = Some(true);
    element
}

impl ResultsView {
    pub(crate) fn column_window(
        &self,
        layout: &ColumnLayout,
        scale: f32,
    ) -> (Range<usize>, Pixels) {
        let viewport = self.hscroll.bounds().size.width;
        let viewport = if viewport > px(0.) {
            viewport
        } else {
            px(4096.)
        };
        let left = -self.hscroll.offset().x - COLUMN_MARGIN;
        let right = -self.hscroll.offset().x + viewport + COLUMN_MARGIN;
        let mut x = GUTTER * scale;
        let mut lead = px(0.);
        let mut start = None;
        let mut end = layout.visible.len();
        for (display, data) in layout.visible.iter().enumerate() {
            let width = layout.scaled_width(*data, scale);
            if start.is_none() {
                if x + width < left {
                    lead += width;
                    x += width;
                    continue;
                }
                start = Some(display);
            }
            if x > right {
                end = display;
                break;
            }
            x += width;
        }
        let start = start.unwrap_or(end);
        (start..end, lead)
    }

    pub(crate) fn render_grid(
        &self,
        result: &dyn ResultSet,
        layout: &ColumnLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = cx.theme().fonts.mono_scale();
        let header = self.render_column_headers(result, layout, cx);
        let count = self.page_range().len();
        let rows = if count == 0 && self.is_filtered() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_1p5()
                .child(
                    Icon::new(IconName::Filter)
                        .size(IconSize::Medium)
                        .color(Color::Disabled),
                )
                .child(
                    Label::new(t("No rows match the current filters"))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .into_any_element()
        } else {
            restrict_axis(
                uniform_list(
                    "grid-rows",
                    count,
                    cx.processor(|this, range: Range<usize>, _window, cx| {
                        this.render_rows(range, cx)
                    }),
                )
                .track_scroll(self.scroll.clone())
                .flex_1(),
            )
            .into_any_element()
        };

        restrict_axis(
            div()
                .id("grid-scroll")
                .size_full()
                .overflow_x_scroll()
                .track_scroll(&self.hscroll),
        )
        .child(
            v_flex()
                .h_full()
                .w(layout.total_width(scale))
                .min_w_full()
                .child(header)
                .child(rows),
        )
        .into_any_element()
    }

    fn render_column_headers(
        &self,
        result: &dyn ResultSet,
        layout: &ColumnLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let scale = cx.theme().fonts.mono_scale();
        let weak = cx.entity().downgrade();
        let columns = result.columns();
        let last_row = self.page_range().len().saturating_sub(1);
        let selection = self.selection.as_ref();
        let all_selected = selection.is_some_and(|selection| {
            selection.rows() == (0..=last_row)
                && selection.cols() == (0..=layout.visible.len().saturating_sub(1))
        });

        let corner = div()
            .id("grid-corner")
            .w(GUTTER * scale)
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .border_r_1()
            .border_color(colors.grid_border)
            .cursor_pointer()
            .hover(|style| style.bg(colors.element_hover))
            .when(all_selected, |this| this.bg(colors.element_selected))
            .child(
                Icon::new(IconName::Table)
                    .size(IconSize::XSmall)
                    .color(if all_selected {
                        Color::Accent
                    } else {
                        Color::Disabled
                    }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle);
                    this.select_all(cx);
                }),
            )
            .context_menu(menus::corner_menu(weak.clone()));

        let source = self.ready_source();
        let (window, lead) = self.column_window(layout, scale);
        let cells = layout
            .visible
            .iter()
            .enumerate()
            .skip(window.start)
            .take(window.len())
            .filter_map(|(display, data)| {
                let column = columns.get(*data)?;
                let key = column.primary_key
                    || source
                        .as_ref()
                        .is_some_and(|source| source.key.contains(data));
                let width = layout.scaled_width(*data, scale);
                let data = *data;
                let sorted = layout
                    .sort
                    .filter(|(col, _)| *col == data)
                    .map(|(_, direction)| direction);
                let pinned = layout.is_pinned(data);
                let highlighted = selection.is_some_and(|selection| {
                    selection.cols().contains(&display) || !selection.extra_rows.is_empty()
                });
                let whole = highlighted
                    && selection.is_some_and(|selection| {
                        selection.rows() == (0..=last_row) && selection.cols().contains(&display)
                    });
                let reset = weak.clone();

                let sort_icon = div()
                    .id(("grid-sort", display))
                    .flex_none()
                    .p_0p5()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.element_active))
                    .child(
                        Icon::new(match sorted {
                            Some(SortDirection::Ascending) => IconName::SortAsc,
                            Some(SortDirection::Descending) => IconName::SortDesc,
                            None => IconName::ArrowUpDown,
                        })
                        .size(IconSize::XSmall)
                        .color(if sorted.is_some() {
                            Color::Accent
                        } else {
                            Color::Disabled
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.cycle_sort(data, cx);
                        }),
                    );

                let cell = h_flex()
                    .id(("grid-col", display))
                    .w(width - px(1.))
                    .h_full()
                    .flex_none()
                    .px_2p5()
                    .gap_1p5()
                    .overflow_hidden()
                    .cursor_pointer()
                    .map(|this| {
                        if highlighted {
                            this.bg(colors.element_selected)
                        } else if pinned {
                            this.bg(colors.element)
                        } else {
                            this
                        }
                    })
                    .hover(|style| style.bg(colors.element_hover))
                    .when(whole, |this| this.border_b_2().border_color(colors.accent))
                    .when(pinned, |this| {
                        this.child(
                            Icon::new(IconName::Pin)
                                .size(IconSize::XSmall)
                                .color(Color::Accent),
                        )
                    })
                    .when(key, |this| {
                        this.child(
                            Icon::new(IconName::Key)
                                .size(IconSize::XSmall)
                                .color(Color::Warning),
                        )
                    })
                    .child(
                        div().min_w_0().overflow_hidden().child(
                            Label::new(SharedString::from(column.name.to_string()))
                                .size(LabelSize::Small)
                                .semibold()
                                .truncate()
                                .color(if highlighted {
                                    Color::Accent
                                } else {
                                    Color::Default
                                }),
                        ),
                    )
                    .child(
                        Label::new(SharedString::from(column.type_label().to_string()))
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder)
                            .mono(),
                    )
                    .child(div().flex_1())
                    .child(sort_icon)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.column_mouse_down(display, &event.modifiers, window, cx)
                        }),
                    )
                    .context_menu(menus::header_menu(weak.clone(), display));

                Some(h_flex().flex_none().h_full().child(cell).child(
                    ResizeHandle::vertical(format!("col:{display}")).on_reset(move |_, cx| {
                        reset.update(cx, |this, cx| this.auto_fit(data, cx)).ok();
                    }),
                ))
            });

        h_flex()
            .id("grid-header")
            .flex_none()
            .h(ui::grid_header_height(cx))
            .w_full()
            .bg(colors.grid_header)
            .border_b_1()
            .border_color(colors.border)
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedResize>, _, cx| {
                    let Some(display) = event
                        .drag(cx)
                        .id
                        .strip_prefix("col:")
                        .and_then(|ix| ix.parse::<usize>().ok())
                    else {
                        return;
                    };
                    let offset = event.event.position.x - event.bounds.left();
                    this.resize_column(display, offset, cx);
                }),
            )
            .child(corner)
            .child(div().w(lead).h_full().flex_none())
            .children(cells)
            .into_any_element()
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (Some(result), Some(layout)) = (self.result.as_ref(), self.layout.as_ref()) else {
            return Vec::new();
        };
        let theme = cx.theme();
        let colors = theme.colors;
        let syntax = theme.syntax;
        let scale = theme.fonts.mono_scale();
        let row_height = ui::grid_row_height(cx);
        let text_size = ui::grid_text_size(cx);
        let weak = cx.entity().downgrade();
        let columns = result.columns();
        let rows = self.rows();
        let selection = self.selection.as_ref();
        let range_rows = selection.map(|selection| selection.rows());
        let range_cols = selection.map(|selection| selection.cols());
        let multi = selection.is_some_and(|selection| !selection.is_single());
        let active = selection.map(|selection| selection.active);

        let editable = self.ready_source();
        let (window, lead) = self.column_window(layout, scale);
        let row_base = self
            .paging
            .server
            .as_ref()
            .map_or(0, |server| server.offset);
        range
            .map(|row| {
                let data_row = rows.data_row(row);
                let row_selected = selection.is_some_and(|selection| selection.row_selected(row));
                let deleted = self.changes.deleted.contains(&data_row);
                let fresh = self.changes.is_new(data_row);
                let row_edited = !deleted && !fresh && self.changes.row_edited(data_row);
                let mark = if fresh {
                    colors.success
                } else {
                    colors.warning
                };
                let cells = layout
                    .visible
                    .iter()
                    .enumerate()
                    .skip(window.start)
                    .take(window.len())
                    .filter_map(|(display, data)| {
                        let column = columns.get(*data)?;
                        let value = result.value(data_row, *data);
                        let follows = !fresh
                            && !deleted
                            && !matches!(value, Value::Null)
                            && self.follow_target(*data).is_some();
                        let (cell, edited) = self.cell_display(column, data_row, *data, value);
                        let edited = edited && !deleted;

                        let selected =
                            selection.is_some_and(|selection| selection.contains(row, display));
                        let in_range = multi
                            && range_rows.as_ref().is_some_and(|rows| rows.contains(&row))
                            && range_cols
                                .as_ref()
                                .is_some_and(|cols| cols.contains(&display));
                        let is_active = active == Some(CellPos::new(row, display));
                        let content = match cell.tone {
                            CellTone::Badge => div()
                                .px_1p5()
                                .rounded(px(4.))
                                .bg(colors.element)
                                .border_1()
                                .border_color(colors.border)
                                .text_color(colors.text)
                                .child(cell.text)
                                .into_any_element(),
                            tone => div()
                                .min_w_0()
                                .ellipsis()
                                .when(deleted, |this| this.line_through())
                                .text_color(match tone {
                                    CellTone::Null => colors.text_disabled,
                                    CellTone::Number => syntax.number,
                                    CellTone::Muted => colors.text_muted,
                                    CellTone::Json => syntax.string,
                                    CellTone::Vector => syntax.number,
                                    CellTone::BoolTrue => colors.success,
                                    CellTone::BoolFalse => colors.text_muted,
                                    CellTone::Text | CellTone::Badge => colors.text,
                                })
                                .when(tone == CellTone::Null, |this| this.italic())
                                .when(deleted, |this| this.text_color(colors.text_disabled))
                                .child(cell.text)
                                .into_any_element(),
                        };
                        let outline = in_range.then(|| {
                            let (rows, cols) = (
                                range_rows.clone().unwrap_or(0..=0),
                                range_cols.clone().unwrap_or(0..=0),
                            );
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .border_color(colors.selection_border)
                                .when(row == *rows.start(), |this| this.border_t_1())
                                .when(row == *rows.end(), |this| this.border_b_1())
                                .when(display == *cols.start(), |this| this.border_l_1())
                                .when(display == *cols.end(), |this| this.border_r_1())
                        });
                        Some(
                            h_flex()
                                .relative()
                                .w(layout.scaled_width(*data, scale))
                                .h_full()
                                .flex_none()
                                .px_2p5()
                                .overflow_hidden()
                                .border_r_1()
                                .border_color(colors.grid_border)
                                .when(cell.align_right, |this| this.justify_end())
                                .when(deleted, |this| this.bg(colors.danger.opacity(0.10)))
                                .when(fresh, |this| this.bg(colors.success.opacity(0.08)))
                                .when(edited, |this| this.bg(mark.opacity(0.14)))
                                .when(selected, |this| this.bg(colors.selection))
                                .when(edited, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .bottom_0()
                                            .w(px(2.))
                                            .bg(mark),
                                    )
                                })
                                .child(content)
                                .when(follows, |this| {
                                    let column = *data;
                                    this.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "grid-follow-{row}-{column}"
                                            )))
                                            .flex_none()
                                            .ml_1()
                                            .when(!cell.align_right, |this| this.ml_auto())
                                            .p(px(2.))
                                            .rounded(px(3.))
                                            .group("grid-follow")
                                            .cursor_pointer()
                                            .hover(|style| style.bg(colors.element_hover))
                                            .tooltip(ui::Tooltip::text(t("Open referenced row")))
                                            .child(
                                                gpui::svg()
                                                    .path(IconName::ArrowUpRight.path())
                                                    .size(IconSize::XSmall.px())
                                                    .flex_none()
                                                    .text_color(colors.text_muted)
                                                    .group_hover("grid-follow", |style| {
                                                        style.text_color(colors.text_accent)
                                                    }),
                                            )
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(action) =
                                                    this.foreign_key_action(data_row, column, cx)
                                                {
                                                    window.dispatch_action(Box::new(action), cx);
                                                }
                                            })),
                                    )
                                })
                                .children(outline)
                                .when(is_active, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .right_0()
                                            .bottom_0()
                                            .border_2()
                                            .border_color(colors.accent),
                                    )
                                })
                                .when(
                                    editable
                                        .as_ref()
                                        .is_some_and(|source| source.can_edit(*data))
                                        && !deleted,
                                    |this| this.cursor_text(),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                        if event.click_count == 2 {
                                            this.start_edit(row, display, None, window, cx);
                                            return;
                                        }
                                        this.cell_mouse_down(
                                            row,
                                            display,
                                            &event.modifiers,
                                            window,
                                            cx,
                                        )
                                    }),
                                )
                                .on_mouse_move(cx.listener(
                                    move |this, event: &MouseMoveEvent, _, cx| {
                                        this.drag_over(row, Some(display), event, cx)
                                    },
                                ))
                                .context_menu(menus::cell_menu(weak.clone(), row, display)),
                        )
                    });

                h_flex()
                    .id(("grid-row", row))
                    .w_full()
                    .h(row_height)
                    .flex_none()
                    .font_mono(cx)
                    .text_size(text_size)
                    .border_b_1()
                    .border_color(colors.grid_border)
                    .when(row % 2 == 1, |this| this.bg(colors.grid_row_alt))
                    .hover(|style| style.bg(colors.grid_row_hover))
                    .child(
                        div()
                            .id(("grid-gutter", row))
                            .w(GUTTER * scale)
                            .h_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .pr_2p5()
                            .border_r_1()
                            .border_color(colors.grid_border)
                            .cursor_pointer()
                            .bg(if row_selected {
                                colors.element_selected
                            } else {
                                colors.grid_header
                            })
                            .text_size(text_size * (11. / 12.5))
                            .text_color(if deleted {
                                colors.danger
                            } else if fresh {
                                colors.success
                            } else if row_edited {
                                colors.warning
                            } else if row_selected {
                                colors.text_accent
                            } else {
                                colors.text_placeholder
                            })
                            .when(deleted, |this| this.line_through())
                            .child(SharedString::from(if fresh {
                                String::from("+")
                            } else {
                                (row_base + data_row + 1).to_string()
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    this.row_mouse_down(row, &event.modifiers, window, cx)
                                }),
                            )
                            .on_mouse_move(cx.listener(
                                move |this, event: &MouseMoveEvent, _, cx| {
                                    this.drag_over(row, None, event, cx)
                                },
                            ))
                            .context_menu(menus::row_menu(weak.clone(), row)),
                    )
                    .child(div().w(lead).h_full().flex_none())
                    .children(cells)
                    .into_any_element()
            })
            .collect()
    }

    pub(crate) fn render_cell_editor(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let editor = self.editor.as_ref()?;
        let layout = self.layout.as_ref()?;
        let data = layout.data_column(editor.col)?;
        let scale = cx.theme().fonts.mono_scale();
        let row_height = ui::grid_row_height(cx);
        let list = self.scroll.0.borrow().base_handle.clone();
        let list_bounds = list.bounds();
        let viewport = self.hscroll.bounds();
        let header = list_bounds.top() - viewport.top();
        let top = (header + list.offset().y + row_height * editor.row as f32)
            .clamp(header, (viewport.size.height - row_height).max(header));
        let left = self.hscroll.offset().x + layout.left_of(editor.col, scale);
        let width = layout.scaled_width(data, scale);
        let colors = cx.theme().colors;
        let wide = editor.wide;
        let input = editor.input.clone();
        let editor_width = if wide {
            width.max(px(420.))
        } else {
            width.max(px(160.))
        };
        Some(
            div()
                .absolute()
                .top(top)
                .left(left)
                .child(
                    v_flex()
                        .id("cell-editor")
                        .key_context("CellEditor")
                        .on_action(cx.listener(|this, _: &CancelCellEdit, window, cx| {
                            this.cancel_edit(window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &CommitCellEdit, window, cx| {
                            this.commit_edit(cx);
                            window.focus(&this.focus_handle);
                        }))
                        .on_action(cx.listener(|this, _: &NextCell, window, cx| {
                            this.step_cell(true, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &PreviousCell, window, cx| {
                            this.step_cell(false, window, cx)
                        }))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .occlude()
                        .w(editor_width)
                        .min_h(row_height)
                        .px_1p5()
                        .justify_center()
                        .bg(colors.elevated.opacity(1.))
                        .border_2()
                        .border_color(colors.accent)
                        .rounded_sm()
                        .shadow_md()
                        .font_ui(cx)
                        .child(input)
                        .when(wide, |this| {
                            this.child(
                                h_flex()
                                    .py_1()
                                    .border_t_1()
                                    .border_color(colors.border_variant)
                                    .child(
                                        Label::new(t(
                                            "Enter saves · Shift+Enter new line · Esc cancels",
                                        ))
                                        .size(LabelSize::XSmall)
                                        .color(Color::Placeholder),
                                    ),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}
