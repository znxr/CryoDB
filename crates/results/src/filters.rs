use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::point;
use ui::prelude::*;

use crate::{ResultsView, clipboard::copy_to_clipboard, filter_editor::FilterEditor, predicate};

const INLINE_ROWS: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FilterOp {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    Like,
    StartsWith,
    EndsWith,
    IsNull,
    IsNotNull,
    Sql,
}

impl FilterOp {
    pub const COLUMN: [FilterOp; 11] = [
        Self::Eq,
        Self::Ne,
        Self::Gt,
        Self::Ge,
        Self::Lt,
        Self::Le,
        Self::Like,
        Self::StartsWith,
        Self::EndsWith,
        Self::IsNull,
        Self::IsNotNull,
    ];

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ne => "≠",
            Self::Gt => ">",
            Self::Ge => "≥",
            Self::Lt => "<",
            Self::Le => "≤",
            Self::Like => "contains",
            Self::StartsWith => "starts with",
            Self::EndsWith => "ends with",
            Self::IsNull => "IS NULL",
            Self::IsNotNull => "IS NOT NULL",
            Self::Sql => "SQL",
        }
    }

    pub const fn takes_value(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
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

    pub fn is_sql(&self) -> bool {
        self.op == FilterOp::Sql
    }

    pub fn label(&self) -> SharedString {
        if self.is_sql() {
            let shown: String = self.text().chars().take(48).collect();
            return shown.into();
        }
        if !self.op.takes_value() {
            return format!("{} {}", self.name, t(self.op.symbol())).into();
        }
        let shown: String = self.text().chars().take(28).collect();
        format!("{} {} {}", self.name, t(self.op.symbol()), quoted(&shown)).into()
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
        Some(self.push_filter(column, name.into(), op, value, cx))
    }

    pub fn filter_equal(
        &mut self,
        pairs: Vec<(SharedString, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        let Some(result) = self.result.as_ref() else {
            self.pending_equal = pairs;
            return;
        };
        let columns = result.columns();
        let chips: Vec<(usize, SharedString, SharedString)> = pairs
            .into_iter()
            .filter_map(|(name, value)| {
                let column = columns
                    .iter()
                    .position(|column| column.name.as_ref() == name.as_ref())?;
                Some((column, name, value))
            })
            .collect();
        if chips.is_empty() {
            return;
        }
        self.filters.clear();
        for (column, name, value) in chips {
            let id = self.next_filter;
            self.filters.push(FilterChip {
                id,
                column,
                name,
                op: FilterOp::Eq,
                value: Some(value),
            });
            self.next_filter += 1;
        }
        self.match_any = false;
        self.filter_bar = true;
        self.apply_view_query(cx);
    }

    fn push_filter(
        &mut self,
        column: usize,
        name: SharedString,
        op: FilterOp,
        value: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> usize {
        let id = self.next_filter;
        self.filters.push(FilterChip {
            id,
            column,
            name,
            op,
            value,
        });
        self.next_filter += 1;
        self.filter_bar = true;
        self.apply_view_query(cx);
        id
    }

    pub(crate) fn supports_sql_filters(&self) -> bool {
        self.server_mode()
    }

    pub(crate) fn add_sql_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.supports_sql_filters() {
            return;
        }
        let id = self.next_filter;
        self.filters.push(FilterChip {
            id,
            column: usize::MAX,
            name: "SQL".into(),
            op: FilterOp::Sql,
            value: None,
        });
        self.next_filter += 1;
        self.filter_bar = true;
        cx.notify();
        self.edit_filter(id, window, cx);
    }

    pub(crate) fn set_match_any(&mut self, match_any: bool, cx: &mut Context<Self>) {
        if self.match_any == match_any {
            return;
        }
        self.match_any = match_any;
        self.apply_view_query(cx);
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
        self.apply_view_query(cx);
    }

    pub(crate) fn remove_filter(&mut self, id: usize, cx: &mut Context<Self>) {
        self.filters.retain(|filter| filter.id != id);
        self.apply_view_query(cx);
    }

    pub(crate) fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.filters.clear();
        self.apply_view_query(cx);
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
        let server = self.server_mode();
        self.filters.retain(|filter| {
            if filter.is_sql() {
                return server;
            }
            columns
                .get(filter.column)
                .is_some_and(|column| *column.name == *filter.name.as_ref())
        });
    }

    pub(crate) fn apply_view_query(&mut self, cx: &mut Context<Self>) {
        if self.server_mode() {
            self.server_requery(cx);
        } else {
            self.refilter(cx);
        }
    }

    pub(crate) fn refilter(&mut self, cx: &mut Context<Self>) {
        self.filter_cancel.store(true, Ordering::Relaxed);
        self.filter_task = None;
        self.filtering = false;
        self.page = 0;
        if self.server_mode() {
            self.order = None;
            self.reset_view(cx);
            return;
        }
        let predicates = self
            .result
            .as_ref()
            .map(|result| predicate::compile(result.as_ref(), &self.filters))
            .unwrap_or_default();
        let match_any = self.match_any;
        let sort = self.layout.as_ref().and_then(|layout| layout.sort);
        let result = match self.result.clone() {
            Some(result) if !predicates.is_empty() || sort.is_some() => result,
            _ => {
                self.order = None;
                self.reset_view(cx);
                return;
            }
        };
        if result.row_count() <= INLINE_ROWS {
            self.order = predicate::run(
                result.as_ref(),
                &predicates,
                match_any,
                sort,
                &AtomicBool::new(false),
            );
            self.reset_view(cx);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.filter_cancel = cancel.clone();
        self.filtering = true;
        let job = cx.background_spawn(async move {
            predicate::run(result.as_ref(), &predicates, match_any, sort, &cancel)
        });
        self.filter_task = Some(cx.spawn(async move |this, cx| {
            let Some(rows) = job.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.filtering = false;
                this.order = Some(rows);
                this.page = 0;
                this.reset_view(cx);
            })
            .ok();
        }));
        self.reset_view(cx);
    }

    pub(crate) fn where_clause(&self, cx: &App) -> String {
        let driver = self.filter_driver(cx);
        let filters = self.server_filters();
        format!(
            "WHERE {}",
            session::paging::where_condition(driver, &filters, self.match_any)
        )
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
                            .map(|view| view.read(cx).where_clause(cx))
                            .unwrap_or_default();
                        let (edit, remove) = (menu_view.clone(), menu_view.clone());
                        menu.entry(
                            t("Edit filter…"),
                            Some(IconName::Pencil),
                            move |window, cx| {
                                edit.update(cx, |this, cx| this.edit_filter(id, window, cx))
                                    .ok();
                            },
                        )
                        .entry(
                            t("Copy WHERE clause"),
                            Some(IconName::Copy),
                            move |_, cx| {
                                copy_to_clipboard(cx, where_clause.clone());
                            },
                        )
                        .separator()
                        .entry(
                            t("Remove filter"),
                            Some(IconName::Close),
                            move |_, cx| {
                                remove
                                    .update(cx, |this, cx| this.remove_filter(id, cx))
                                    .ok();
                            },
                        )
                    })
                    .child(
                        Chip::new(("filter-chip", id), label)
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

        let sql_view = weak.clone();
        let sql_option = self.supports_sql_filters().then(|| {
            SelectOption::new(t("SQL condition…")).on_select(move |window, cx| {
                sql_view
                    .update(cx, |this, cx| this.add_sql_filter(window, cx))
                    .ok();
            })
        });
        let add = Select::new("add-filter", t("Add filter"))
            .icon(IconName::Plus)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .options(
                columns
                    .into_iter()
                    .map(|(column, name)| {
                        let view = weak.clone();
                        SelectOption::new(name).on_select(move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.add_filter_and_edit(column, window, cx)
                            })
                            .ok();
                        })
                    })
                    .chain(sql_option),
            );

        let combinator = (self.filters.len() > 1).then(|| {
            let any = self.match_any;
            Button::new(
                "filters-match",
                if any { t("Match any") } else { t("Match all") },
            )
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Outlined)
            .tooltip(if any {
                t("Rows matching at least one filter (OR). Click to require all.")
            } else {
                t("Rows matching every filter (AND). Click to accept any.")
            })
            .on_click(cx.listener(move |this, _, _, cx| this.set_match_any(!any, cx)))
        });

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
                    Label::new(t("Filtering…"))
                        .size(LabelSize::Small)
                        .color(Color::Accent),
                )
        });

        h_flex()
            .id("filter-bar")
            .w_full()
            .flex_none()
            .min_h(ui::density_rems(36., 30., cx))
            .px_2()
            .py_1()
            .gap_1p5()
            .flex_wrap()
            .border_b_1()
            .border_color(colors.border_variant)
            .bg(ui::chrome_background(cx))
            .child(
                Icon::new(IconName::Filter)
                    .size(IconSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Label::new(t("Where"))
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .mono(),
            )
            .children(combinator)
            .children(chips)
            .child(add)
            .child(div().flex_1())
            .children(status)
            .when(!self.filters.is_empty(), |this| {
                this.child(
                    Button::new("filters-clear", t("Clear all"))
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| this.clear_filters(cx))),
                )
            })
            .into_any_element()
    }
}
