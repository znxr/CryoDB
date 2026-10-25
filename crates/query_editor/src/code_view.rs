use std::rc::Rc;

use gpui::{FocusHandle, MouseButton, ScrollHandle, WeakEntity, font};
use syntax::{HighlightedLine, styled_line};
use ui::prelude::*;

use crate::{
    QueryItem,
    completion::{Completion, CompletionKind},
    document::Cursor,
};

const LINE_HEIGHT: Pixels = px(20.);
const GUTTER_WIDTH: Pixels = px(56.);
const TEXT_INSET: Pixels = px(8.);
const TOP_PADDING: Pixels = px(8.);
const POPOVER_WIDTH: Pixels = px(260.);

pub(crate) struct CompletionView {
    kind: CompletionKind,
    items: Rc<[SharedString]>,
    selected: usize,
}

impl CompletionView {
    pub fn new(completion: &Completion) -> Self {
        Self {
            kind: completion.kind,
            items: completion.items.clone(),
            selected: completion.selected,
        }
    }
}

#[derive(IntoElement)]
pub(crate) struct CodeView {
    item: WeakEntity<QueryItem>,
    focus: FocusHandle,
    lines: Rc<[HighlightedLine]>,
    cursor: Cursor,
    scroll: ScrollHandle,
    completion: Option<CompletionView>,
}

impl CodeView {
    pub fn new(
        item: WeakEntity<QueryItem>,
        focus: FocusHandle,
        lines: Rc<[HighlightedLine]>,
        cursor: Cursor,
        scroll: ScrollHandle,
    ) -> Self {
        Self {
            item,
            focus,
            lines,
            cursor,
            scroll,
            completion: None,
        }
    }

    pub fn completion(mut self, completion: Option<CompletionView>) -> Self {
        self.completion = completion;
        self
    }
}

fn render_completion(
    completion: CompletionView,
    item: WeakEntity<QueryItem>,
    top: Pixels,
    left: Pixels,
    cx: &App,
) -> impl IntoElement + use<> {
    let colors = cx.theme().colors;
    let (icon, title) = match completion.kind {
        CompletionKind::Table => (IconName::Table, "Tables"),
        CompletionKind::Column => (IconName::Columns, "Columns"),
    };
    let rows = completion
        .items
        .iter()
        .enumerate()
        .map(|(ix, name)| {
            let selected = ix == completion.selected;
            let item = item.clone();
            h_flex()
                .id(("completion", ix))
                .w_full()
                .h(px(24.))
                .px_2()
                .gap_2()
                .rounded_sm()
                .cursor_pointer()
                .when(selected, |this| this.bg(colors.element_selected))
                .hover(|style| style.bg(colors.element_hover))
                .child(Icon::new(icon).size(IconSize::XSmall).color(Color::Muted))
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(name.clone())
                            .size(LabelSize::Small)
                            .mono()
                            .truncate(),
                    ),
                )
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    item.update(cx, |item, cx| item.pick_completion(Some(ix), cx))
                        .ok();
                })
        })
        .collect::<Vec<_>>();

    v_flex()
        .id("query-completion")
        .absolute()
        .top(top)
        .left(left)
        .w(POPOVER_WIDTH)
        .p_1()
        .gap_0p5()
        .elevation_1(cx)
        .font_ui(cx)
        .occlude()
        .child(
            h_flex()
                .w_full()
                .px_2()
                .pb_1()
                .justify_between()
                .child(
                    Label::new(title)
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .child(
                    Label::new("↑↓ select · Enter insert · Esc close")
                        .size(LabelSize::XSmall)
                        .color(Color::Placeholder),
                ),
        )
        .children(rows)
}

impl RenderOnce for CodeView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let colors = theme.colors;
        let syntax = theme.syntax;
        let mono_size = theme.fonts.mono_size;
        let font_id = window
            .text_system()
            .resolve_font(&font(theme.fonts.mono.clone()));
        let char_width = window
            .text_system()
            .em_advance(font_id, mono_size)
            .unwrap_or(mono_size * 0.6);
        let cursor = self.cursor;
        let focused = self.focus.is_focused(window);
        let cursor_color = if focused {
            colors.editor_cursor
        } else {
            colors.editor_cursor.opacity(0.35)
        };
        let column_offset = char_width * cursor.column as f32;

        let rows = self
            .lines
            .iter()
            .enumerate()
            .map(|(ix, line)| {
                let active = ix == cursor.line;
                let text = styled_line(line, &syntax);
                let item = self.item.clone();
                let focus = self.focus.clone();

                h_flex()
                    .id(("code-line", ix))
                    .h(LINE_HEIGHT)
                    .w_full()
                    .flex_none()
                    .cursor_text()
                    .when(active, |this| this.bg(colors.editor_active_line))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.focus(&focus);
                        item.update(cx, |item, cx| item.click_line(ix, cx)).ok();
                    })
                    .on_mouse_down(MouseButton::Right, {
                        let item = self.item.clone();
                        move |_, _, cx| {
                            item.update(cx, |item, cx| {
                                if item.document.cursor.line != ix {
                                    item.click_line(ix, cx);
                                }
                            })
                            .ok();
                        }
                    })
                    .child(
                        div()
                            .w(GUTTER_WIDTH)
                            .flex_none()
                            .pr_4()
                            .text_right()
                            .text_color(if active {
                                colors.editor_active_line_number
                            } else {
                                colors.editor_line_number
                            })
                            .child(SharedString::from((ix + 1).to_string())),
                    )
                    .child(
                        div().pl(TEXT_INSET).child(
                            div()
                                .relative()
                                .whitespace_nowrap()
                                .text_color(syntax.identifier)
                                .child(text)
                                .when(active, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .top(px(2.))
                                            .left(column_offset)
                                            .w(px(2.))
                                            .h(px(16.))
                                            .bg(cursor_color),
                                    )
                                }),
                        ),
                    )
            })
            .collect::<Vec<_>>();

        let popover = self.completion.filter(|_| focused).map(|completion| {
            let top = TOP_PADDING + LINE_HEIGHT * (cursor.line + 1) as f32;
            let left = GUTTER_WIDTH + TEXT_INSET + column_offset;
            render_completion(completion, self.item.clone(), top, left, cx)
        });

        let item = self.item.clone();
        let focus = self.focus.clone();
        div()
            .id("code-view")
            .key_context("QueryEditor")
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, move |_, window, _| window.focus(&focus))
            .on_key_down(move |event, _, cx| {
                item.update(cx, |item, cx| item.handle_key(event, cx)).ok();
            })
            .relative()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .bg(colors.editor)
            .font_mono(cx)
            .text_size(mono_size)
            .line_height(LINE_HEIGHT)
            .pt(TOP_PADDING)
            .pb_8()
            .children(rows)
            .children(popover)
    }
}
