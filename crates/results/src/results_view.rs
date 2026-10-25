use std::{
    collections::HashMap,
    sync::{Arc, atomic::AtomicBool},
};

use actions::grid::{ClearSelection, CopySelection, SelectAll};
use domain::ResultSet;
use gpui::{FocusHandle, Focusable, MouseButton, Task, UniformListScrollHandle};
use ui::{EmptyState, prelude::*};

use crate::{
    aggregate::Summary,
    columns::ColumnLayout,
    filters::FilterChip,
    plan::{PlanRequest, PlanState},
    rows::DEFAULT_PAGE_SIZE,
    selection::{DragMode, Selection},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ResultsTab {
    Data,
    Messages,
    Plan,
}

pub struct ResultsView {
    pub(crate) result: Option<Arc<dyn ResultSet>>,
    pub(crate) layout: Option<ColumnLayout>,
    pub(crate) layouts: HashMap<SharedString, ColumnLayout>,
    pub(crate) selection: Option<Selection>,
    pub(crate) dragging: Option<DragMode>,
    pub(crate) summary: Option<Summary>,
    pub(crate) scroll: UniformListScrollHandle,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) filters: Vec<FilterChip>,
    pub(crate) filter_bar: bool,
    pub(crate) next_filter: usize,
    pub(crate) page: usize,
    pub(crate) page_size: Option<usize>,
    pub(crate) order: Option<Arc<[u32]>>,
    pub(crate) filtering: bool,
    pub(crate) filter_task: Option<Task<()>>,
    pub(crate) filter_cancel: Arc<AtomicBool>,
    pub(crate) exporting: Option<SharedString>,
    pub(crate) export_task: Option<Task<()>>,
    pub(crate) plan_request: Option<PlanRequest>,
    pub(crate) plan: Option<PlanState>,
    pub(crate) plan_running: bool,
    pub(crate) plan_task: Option<Task<()>>,
    pub(crate) tab: ResultsTab,
}

impl ResultsView {
    pub fn new(result: Option<Arc<dyn ResultSet>>, cx: &mut Context<Self>) -> Self {
        let layout = result.as_deref().map(ColumnLayout::new);
        Self {
            result,
            layout,
            layouts: HashMap::new(),
            selection: None,
            dragging: None,
            summary: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            filters: Vec::new(),
            filter_bar: false,
            next_filter: 1,
            page: 0,
            page_size: Some(DEFAULT_PAGE_SIZE),
            order: None,
            filtering: false,
            filter_task: None,
            filter_cancel: Arc::new(AtomicBool::new(false)),
            exporting: None,
            export_task: None,
            plan_request: None,
            plan: None,
            plan_running: false,
            plan_task: None,
            tab: ResultsTab::Data,
        }
    }

    pub fn set_result(&mut self, result: Option<Arc<dyn ResultSet>>, cx: &mut Context<Self>) {
        if let (Some(previous), Some(layout)) = (self.result.as_ref(), self.layout.take()) {
            self.layouts
                .insert(SharedString::from(previous.statement().to_owned()), layout);
        }
        self.layout = result.as_deref().map(|result| {
            self.layouts
                .remove(result.statement())
                .filter(|layout| layout.widths.len() == result.columns().len())
                .unwrap_or_else(|| ColumnLayout::new(result))
        });
        self.result = result;
        self.retain_filters();
        self.refilter(cx);
    }

    pub fn show_data(&mut self, cx: &mut Context<Self>) {
        self.set_tab(ResultsTab::Data, cx);
    }

    pub fn row_count(&self) -> Option<usize> {
        self.result.as_ref().map(|_| self.filtered_rows())
    }

    pub fn elapsed_ms(&self) -> Option<u128> {
        self.result
            .as_ref()
            .map(|result| result.elapsed().as_millis())
    }

    pub fn show_plan(&mut self, cx: &mut Context<Self>) {
        self.set_tab(ResultsTab::Plan, cx);
    }

    pub(crate) fn set_tab(&mut self, tab: ResultsTab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    fn render_data(&self, result: &Arc<dyn ResultSet>, cx: &mut Context<Self>) -> AnyElement {
        let Some(layout) = self.layout.as_ref() else {
            return div().into_any_element();
        };
        let grid = self.render_grid(result.as_ref(), layout, cx);
        div()
            .id("grid-viewport")
            .key_context("Grid")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &ClearSelection, _, cx| this.clear_selection(cx)))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = None),
            )
            .flex_1()
            .min_h_0()
            .child(grid)
            .into_any_element()
    }
}

impl Focusable for ResultsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ResultsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let data_tab = self.tab == ResultsTab::Data;
        let body = match (self.result.clone(), self.tab) {
            (_, ResultsTab::Plan) => self.render_plan(cx),
            (None, _) => EmptyState::new(
                IconName::Table,
                "No results yet",
                "Run a query to see rows here.",
            )
            .into_any_element(),
            (Some(result), ResultsTab::Data) => self.render_data(&result, cx),
            (Some(result), ResultsTab::Messages) => self.render_messages(result.as_ref(), cx),
        };
        let has_result = self.result.is_some();

        v_flex()
            .size_full()
            .bg(colors.surface)
            .child(self.render_toolbar(cx))
            .when(data_tab && has_result && self.filter_bar, |this| {
                this.child(self.render_filter_bar(cx))
            })
            .child(v_flex().flex_1().min_h_0().child(body))
            .when(data_tab && has_result, |this| {
                this.child(self.render_footer(cx))
            })
    }
}
