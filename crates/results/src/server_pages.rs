use domain::{NotificationLevel, QueryLanguage, Value};
use gpui::Task;
use session::{
    Session,
    db::{CancelToken, ExecuteOptions, StatementOutcome},
    paging::{count_statement, page_statement, paged_query},
};
use ui::prelude::*;

use crate::{
    ResultsView, editing::ResultsEvent, format::thousands, rows::DEFAULT_PAGE_SIZE,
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
}

#[derive(Default)]
pub(crate) struct PagingState {
    pub server: Option<ServerPaging>,
    pub requested: bool,
    pub count_task: Option<Task<()>>,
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
        (connection.driver.info().language == QueryLanguage::Sql).then_some(connection.driver)
    }

    pub(crate) fn detect_paging(&mut self, cx: &mut Context<Self>) {
        let requested = std::mem::take(&mut self.paging.requested);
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
        let keep_total = requested
            && previous
                .as_ref()
                .is_some_and(|previous| previous.base == parsed.base);
        let total = previous
            .filter(|_| keep_total)
            .and_then(|previous| previous.total);
        self.paging.server = Some(ServerPaging {
            base: parsed.base,
            limit: parsed.limit,
            offset: parsed.offset,
            total,
            counting: false,
            loading: false,
        });
        self.page_size = None;
        self.page = 0;
        if !keep_total {
            self.start_count(cx);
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
        let base = server.base.clone();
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
                    && server.base == base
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
                "Unsaved changes in the results",
                "Save or discard them before loading another page.",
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
        let statement = page_statement(driver, &server.base, limit.max(1), offset);
        self.paging.requested = true;
        cx.emit(ResultsEvent::Reload {
            connection: id,
            statement,
            row_limit: Some(limit.max(1)),
        });
        cx.notify();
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
        session::notify(
            cx,
            NotificationLevel::Error,
            "Could not load the rows",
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
            format!("No rows · of {total_label}")
        } else {
            format!(
                "Rows {}–{} of {total_label}",
                thousands(offset + 1),
                thousands(offset + fetched)
            )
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
            SelectOption::new(format!("{} / page", thousands(size)))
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
                    .tooltip("First page")
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.load_server_page(0, limit, cx)),
                    ),
            )
            .child(
                IconButton::new("server-page-prev", IconName::ChevronLeft)
                    .size(ButtonSize::Compact)
                    .disabled(!has_prev || server.loading)
                    .tooltip("Previous page")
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
                    .tooltip("Next page")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_server_page(offset + limit, limit, cx)
                    })),
            )
            .child(
                IconButton::new("server-page-last", IconName::ArrowRight)
                    .size(ButtonSize::Compact)
                    .disabled(last_offset.is_none_or(|last| last <= offset) || server.loading)
                    .tooltip("Last page")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(last) = last_offset {
                            this.load_server_page(last, limit, cx)
                        }
                    })),
            )
            .child(
                Select::new("server-page-size", format!("{} / page", thousands(limit)))
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .disabled(server.loading)
                    .options(size_options),
            )
            .into_any_element();
        (label, controls)
    }
}
