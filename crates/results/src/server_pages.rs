use domain::{NotificationLevel, Value};
use gpui::Task;
use session::{
    Session,
    db::{CancelToken, ExecuteOptions, StatementOutcome},
    paging::{
        FilterKind, ServerFilter, ServerQuery, ValueKind, count_statement, filtered_statement,
        page_statement, paged_query,
    },
};
use ui::prelude::*;

use crate::{
    ResultsView,
    columns::SortDirection,
    editing::ResultsEvent,
    filters::{FilterChip, FilterOp},
    format::thousands,
    rows::DEFAULT_PAGE_SIZE,
    rows::PAGE_SIZES,
};

#[derive(Clone, Debug)]
pub(crate) struct ServerPaging {
    pub base: String,
    pub limit: usize,
    pub offset: usize,
    pub total: Option<u64>,
    pub counting: bool,
    pub loading: bool,
    pub applied: ServerQuery,
}

type ViewQuery = (Vec<FilterChip>, bool, Option<(usize, SortDirection)>);

#[derive(Default)]
pub(crate) struct PagingState {
    pub server: Option<ServerPaging>,
    pub requested: bool,
    pub pending: Option<ServerQuery>,
    pub last_good: Option<ViewQuery>,
    pub count_task: Option<Task<()>>,
}

fn filter_kind(op: FilterOp) -> FilterKind {
    match op {
        FilterOp::Eq => FilterKind::Eq,
        FilterOp::Ne => FilterKind::Ne,
        FilterOp::Gt => FilterKind::Gt,
        FilterOp::Ge => FilterKind::Ge,
        FilterOp::Lt => FilterKind::Lt,
        FilterOp::Le => FilterKind::Le,
        FilterOp::Like => FilterKind::Like,
        FilterOp::StartsWith => FilterKind::StartsWith,
        FilterOp::EndsWith => FilterKind::EndsWith,
        FilterOp::IsNull => FilterKind::IsNull,
        FilterOp::IsNotNull => FilterKind::IsNotNull,
        FilterOp::Sql => FilterKind::Sql,
    }
}

fn count_value(outcomes: &[StatementOutcome]) -> Option<u64> {
    let rows = outcomes.iter().find_map(StatementOutcome::rows)?;
    match domain::ResultSet::value(rows.as_ref(), 0, 0) {
        Value::Int(count) => u64::try_from(count).ok(),
        Value::Float(count) if count >= 0. => Some(count as u64),
        Value::Text(text) => text.trim().parse().ok(),
        _ => None,
    }
}

impl ResultsView {
    fn paging_driver(&self, cx: &App) -> Option<domain::DriverKind> {
        let id = self.edit.connection?;
        let connection = Session::global(cx).read(cx).connection(id)?;
        connection.driver.full_sql().then_some(connection.driver)
    }

    pub(crate) fn absolute_row(&self, data_row: usize) -> usize {
        data_row
            + self
                .paging
                .server
                .as_ref()
                .map_or(0, |server| server.offset)
    }

    pub(crate) fn server_mode(&self) -> bool {
        self.paging.server.is_some()
    }

    pub(crate) fn edit_statement(&self) -> Option<String> {
        self.paging
            .server
            .as_ref()
            .map(|server| server.base.clone())
    }

    pub(crate) fn filter_driver(&self, cx: &App) -> domain::DriverKind {
        self.paging_driver(cx)
            .unwrap_or(domain::DriverKind::Postgres)
    }

    pub(crate) fn server_filters(&self) -> Vec<ServerFilter> {
        let Some(result) = self.result.as_ref() else {
            return Vec::new();
        };
        let columns = result.columns();
        self.filters
            .iter()
            .filter(|chip| !chip.op.takes_value() || !chip.text().trim().is_empty())
            .filter_map(|chip| {
                if chip.is_sql() {
                    return Some(ServerFilter {
                        column: String::new(),
                        kind: FilterKind::Sql,
                        value: chip.text().to_string(),
                        value_kind: ValueKind::Text,
                    });
                }
                let column = columns.get(chip.column)?;
                let value_kind = if column.ty.is_numeric() {
                    ValueKind::Number
                } else if column.ty == domain::ColumnType::Boolean {
                    ValueKind::Bool
                } else {
                    ValueKind::Text
                };
                Some(ServerFilter {
                    column: column.name.to_string(),
                    kind: filter_kind(chip.op),
                    value: chip.text().to_string(),
                    value_kind,
                })
            })
            .collect()
    }

    fn view_query(&self) -> ServerQuery {
        let Some(result) = self.result.as_ref() else {
            return ServerQuery::default();
        };
        let columns = result.columns();
        let filters = self.server_filters();
        let match_any = self.match_any && filters.len() > 1;
        let sort = self
            .layout
            .as_ref()
            .and_then(|layout| layout.sort)
            .and_then(|(column, direction)| {
                let name = columns.get(column)?.name.to_string();
                Some((name, direction == SortDirection::Descending))
            });
        ServerQuery {
            filters,
            match_any,
            sort,
        }
    }

