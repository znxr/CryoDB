use std::{ops::Range, rc::Rc};

use actions::editor::{Copy, Cut, Paste, SelectAll};
use gpui::{
    Bounds, DispatchPhase, FocusHandle, Hitbox, HitboxBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Point, ScrollHandle, WeakEntity, canvas, font,
};
use syntax::{HighlightedLine, styled_line};
use ui::prelude::*;

use crate::{
    QueryItem,
    completion::{Completion, CompletionKind},
    document::Cursor,
};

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
    selection: Option<(Cursor, Cursor)>,
    flash: Option<Range<usize>>,
    completion: Option<CompletionView>,
    ghost: Option<SharedString>,
    line_numbers: bool,
    active_line: bool,
}

#[derive(Clone, Copy)]
struct Geometry {
    bounds: Bounds<Pixels>,
    gutter: Pixels,
    char_width: Pixels,
    line_height: Pixels,
}

impl Geometry {
    fn locate(&self, point: Point<Pixels>, scroll: &ScrollHandle) -> Cursor {
        let offset = scroll.offset();
        let y = point.y - self.bounds.origin.y - offset.y - TOP_PADDING;
        let x = point.x - self.bounds.origin.x - offset.x - self.gutter - TEXT_INSET;
        let line = if y <= px(0.) {
            0
        } else {
            (y / self.line_height).floor() as usize
        };
        let column = if x <= px(0.) {
            0
        } else {
            (x / self.char_width).round() as usize
        };
        Cursor { line, column }
    }
}

fn selected_columns(
    selection: Option<(Cursor, Cursor)>,
    line: usize,
    length: usize,
) -> Option<(usize, usize, bool)> {
    let (start, end) = selection?;
    if line < start.line || line > end.line {
        return None;
    }
    let from = if line == start.line { start.column } else { 0 };
    let to = if line == end.line { end.column } else { length };
    let continues = line < end.line;
    (to > from || continues).then_some((from, to, continues))
}

