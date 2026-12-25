use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use actions::editor::{
    AddCursorAbove, AddCursorBelow, Copy, Cut, Find, FindNext, FindPrevious, Paste, Redo, Replace,
    SelectAll, SelectAllOccurrences, SelectNextOccurrence, Undo,
};
use gpui::{
    Bounds, DispatchPhase, ElementInputHandler, FocusHandle, Hitbox, HitboxBehavior, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Point, ScrollHandle, ShapedLine, TextRun,
    UnderlineStyle, WeakEntity, canvas, font, point,
};
use syntax::{HighlightedLine, styled_line};
use ui::prelude::*;
use unicode_width::UnicodeWidthChar;

use crate::{
    QueryItem,
    completion::{Completion, CompletionKind},
    document::{Caret, Cursor},
};

pub(crate) type Span = (Cursor, Cursor);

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
    carets: Vec<Caret>,
    matches: Rc<[Span]>,
    current_match: Option<usize>,
    flash: Option<Range<usize>>,
    error: Option<Span>,
    completion: Option<CompletionView>,
    ghost: Option<SharedString>,
    line_numbers: bool,
    active_line: bool,
    block_cursor: bool,
    wrap: Option<WrapState>,
    geometry: GeometryCell,
    marked: Option<Span>,
}

pub(crate) type GeometryCell = Rc<RefCell<Option<Geometry>>>;

#[derive(Clone, Default)]
pub(crate) struct WrapState {
    pub width: Rc<Cell<Pixels>>,
    pub cols: Rc<Cell<usize>>,
}

pub(crate) fn chunks(text: &str, cols: usize) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let length = chars.len();
    if cols == 0 {
        return vec![(0, length)];
    }
    let mut parts = Vec::new();
    let mut start = 0;
    loop {
        let mut limit = start;
        let mut used = 0;
        while limit < length {
            used += chars[limit].width().unwrap_or(1);
            if used > cols {
                break;
            }
            limit += 1;
        }
        let limit = limit.max(start + 1).min(length);
        if limit == length {
            parts.push((start, length));
            return parts;
        }
        let end = (start + (limit - start) / 2..limit)
            .rev()
            .find(|ix| chars[*ix].is_whitespace())
            .map_or(limit, |ix| ix + 1);
        parts.push((start, end));
        start = end;
    }
}

pub(crate) fn visual_row(lines: &[HighlightedLine], cols: usize, cursor: Cursor) -> usize {
    if cols == 0 {
        return cursor.line;
    }
    let before: usize = lines
        .iter()
        .take(cursor.line)
        .map(|line| chunks(&line.text, cols).len())
        .sum();
    let parts = lines
        .get(cursor.line)
        .map_or_else(|| vec![(0, 0)], |line| chunks(&line.text, cols));
    let last = parts.len() - 1;
    let within = parts
        .iter()
        .position(|(_, end)| cursor.column < *end)
        .unwrap_or(last)
        .min(last);
    before + within
}

fn byte_at(text: &str, column: usize) -> usize {
    text.char_indices()
        .nth(column)
        .map_or(text.len(), |(index, _)| index)
}

fn chunk_line(line: &HighlightedLine, from: usize, to: usize) -> HighlightedLine {
    let (start, end) = (byte_at(&line.text, from), byte_at(&line.text, to));
    HighlightedLine {
        text: SharedString::from(line.text[start..end].to_string()),
        tokens: line
            .tokens
            .iter()
            .filter_map(|(range, kind)| {
                let a = range.start.max(start);
                let b = range.end.min(end);
                (a < b).then(|| (a - start..b - start, *kind))
            })
            .collect(),
    }
}

fn x_at(char_width: Pixels, shaped: Option<&ShapedLine>, column: usize) -> Pixels {
    match shaped {
        Some(shaped) => shaped.x_for_index(byte_at(&shaped.text, column)),
        None => char_width * column as f32,
    }
}

fn column_at(char_width: Pixels, shaped: Option<&ShapedLine>, x: Pixels) -> usize {
    match shaped {
        Some(shaped) => {
            let mut index = shaped.closest_index_for_x(x).min(shaped.text.len());
            while !shaped.text.is_char_boundary(index) {
                index -= 1;
            }
            shaped.text[..index].chars().count()
        }
        None => (x / char_width).round() as usize,
    }
}

type Row = (usize, usize, usize, Option<ShapedLine>);

