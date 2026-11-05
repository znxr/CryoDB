use std::{
    ops::Range,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

use domain::{DocumentId, QueryDocument};

use syntax::{HighlightedLine, highlight_line};

static NEXT_DOCUMENT_ID: AtomicU32 = AtomicU32::new(1);

pub(crate) fn next_document_id() -> DocumentId {
    DocumentId(NEXT_DOCUMENT_ID.fetch_add(1, Ordering::Relaxed))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub(crate) struct Cursor {
    pub line: usize,
    pub column: usize,
}

pub(crate) struct OpenDocument {
    pub doc: QueryDocument,
    pub lines: Rc<[HighlightedLine]>,
    pub cursor: Cursor,
    pub anchor: Option<Cursor>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Other,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() {
        CharClass::Space
    } else {
        CharClass::Other
    }
}

fn highlight_text(text: &str) -> Rc<[HighlightedLine]> {
    text.split('\n').map(highlight_line).collect()
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

fn byte_index(text: &str, column: usize) -> usize {
    text.char_indices()
        .nth(column)
        .map_or(text.len(), |(index, _)| index)
}

impl OpenDocument {
    pub fn new(doc: QueryDocument) -> Self {
        let lines = highlight_text(&doc.text);
        let line = lines.len().saturating_sub(1);
        let column = lines.last().map_or(0, |last| char_len(&last.text));
        Self {
            doc,
            lines,
            cursor: Cursor { line, column },
            anchor: None,
        }
    }

    pub fn line_text(&self, line: usize) -> &str {
        self.lines.get(line).map_or("", |line| line.text.as_ref())
    }

    pub fn active_line(&self) -> &str {
        self.line_text(self.cursor.line)
    }

    pub fn text_before_cursor(&self) -> &str {
        let line = self.active_line();
        &line[..byte_index(line, self.cursor.column)]
    }

    pub fn set_text(&mut self, text: impl Into<Arc<str>>) {
        self.doc.text = text.into();
        self.lines = highlight_text(&self.doc.text);
        self.doc.dirty = true;
        self.anchor = None;
        self.clamp_cursor();
    }

    fn clamp_cursor(&mut self) {
        self.cursor = self.clamp(self.cursor);
    }

    pub fn clamp(&self, cursor: Cursor) -> Cursor {
        let last = self.lines.len().saturating_sub(1);
        if cursor.line > last {
            return Cursor {
                line: last,
                column: char_len(self.line_text(last)),
            };
        }
        Cursor {
            line: cursor.line,
            column: cursor.column.min(char_len(self.line_text(cursor.line))),
        }
    }

    pub fn offset_of(&self, cursor: Cursor) -> usize {
        let preceding: usize = self
            .lines
            .iter()
            .take(cursor.line)
            .map(|line| line.text.len() + 1)
            .sum();
        preceding + byte_index(self.line_text(cursor.line), cursor.column)
    }

    pub fn cursor_at(&self, offset: usize) -> Cursor {
        let text = self.doc.text.as_ref();
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let before = &text[..offset];
        let line_start = before.rfind('\n').map_or(0, |index| index + 1);
        self.clamp(Cursor {
            line: before.matches('\n').count(),
            column: char_len(&before[line_start..]),
        })
    }

    pub fn selection(&self) -> Option<(Cursor, Cursor)> {
        let anchor = self.anchor.filter(|anchor| *anchor != self.cursor)?;
        Some((anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    pub fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    pub fn selected_range(&self) -> Option<Range<usize>> {
        self.selection()
            .map(|(start, end)| self.offset_of(start)..self.offset_of(end))
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selected_range()
            .and_then(|range| self.doc.text.get(range))
    }

    pub fn begin_selection(&mut self) {
        self.anchor.get_or_insert(self.cursor);
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    pub fn collapse_selection(&mut self, to_end: bool) -> bool {
        let Some((start, end)) = self.selection() else {
            return false;
        };
        self.cursor = if to_end { end } else { start };
        self.anchor = None;
        true
    }

    pub fn select(&mut self, anchor: Cursor, cursor: Cursor) {
        self.anchor = Some(self.clamp(anchor));
        self.cursor = self.clamp(cursor);
    }

    pub fn select_all(&mut self) {
        let last = self.lines.len().saturating_sub(1);
        let end = Cursor {
            line: last,
            column: char_len(self.line_text(last)),
        };
        self.select(Cursor::default(), end);
    }

    pub fn select_word_at(&mut self, at: Cursor) {
        let at = self.clamp(at);
        let chars: Vec<char> = self.line_text(at.line).chars().collect();
        if chars.is_empty() {
            self.select(at, at);
            return;
        }
        let probe = if at.column >= chars.len() {
            chars.len() - 1
        } else {
            at.column
        };
        let class = char_class(chars[probe]);
        let mut start = probe;
        while start > 0 && char_class(chars[start - 1]) == class {
            start -= 1;
        }
        let mut end = probe + 1;
        while end < chars.len() && char_class(chars[end]) == class {
            end += 1;
        }
        let line = at.line;
        self.select(
            Cursor {
                line,
                column: start,
            },
            Cursor { line, column: end },
        );
    }

    pub fn select_line(&mut self, line: usize) {
        let line = line.min(self.lines.len().saturating_sub(1));
        let start = Cursor { line, column: 0 };
        let end = if line + 1 < self.lines.len() {
            Cursor {
                line: line + 1,
                column: 0,
            }
        } else {
            Cursor {
                line,
                column: char_len(self.line_text(line)),
            }
        };
        self.select(start, end);
    }

    pub fn delete_selection(&mut self) -> bool {
        let Some(range) = self.selected_range() else {
            return false;
        };
        self.replace_range(range, "");
        true
    }

    fn replace_range(&mut self, range: Range<usize>, replacement: &str) {
        let mut text = self.doc.text.to_string();
        let start = range.start;
        text.replace_range(range, replacement);
        self.set_text(text);
        self.cursor = self.cursor_at(start + replacement.len());
    }

    pub fn selected_lines(&self) -> Range<usize> {
        match self.selection() {
            Some((start, end)) => {
                let last = if end.column == 0 && end.line > start.line {
                    end.line - 1
                } else {
                    end.line
                };
                start.line..last + 1
            }
            None => self.cursor.line..self.cursor.line + 1,
        }
    }

    pub fn move_to_line(&mut self, line: usize) {
        self.cursor.line = line.min(self.lines.len().saturating_sub(1));
        self.cursor.column = char_len(self.active_line());
    }

    pub fn move_to_offset(&mut self, offset: usize) {
        self.cursor = self.cursor_at(offset);
    }

    pub fn cursor_offset(&self) -> usize {
        self.offset_of(self.cursor)
    }

    pub fn move_lines(&mut self, delta: isize) {
        let target = self.cursor.line.saturating_add_signed(delta);
        let column = self.cursor.column;
        self.cursor.line = target.min(self.lines.len().saturating_sub(1));
        self.cursor.column = column.min(char_len(self.active_line()));
    }

    pub fn move_home(&mut self) {
        let line = self.active_line();
        let indent = char_len(line) - char_len(line.trim_start());
        self.cursor.column = if self.cursor.column == indent {
            0
        } else {
            indent
        };
    }

    pub fn move_end(&mut self) {
        self.cursor.column = char_len(self.active_line());
    }

    pub fn move_document_start(&mut self) {
        self.cursor.line = 0;
        self.cursor.column = 0;
    }

    pub fn move_document_end(&mut self) {
        self.cursor.line = self.lines.len().saturating_sub(1);
        self.cursor.column = char_len(self.active_line());
    }

    pub fn move_words(&mut self, forward: bool) {
        let chars: Vec<char> = self.active_line().chars().collect();
        let mut column = self.cursor.column.min(chars.len());
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
        if forward {
            if column == chars.len() {
                self.move_columns(1);
                return;
            }
            while column < chars.len() && !is_word(chars[column]) {
                column += 1;
            }
            while column < chars.len() && is_word(chars[column]) {
                column += 1;
            }
        } else {
            if column == 0 {
                self.move_columns(-1);
                return;
            }
            while column > 0 && !is_word(chars[column - 1]) {
                column -= 1;
            }
            while column > 0 && is_word(chars[column - 1]) {
                column -= 1;
            }
        }
        self.cursor.column = column;
    }

    pub fn move_columns(&mut self, delta: isize) {
        let length = char_len(self.active_line());
        let target = self.cursor.column.checked_add_signed(delta);
        match target {
            Some(column) if column <= length => self.cursor.column = column,
            Some(_) if self.cursor.line + 1 < self.lines.len() => {
                self.cursor.line += 1;
                self.cursor.column = 0;
            }
            None if self.cursor.line > 0 => {
                self.cursor.line -= 1;
                self.cursor.column = char_len(self.active_line());
            }
            _ => {}
        }
    }

    fn edit_lines(&mut self, edit: impl FnOnce(&mut Vec<String>, &mut Cursor)) {
        let mut lines: Vec<String> = self
            .lines
            .iter()
            .map(|line| line.text.to_string())
            .collect();
        let mut cursor = self.cursor;
        edit(&mut lines, &mut cursor);
        self.cursor = cursor;
        self.set_text(lines.join("\n"));
    }

    pub fn insert(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let range = self.selected_range().unwrap_or_else(|| {
            let offset = self.cursor_offset();
            offset..offset
        });
        self.replace_range(range, &text);
    }

    pub fn newline(&mut self) {
        let line = match self.selection() {
            Some((start, _)) => self.line_text(start.line),
            None => self.active_line(),
        };
        let indent = &line[..line.len() - line.trim_start().len()];
        let mut text = String::from("\n");
        text.push_str(indent);
        self.insert(&text);
    }

    pub fn delete_forward(&mut self) {
        if self.delete_selection() {
            return;
        }
        let offset = self.cursor_offset();
        let text = self.doc.text.as_ref();
        let Some(next) = text[offset..].chars().next() else {
            return;
        };
        self.replace_range(offset..offset + next.len_utf8(), "");
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        self.edit_lines(|lines, cursor| {
            if cursor.column > 0 {
                if let Some(line) = lines.get_mut(cursor.line) {
                    let start = byte_index(line, cursor.column - 1);
                    let end = byte_index(line, cursor.column);
                    line.replace_range(start..end, "");
                    cursor.column -= 1;
                }
            } else if cursor.line > 0 {
                let removed = lines.remove(cursor.line);
                cursor.line -= 1;
                if let Some(previous) = lines.get_mut(cursor.line) {
                    cursor.column = char_len(previous);
                    previous.push_str(&removed);
                }
            }
        });
    }

    pub fn replace_lines(&mut self, range: Range<usize>, edit: impl Fn(&str) -> String) {
        let selection = self.anchor.map(|anchor| (anchor, self.cursor));
        let active = self.cursor.line;
        self.edit_lines(|lines, cursor| {
            for line in lines.iter_mut().take(range.end).skip(range.start) {
                *line = edit(line);
            }
            if let Some(line) = lines.get(active) {
                cursor.column = char_len(line);
            }
        });
        if let Some((anchor, cursor)) = selection {
            let start = anchor.min(cursor);
            let end = anchor.max(cursor);
            let start = Cursor {
                line: start.line,
                column: 0,
            };
            let end = self.clamp(Cursor {
                line: end.line,
                column: if end.column == 0 { 0 } else { usize::MAX },
            });
            if anchor <= cursor {
                self.select(start, end);
            } else {
                self.select(end, start);
            }
        }
    }

    pub fn append_block(&mut self, block: &str) {
        let mut text = self.doc.text.trim_end().to_string();
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(block);
        self.set_text(text);
        self.move_to_line(self.lines.len().saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use domain::{ConnectionId, DocumentKind};

    use super::*;

    fn document(text: &str) -> OpenDocument {
        OpenDocument::new(QueryDocument {
            id: DocumentId(0),
            kind: DocumentKind::Query,
            title: Arc::from("test.sql"),
            connection: ConnectionId(1),
            text: Arc::from(text),
            dirty: false,
            result: None,
        })
    }

    fn at(line: usize, column: usize) -> Cursor {
        Cursor { line, column }
    }

    #[test]
    fn multi_line_selections_map_to_byte_ranges() {
        let mut doc = document("SELECT 1;\nSELECT 'ñ';\nSELECT 3;");
        doc.select(at(2, 3), at(0, 7));
        assert_eq!(doc.selection(), Some((at(0, 7), at(2, 3))));
        assert_eq!(doc.selected_text(), Some("1;\nSELECT 'ñ';\nSEL"));
        assert_eq!(doc.selected_lines(), 0..3);
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut doc = document("SELECT a, b FROM t");
        doc.select(at(0, 7), at(0, 11));
        doc.insert("*");
        assert_eq!(doc.doc.text.as_ref(), "SELECT * FROM t");
        assert_eq!(doc.cursor, at(0, 8));
        assert!(!doc.has_selection());
    }

    #[test]
    fn deleting_removes_the_selection_across_lines() {
        let mut doc = document("one\ntwo\nthree");
        doc.select(at(0, 1), at(2, 2));
        doc.backspace();
        assert_eq!(doc.doc.text.as_ref(), "oree");
        assert_eq!(doc.cursor, at(0, 1));
        doc.select(at(0, 0), at(0, 2));
        doc.delete_forward();
        assert_eq!(doc.doc.text.as_ref(), "ee");
        doc.delete_forward();
        assert_eq!(doc.doc.text.as_ref(), "e");
    }

    #[test]
    fn select_all_word_and_line() {
        let mut doc = document("SELECT user_id, 2\nFROM t");
        doc.select_all();
        assert_eq!(doc.selected_text(), Some("SELECT user_id, 2\nFROM t"));
        doc.select_word_at(at(0, 9));
        assert_eq!(doc.selected_text(), Some("user_id"));
        doc.select_word_at(at(0, 99));
        assert_eq!(doc.selected_text(), Some("2"));
        doc.select_line(0);
        assert_eq!(doc.selected_text(), Some("SELECT user_id, 2\n"));
    }

    #[test]
    fn pasting_multiple_lines_moves_the_cursor_to_the_end() {
        let mut doc = document("AB");
        doc.cursor = at(0, 1);
        doc.insert("x\r\ny");
        assert_eq!(doc.doc.text.as_ref(), "Ax\nyB");
        assert_eq!(doc.cursor, at(1, 1));
    }

    #[test]
    fn clamping_past_the_end_lands_on_the_last_character() {
        let doc = document("ab\ncd");
        assert_eq!(doc.clamp(at(9, 0)), at(1, 2));
        assert_eq!(doc.clamp(at(0, 9)), at(0, 2));
    }

    #[test]
    fn line_edits_keep_full_line_selections() {
        let mut doc = document("a\nb\nc");
        doc.select(at(0, 1), at(1, 1));
        doc.replace_lines(doc.selected_lines(), |line| format!("-- {line}"));
        assert_eq!(doc.doc.text.as_ref(), "-- a\n-- b\nc");
        assert_eq!(doc.selection(), Some((at(0, 0), at(1, 4))));
    }
}
