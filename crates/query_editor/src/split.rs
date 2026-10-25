use actions::{
    assistant::FocusComposer,
    query::{ExplainQuery, FormatQuery, RunQuery, SaveQuery},
};
use gpui::{Action, DragMoveEvent, WeakEntity};
use ui::{ContextMenu, ContextMenuItem, DraggedResize, ResizeHandle, prelude::*};

use crate::{
    QueryItem,
    code_view::{CodeView, CompletionView},
    sql::SNIPPETS,
};

const RESULTS_HANDLE: &str = "query-results";
const MIN_PANE_HEIGHT: Pixels = px(120.);

fn with_item(
    item: &WeakEntity<QueryItem>,
    update: impl Fn(&mut QueryItem, &mut Context<QueryItem>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let item = item.clone();
    move |_, cx| {
        item.update(cx, |item, cx| update(item, cx)).ok();
    }
}

fn editor_menu(menu: ContextMenu, item: &WeakEntity<QueryItem>) -> ContextMenu {
    let menu = menu
        .entry(
            "Toggle comment",
            Some(IconName::Hash),
            with_item(item, |item, cx| item.toggle_comment(cx)),
        )
        .entry(
            "Copy line",
            Some(IconName::Copy),
            with_item(item, |item, cx| item.copy_line(cx)),
        )
        .entry(
            "Copy all",
            Some(IconName::Copy),
            with_item(item, |item, cx| item.copy_all(cx)),
        )
        .separator()
        .header("Insert snippet");
    let menu = SNIPPETS
        .iter()
        .enumerate()
        .fold(menu, |menu, (ix, (name, _))| {
            menu.entry(
                *name,
                Some(IconName::Code),
                with_item(item, move |item, cx| item.insert_snippet(ix, cx)),
            )
        });
    menu.separator()
        .action("Save query", Some(IconName::Save), SaveQuery.boxed_clone())
        .action(
            "Ask Cryo AI",
            Some(IconName::Sparkles),
            FocusComposer.boxed_clone(),
        )
}

impl QueryItem {
    fn resize_results(
        &mut self,
        event: &DragMoveEvent<DraggedResize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).id.as_ref() != RESULTS_HANDLE {
            return;
        }
        let bounds = event.bounds;
        let max = (bounds.size.height - MIN_PANE_HEIGHT).max(MIN_PANE_HEIGHT);
        let height = (bounds.bottom() - event.event.position.y).clamp(MIN_PANE_HEIGHT, max);
        self.results_height = Some(height);
        cx.notify();
    }

    fn render_code(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let has_statement = self.has_statement();
        let can_format = self.can_format(cx);
        let weak = cx.entity().downgrade();
        let line = self.document.cursor.line + 1;
        let code = CodeView::new(
            weak.clone(),
            self.focus_handle.clone(),
            self.document.lines.clone(),
            self.document.cursor,
            self.scroll.clone(),
        )
        .completion(self.completion.as_ref().map(CompletionView::new));
        div()
            .id("query-code")
            .flex_1()
            .min_h_0()
            .w_full()
            .child(code)
            .context_menu(move |menu, _, _| {
                let menu = menu
                    .header(format!("Line {line}"))
                    .item(
                        ContextMenuItem::new("Run")
                            .icon(IconName::Play)
                            .disabled(!has_statement)
                            .action(RunQuery.boxed_clone()),
                    )
                    .item(
                        ContextMenuItem::new("Explain")
                            .icon(IconName::Zap)
                            .disabled(!has_statement)
                            .action(ExplainQuery.boxed_clone()),
                    )
                    .item(
                        ContextMenuItem::new("Format")
                            .icon(IconName::Wand)
                            .disabled(!can_format)
                            .action(FormatQuery.boxed_clone()),
                    )
                    .separator();
                editor_menu(menu, &weak)
            })
    }

    pub(crate) fn render_split(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let code = self.render_code(cx);
        if !self.results_open {
            return v_flex().flex_1().min_h_0().w_full().child(code);
        }

        let weak = cx.entity().downgrade();
        let results_height = self.results_height;
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .on_drag_move(cx.listener(Self::resize_results))
            .child(code)
            .child(
                ResizeHandle::horizontal(RESULTS_HANDLE).on_reset(move |_, cx| {
                    weak.update(cx, |item, cx| {
                        item.results_height = None;
                        cx.notify();
                    })
                    .ok();
                }),
            )
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .min_h(MIN_PANE_HEIGHT)
                    .map(|this| match results_height {
                        Some(height) => this.h(height),
                        None => this.h(relative(0.5)),
                    })
                    .child(self.results.clone()),
            )
    }
}