#[derive(Clone)]
pub(crate) struct Geometry {
    bounds: Bounds<Pixels>,
    gutter: Pixels,
    char_width: Pixels,
    line_height: Pixels,
    rows: Rc<Vec<Row>>,
}

impl Geometry {
    pub(crate) fn origin_of(&self, at: Cursor, scroll: &ScrollHandle) -> Option<Point<Pixels>> {
        let (row, (_, start, _, shaped)) = self
            .rows
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (line, start, _, _))| *line == at.line && *start <= at.column)?;
        let offset = scroll.offset();
        Some(point(
            self.bounds.origin.x
                + offset.x
                + self.gutter
                + TEXT_INSET
                + x_at(self.char_width, shaped.as_ref(), at.column - start),
            self.bounds.origin.y + offset.y + TOP_PADDING + self.line_height * row as f32,
        ))
    }

    pub(crate) fn line_height(&self) -> Pixels {
        self.line_height
    }

    pub(crate) fn locate(&self, point: Point<Pixels>, scroll: &ScrollHandle) -> Cursor {
        let offset = scroll.offset();
        let y = point.y - self.bounds.origin.y - offset.y - TOP_PADDING;
        let x = point.x - self.bounds.origin.x - offset.x - self.gutter - TEXT_INSET;
        let row = if y <= px(0.) {
            0
        } else {
            (y / self.line_height).floor() as usize
        };
        let x = x.max(px(0.));
        match self.rows.get(row).or(self.rows.last()) {
            Some((line, start, end, shaped)) if row < self.rows.len() => Cursor {
                line: *line,
                column: (start + column_at(self.char_width, shaped.as_ref(), x)).min(*end),
            },
            Some((line, _, end, shaped)) => Cursor {
                line: *line + row.saturating_sub(self.rows.len() - 1),
                column: column_at(self.char_width, shaped.as_ref(), x).max(*end),
            },
            None => Cursor {
                line: row,
                column: column_at(self.char_width, None, x),
            },
        }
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
    layout: Geometry,
    wrap: Option<WrapState>,
    cell: GeometryCell,
) -> impl IntoElement {
    canvas(
        |bounds, window, _| (bounds, window.insert_hitbox(bounds, HitboxBehavior::Normal)),
        move |_, (bounds, hitbox): (Bounds<Pixels>, Hitbox), window, cx| {
            if let Some(wrap) = wrap.as_ref()
                && wrap.width.get() != bounds.size.width
            {
                wrap.width.set(bounds.size.width);
                let item = item.clone();
                cx.defer(move |cx| {
                    item.update(cx, |_, cx| cx.notify()).ok();
                });
            }
            let geometry = Geometry { bounds, ..layout };
            cell.replace(Some(geometry.clone()));
            if let Some(entity) = item.upgrade() {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            }
            window.on_mouse_event({
                let item = item.clone();
                let scroll = scroll.clone();
                let geometry = geometry.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                        return;
                    }
                    let at = geometry.locate(event.position, &scroll);
                    match event.button {
                        MouseButton::Left => {
                            window.focus(&focus);
                            item.update(cx, |item, cx| {
                                item.mouse_down(
                                    at,
                                    event.click_count,
                                    event.modifiers.shift,
                                    event.modifiers.alt,
                                    cx,
                                )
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
            carets: Vec::new(),
            matches: Rc::from([]),
            current_match: None,
            flash: None,
            error: None,
            completion: None,
            ghost: None,
            line_numbers: true,
            active_line: true,
            block_cursor: false,
            wrap: None,
            geometry: Default::default(),
            marked: None,
        }
    }

    pub fn geometry(mut self, geometry: GeometryCell) -> Self {
        self.geometry = geometry;
        self
    }

    pub fn marked(mut self, marked: Option<Span>) -> Self {
        self.marked = marked;
        self
    }

    pub fn wrap(mut self, wrap: Option<WrapState>) -> Self {
        self.wrap = wrap;
        self
    }

    pub fn line_numbers(mut self, show: bool) -> Self {
        self.line_numbers = show;
        self
    }

    pub fn active_line(mut self, highlight: bool) -> Self {
        self.active_line = highlight;
        self
    }

    pub fn block_cursor(mut self, block: bool) -> Self {
        self.block_cursor = block;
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

    pub fn carets(mut self, carets: Vec<Caret>) -> Self {
        self.carets = carets;
        self
    }

    pub fn matches(mut self, matches: Rc<[Span]>, current: Option<usize>) -> Self {
        self.matches = matches;
        self.current_match = current;
        self
    }

    pub fn flash(mut self, flash: Option<Range<usize>>) -> Self {
        self.flash = flash;
        self
    }

    pub fn error(mut self, error: Option<Span>) -> Self {
        self.error = error;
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
                    Label::new(t("↑↓ select · Enter insert · Esc close"))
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
        let mono = font(theme.fonts.mono.clone());
        let font_id = window.text_system().resolve_font(&mono);
        let char_width = window
            .text_system()
            .em_advance(font_id, mono_size)
            .unwrap_or(mono_size * 0.6);
        let shape = |text: &str| {
            (!text.is_ascii()).then(|| {
                window.text_system().shape_line(
                    SharedString::from(text.to_string()),
                    mono_size,
                    &[TextRun {
                        len: text.len(),
                        font: mono.clone(),
                        color: colors.text,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                )
            })
        };
        let cursor = self.cursor;
        let focused = self.focus.is_focused(window);
        let cursor_color = if focused {
            colors.editor_cursor
        } else {
            colors.editor_cursor.opacity(0.35)
        };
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
        let block_cursor = self.block_cursor;

        let cols = self.wrap.as_ref().and_then(|wrap| {
            let width = wrap.width.get();
            (width > px(0.)).then(|| {
                ((width - gutter - TEXT_INSET - px(24.)) / char_width)
                    .floor()
                    .max(16.) as usize
            })
        });
        if let Some(wrap) = self.wrap.as_ref() {
            wrap.cols.set(cols.unwrap_or(0));
        }
        let mut row_map: Vec<Row> = Vec::with_capacity(self.lines.len());
        let mut cursor_row = cursor.line;
        let mut cursor_start = 0usize;
        let mut pieces = Vec::with_capacity(self.lines.len());
        for (ix, line) in self.lines.iter().enumerate() {
            let parts = chunks(&line.text, cols.unwrap_or(0));
            let count = parts.len();
            for (part, (from, to)) in parts.into_iter().enumerate() {
                let last = part + 1 == count;
                if ix == cursor.line && cursor.column >= from && (cursor.column < to || last) {
                    cursor_row = row_map.len();
                    cursor_start = from;
                }
                let shaped = shape(&line.text[byte_at(&line.text, from)..byte_at(&line.text, to)]);
                row_map.push((ix, from, to, shaped.clone()));
                pieces.push((ix, from, to, last, shaped));
            }
        }
        let cursor_shape = row_map.get(cursor_row).and_then(|row| row.3.clone());
        let cursor_column = cursor.column.saturating_sub(cursor_start);
        let column_offset = x_at(char_width, cursor_shape.as_ref(), cursor_column);
        let cursor_width = match cursor_shape.as_ref() {
            Some(shaped) if cursor_column < shaped.text.chars().count() => {
                x_at(char_width, Some(shaped), cursor_column + 1) - column_offset
            }
            _ => char_width,
        };
        let marked = self.marked;
        let text_color = colors.text;
        let error = self.error;
        let danger = colors.danger;
        let extra_carets = self.carets;
        let matches = self.matches;
        let current_match = self.current_match;
        let match_color = colors.accent.opacity(0.22);
        let match_current_color = colors.accent.opacity(0.5);
        let mut match_lines: std::collections::HashMap<usize, Vec<usize>> = Default::default();
        for (index, (start, end)) in matches.iter().enumerate() {
            for line in start.line..=end.line {
                match_lines.entry(line).or_default().push(index);
            }
        }
        let rows = pieces
            .into_iter()
            .enumerate()
            .map(|(row, (ix, from, to, last, shaped))| {
                let x =
                    |column: usize| x_at(char_width, shaped.as_ref(), column.saturating_sub(from));
                let line = &self.lines[ix];
                let first = from == 0;
                let active = ix == cursor.line;
                let cursor_here = row == cursor_row;
                let flashing = flash.as_ref().is_some_and(|range| range.contains(&ix));
                let piece = if cols.is_some() {
                    chunk_line(line, from, to)
                } else {
                    line.clone()
                };
                let text = styled_line(&piece, &syntax);
                let length = line.text.chars().count();
                let band = |span: Option<Span>, color: gpui::Hsla| {
                    selected_columns(span, ix, length).and_then(|(start, end, continues)| {
                        let a = start.max(from);
                        let b = end.min(to);
                        let tail = continues && last;
                        let spill = end > to && !last;
                        (a < b || (tail && start <= to) || (spill && a <= to)).then(|| {
                            let extra = if tail { char_width } else { px(0.) };
                            div()
                                .absolute()
                                .top_0()
                                .left(x(a))
                                .w(x(b.max(a)) - x(a) + extra)
                                .h(line_height)
                                .bg(color)
                        })
                    })
                };
                let found = match_lines
                    .get(&ix)
                    .into_iter()
                    .flatten()
                    .filter_map(|index| {
                        let color = if Some(*index) == current_match {
                            match_current_color
                        } else {
                            match_color
                        };
                        band(matches.get(*index).copied(), color)
                    })
                    .collect::<Vec<_>>();
                let highlight = band(selection, colors.selection);
                let composing = selected_columns(marked, ix, length).and_then(|(start, end, _)| {
                    let a = start.max(from);
                    let b = end.min(to);
                    (a < b).then(|| {
                        div()
                            .absolute()
                            .bottom(px(1.))
                            .left(x(a))
                            .w(x(b) - x(a))
                            .h(px(1.))
                            .bg(text_color)
                    })
                });
                let failed = selected_columns(error, ix, length).and_then(|(start, end, _)| {
                    let a = start.max(from);
                    let b = end.min(to);
                    (a < b).then(|| {
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                window.paint_underline(
                                    bounds.origin,
                                    bounds.size.width,
                                    &UnderlineStyle {
                                        thickness: px(1.),
                                        color: Some(danger),
                                        wavy: true,
                                    },
                                );
                            },
                        )
                        .absolute()
                        .bottom(px(0.))
                        .left(x(a))
                        .w(x(b) - x(a))
                        .h(px(4.))
                    })
                });
                let extra_bands = extra_carets
                    .iter()
                    .filter_map(|caret| band(caret.selection(), colors.selection))
                    .collect::<Vec<_>>();
                let extra_cursors = extra_carets
                    .iter()
                    .map(|caret| caret.cursor)
                    .filter(|at| at.line == ix && at.column >= from && (at.column < to || last))
                    .map(|at| {
                        div()
                            .absolute()
                            .top(px(2.))
                            .left(x(at.column))
                            .w(px(2.))
                            .h(line_height * 0.8)
                            .bg(cursor_color)
                    })
                    .collect::<Vec<_>>();
                h_flex()
                    .id(("code-line", row))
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
                            .when(line_numbers && first, |this| {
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
                                .children(found)
                                .children(highlight)
                                .children(extra_bands)
                                .child(text)
                                .children(composing)
                                .children(failed)
                                .children(extra_cursors)
                                .when(cursor_here, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .top(px(2.))
                                            .left(column_offset)
                                            .w(if block_cursor { cursor_width } else { px(2.) })
                                            .h(line_height * 0.8)
                                            .bg(if block_cursor {
                                                cursor_color.opacity(0.45)
                                            } else {
                                                cursor_color
                                            }),
                                    )
                                })
                                .when_some(ghost.clone().filter(|_| cursor_here), |this, ghost| {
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
                                                        ui::tf("Tab · Ctrl → · +{} lines", &[&more])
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
            let top = TOP_PADDING + line_height * (cursor_row + 1) as f32;
            let left = gutter + TEXT_INSET + column_offset;
            render_completion(completion, self.item.clone(), top, left, cx)
        });

        let item = self.item.clone();
        let copy = self.item.clone();
        let cut = self.item.clone();
        let paste = self.item.clone();
        let select_all = self.item.clone();
        let on = |update: fn(&mut QueryItem, &mut Window, &mut Context<QueryItem>)| {
            let item = self.item.clone();
            move |window: &mut Window, cx: &mut App| {
                item.update(cx, |item, cx| update(item, window, cx)).ok();
            }
        };
        let undo = on(|item, _, cx| item.undo(cx));
        let redo = on(|item, _, cx| item.redo(cx));
        let find = on(|item, window, cx| item.open_find(false, window, cx));
        let replace = on(|item, window, cx| item.open_find(true, window, cx));
        let find_next = on(|item, _, cx| item.find_step(true, cx));
        let find_previous = on(|item, _, cx| item.find_step(false, cx));
        let next_occurrence = on(|item, _, cx| item.select_next_occurrence(cx));
        let all_occurrences = on(|item, _, cx| item.select_all_occurrences(cx));
        let cursor_above = on(|item, _, cx| item.add_cursor(-1, cx));
        let cursor_below = on(|item, _, cx| item.add_cursor(1, cx));
        div()
            .id("code-view")
            .key_context("QueryEditor")
            .track_focus(&self.focus)
            .on_key_down(move |event, window, cx| {
                item.update(cx, |item, cx| {
                    item.handle_key(event, cx);
                    if std::mem::take(&mut item.pending_find) {
                        item.open_find(false, window, cx);
                    }
                })
                .ok();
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
            .on_action(move |_: &Undo, window, cx| undo(window, cx))
            .on_action(move |_: &Redo, window, cx| redo(window, cx))
            .on_action(move |_: &Find, window, cx| find(window, cx))
            .on_action(move |_: &Replace, window, cx| replace(window, cx))
            .on_action(move |_: &FindNext, window, cx| find_next(window, cx))
            .on_action(move |_: &FindPrevious, window, cx| find_previous(window, cx))
            .on_action(move |_: &SelectNextOccurrence, window, cx| next_occurrence(window, cx))
            .on_action(move |_: &SelectAllOccurrences, window, cx| all_occurrences(window, cx))
            .on_action(move |_: &AddCursorAbove, window, cx| cursor_above(window, cx))
            .on_action(move |_: &AddCursorBelow, window, cx| cursor_below(window, cx))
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
                Geometry {
                    bounds: Bounds::default(),
                    gutter,
                    char_width,
                    line_height,
                    rows: Rc::new(row_map),
                },
                self.wrap.clone(),
                self.geometry.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> HighlightedLine {
        HighlightedLine {
            text: SharedString::from(text.to_string()),
            tokens: Vec::new(),
        }
    }

    #[test]
    fn splits_lines_into_columns() {
        assert_eq!(chunks("abcde", 0), vec![(0, 5)]);
        assert_eq!(chunks("abcde", 10), vec![(0, 5)]);
        assert_eq!(
            chunks("abcdefghijklmnopqrstuvwxy", 10),
            vec![(0, 10), (10, 20), (20, 25)]
        );
        assert_eq!(chunks("", 10), vec![(0, 0)]);
        assert_eq!(
            chunks("SELECT name, email FROM users", 12),
            vec![(0, 7), (7, 19), (19, 29)]
        );
    }

    #[test]
    fn wide_characters_take_two_columns_when_wrapping() {
        assert_eq!(chunks("中文字段", 8), vec![(0, 4)]);
        assert_eq!(chunks("中文字段名", 8), vec![(0, 4), (4, 5)]);
        assert_eq!(
            chunks("SELECT 名称 FROM 表", 10),
            vec![(0, 7), (7, 15), (15, 16)]
        );
        assert_eq!(chunks("中", 1), vec![(0, 1)]);
        assert_eq!(chunks("中文", 1), vec![(0, 1), (1, 2)]);
    }

    #[test]
    fn maps_cursors_to_visual_rows() {
        let lines = [line("abcdefghijklmnopqrstuvwxy"), line("short"), line("")];
        let at = |line, column| Cursor { line, column };
        assert_eq!(visual_row(&lines, 0, at(1, 2)), 1);
        assert_eq!(visual_row(&lines, 10, at(0, 3)), 0);
        assert_eq!(visual_row(&lines, 10, at(0, 12)), 1);
        assert_eq!(visual_row(&lines, 10, at(0, 25)), 2);
        assert_eq!(visual_row(&lines, 10, at(1, 0)), 3);
        assert_eq!(visual_row(&lines, 10, at(2, 0)), 4);
    }

    #[test]
    fn slices_highlight_tokens() {
        let mut source = line("SELECT name FROM t");
        source.tokens = vec![
            (0..6, syntax::TokenKind::Keyword),
            (12..16, syntax::TokenKind::Keyword),
        ];
        let piece = chunk_line(&source, 4, 14);
        assert_eq!(piece.text.as_ref(), "CT name FR");
        assert_eq!(piece.tokens.len(), 2);
        assert_eq!(piece.tokens[0].0, 0..2);
        assert_eq!(piece.tokens[1].0, 8..10);
    }
}
