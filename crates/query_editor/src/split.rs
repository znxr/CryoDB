use actions::{
    assistant::FocusComposer,
    query::{ExplainQuery, FormatQuery, RunAll, RunQuery, SaveQuery},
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

fn editor_menu(
    menu: ContextMenu,
    item: &WeakEntity<QueryItem>,
    has_selection: bool,
    (can_undo, can_redo): (bool, bool),
    ai: bool,
    cx: &App,
) -> ContextMenu {
    let menu = menu
        .item(
            ContextMenuItem::new(if has_selection {
                t("Cut")
            } else {
                t("Cut line")
            })
            .icon(IconName::Copy)
            .key(ui::action_key(&actions::editor::Cut, cx).unwrap_or_default())
            .on_click(with_item(item, |item, cx| item.cut(cx))),
        )
        .item(
            ContextMenuItem::new(if has_selection {
                t("Copy")
            } else {
                t("Copy line")
            })
            .icon(IconName::Copy)
            .key(ui::action_key(&actions::editor::Copy, cx).unwrap_or_default())
            .on_click(with_item(item, |item, cx| item.copy(cx))),
        )
        .item(
            ContextMenuItem::new(t("Paste"))
                .icon(IconName::FileText)
                .key(ui::action_key(&actions::editor::Paste, cx).unwrap_or_default())
                .on_click(with_item(item, |item, cx| item.paste(cx))),
        )
        .item(
            ContextMenuItem::new(t("Select all"))
                .key(ui::action_key(&actions::editor::SelectAll, cx).unwrap_or_default())
                .on_click(with_item(item, |item, cx| item.select_all(cx))),
        )
        .separator()
        .item(
            ContextMenuItem::new(t("Undo"))
                .icon(IconName::Undo)
                .key(ui::action_key(&actions::editor::Undo, cx).unwrap_or_default())
                .disabled(!can_undo)
                .on_click(with_item(item, |item, cx| item.undo(cx))),
        )
        .item(
            ContextMenuItem::new(t("Redo"))
                .icon(IconName::Redo)
                .key(ui::action_key(&actions::editor::Redo, cx).unwrap_or_default())
                .disabled(!can_redo)
                .on_click(with_item(item, |item, cx| item.redo(cx))),
        )
        .item(
            ContextMenuItem::new(t("Find and replace…"))
                .icon(IconName::Search)
                .key(ui::action_key(&actions::editor::Find, cx).unwrap_or_default())
                .action(actions::editor::Find.boxed_clone()),
        )
        .separator()
        .entry(
            t("Toggle comment"),
            Some(IconName::Hash),
            with_item(item, |item, cx| item.toggle_comment(cx)),
        )
        .entry(
            t("Copy all"),
            Some(IconName::Copy),
            with_item(item, |item, cx| item.copy_all(cx)),
        )
        .separator()
        .header(t("Insert snippet"));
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
    let menu = menu.separator().action(
        t("Save query"),
        Some(IconName::Save),
        SaveQuery.boxed_clone(),
    );
    if !ai {
        return menu;
    }
    menu.action(
        t("Ask Cryo AI"),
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
        let run_label = self.run_label(cx);
        let has_selection = self.document.has_selection();
        let history = (self.history.can_undo(), self.history.can_redo());
        let editor = crate::editor_settings(cx);
        if !editor.word_wrap {
            self.wrap.cols.set(0);
        }
        let (matches, current_match) = match self.find.as_ref() {
            Some(find) => (
                find.matches
                    .iter()
                    .map(|found| {
                        (
                            self.document.cursor_at(found.start),
                            self.document.cursor_at(found.end),
                        )
                    })
                    .collect(),
                find.current,
            ),
            None => (std::rc::Rc::from([]), None),
        };
        let find_bar = self.render_find(cx);
        let code = CodeView::new(
            weak.clone(),
            self.focus_handle.clone(),
            self.document.lines.clone(),
            self.document.cursor,
            self.scroll.clone(),
        )
        .selection(self.document.selection())
        .carets(self.document.extra.clone())
        .matches(matches, current_match)
        .ghost(self.ghost_text())
        .flash(self.flash.clone())
        .error(self.error_range.as_ref().map(|range| {
            (
                self.document.cursor_at(range.start),
                self.document.cursor_at(range.end),
            )
        }))
        .completion(self.completion.as_ref().map(CompletionView::new))
        .wrap(editor.word_wrap.then(|| self.wrap.clone()))
        .block_cursor(editor.vim_mode && self.vim.block_cursor())
        .line_numbers(editor.line_numbers)
        .active_line(editor.highlight_active_line)
        .geometry(self.geometry.clone())
        .marked(self.marked.clone().map(|range| {
            (
                self.document.cursor_at(range.start),
                self.document.cursor_at(range.end),
            )
        }));
        v_flex()
            .id("query-code")
            .flex_1()
            .min_h_0()
            .w_full()
            .children(find_bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(code)
                    .when(editor.vim_mode, |this| {
                        this.child(
                            div().absolute().bottom_1().right_3().child(
                                Label::new(self.vim.mode.label())
                                    .size(LabelSize::XSmall)
                                    .mono()
                                    .color(Color::Muted),
                            ),
                        )
                    }),
            )
            .context_menu(move |menu, _, cx| {
                let menu = menu
                    .header(ui::tf("Line {}", &[&line]))
                    .item(
                        ContextMenuItem::new(run_label)
                            .icon(IconName::Play)
                            .key(ui::action_key(&RunQuery, cx).unwrap_or_default())
                            .disabled(!has_statement)
                            .action(RunQuery.boxed_clone()),
                    )
                    .item(
                        ContextMenuItem::new(t("Run all"))
                            .icon(IconName::PlayCircle)
                            .key(ui::action_key(&RunAll, cx).unwrap_or_default())
                            .disabled(!has_statement)
                            .action(RunAll.boxed_clone()),
                    )
                    .item(
                        ContextMenuItem::new(t("Explain"))
                            .icon(IconName::Zap)
                            .disabled(!has_statement)
                            .action(ExplainQuery.boxed_clone()),
                    )
                    .item(
                        ContextMenuItem::new(t("Format"))
                            .icon(IconName::Wand)
                            .disabled(!can_format)
                            .action(FormatQuery.boxed_clone()),
                    )
                    .separator();
                editor_menu(
                    menu,
                    &weak,
                    has_selection,
                    history,
                    workspace::ai_enabled(cx),
                    cx,
                )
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