    fn snapshot_view(&self) -> ViewQuery {
        (
            self.filters.clone(),
            self.match_any,
            self.layout.as_ref().and_then(|layout| layout.sort),
        )
    }

    pub(crate) fn server_requery(&mut self, cx: &mut Context<Self>) {
        let Some(server) = self.paging.server.as_ref() else {
            return;
        };
        let query = self.view_query();
        if query == server.applied && self.paging.pending.is_none() {
            self.order = None;
            cx.notify();
            return;
        }
        let limit = server.limit;
        self.paging.pending = Some(query);
        self.load_server_page(0, limit, cx);
        if !self.paging.requested {
            self.paging.pending = None;
            self.restore_view(cx);
        }
    }

    fn restore_view(&mut self, cx: &mut Context<Self>) {
        let Some((filters, match_any, sort)) = self.paging.last_good.clone() else {
            return;
        };
        self.filters = filters;
        self.match_any = match_any;
        if let Some(layout) = self.layout.as_mut() {
            layout.sort = sort;
        }
        cx.notify();
    }

    pub(crate) fn detect_paging(&mut self, cx: &mut Context<Self>) {
        let requested = std::mem::take(&mut self.paging.requested);
        let pending = self.paging.pending.take();
        let previous = self.paging.server.take();
        let parsed = match (self.result.as_ref(), self.paging_driver(cx)) {
            (Some(result), Some(driver)) => paged_query(
                driver,
                result.statement(),
                result.row_count(),
                result.is_truncated(),
            ),
            _ => None,
        };
        let Some(parsed) = parsed else {
            if previous.is_some() {
                self.page_size = Some(DEFAULT_PAGE_SIZE);
            }
            self.paging.count_task = None;
            return;
        };
        let (base, applied, total) = match previous.filter(|_| requested) {
            Some(previous) => {
                let changed = pending
                    .as_ref()
                    .is_some_and(|query| *query != previous.applied);
                let applied = pending.unwrap_or(previous.applied);
                let total = (!changed).then_some(previous.total).flatten();
                (previous.base, applied, total)
            }
            None => (parsed.base, ServerQuery::default(), None),
        };
        let fresh = !requested;
        let recount = total.is_none();
        self.paging.server = Some(ServerPaging {
            base,
            limit: parsed.limit,
            offset: parsed.offset,
            total,
            counting: false,
            loading: false,
            applied,
        });
        self.page_size = None;
        self.page = 0;
        self.order = None;
        if recount {
            self.start_count(cx);
        }
        if fresh && !self.view_query().is_empty() {
            self.server_requery(cx);
        } else {
            self.paging.last_good = Some(self.snapshot_view());
        }
    }

