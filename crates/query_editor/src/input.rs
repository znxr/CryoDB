use std::ops::Range;

use gpui::{Bounds, EntityInputHandler, Point, UTF16Selection, size};
use ui::prelude::*;
use workspace::ItemEvent;

use crate::QueryItem;

fn to_utf16(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .chars()
        .map(char::len_utf16)
        .sum()
}

fn from_utf16(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        if units >= offset {
            return index;
        }
        units += ch.len_utf16();
    }
    text.len()
}

impl QueryItem {
    fn utf16_range(&self, range: &Range<usize>) -> Range<usize> {
        let text = &self.document.doc.text;
        to_utf16(text, range.start)..to_utf16(text, range.end)
    }

    fn byte_range(&self, range: &Range<usize>) -> Range<usize> {
        let text = &self.document.doc.text;
        let (start, end) = (from_utf16(text, range.start), from_utf16(text, range.end));
        start.min(end)..start.max(end)
    }

    fn marked_range(&self) -> Option<Range<usize>> {
        let text = &self.document.doc.text;
        self.marked.clone().filter(|range| {
            range.start <= range.end
                && text.is_char_boundary(range.start)
                && text.is_char_boundary(range.end)
        })
    }

    fn input_blocked(&self, cx: &App) -> bool {
        self.marked.is_none() && self.vim_commands(cx)
    }
}

impl EntityInputHandler for QueryItem {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.byte_range(&range_utf16);
        actual_range.replace(self.utf16_range(&range));
        self.document.doc.text.get(range).map(str::to_string)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let doc = &self.document;
        let cursor = doc.offset_of(doc.cursor);
        let anchor = doc.anchor.map_or(cursor, |anchor| doc.offset_of(anchor));
        Some(UTF16Selection {
            range: self.utf16_range(&(cursor.min(anchor)..cursor.max(anchor))),
            reversed: cursor < anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range().map(|range| self.utf16_range(&range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            self.edited(cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.input_blocked(cx) || text.chars().any(char::is_control) {
            return;
        }
        match range_utf16
            .map(|range| self.byte_range(&range))
            .or(self.marked_range())
        {
            Some(range) => {
                self.document.clear_extra();
                self.document.replace(range, text);
            }
            None => self.document.each_caret(|doc| doc.insert(text)),
        }
        self.edited(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        selected_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.input_blocked(cx) || text.chars().any(char::is_control) {
            return;
        }
        let range = range_utf16
            .map(|range| self.byte_range(&range))
            .or(self.marked_range())
            .or(self.document.selected_range())
            .unwrap_or_else(|| {
                let offset = self.document.cursor_offset();
                offset..offset
            });
        let start = range.start;
        self.document.clear_extra();
        self.document.replace(range, text);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        if let Some(selected) = selected_utf16 {
            self.document
                .move_to_offset(start + from_utf16(text, selected.end));
        }
        self.pristine = false;
        self.confirm_run = None;
        self.params = None;
        self.error_range = None;
        self.completion = None;
        self.clear_ghost();
        self.scroll_to_cursor();
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.byte_range(&range_utf16);
        let geometry = self.geometry.borrow();
        let geometry = geometry.as_ref()?;
        let start = geometry.origin_of(self.document.cursor_at(range.start), &self.scroll)?;
        let end = geometry
            .origin_of(self.document.cursor_at(range.end), &self.scroll)
            .filter(|end| end.y == start.y && end.x > start.x)
            .unwrap_or(start + gpui::point(px(1.), px(0.)));
        Some(Bounds::new(
            start,
            size(end.x - start.x, geometry.line_height()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let geometry = self.geometry.borrow();
        let at = self
            .document
            .clamp(geometry.as_ref()?.locate(point, &self.scroll));
        Some(to_utf16(
            &self.document.doc.text,
            self.document.offset_of(at),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_round_trip() {
        let text = "SELECT '中文' -- 😀 ñ";
        for (index, _) in text.char_indices().chain([(text.len(), ' ')]) {
            assert_eq!(from_utf16(text, to_utf16(text, index)), index);
        }
        assert_eq!(to_utf16(text, text.len()), 19);
        assert_eq!(from_utf16(text, 99), text.len());
    }
}
