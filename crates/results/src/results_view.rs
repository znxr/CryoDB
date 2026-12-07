use std::{
    collections::HashMap,
    rc::Rc,
    sync::{Arc, atomic::AtomicBool},
};

use actions::grid::{
    AddRow, ApplyChanges, CancelCellEdit, ClearSelection, CopySelection, DeleteRows,
    DiscardChanges, DuplicateRows, EditCell, FirstResultsPage, LastResultsPage, MoveDown, MoveLeft,
    MoveRight, MoveToFirstRow, MoveToLastRow, MoveToRowEnd, MoveToRowStart, MoveUp, NextCell,
    NextResultsPage, OpenReferencedRow, PageDown, PageUp, PreviousCell, PreviousResultsPage,
    RedoChange, RevertSelection, SelectAll, SelectDown, SelectLeft, SelectRight, SelectUp, SetNull,
    UndoChange,
};
use domain::ResultSet;
use gpui::{
    EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseMoveEvent, ScrollHandle,
    Task, UniformListScrollHandle,
};
use session::CellInput;
use ui::{EmptyState, prelude::*};

use crate::{
    aggregate::Summary,
    columns::ColumnLayout,
    editing::{CellEditor, Changes, EditState, Editing, ResultsEvent},
    filters::FilterChip,
    plan::{PlanRequest, PlanState},
    rows::DEFAULT_PAGE_SIZE,
    scrollbars::ScrollbarDrag,
    selection::{DragMode, Selection},
    server_pages::PagingState,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ResultsTab {
    Data,
    Messages,
    Plan,
    Chart,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MessageLevel {
    Statement,
    Info,
    Success,
    Warning,
    Error,
}

impl MessageLevel {
    pub(crate) fn color(self) -> Color {
        match self {
            Self::Statement => Color::Muted,
            Self::Info => Color::Info,
            Self::Success => Color::Success,
            Self::Warning => Color::Warning,
            Self::Error => Color::Danger,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ResultMessage {
    pub level: MessageLevel,
    pub text: SharedString,
}

impl ResultMessage {
    pub fn new(level: MessageLevel, text: impl Into<SharedString>) -> Self {
        Self {
            level,
            text: text.into(),
        }
    }
}

type NoticeHandler = Rc<dyn Fn(&mut Window, &mut App)>;

struct NoticeAction {
    label: SharedString,
    icon: IconName,
    handler: NoticeHandler,
}

pub(crate) struct ResultsNotice {
    icon: IconName,
    title: SharedString,
    detail: SharedString,
    action: Option<NoticeAction>,
}

pub struct ResultsView {
    pub(crate) toolbar_width: ui::WidthProbe,
    pub(crate) result: Option<Arc<dyn ResultSet>>,
    pub(crate) sets: Vec<Arc<dyn ResultSet>>,
    pub(crate) notice: Option<ResultsNotice>,
    pub(crate) messages: Vec<ResultMessage>,
    pub(crate) layout: Option<ColumnLayout>,
    pub(crate) layouts: HashMap<SharedString, ColumnLayout>,
    pub(crate) selection: Option<Selection>,
    pub(crate) dragging: Option<DragMode>,
    pub(crate) summary: Option<Summary>,
    pub(crate) scroll: UniformListScrollHandle,
    pub(crate) hscroll: ScrollHandle,
    pub(crate) scrollbar_drag: Option<ScrollbarDrag>,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) filters: Vec<FilterChip>,
    pub(crate) filter_bar: bool,
    pub(crate) match_any: bool,
    pub(crate) vector_columns: Vec<bool>,
    pub(crate) next_filter: usize,
    pub(crate) pending_equal: Vec<(SharedString, SharedString)>,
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
    pub(crate) plan_as_text: bool,
    pub(crate) chart: crate::chart_tab::ChartSetup,
    pub(crate) plan_task: Option<Task<()>>,
    pub(crate) tab: ResultsTab,
    pub(crate) editing: Editing,
    pub(crate) changes: Changes,
    pub(crate) editor: Option<CellEditor>,
    pub(crate) edit: EditState,
    pub(crate) paging: PagingState,
    _settings: gpui::Subscription,
}

impl EventEmitter<ResultsEvent> for ResultsView {}

impl ResultsView {
    pub fn new(result: Option<Arc<dyn ResultSet>>, cx: &mut Context<Self>) -> Self {
        let layout = result.as_deref().map(ColumnLayout::new);
        let mut view = Self {
            result,
            sets: Vec::new(),
            notice: None,
            messages: Vec::new(),
            layout,
            layouts: HashMap::new(),
            selection: None,
            dragging: None,
            summary: None,
            scroll: UniformListScrollHandle::new(),
            hscroll: ScrollHandle::new(),
            scrollbar_drag: None,
            toolbar_width: Default::default(),
            focus_handle: cx.focus_handle(),
            filters: Vec::new(),
            filter_bar: false,
            match_any: false,
            vector_columns: Vec::new(),
            next_filter: 1,
            pending_equal: Vec::new(),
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
            plan_as_text: false,
            chart: Default::default(),
            plan_task: None,
            tab: ResultsTab::Data,
            editing: Editing::Off,
            changes: Changes::default(),
            editor: None,
            edit: EditState::default(),
            paging: PagingState::default(),
            _settings: cx.observe_global::<settings::Settings>(|_, cx| {
                crate::format::sync_max_cell_chars(cx);
                cx.notify();
            }),
        };
        crate::format::sync_max_cell_chars(cx);
        view.watch_catalog(cx);
        view
    }

    pub fn set_results(&mut self, sets: Vec<Arc<dyn ResultSet>>, cx: &mut Context<Self>) {
        let last = sets.last().cloned();
        self.set_result(last, cx);
        self.sets = if sets.len() > 1 { sets } else { Vec::new() };
    }

    pub(crate) fn active_set(&self) -> Option<usize> {
        let current = self.result.as_ref()?;
        self.sets
            .iter()
            .position(|set| std::ptr::addr_eq(Arc::as_ptr(set), Arc::as_ptr(current)))
    }

    pub(crate) fn select_set(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.active_set() == Some(ix) || !self.changes.is_empty() {
            return;
        }
        let Some(set) = self.sets.get(ix).cloned() else {
            return;
        };
        let sets = std::mem::take(&mut self.sets);
        let messages = std::mem::take(&mut self.messages);
        self.set_result(Some(set), cx);
        self.sets = sets;
        self.messages = messages;
        self.set_tab(ResultsTab::Data, cx);
        cx.notify();
    }

    pub fn set_result(&mut self, result: Option<Arc<dyn ResultSet>>, cx: &mut Context<Self>) {
        self.sets.clear();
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
        self.notice = None;
        self.messages.clear();
        self.changes = Changes::default();
        self.editor = None;
        self.edit.base = None;
        self.edit.clear_history();
        self.retain_filters();
        self.detect_paging(cx);
        self.refilter(cx);
        if self.result.is_some() && !self.pending_equal.is_empty() {
            let pending = std::mem::take(&mut self.pending_equal);
            self.filter_equal(pending, cx);
        }
        self.detect_editing(cx);
        self.refresh_vector_columns(cx);
    }

    pub fn show_notice(
        &mut self,
        icon: IconName,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.set_result(None, cx);
        self.notice = Some(ResultsNotice {
            icon,
            title: title.into(),
            detail: detail.into(),
            action: None,
        });
        self.set_tab(ResultsTab::Data, cx);
    }

    pub fn set_notice_action(
        &mut self,
        label: impl Into<SharedString>,
        icon: IconName,
        handler: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        if let Some(notice) = self.notice.as_mut() {
            notice.action = Some(NoticeAction {
                label: label.into(),
                icon,
                handler: Rc::new(handler),
            });
            cx.notify();
        }
    }

    pub fn set_messages(&mut self, messages: Vec<ResultMessage>, cx: &mut Context<Self>) {
        self.messages = messages;
        cx.notify();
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

    fn render_notice(&self) -> AnyElement {
        let Some(notice) = self.notice.as_ref() else {
            return EmptyState::new(
                IconName::Table,
                t("No results yet"),
                t("Run a query to see rows here."),
            )
            .into_any_element();
        };
        let state = EmptyState::new(notice.icon, notice.title.clone(), notice.detail.clone());
        match notice.action.as_ref() {
            Some(action) => {
                let handler = action.handler.clone();
                state
                    .action(
                        Button::new("results-notice-action", action.label.clone())
                            .icon(action.icon)
                            .style(ButtonStyle::Filled)
                            .on_click(move |_, window, cx| handler(window, cx)),
                    )
                    .into_any_element()
            }
            None => state.into_any_element(),
        }
    }

    fn render_data(&self, result: &Arc<dyn ResultSet>, cx: &mut Context<Self>) -> AnyElement {
        let Some(layout) = self.layout.as_ref() else {
            return div().into_any_element();
        };
        let grid = self.render_grid(result.as_ref(), layout, cx);
        let editor = self.render_cell_editor(cx);
        let scrollbars = self.render_scrollbars(cx);
        div()
            .id("grid-viewport")
            .key_context("Grid")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &ClearSelection, _, cx| this.clear_selection(cx)))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &EditCell, window, cx| this.edit_active(window, cx)))
            .on_action(
                cx.listener(|this, _: &CancelCellEdit, window, cx| this.cancel_edit(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &NextCell, window, cx| this.step_cell(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousCell, window, cx| this.step_cell(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SetNull, _, cx| {
                    this.set_selection_input(CellInput::Null, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &DeleteRows, _, cx| this.toggle_delete_rows(cx)))
            .on_action(cx.listener(|this, _: &AddRow, window, cx| this.add_row(window, cx)))
            .on_action(cx.listener(|this, _: &NextResultsPage, _, cx| this.step_page(true, cx)))
            .on_action(cx.listener(|this, _: &FirstResultsPage, _, cx| this.edge_page(false, cx)))
            .on_action(cx.listener(|this, _: &LastResultsPage, _, cx| this.edge_page(true, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousResultsPage, _, cx| this.step_page(false, cx)),
            )
            .on_action(
                cx.listener(|this, _: &DuplicateRows, window, cx| this.duplicate_rows(window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenReferencedRow, window, cx| {
                this.follow_active_reference(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &actions::grid::ViewCell, window, cx| {
                    this.view_active_cell(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &RevertSelection, _, cx| this.revert_selection(cx)))
            .on_action(cx.listener(|this, _: &UndoChange, window, cx| this.undo(window, cx)))
            .on_action(cx.listener(|this, _: &RedoChange, window, cx| this.redo(window, cx)))
            .on_action(cx.listener(|this, _: &ApplyChanges, _, cx| this.apply_changes(cx)))
            .on_action(cx.listener(|this, _: &DiscardChanges, _, cx| this.discard_changes(cx)))
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_active(-1, 0, false, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_active(1, 0, false, cx)))
            .on_action(cx.listener(|this, _: &MoveLeft, _, cx| this.move_active(0, -1, false, cx)))
            .on_action(cx.listener(|this, _: &MoveRight, _, cx| this.move_active(0, 1, false, cx)))
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.move_active(-1, 0, true, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.move_active(1, 0, true, cx)))
            .on_action(cx.listener(|this, _: &SelectLeft, _, cx| this.move_active(0, -1, true, cx)))
            .on_action(cx.listener(|this, _: &SelectRight, _, cx| this.move_active(0, 1, true, cx)))
            .on_action(cx.listener(|this, _: &MoveToRowStart, _, cx| {
                this.move_active(0, isize::MIN, false, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveToRowEnd, _, cx| {
                this.move_active(0, isize::MAX, false, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveToFirstRow, _, cx| {
                this.move_active(isize::MIN, 0, false, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveToLastRow, _, cx| {
                this.move_active(isize::MAX, 0, false, cx)
            }))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.move_active(-20, 0, false, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.move_active(20, 0, false, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.type_to_edit(event, window, cx)
            }))
            .on_mouse_move(
                cx.listener(|this, event: &MouseMoveEvent, _, cx| this.drag_scrollbar(event, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.dragging = None;
                    this.scrollbar_drag = None;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.dragging = None;
                    this.scrollbar_drag = None;
                }),
            )
            .relative()
            .flex_1()
            .min_h_0()
            .child(grid)
            .children(scrollbars)
            .children(editor)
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
            (_, ResultsTab::Chart) => self.render_chart_tab(cx),
            (_, ResultsTab::Messages) if !self.messages.is_empty() => {
                self.render_message_list(&self.messages, cx)
            }
            (None, _) => self.render_notice(),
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
