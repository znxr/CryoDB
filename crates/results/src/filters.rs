use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use domain::NotificationLevel;
use gpui::{ClipboardItem, point};
use ui::prelude::*;

use crate::{ResultsView, filter_editor::FilterEditor, predicate};

const INLINE_ROWS: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FilterOp {
    Eq,
    Ne,
    Gt,
    Lt,
    Like,
    IsNull,
    IsNotNull,
}

impl FilterOp {
    pub const ALL: [FilterOp; 7] = [
        Self::Eq,
        Self::Ne,
        Self::Gt,
        Self::Lt,
        Self::Like,
        Self::IsNull,
        Self::IsNotNull,
    ];

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ne => "≠",
            Self::Gt => ">",
            Self::Lt => "<",
            Self::Like => "LIKE",
            Self::IsNull => "IS NULL",
            Self::IsNotNull => "IS NOT NULL",
        }
    }

    pub const fn sql(self) -> &'static str {
        match self {
            Self::Ne => "<>",
            Self::Like => "ILIKE",
            op => op.symbol(),
        }
    }

    pub const fn takes_value(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
    }

    pub fn next(self) -> Self {
        let ix = Self::ALL.iter().position(|op| *op == self).unwrap_or(0);
        Self::ALL[(ix + 1) % Self::ALL.len()]
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FilterChip {
    pub id: usize,
    pub column: usize,
    pub name: SharedString,
    pub op: FilterOp,
    pub value: Option<SharedString>,
}

fn quoted(value: &str) -> String {
    if value.trim().parse::<f64>().is_ok() {
        value.trim().to_owned()
    } else {
        format!("'{value}'")
    }
}

impl FilterChip {
    pub fn text(&self) -> &str {
        self.value.as_ref().map_or("", |value| value.as_ref())
    }

    pub fn label(&self) -> SharedString {
        if !self.op.takes_value() {
            return format!("{} {}", self.name, self.op.symbol()).into();
        }
        let shown: String = self.text().chars().take(28).collect();
        format!("{} {} {}", self.name, self.op.symbol(), quoted(&shown)).into()
    }

    pub fn sql(&self) -> String {
        if !self.op.takes_value() {
            return format!("{} {}", self.name, self.op.sql());
        }
        let value = self.text().replace('\'', "''");
        let value = if self.op == FilterOp::Like && !value.contains('%') {
            format!("'%{value}%'")
        } else if self.op == FilterOp::Like {
            format!("'{value}'")
        } else {
            quoted(&value)
        };
        format!("{} {} {value}", self.name, self.op.sql())
    }
}

impl ResultsView {
    pub(crate) fn add_filter(
        &mut self,
        column: usize,
        op: FilterOp,
        value: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let name = self
            .result
            .as_ref()?
            .columns()
            .get(column)?
            .name
            .to_string();
        let id = self.next_filter;
        self.filters.push(FilterChip {
            id,
            column,
            name: name.into(),
            op,
            value,
        });
        self.next_filter += 1;
        self.filter_bar = true;
        self.refilter(cx);
        Some(id)
    }

    pub(crate) fn add_filter_and_edit(
        &mut self,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.add_filter(column, FilterOp::IsNotNull, None, cx) {
            self.edit_filter(id, window, cx);
        }
    }

    pub(crate) fn edit_filter(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chip) = self.filters.iter().find(|filter| filter.id == id).cloned() else {
            return;
        };
        let view = cx.entity().downgrade();
        let editor = cx.new(|cx| FilterEditor::new(view, &chip, cx));
        let position = window.mouse_position() + point(px(-12.), px(14.));
        ui::show_overlay(editor, position, Corner::TopLeft, window, cx);
    }

    pub(crate) fn update_filter(
        &mut self,
        id: usize,
        op: FilterOp,
        value: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(filter) = self.filters.iter_mut().find(|filter| filter.id == id) {
            filter.op = op;
            filter.value = Some(value.into());
        }
        self.refilter(cx);
    }

    pub(crate) fn remove_filter(&mut self, id: usize, cx: &mut Context<Self>) {
        self.filters.retain(|filter| filter.id != id);
        self.refilter(cx);
    }

    pub(crate) fn cycle_filter(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(filter) = self.filters.iter_mut().find(|filter| filter.id == id) {
            filter.op = filter.op.next();
        }
        self.refilter(cx);
    }

    pub(crate) fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.filters.clear();
        self.refilter(cx);
    }

    pub(crate) fn toggle_filter_bar(&mut self, cx: &mut Context<Self>) {
        self.filter_bar = !self.filter_bar;
        cx.notify();
    }

    pub(crate) fn retain_filters(&mut self) {
        let Some(result) = self.result.as_ref() else {
            self.filters.clear();
            return;
        };
        let columns = result.columns();
        self.filters.retain(|filter| {
            columns
                .get(filter.column)
                .is_some_and(|column| *column.name == *filter.name.as_ref())
        });
    }

    pub(crate) fn refilter(&mut self, cx: &mut Context<Self>) {
        self.filter_cancel.store(true, Ordering::Relaxed);
        self.filter_task = None;
        self.filtering = false;
        self.page = 0;
        let predicates = self
            .result
            .as_ref()
            .map(|result| predicate::compile(result.as_ref(), &self.filters))
            .unwrap_or_default();
        let result = match self.result.clone() {
            Some(result) if !predicates.is_empty() => result,
            _ => {
                self.filtered = None;
                self.reset_view(cx);
                return;
            }
        };
        if result.row_count() <= INLINE_ROWS {
            self.filtered = predicate::run(result.as_ref(), &predicates, &AtomicBool::new(false));
            self.reset_view(cx);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.filter_cancel = cancel.clone();
        self.filtering = true;
        let job = cx
            .background_spawn(async move { predicate::run(result.as_ref(), &predicates, &cancel) });
        self.filter_task = Some(cx.spawn(async move |this, cx| {
            let Some(rows) = job.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.filtering = false;
                this.filtered = Some(rows);
                this.page = 0;
                this.reset_view(cx);
            })
            .ok();
        }));
        self.reset_view(cx);
    }

    pub(crate) fn where_clause(&self) -> String {
        let parts: Vec<String> = self.filters.iter().map(FilterChip::sql).collect();
        format!("WHERE {}", parts.join(" AND "))
    }

    pub(crate) fn render_filter_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let columns: Vec<(usize, SharedString)> = match (self.result.as_ref(), self.layout.as_ref())
        {
            (Some(result), Some(layout)) => layout
                .visible
                .iter()
                .filter_map(|col| {
                    result
                        .columns()
                        .get(*col)
                        .map(|column| (*col, SharedString::from(column.name.to_string())))
                })
                .collect(),
            _ => Vec::new(),
        };

        let chips: Vec<AnyElement> = self
            .filters
            .iter()
            .map(|filter| {
                let id = filter.id;
                let label = filter.label();
                let (edit, remove, menu_view) = (weak.clone(), weak.clone(), weak.clone());
                div()
                    .context_menu(move |menu, _, cx| {
                        let where_clause = menu_view
                            .upgrade()
                            .map(|view| view.read(cx).where_clause())
                            .unwrap_or_default();
                        let (edit, cycle, remove, clear) = (
                            menu_view.clone(),
                            menu_view.clone(),
                            menu_view.clone(),
                            menu_view.clone(),
                        );
                        menu.header("Filter")
                            .entry(
                                "Edit filter…",
                                Some(IconName::Pencil),
                                move |window, cx| {
                                    edit.update(cx, |this, cx| this.edit_filter(id, window, cx))
                                        .ok();
                                },
                            )
                            .entry(
                                "Change operator",
                                Some(IconName::RefreshCcw),
                                move |_, cx| {
                                    cycle.update(cx, |this, cx| this.cycle_filter(id, cx)).ok();
                                },
                            )
                            .entry("Copy WHERE clause", Some(IconName::Copy), move |_, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    where_clause.clone(),
                                ));
                                session::notify(
                                    cx,
                                    NotificationLevel::Success,
                                    "Copied to clipboard",
                                    where_clause.clone(),
                                );
                            })
                            .separator()
                            .entry("Remove filter", Some(IconName::Close), move |_, cx| {
                                remove
                                    .update(cx, |this, cx| this.remove_filter(id, cx))
                                    .ok();
                            })
                            .entry("Clear all filters", Some(IconName::Trash), move |_, cx| {
                                clear.update(cx, |this, cx| this.clear_filters(cx)).ok();
                            })
                    })
                    .child(
                        Chip::new(("filter-chip", id), label)
                            .icon(IconName::Filter)
                            .color(Color::Accent)
                            .on_click(move |_, window, cx| {
                                edit.update(cx, |this, cx| this.edit_filter(id, window, cx))
                                    .ok();
                            })
                            .on_remove(move |_, _, cx| {
                                remove
                                    .update(cx, |this, cx| this.remove_filter(id, cx))
                                    .ok();
                            }),
                    )
                    .into_any_element()
            })
            .collect();

        let add = Select::new("add-filter", "Add filter")
            .icon(IconName::Plus)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .options(columns.into_iter().map(|(column, name)| {
                let view = weak.clone();
                SelectOption::new(name).on_select(move |window, cx| {
                    view.update(cx, |this, cx| this.add_filter_and_edit(column, window, cx))
                        .ok();
                })
            }));

        let status = self.filtering.then(|| {
            h_flex()
                .gap_1p5()
                .child(
                    Spinner::new()
                        .id("filter-spinner")
                        .size(IconSize::XSmall)
                        .color(Color::Accent),
                )
                .child(
                    Label::new("Filtering…")
                        .size(LabelSize::Small)
                        .color(Color::Accent),
                )
        });

        h_flex()
            .id("filter-bar")
            .w_full()
            .flex_none()
            .min_h(px(36.))
            .px_2()
            .py_1()
            .gap_1p5()
            .flex_wrap()
            .border_b_1()
            .border_color(colors.border_variant)
            .bg(colors.background)
            .context_menu({
                let view = weak.clone();
                move |menu, _, _| {
                    let (clear, close) = (view.clone(), view.clone());
                    menu.entry("Clear all filters", Some(IconName::Trash), move |_, cx| {
                        clear.update(cx, |this, cx| this.clear_filters(cx)).ok();
                    })
                    .entry(
                        "Hide filter bar",
                        Some(IconName::EyeOff),
                        move |_, cx| {
                            close.update(cx, |this, cx| this.toggle_filter_bar(cx)).ok();
                        },
                    )
                }
            })
            .child(
                Icon::new(IconName::ListFilter)
                    .size(IconSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Label::new("Where")
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .mono(),
            )
            .children(chips)
            .when(self.filters.is_empty(), |this| {
                this.child(
                    Label::new("No filters yet")
                        .size(LabelSize::Small)
                        .color(Color::Placeholder),
                )
            })
            .child(add)
            .child(div().flex_1())
            .children(status)
            .when(!self.filters.is_empty(), |this| {
                this.child(
                    Button::new("filters-clear", "Clear all")
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| this.clear_filters(cx))),
                )
            })
            .into_any_element()
    }
}
