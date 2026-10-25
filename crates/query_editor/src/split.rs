use actions::{
    assistant::ToggleAssistant,
    query::{ExplainQuery, FormatQuery, RunQuery, SaveQuery, ToggleResults},
};
use domain::NotificationLevel;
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

fn editor_menu(menu: ContextMenu, item: &WeakEntity<QueryItem>, results_open: bool) -> ContextMenu {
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
    let ask = item.clone();
    menu.separator()
        .item(
            ContextMenuItem::new("Show results")
                .checked(results_open)
                .action(ToggleResults.boxed_clone()),
        )
        .action("Save query", Some(IconName::Save), SaveQuery.boxed_clone())
        .separator()
        .entry(
            "Ask Cryo AI about this query",
            Some(IconName::Sparkles),
            move |window, cx| {
                let title = ask
                    .read_with(cx, |item, _| SharedString::from(&item.document.doc.title))
                    .unwrap_or_default();
                window.dispatch_action(ToggleAssistant.boxed_clone(), cx);
                session::notify(
                    cx,
                    NotificationLevel::Info,
                    "Shared with Cryo AI",
                    format!("{title} was attached to the assistant as context."),
                );
            },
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
        let results_open = self.results_open;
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
                    .action(
                        "Run statement",
                        Some(IconName::Play),
                        RunQuery.boxed_clone(),
                    )
                    .action("Explain", Some(IconName::Zap), ExplainQuery.boxed_clone())
                    .action("Format", Some(IconName::Wand), FormatQuery.boxed_clone())
                    .separator();
                editor_menu(menu, &weak, results_open)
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
