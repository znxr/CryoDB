use std::{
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Cursor {
    pub line: usize,
    pub column: usize,
}

pub(crate) struct OpenDocument {
    pub doc: QueryDocument,
    pub lines: Rc<[HighlightedLine]>,
    pub cursor: Cursor,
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
        self.clamp_cursor();
    }

    fn clamp_cursor(&mut self) {
        let last = self.lines.len().saturating_sub(1);
        self.cursor.line = self.cursor.line.min(last);
        self.cursor.column = self.cursor.column.min(char_len(self.active_line()));
    }

    pub fn move_to_line(&mut self, line: usize) {
        self.cursor.line = line.min(self.lines.len().saturating_sub(1));
        self.cursor.column = char_len(self.active_line());
    }

    pub fn move_to_offset(&mut self, offset: usize) {
        let text = self.doc.text.as_ref();
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let before = &text[..offset];
        let line_start = before.rfind('\n').map_or(0, |index| index + 1);
        self.cursor.line = before.matches('\n').count();
        self.cursor.column = char_len(&before[line_start..]);
        self.clamp_cursor();
    }

    pub fn cursor_offset(&self) -> usize {
        let preceding: usize = self
            .lines
            .iter()
            .take(self.cursor.line)
            .map(|line| line.text.len() + 1)
            .sum();
        preceding + byte_index(self.active_line(), self.cursor.column)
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
        self.edit_lines(|lines, cursor| {
            let Some(line) = lines.get_mut(cursor.line) else {
                return;
            };
            let at = byte_index(line, cursor.column);
            let tail = line.split_off(at);
            let mut pieces = text.split('\n');
            if let Some(first) = pieces.next() {
                line.push_str(first);
                cursor.column += char_len(first);
            }
            for piece in pieces {
                cursor.line += 1;
                cursor.column = char_len(piece);
                lines.insert(cursor.line, piece.to_string());
            }
            if let Some(line) = lines.get_mut(cursor.line) {
                line.push_str(&tail);
            }
        });
    }

    pub fn newline(&mut self) {
        let line = self.active_line();
        let indent = &line[..line.len() - line.trim_start().len()];
        let mut text = String::from("\n");
        text.push_str(indent);
        self.insert(&text);
    }

    pub fn backspace(&mut self) {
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

    pub fn replace_active_line(&mut self, text: String) {
        self.edit_lines(|lines, cursor| {
            if let Some(line) = lines.get_mut(cursor.line) {
                *line = text;
                cursor.column = char_len(line);
            }
        });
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
