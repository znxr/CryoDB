use crate::document::{Cursor, OpenDocument};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum VimMode {
    #[default]
    Normal,
    Insert,
    Visual,
    VisualLine,
}

impl VimMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual => "VISUAL",
            Self::VisualLine => "V-LINE",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum VimAction {
    Undo,
    Redo,
    Find,
    FindNext,
    FindPrevious,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct VimOutcome {
    pub handled: bool,
    pub edited: bool,
    pub action: Option<VimAction>,
}

#[derive(Default)]
pub(crate) struct Vim {
    pub mode: VimMode,
    count: String,
    operator: Option<char>,
    pending: Option<char>,
    register: String,
    linewise: bool,
    visual_anchor: Cursor,
    count_given: bool,
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn class(ch: char) -> u8 {
    if is_word(ch) {
        0
    } else if ch.is_whitespace() {
        1
    } else {
        2
    }
}

fn line_chars(doc: &OpenDocument, line: usize) -> Vec<char> {
    doc.line_text(line).chars().collect()
}

fn last_line(doc: &OpenDocument) -> usize {
    doc.lines.len().saturating_sub(1)
}

fn word_forward(doc: &OpenDocument, from: Cursor) -> Cursor {
    let chars = line_chars(doc, from.line);
    let mut column = from.column.min(chars.len());
    if column < chars.len() {
        let start = class(chars[column]);
        while column < chars.len() && class(chars[column]) == start && start != 1 {
            column += 1;
        }
        while column < chars.len() && chars[column].is_whitespace() {
            column += 1;
        }
    }
    if column >= chars.len() && from.line < last_line(doc) {
        let next = line_chars(doc, from.line + 1);
        let indent = next.iter().take_while(|ch| ch.is_whitespace()).count();
        return Cursor {
            line: from.line + 1,
            column: indent.min(next.len()),
        };
    }
    Cursor {
        line: from.line,
        column,
    }
}

fn word_end(doc: &OpenDocument, from: Cursor) -> Cursor {
    let mut at = from;
    let mut chars = line_chars(doc, at.line);
    let mut column = at.column + 1;
    loop {
        while column < chars.len() && chars[column].is_whitespace() {
            column += 1;
        }
        if column < chars.len() {
            break;
        }
        if at.line >= last_line(doc) {
            return Cursor {
                line: at.line,
                column: chars.len().saturating_sub(1),
            };
        }
        at.line += 1;
        chars = line_chars(doc, at.line);
        column = 0;
    }
    let kind = class(chars[column]);
    while column + 1 < chars.len() && class(chars[column + 1]) == kind {
        column += 1;
    }
    Cursor {
        line: at.line,
        column,
    }
}

fn word_back(doc: &OpenDocument, from: Cursor) -> Cursor {
    let chars = line_chars(doc, from.line);
    let mut column = from.column.min(chars.len());
    while column > 0 && chars[column - 1].is_whitespace() {
        column -= 1;
    }
    if column == 0 {
        if from.line == 0 {
            return Cursor { line: 0, column: 0 };
        }
        let previous = line_chars(doc, from.line - 1);
        return word_back(
            doc,
            Cursor {
                line: from.line - 1,
                column: previous.len(),
            },
        );
    }
    let kind = class(chars[column - 1]);
    while column > 0 && class(chars[column - 1]) == kind {
        column -= 1;
    }
    Cursor {
        line: from.line,
        column,
    }
}

fn first_non_blank(doc: &OpenDocument, line: usize) -> usize {
    line_chars(doc, line)
        .iter()
        .take_while(|ch| ch.is_whitespace())
        .count()
}

impl Vim {
    pub fn block_cursor(&self) -> bool {
        self.mode != VimMode::Insert
    }

    fn take_count(&mut self) -> usize {
        let count = self.count.parse::<usize>().unwrap_or(1).clamp(1, 10_000);
        self.count.clear();
        count
    }

    fn reset(&mut self) {
        self.count.clear();
        self.operator = None;
        self.pending = None;
    }

    fn clamp_normal(&self, doc: &mut OpenDocument) {
        if self.mode == VimMode::Insert {
            return;
        }
        let length = line_chars(doc, doc.cursor.line).len();
        if length > 0 && doc.cursor.column >= length && self.mode == VimMode::Normal {
            doc.cursor.column = length - 1;
        }
    }

    fn motion(&mut self, doc: &OpenDocument, key: &str, count: usize) -> Option<(Cursor, bool)> {
        let mut at = doc.cursor;
        let mut inclusive = false;
        match key {
            "h" | "left" | "backspace" => at.column = at.column.saturating_sub(count),
            "l" | "right" | " " => {
                at.column = (at.column + count).min(line_chars(doc, at.line).len());
            }
            "j" | "down" => at.line = (at.line + count).min(last_line(doc)),
            "k" | "up" => at.line = at.line.saturating_sub(count),
            "w" => {
                for _ in 0..count {
                    at = word_forward(doc, at);
                }
            }
            "e" => {
                for _ in 0..count {
                    at = word_end(doc, at);
                }
                inclusive = true;
            }
            "b" => {
                for _ in 0..count {
                    at = word_back(doc, at);
                }
            }
            "0" | "home" => at.column = 0,
            "^" => at.column = first_non_blank(doc, at.line),
            "$" | "end" => {
                at.column = line_chars(doc, at.line).len();
            }
            "G" => {
                at.line = if self.count_given {
                    count.saturating_sub(1).min(last_line(doc))
                } else {
                    last_line(doc)
                };
                at.column = first_non_blank(doc, at.line);
            }
            _ => return None,
        }
        Some((doc.clamp(at), inclusive))
    }

    fn yank(&mut self, doc: &OpenDocument, linewise: bool) {
        if let Some(text) = doc.selected_text() {
            self.register = text.to_string();
            self.linewise = linewise;
        }
    }

    fn select_lines(&self, doc: &mut OpenDocument, first: usize, last: usize) {
        let last = last.min(last_line(doc));
        let start = Cursor {
            line: first,
            column: 0,
        };
        let end = if last < last_line(doc) {
            Cursor {
                line: last + 1,
                column: 0,
            }
        } else {
            Cursor {
                line: last,
                column: usize::MAX,
            }
        };
        doc.select(start, end);
    }

    fn delete_lines(&mut self, doc: &mut OpenDocument, first: usize, last: usize) {
        self.select_lines(doc, first, last);
        self.yank(doc, true);
        if !self.register.ends_with('\n') {
            self.register.push('\n');
            if first > 0 {
                let previous = line_chars(doc, first - 1).len();
                let end = doc.selection().map(|(_, end)| end).unwrap_or(doc.cursor);
                doc.select(
                    Cursor {
                        line: first - 1,
                        column: previous,
                    },
                    end,
                );
            }
        }
        doc.delete_selection();
        doc.cursor.column = first_non_blank(doc, doc.cursor.line);
    }

    fn apply_operator(
        &mut self,
        doc: &mut OpenDocument,
        operator: char,
        target: Cursor,
        inclusive: bool,
    ) -> bool {
        let origin = doc.cursor;
        let (start, mut end) = if target < origin {
            (target, origin)
        } else {
            (origin, target)
        };
        if inclusive {
            end.column += 1;
        }
        doc.select(start, end);
        self.yank(doc, false);
        match operator {
            'y' => {
                doc.clear_selection();
                doc.cursor = start;
                false
            }
            _ => {
                doc.delete_selection();
                if operator == 'c' {
                    self.mode = VimMode::Insert;
                }
                true
            }
        }
    }

    fn paste(&mut self, doc: &mut OpenDocument, before: bool, count: usize) -> bool {
        if self.register.is_empty() {
            return false;
        }
        let text = self.register.repeat(count);
        if self.linewise {
            let line = doc.cursor.line;
            if before {
                doc.cursor = Cursor { line, column: 0 };
                doc.clear_selection();
                doc.insert(&text);
                doc.cursor = Cursor {
                    line,
                    column: first_non_blank(doc, line),
                };
            } else if line >= last_line(doc) {
                doc.cursor = doc.clamp(Cursor {
                    line,
                    column: usize::MAX,
                });
                doc.clear_selection();
                doc.insert(&format!("\n{}", text.trim_end_matches('\n')));
                doc.cursor = Cursor {
                    line: line + 1,
                    column: first_non_blank(doc, line + 1),
                };
            } else {
                doc.cursor = Cursor {
                    line: line + 1,
                    column: 0,
                };
                doc.clear_selection();
                doc.insert(&text);
                doc.cursor = Cursor {
                    line: line + 1,
                    column: first_non_blank(doc, line + 1),
                };
            }
        } else {
            if !before && !line_chars(doc, doc.cursor.line).is_empty() {
                doc.cursor.column += 1;
            }
            doc.clear_selection();
            doc.insert(&text);
            doc.cursor.column = doc.cursor.column.saturating_sub(1);
        }
        true
    }

    fn visual_key(&mut self, doc: &mut OpenDocument, key: &str) -> VimOutcome {
        let done = |edited| VimOutcome {
            handled: true,
            edited,
            action: None,
        };
        let linewise = self.mode == VimMode::VisualLine;
        match key {
            "escape" => {
                doc.clear_selection();
                self.mode = VimMode::Normal;
                self.clamp_normal(doc);
                return done(false);
            }
            "v" | "V" => {
                let same = (key == "V") == linewise;
                self.mode = match (same, key) {
                    (true, _) => VimMode::Normal,
                    (false, "V") => VimMode::VisualLine,
                    (false, _) => VimMode::Visual,
                };
                if same {
                    doc.clear_selection();
                    return done(false);
                }
            }
            "d" | "x" | "c" | "y" => {
                let head = doc.cursor;
                let (first, last) = (self.visual_anchor.min(head), self.visual_anchor.max(head));
                self.mode = VimMode::Normal;
                if linewise {
                    if key == "y" {
                        self.select_lines(doc, first.line, last.line);
                        self.yank(doc, true);
                        if !self.register.ends_with('\n') {
                            self.register.push('\n');
                        }
                        doc.clear_selection();
                        doc.cursor = first;
                        return done(false);
                    }
                    self.delete_lines(doc, first.line, last.line);
                    if key == "c" {
                        let line = doc.cursor.line;
                        doc.cursor = Cursor { line, column: 0 };
                        doc.insert("\n");
                        doc.cursor = Cursor { line, column: 0 };
                        self.mode = VimMode::Insert;
                    }
                    return done(true);
                }
                doc.cursor = first;
                let operator = if key == "x" {
                    'd'
                } else {
                    key.chars().next().unwrap_or('d')
                };
                let edited = self.apply_operator(doc, operator, last, true);
                return done(edited);
            }
            _ => {
                if key.len() == 1 && key.chars().all(|ch| ch.is_ascii_digit()) && key != "0" {
                    self.count.push_str(key);
                    return done(false);
                }
                if key == "g" {
                    if self.pending.take() == Some('g') {
                        doc.cursor = Cursor::default();
                    } else {
                        self.pending = Some('g');
                        return done(false);
                    }
                } else {
                    self.count_given = !self.count.is_empty();
                    let count = self.take_count();
                    let Some((target, _)) = self.motion(doc, key, count) else {
                        return done(false);
                    };
                    doc.cursor = target;
                }
            }
        }
        let head = doc.cursor;
        if self.mode == VimMode::VisualLine {
            let (first, last) = (
                self.visual_anchor.line.min(head.line),
                self.visual_anchor.line.max(head.line),
            );
            self.select_lines(doc, first, last);
            doc.cursor = head;
            doc.anchor = Some(if head.line >= self.visual_anchor.line {
                Cursor {
                    line: first,
                    column: 0,
                }
            } else {
                doc.clamp(Cursor {
                    line: last,
                    column: usize::MAX,
                })
            });
        } else {
            doc.anchor = Some(self.visual_anchor);
        }
        done(false)
    }

    pub fn key(&mut self, doc: &mut OpenDocument, key: &str, ctrl: bool) -> VimOutcome {
        let done = |edited| VimOutcome {
            handled: true,
            edited,
            action: None,
        };
        let act = |action| VimOutcome {
            handled: true,
            edited: false,
            action: Some(action),
        };
        if self.mode == VimMode::Insert {
            if key != "escape" {
                return VimOutcome::default();
            }
            self.mode = VimMode::Normal;
            doc.clear_selection();
            doc.cursor.column = doc.cursor.column.saturating_sub(1);
            return done(false);
        }
        if ctrl {
            self.reset();
            return match key {
                "r" => act(VimAction::Redo),
                _ => VimOutcome::default(),
            };
        }
        if matches!(self.mode, VimMode::Visual | VimMode::VisualLine) {
            return self.visual_key(doc, key);
        }
        if let Some(pending) = self.pending.take() {
            match (pending, key) {
                ('g', "g") => {
                    let line = if self.count.is_empty() {
                        0
                    } else {
                        self.take_count().saturating_sub(1).min(last_line(doc))
                    };
                    let target = Cursor {
                        line,
                        column: first_non_blank(doc, line),
                    };
                    if let Some(operator) = self.operator.take() {
                        let (first, last) = (doc.cursor.line.min(line), doc.cursor.line.max(line));
                        return self.line_operator(doc, operator, first, last);
                    }
                    doc.cursor = target;
                }
                ('r', replacement) if replacement.chars().count() == 1 => {
                    let chars = line_chars(doc, doc.cursor.line);
                    if doc.cursor.column < chars.len() {
                        let start = doc.cursor;
                        doc.select(
                            start,
                            Cursor {
                                line: start.line,
                                column: start.column + 1,
                            },
                        );
                        doc.insert(replacement);
                        doc.cursor = start;
                        self.reset();
                        return done(true);
                    }
                }
                _ => {}
            }
            self.reset();
            return done(false);
        }
        if key.len() == 1
            && key.chars().all(|ch| ch.is_ascii_digit())
            && (key != "0" || !self.count.is_empty())
        {
            self.count.push_str(key);
            return done(false);
        }
        if let Some(operator) = self.operator {
            let doubled = key.starts_with(operator) && key.len() == 1;
            self.count_given = !self.count.is_empty();
            let count = self.take_count();
            self.operator = None;
            if doubled {
                let first = doc.cursor.line;
                return self.line_operator(doc, operator, first, first + count - 1);
            }
            if key == "g" {
                self.operator = Some(operator);
                self.pending = Some('g');
                return done(false);
            }
            if matches!(key, "j" | "k" | "G") {
                let Some((target, _)) = self.motion(doc, key, count) else {
                    return done(false);
                };
                let (first, last) = (
                    doc.cursor.line.min(target.line),
                    doc.cursor.line.max(target.line),
                );
                return self.line_operator(doc, operator, first, last);
            }
            let key = if operator == 'c' && key == "w" {
                "e"
            } else {
                key
            };
            let Some((target, inclusive)) = self.motion(doc, key, count) else {
                self.reset();
                return done(false);
            };
            let edited = self.apply_operator(doc, operator, target, inclusive);
            self.clamp_normal(doc);
            return done(edited);
        }
        self.count_given = !self.count.is_empty();
        match key {
            "escape" => {
                self.reset();
                doc.clear_selection();
                return done(false);
            }
            "d" | "c" | "y" => {
                self.operator = key.chars().next();
                return done(false);
            }
            "g" | "r" => {
                self.pending = key.chars().next();
                return done(false);
            }
            _ => {}
        }
        let count = self.take_count();
        let edited = match key {
            "i" => {
                self.mode = VimMode::Insert;
                false
            }
            "a" => {
                self.mode = VimMode::Insert;
                let length = line_chars(doc, doc.cursor.line).len();
                doc.cursor.column = (doc.cursor.column + 1).min(length);
                false
            }
            "I" => {
                self.mode = VimMode::Insert;
                doc.cursor.column = first_non_blank(doc, doc.cursor.line);
                false
            }
            "A" => {
                self.mode = VimMode::Insert;
                doc.cursor.column = line_chars(doc, doc.cursor.line).len();
                false
            }
            "o" => {
                self.mode = VimMode::Insert;
                doc.cursor.column = line_chars(doc, doc.cursor.line).len();
                doc.clear_selection();
                doc.newline();
                true
            }
            "O" => {
                self.mode = VimMode::Insert;
                let line = doc.cursor.line;
                let indent: String = line_chars(doc, line)
                    .iter()
                    .take_while(|ch| ch.is_whitespace())
                    .collect();
                doc.cursor = Cursor { line, column: 0 };
                doc.clear_selection();
                doc.insert(&format!("{indent}\n"));
                doc.cursor = Cursor {
                    line,
                    column: indent.chars().count(),
                };
                true
            }
            "x" => {
                let length = line_chars(doc, doc.cursor.line).len();
                if doc.cursor.column >= length {
                    false
                } else {
                    let target = Cursor {
                        line: doc.cursor.line,
                        column: (doc.cursor.column + count).min(length),
                    };
                    self.apply_operator(doc, 'd', target, false)
                }
            }
            "D" | "C" => {
                let target = Cursor {
                    line: doc.cursor.line,
                    column: line_chars(doc, doc.cursor.line).len(),
                };
                self.apply_operator(doc, if key == "C" { 'c' } else { 'd' }, target, false)
            }
            "J" => {
                let line = doc.cursor.line;
                if line >= last_line(doc) {
                    false
                } else {
                    let end = line_chars(doc, line).len();
                    let next_indent = first_non_blank(doc, line + 1);
                    doc.select(
                        Cursor { line, column: end },
                        Cursor {
                            line: line + 1,
                            column: next_indent,
                        },
                    );
                    doc.insert(" ");
                    doc.cursor = Cursor { line, column: end };
                    true
                }
            }
            "p" => self.paste(doc, false, count),
            "P" => self.paste(doc, true, count),
            "u" => return act(VimAction::Undo),
            "/" => return act(VimAction::Find),
            "n" => return act(VimAction::FindNext),
            "N" => return act(VimAction::FindPrevious),
            "v" | "V" => {
                self.visual_anchor = doc.cursor;
                self.mode = if key == "V" {
                    VimMode::VisualLine
                } else {
                    VimMode::Visual
                };
                if key == "V" {
                    let line = doc.cursor.line;
                    let head = doc.cursor;
                    self.select_lines(doc, line, line);
                    doc.cursor = head;
                    doc.anchor = Some(Cursor { line, column: 0 });
                } else {
                    doc.anchor = Some(doc.cursor);
                }
                false
            }
            _ => {
                if let Some((target, _)) = self.motion(doc, key, count) {
                    doc.clear_selection();
                    doc.cursor = target;
                }
                false
            }
        };
        self.clamp_normal(doc);
        done(edited)
    }

    fn line_operator(
        &mut self,
        doc: &mut OpenDocument,
        operator: char,
        first: usize,
        last: usize,
    ) -> VimOutcome {
        let done = |edited| VimOutcome {
            handled: true,
            edited,
            action: None,
        };
        let last = last.min(last_line(doc));
        match operator {
            'y' => {
                let origin = doc.cursor;
                self.select_lines(doc, first, last);
                self.yank(doc, true);
                if !self.register.ends_with('\n') {
                    self.register.push('\n');
                }
                doc.clear_selection();
                doc.cursor = origin;
                done(false)
            }
            'c' => {
                let indent: String = line_chars(doc, first)
                    .iter()
                    .take_while(|ch| ch.is_whitespace())
                    .collect();
                self.select_lines(doc, first, last);
                self.yank(doc, true);
                let keeps_break = doc.selected_text().is_some_and(|text| text.ends_with('\n'));
                doc.insert(&if keeps_break {
                    format!("{indent}\n")
                } else {
                    indent.clone()
                });
                doc.cursor = Cursor {
                    line: first,
                    column: indent.chars().count(),
                };
                self.mode = VimMode::Insert;
                done(true)
            }
            _ => {
                self.delete_lines(doc, first, last);
                done(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use domain::{ConnectionId, DocumentId, DocumentKind, QueryDocument};

    use super::*;

    fn document(text: &str) -> OpenDocument {
        let mut doc = OpenDocument::new(QueryDocument {
            id: DocumentId(0),
            kind: DocumentKind::Query,
            title: Arc::from("test.sql"),
            connection: ConnectionId(1),
            text: Arc::from(text),
            dirty: false,
            result: None,
        });
        doc.cursor = Cursor::default();
        doc
    }

    fn run(vim: &mut Vim, doc: &mut OpenDocument, keys: &str) {
        for ch in keys.chars() {
            let key = match ch {
                '\u{1b}' => String::from("escape"),
                other => other.to_string(),
            };
            let outcome = vim.key(doc, &key, false);
            if !outcome.handled && vim.mode == VimMode::Insert {
                doc.insert(&key);
            }
        }
    }

    fn at(line: usize, column: usize) -> Cursor {
        Cursor { line, column }
    }

    #[test]
    fn motions_move_like_vim() {
        let mut doc = document("select id, name\n  from users\nwhere id = 1");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "w");
        assert_eq!(doc.cursor, at(0, 7));
        run(&mut vim, &mut doc, "e");
        assert_eq!(doc.cursor, at(0, 8));
        run(&mut vim, &mut doc, "$");
        assert_eq!(doc.cursor, at(0, 14));
        run(&mut vim, &mut doc, "w");
        assert_eq!(doc.cursor, at(1, 2));
        run(&mut vim, &mut doc, "b");
        assert_eq!(doc.cursor, at(0, 11));
        run(&mut vim, &mut doc, "G");
        assert_eq!(doc.cursor, at(2, 0));
        run(&mut vim, &mut doc, "gg2j");
        assert_eq!(doc.cursor.line, 2);
        run(&mut vim, &mut doc, "2G^");
        assert_eq!(doc.cursor, at(1, 2));
        run(&mut vim, &mut doc, "0");
        assert_eq!(doc.cursor, at(1, 0));
    }

    #[test]
    fn operators_delete_change_and_yank() {
        let mut doc = document("select id, name\nfrom users\nwhere id = 1");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "dw");
        assert_eq!(doc.line_text(0), "id, name");
        run(&mut vim, &mut doc, "cwuid\u{1b}");
        assert_eq!(doc.line_text(0), "uid, name");
        assert_eq!(vim.mode, VimMode::Normal);
        run(&mut vim, &mut doc, "jdd");
        assert_eq!(doc.doc.text.as_ref(), "uid, name\nwhere id = 1");
        run(&mut vim, &mut doc, "p");
        assert_eq!(doc.doc.text.as_ref(), "uid, name\nwhere id = 1\nfrom users");
        run(&mut vim, &mut doc, "ggyyP");
        assert_eq!(doc.line_text(0), "uid, name");
        assert_eq!(doc.line_text(1), "uid, name");
        run(&mut vim, &mut doc, "2dd");
        assert_eq!(doc.doc.text.as_ref(), "where id = 1\nfrom users");
        run(&mut vim, &mut doc, "$x");
        assert_eq!(doc.line_text(0), "where id = ");
        run(&mut vim, &mut doc, "0D");
        assert_eq!(doc.line_text(0), "");
        run(&mut vim, &mut doc, "ix = 2\u{1b}0rybp");
        assert_eq!(doc.line_text(0), "ywhere id =  = 2");
    }

    #[test]
    fn insert_commands_and_joins() {
        let mut doc = document("  a\nb");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "A1\u{1b}");
        assert_eq!(doc.line_text(0), "  a1");
        run(&mut vim, &mut doc, "ox\u{1b}");
        assert_eq!(doc.doc.text.as_ref(), "  a1\n  x\nb");
        run(&mut vim, &mut doc, "Oy\u{1b}");
        assert_eq!(doc.doc.text.as_ref(), "  a1\n  y\n  x\nb");
        run(&mut vim, &mut doc, "I-\u{1b}");
        assert_eq!(doc.line_text(1), "  -y");
        run(&mut vim, &mut doc, "ggJ");
        assert_eq!(doc.line_text(0), "  a1 -y");
        assert_eq!(vim.key(&mut doc, "u", false).action, Some(VimAction::Undo));
        assert_eq!(vim.key(&mut doc, "r", true).action, Some(VimAction::Redo));
        assert_eq!(vim.key(&mut doc, "/", false).action, Some(VimAction::Find));
    }

    #[test]
    fn visual_modes_select_and_act() {
        let mut doc = document("one two three\nfour\nfive");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "wve");
        assert_eq!(vim.mode, VimMode::Visual);
        run(&mut vim, &mut doc, "d");
        assert_eq!(doc.line_text(0), "one  three");
        assert_eq!(vim.mode, VimMode::Normal);
        run(&mut vim, &mut doc, "Vjd");
        assert_eq!(doc.doc.text.as_ref(), "five");
        run(&mut vim, &mut doc, "P");
        assert_eq!(doc.doc.text.as_ref(), "one  three\nfour\nfive");
        run(&mut vim, &mut doc, "vly$p");
        assert_eq!(doc.line_text(0), "one  threeon");
        run(&mut vim, &mut doc, "v\u{1b}");
        assert_eq!(vim.mode, VimMode::Normal);
        assert!(!doc.has_selection());
    }
}