fn mouse_layer(
    item: WeakEntity<QueryItem>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    gutter: Pixels,
    char_width: Pixels,
    line_height: Pixels,
) -> impl IntoElement {
    canvas(
        |bounds, window, _| (bounds, window.insert_hitbox(bounds, HitboxBehavior::Normal)),
        move |_, (bounds, hitbox): (Bounds<Pixels>, Hitbox), window, _| {
            let geometry = Geometry {
                bounds,
                gutter,
                char_width,
                line_height,
            };
            window.on_mouse_event({
                let item = item.clone();
                let scroll = scroll.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                        return;
                    }
                    let at = geometry.locate(event.position, &scroll);
                    match event.button {
                        MouseButton::Left => {
                            window.focus(&focus);
                            item.update(cx, |item, cx| {
                                item.mouse_down(at, event.click_count, event.modifiers.shift, cx)
                            })
                            .ok();
                        }
                        MouseButton::Right => {
                            item.update(cx, |item, cx| item.secondary_click(at, cx))
                                .ok();
                        }
                        _ => {}
                    }
                }
            });
            window.on_mouse_event({
                let item = item.clone();
                move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.pressed_button != Some(MouseButton::Left)
                    {
                        return;
                    }
                    let at = geometry.locate(event.position, &scroll);
                    item.update(cx, |item, cx| item.drag_to(at, cx)).ok();
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    item.update(cx, |item, _| item.end_drag()).ok();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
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
            selection: None,
            flash: None,
            completion: None,
            ghost: None,
            line_numbers: true,
            active_line: true,
        }
    }

    pub fn line_numbers(mut self, show: bool) -> Self {
        self.line_numbers = show;
        self
    }

    pub fn active_line(mut self, highlight: bool) -> Self {
        self.active_line = highlight;
        self
    }

    pub fn ghost(mut self, ghost: Option<SharedString>) -> Self {
        self.ghost = ghost;
        self
    }

    pub fn selection(mut self, selection: Option<(Cursor, Cursor)>) -> Self {
        self.selection = selection;
        self
    }

    pub fn flash(mut self, flash: Option<Range<usize>>) -> Self {
        self.flash = flash;
        self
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
        CompletionKind::Table => (IconName::Table, t("Tables")),
        CompletionKind::Column => (IconName::Columns, t("Columns")),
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
        let line_height = theme.fonts.mono_line_height();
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
        let selection = self.selection;
        let ghost = self.ghost.clone().filter(|_| focused);
        let flash = self.flash.clone();
        let flash_color = colors.accent.opacity(0.14);
        let gutter = if self.line_numbers {
            GUTTER_WIDTH
        } else {
            px(8.)
        };
        let line_numbers = self.line_numbers;
        let highlight_active = self.active_line;

        let rows = self
            .lines
            .iter()
            .enumerate()
            .map(|(ix, line)| {
                let active = ix == cursor.line;
                let flashing = flash.as_ref().is_some_and(|range| range.contains(&ix));
                let text = styled_line(line, &syntax);
                let highlight = selected_columns(selection, ix, line.text.chars().count()).map(
                    |(from, to, continues)| {
                        let extra = if continues { char_width } else { px(0.) };
                        div()
                            .absolute()
                            .top_0()
                            .left(char_width * from as f32)
                            .w(char_width * (to - from) as f32 + extra)
                            .h(line_height)
                            .bg(colors.selection)
                    },
                );

                h_flex()
                    .id(("code-line", ix))
                    .h(line_height)
                    .w_full()
                    .flex_none()
                    .cursor_text()
                    .when(active && highlight_active, |this| {
                        this.bg(colors.editor_active_line)
                    })
                    .when(flashing, |this| this.bg(flash_color))
                    .child(
                        div()
                            .w(gutter)
                            .flex_none()
                            .pr_4()
                            .text_right()
                            .text_color(if active {
                                colors.editor_active_line_number
                            } else {
                                colors.editor_line_number
                            })
                            .when(line_numbers, |this| {
                                this.child(SharedString::from((ix + 1).to_string()))
                            }),
                    )
                    .child(
                        div().pl(TEXT_INSET).child(
                            div()
                                .relative()
                                .h(line_height)
                                .whitespace_nowrap()
                                .text_color(syntax.identifier)
                                .children(highlight)
                                .child(text)
                                .when(active, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .top(px(2.))
                                            .left(column_offset)
                                            .w(px(2.))
                                            .h(line_height * 0.8)
                                            .bg(cursor_color),
                                    )
                                })
                                .when_some(ghost.clone().filter(|_| active), |this, ghost| {
                                    let mut lines = ghost.lines();
                                    let first = lines.next().unwrap_or("").to_string();
                                    let more = lines.count();
                                    this.child(
                                        h_flex()
                                            .absolute()
                                            .top_0()
                                            .left(column_offset + px(2.))
                                            .h(line_height)
                                            .gap_2()
                                            .text_color(colors.text_placeholder)
                                            .child(first)
                                            .child(
                                                div()
                                                    .px_1()
                                                    .rounded_sm()
                                                    .bg(colors.element)
                                                    .text_size(rems_from_px(10.))
                                                    .text_color(colors.text_muted)
                                                    .child(if more > 0 {
                                                        format!("Tab · Ctrl → · +{more} lines")
                                                    } else {
                                                        String::from("Tab · Ctrl →")
                                                    }),
                                            ),
                                    )
                                }),
                        ),
                    )
            })
            .collect::<Vec<_>>();

        let popover = self.completion.filter(|_| focused).map(|completion| {
            let top = TOP_PADDING + line_height * (cursor.line + 1) as f32;
            let left = gutter + TEXT_INSET + column_offset;
            render_completion(completion, self.item.clone(), top, left, cx)
        });

        let item = self.item.clone();
        let copy = self.item.clone();
        let cut = self.item.clone();
        let paste = self.item.clone();
        let select_all = self.item.clone();
        div()
            .id("code-view")
            .key_context("QueryEditor")
            .track_focus(&self.focus)
            .on_key_down(move |event, _, cx| {
                item.update(cx, |item, cx| item.handle_key(event, cx)).ok();
            })
            .on_action(move |_: &Copy, _, cx| {
                copy.update(cx, |item, cx| item.copy(cx)).ok();
            })
            .on_action(move |_: &Cut, _, cx| {
                cut.update(cx, |item, cx| item.cut(cx)).ok();
            })
            .on_action(move |_: &Paste, _, cx| {
                paste.update(cx, |item, cx| item.paste(cx)).ok();
            })
            .on_action(move |_: &SelectAll, _, cx| {
                select_all.update(cx, |item, cx| item.select_all(cx)).ok();
            })
            .relative()
            .size_full()
            .bg(colors.editor)
            .font_mono(cx)
            .text_size(mono_size)
            .line_height(line_height)
            .child(mouse_layer(
                self.item.clone(),
                self.focus.clone(),
                self.scroll.clone(),
                gutter,
                char_width,
                line_height,
            ))
            .child(
                div()
                    .id("code-scroll")
                    .relative()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pt(TOP_PADDING)
                    .pb_8()
                    .children(rows)
                    .children(popover),
            )
    }
}