    fn start_count(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(driver)) = (self.edit.connection, self.paging_driver(cx)) else {
            return;
        };
        let Some(server) = self.paging.server.as_mut() else {
            return;
        };
        server.counting = true;
        let base = filtered_statement(driver, &server.base, &server.applied);
        let sql = count_statement(driver, &base);
        let task = Session::global(cx).update(cx, |session, cx| {
            session.execute_untracked(
                id,
                sql,
                ExecuteOptions::default().with_row_limit(Some(1)),
                CancelToken::new(),
                cx,
            )
        });
        self.paging.count_task = Some(cx.spawn(async move |this, cx| {
            let outcomes = task.await;
            this.update(cx, |this, cx| {
                if let Some(server) = this.paging.server.as_mut()
                    && filtered_statement(driver, &server.base, &server.applied) == base
                {
                    server.counting = false;
                    server.total = outcomes.ok().as_deref().and_then(count_value);
                }
                this.paging.count_task = None;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn load_server_page(&mut self, offset: usize, limit: usize, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        if !self.changes.is_empty() {
            session::notify(
                cx,
                NotificationLevel::Warning,
                t("Unsaved changes in the results"),
                t("Save or discard them before loading another page."),
            );
            return;
        }
        let (Some(id), Some(driver)) = (self.edit.connection, self.paging_driver(cx)) else {
            return;
        };
        let Some(server) = self.paging.server.as_mut() else {
            return;
        };
        if server.loading {
            return;
        }
        server.loading = true;
        let query = self.paging.pending.as_ref().unwrap_or(&server.applied);
        let base = filtered_statement(driver, &server.base, query);
        let statement = page_statement(driver, &base, limit.max(1), offset);
        self.paging.requested = true;
        cx.emit(ResultsEvent::Reload {
            connection: id,
            statement,
            row_limit: Some(limit.max(1)),
        });
        cx.notify();
    }

    pub(crate) fn edge_page(&mut self, last: bool, cx: &mut Context<Self>) {
        let Some(server) = self.paging.server.clone() else {
            let page = if last {
                self.page_count().saturating_sub(1)
            } else {
                0
            };
            self.set_page(page, cx);
            return;
        };
        let limit = server.limit.max(1);
        let target = if last {
            server
                .total
                .map(|total| (total.saturating_sub(1) as usize / limit) * limit)
        } else {
            Some(0)
        };
        if let Some(target) = target.filter(|target| *target != server.offset) {
            self.load_server_page(target, limit, cx);
        }
    }

    pub(crate) fn step_page(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(server) = self.paging.server.clone() else {
            let page = if forward {
                self.page + 1
            } else {
                self.page.saturating_sub(1)
            };
            self.set_page(page, cx);
            return;
        };
        let limit = server.limit.max(1);
        if forward {
            let more = match server.total {
                Some(total) => ((server.offset + limit) as u64) < total,
                None => self.source_rows() >= limit,
            };
            if more {
                self.load_server_page(server.offset + limit, limit, cx);
            }
        } else if server.offset > 0 {
            self.load_server_page(server.offset.saturating_sub(limit), limit, cx);
        }
    }

    pub fn reload_failed(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.paging.requested = false;
        if let Some(server) = self.paging.server.as_mut() {
            server.loading = false;
        }
        if self.paging.pending.take().is_some() {
            self.restore_view(cx);
        }
        session::notify(
            cx,
            NotificationLevel::Error,
            t("Could not load the rows"),
            message,
        );
        cx.notify();
    }

    pub(crate) fn render_server_pager(
        &self,
        server: &ServerPaging,
        cx: &mut Context<Self>,
    ) -> (String, AnyElement) {
        let fetched = self.source_rows();
        let limit = server.limit.max(1);
        let offset = server.offset;
        let total_label = match (server.total, server.counting) {
            (Some(total), _) => thousands(total as usize),
            (None, true) => String::from("…"),
            (None, false) => String::from("?"),
        };
        let label = if fetched == 0 {
            ui::tf("No rows · of {}", &[&total_label])
        } else {
            let mut label = ui::tf(
                "Rows {}–{} of {}",
                &[
                    &thousands(offset + 1),
                    &thousands(offset + fetched),
                    &total_label,
                ],
            );
            if !server.applied.filters.is_empty() {
                label.push_str(ui::t(" · filtered"));
            }
            label
        };
        let page = offset / limit;
        let last_offset = server
            .total
            .map(|total| (total.saturating_sub(1) as usize / limit) * limit);
        let has_next = match server.total {
            Some(total) => ((offset + limit) as u64) < total,
            None => fetched >= limit,
        };
        let has_prev = offset > 0;
        let busy = server.loading || server.counting;
        let weak = cx.entity().downgrade();
        let size_options = PAGE_SIZES.into_iter().map(|size| {
            let view = weak.clone();
            SelectOption::new(ui::tf("{} / page", &[&thousands(size)]))
                .selected(size == limit)
                .on_select(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.load_server_page(offset - offset % size, size, cx)
                    })
                    .ok();
                })
        });
        let controls = h_flex()
            .gap_0p5()
            .when(busy, |this| {
                this.child(
                    Spinner::new()
                        .id("server-page-spinner")
                        .size(IconSize::XSmall)
                        .color(Color::Accent),
                )
            })
            .child(
                IconButton::new("server-page-first", IconName::ArrowLeft)
                    .size(ButtonSize::Compact)
                    .disabled(!has_prev || server.loading)
                    .tooltip(t("First page · Ctrl Alt Home"))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.load_server_page(0, limit, cx)),
                    ),
            )
            .child(
                IconButton::new("server-page-prev", IconName::ChevronLeft)
                    .size(ButtonSize::Compact)
                    .disabled(!has_prev || server.loading)
                    .tooltip(t("Previous page · Ctrl ←"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_server_page(offset.saturating_sub(limit), limit, cx)
                    })),
            )
            .child(
                Label::new(format!(
                    "{} / {}",
                    thousands(page + 1),
                    last_offset
                        .map_or_else(|| String::from("?"), |last| thousands(last / limit + 1))
                ))
                .size(LabelSize::XSmall)
                .color(Color::Placeholder)
                .mono(),
            )
            .child(
                IconButton::new("server-page-next", IconName::ChevronRight)
                    .size(ButtonSize::Compact)
                    .disabled(!has_next || server.loading)
                    .tooltip(t("Next page · Ctrl →"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_server_page(offset + limit, limit, cx)
                    })),
            )
            .child(
                IconButton::new("server-page-last", IconName::ArrowRight)
                    .size(ButtonSize::Compact)
                    .disabled(last_offset.is_none_or(|last| last <= offset) || server.loading)
                    .tooltip(t("Last page · Ctrl Alt End"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(last) = last_offset {
                            this.load_server_page(last, limit, cx)
                        }
                    })),
            )
            .child(
                Select::new(
                    "server-page-size",
                    ui::tf("{} / page", &[&thousands(limit)]),
                )
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Ghost)
                .disabled(server.loading)
                .options(size_options),
            )
            .into_any_element();
        (label, controls)
    }
}
