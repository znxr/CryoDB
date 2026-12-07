use std::collections::HashMap;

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
    selected: Option<char>,
    registers: HashMap<char, (String, bool)>,
    wrote: bool,
    marks: HashMap<char, Cursor>,
    last_find: Option<(char, char)>,
    recording: Vec<String>,
    inserting: Option<(Vec<String>, Cursor)>,
    last_change: Option<(Vec<String>, String)>,
}

enum Object {
    Span(Cursor, Cursor),
    Lines(usize, usize),
}

fn single(key: &str) -> Option<char> {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => Some(ch),
        _ => None,
    }
}

fn find_char(
    doc: &OpenDocument,
    from: Cursor,
    kind: char,
    target: char,
    count: usize,
    repeated: bool,
) -> Option<Cursor> {
    let chars = line_chars(doc, from.line);
    let mut column = from.column;
    for round in 0..count {
        let skip = repeated || round > 0;
        if matches!(kind, 'f' | 't') {
            let start = column + if kind == 't' && skip { 2 } else { 1 };
            let found = (start..chars.len()).find(|index| chars[*index] == target)?;
            column = if kind == 't' { found - 1 } else { found };
        } else {
            let end = if kind == 'T' && skip {
                column.saturating_sub(1)
            } else {
                column
            };
            let found = (0..end.min(chars.len()))
                .rev()
                .find(|index| chars[*index] == target)?;
            column = if kind == 'T' { found + 1 } else { found };
        }
    }
    Some(Cursor {
        line: from.line,
        column,
    })
}

fn word_object(doc: &OpenDocument, at: Cursor, around: bool) -> Option<Object> {
    let chars = line_chars(doc, at.line);
    if chars.is_empty() {
        return None;
    }
    let column = at.column.min(chars.len() - 1);
    let kind = class(chars[column]);
    let mut start = column;
    while start > 0 && class(chars[start - 1]) == kind {
        start -= 1;
    }
    let mut end = column + 1;
    while end < chars.len() && class(chars[end]) == kind {
        end += 1;
    }
    if around {
        if end < chars.len() && chars[end].is_whitespace() {
            while end < chars.len() && chars[end].is_whitespace() {
                end += 1;
            }
        } else {
            while start > 0 && chars[start - 1].is_whitespace() {
                start -= 1;
            }
        }
    }
    let line = at.line;
    Some(Object::Span(
        Cursor {
            line,
            column: start,
        },
        Cursor { line, column: end },
    ))
}

fn quote_object(doc: &OpenDocument, at: Cursor, around: bool, quote: char) -> Option<Object> {
    let chars = line_chars(doc, at.line);
    let marks: Vec<usize> = (0..chars.len())
        .filter(|index| chars[*index] == quote && (*index == 0 || chars[*index - 1] != '\\'))
        .collect();
    let pairs: Vec<(usize, usize)> = marks
        .chunks(2)
        .filter(|pair| pair.len() == 2)
        .map(|pair| (pair[0], pair[1]))
        .collect();
    let (open, close) = pairs
        .iter()
        .find(|(open, close)| *open <= at.column && at.column <= *close)
        .or_else(|| pairs.iter().find(|(open, _)| *open > at.column))
        .copied()?;
    let line = at.line;
    let (start, end) = if around {
        (open, close + 1)
    } else {
        (open + 1, close)
    };
    Some(Object::Span(
        Cursor {
            line,
            column: start,
        },
        Cursor { line, column: end },
    ))
}

fn pair_object(
    doc: &OpenDocument,
    at: Cursor,
    around: bool,
    open: char,
    close: char,
) -> Option<Object> {
    let mut flat: Vec<char> = Vec::new();
    let mut starts = Vec::with_capacity(doc.lines.len());
    for line in 0..doc.lines.len() {
        starts.push(flat.len());
        flat.extend(doc.line_text(line).chars());
        flat.push('\n');
    }
    let line_length = line_chars(doc, at.line).len();
    let index = starts.get(at.line)? + at.column.min(line_length);
    let mut depth = 0usize;
    let mut first = None;
    for position in (0..=index.min(flat.len().saturating_sub(1))).rev() {
        let ch = flat[position];
        if ch == close && position != index {
            depth += 1;
        } else if ch == open {
            if depth == 0 {
                first = Some(position);
                break;
            }
            depth -= 1;
        }
    }
    let first = first?;
    let mut depth = 0usize;
    let mut last = None;
    for (position, ch) in flat.iter().enumerate().skip(first + 1) {
        if *ch == open {
            depth += 1;
        } else if *ch == close {
            if depth == 0 {
                last = Some(position);
                break;
            }
            depth -= 1;
        }
    }
    let last = last?;
    let cursor = |position: usize| {
        let line = starts.partition_point(|start| *start <= position) - 1;
        Cursor {
            line,
            column: position - starts[line],
        }
    };
    Some(if around {
        Object::Span(cursor(first), cursor(last + 1))
    } else {
        Object::Span(cursor(first + 1), cursor(last))
    })
}

fn paragraph_object(doc: &OpenDocument, at: Cursor, around: bool) -> Option<Object> {
    let blank = |line: usize| doc.line_text(line).trim().is_empty();
    let kind = blank(at.line);
    let mut first = at.line;
    while first > 0 && blank(first - 1) == kind {
        first -= 1;
    }
    let mut last = at.line;
    while last < last_line(doc) && blank(last + 1) == kind {
        last += 1;
    }
    if around && !kind {
        while last < last_line(doc) && blank(last + 1) {
            last += 1;
        }
    }
    Some(Object::Lines(first, last))
}

fn text_object(doc: &OpenDocument, at: Cursor, around: bool, key: &str) -> Option<Object> {
    match key {
        "w" => word_object(doc, at, around),
        "\"" | "'" | "`" => quote_object(doc, at, around, single(key)?),
        "(" | ")" | "b" => pair_object(doc, at, around, '(', ')'),
        "[" | "]" => pair_object(doc, at, around, '[', ']'),
        "{" | "}" | "B" => pair_object(doc, at, around, '{', '}'),
        "<" | ">" => pair_object(doc, at, around, '<', '>'),
        "p" => paragraph_object(doc, at, around),
        _ => None,
    }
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
        self.selected = None;
    }

    fn idle(&self) -> bool {
        self.mode == VimMode::Normal
            && self.operator.is_none()
            && self.pending.is_none()
            && self.count.is_empty()
            && self.selected.is_none()
    }

    fn choose_register(&mut self, key: &str) {
        self.selected =
            single(key).filter(|name| name.is_ascii_alphabetic() || matches!(name, '0' | '_'));
    }

    fn file_register(&mut self, edited: bool, unnamed: Option<(String, bool)>) {
        if !std::mem::take(&mut self.wrote) {
            return;
        }
        let target = self.selected.take();
        match target {
            Some('_') => {
                if let Some((text, linewise)) = unnamed {
                    self.register = text;
                    self.linewise = linewise;
                }
                return;
            }
            Some(name) if name.is_ascii_uppercase() => {
                let entry = self.registers.entry(name.to_ascii_lowercase()).or_default();
                if self.linewise && !entry.0.is_empty() && !entry.0.ends_with('\n') {
                    entry.0.push('\n');
                }
                entry.0.push_str(&self.register);
                entry.1 = entry.1 || self.linewise;
            }
            Some(name) => {
                self.registers
                    .insert(name, (self.register.clone(), self.linewise));
            }
            None => {}
        }
        if !edited {
            self.registers
                .insert('0', (self.register.clone(), self.linewise));
        }
    }

    fn run(&mut self, doc: &mut OpenDocument, key: &str, ctrl: bool) -> VimOutcome {
        let unnamed = (self.selected == Some('_')).then(|| (self.register.clone(), self.linewise));
        let outcome = self.step(doc, key, ctrl);
        self.file_register(outcome.edited, unnamed);
        outcome
    }

    fn repeat(&mut self, doc: &mut OpenDocument, count: usize) -> VimOutcome {
        self.reset();
        let Some((keys, text)) = self.last_change.clone() else {
            return VimOutcome {
                handled: true,
                edited: false,
                action: None,
            };
        };
        for _ in 0..count {
            for key in &keys {
                self.run(doc, key, false);
            }
            if self.mode == VimMode::Insert {
                if !text.is_empty() {
                    doc.clear_selection();
                    doc.insert(&text);
                }
                self.step(doc, "escape", false);
            }
            self.reset();
        }
        self.clamp_normal(doc);
        VimOutcome {
            handled: true,
            edited: true,
            action: None,
        }
    }

    pub fn key(&mut self, doc: &mut OpenDocument, key: &str, ctrl: bool) -> VimOutcome {
        if self.mode == VimMode::Insert {
            if key == "escape"
                && let Some((keys, start)) = self.inserting.take()
            {
                let (from, to) = (doc.offset_of(start), doc.offset_of(doc.cursor));
                let text = doc
                    .doc
                    .text
                    .get(from..to.max(from))
                    .unwrap_or_default()
                    .to_string();
                self.last_change = Some((keys, text));
            }
            return self.step(doc, key, ctrl);
        }
        if !ctrl
            && key == "."
            && self.mode == VimMode::Normal
            && self.operator.is_none()
            && self.pending.is_none()
        {
            let count = self.take_count();
            return self.repeat(doc, count);
        }
        if self.idle() {
            self.recording.clear();
        }
        if !ctrl {
            self.recording.push(key.to_string());
        }
        let outcome = self.run(doc, key, ctrl);
        if self.mode == VimMode::Insert {
            self.inserting = Some((self.recording.clone(), doc.cursor));
        } else if outcome.edited && outcome.action.is_none() {
            self.last_change = Some((self.recording.clone(), String::new()));
        }
        outcome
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
            ";" | "," => {
                let (kind, target) = self.last_find?;
                let kind = match (key, kind) {
                    (";", kind) => kind,
                    (_, 'f') => 'F',
                    (_, 'F') => 'f',
                    (_, 't') => 'T',
                    (_, _) => 't',
                };
                at = find_char(doc, at, kind, target, count, true)?;
                inclusive = matches!(kind, 'f' | 't');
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
            self.wrote = true;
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
        let (register, linewise) = match self.selected.take() {
            Some(name) => self
                .registers
                .get(&name.to_ascii_lowercase())
                .cloned()
                .unwrap_or_default(),
            None => (self.register.clone(), self.linewise),
        };
        if register.is_empty() {
            return false;
        }
        let text = register.repeat(count);
        if linewise {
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
                doc.insert(&format!("\n{}", text.strip_suffix('\n').unwrap_or(&text)));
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
        let prefixed = self.pending.take();
        if let Some(pending) = prefixed {
            match (pending, key) {
                ('g', "g") => doc.cursor = Cursor::default(),
                ('"', name) => {
                    self.choose_register(name);
                    return done(false);
                }
                ('f' | 'F' | 't' | 'T', target) => {
                    let count = self.take_count();
                    if let Some(target) = single(target) {
                        self.last_find = Some((pending, target));
                        if let Some(found) =
                            find_char(doc, doc.cursor, pending, target, count, false)
                        {
                            doc.cursor = found;
                        }
                    }
                }
                ('\'' | '`', name) => {
                    if let Some(mark) = single(name).and_then(|name| self.marks.get(&name)) {
                        let mark = doc.clamp(*mark);
                        doc.cursor = if pending == '\'' {
                            Cursor {
                                line: mark.line,
                                column: first_non_blank(doc, mark.line),
                            }
                        } else {
                            mark
                        };
                    }
                }
                ('i' | 'a', object) => match text_object(doc, doc.cursor, pending == 'a', object) {
                    Some(Object::Span(start, end)) => {
                        self.visual_anchor = start;
                        self.mode = VimMode::Visual;
                        doc.cursor = Cursor {
                            line: end.line,
                            column: end.column.saturating_sub(1),
                        };
                    }
                    Some(Object::Lines(first, last)) => {
                        self.mode = VimMode::VisualLine;
                        self.visual_anchor = Cursor {
                            line: first,
                            column: 0,
                        };
                        doc.cursor = Cursor {
                            line: last,
                            column: 0,
                        };
                    }
                    None => return done(false),
                },
                _ => return done(false),
            }
        }
        match key {
            _ if prefixed.is_some() => {}
            "escape" => {
                doc.clear_selection();
                self.mode = VimMode::Normal;
                self.selected = None;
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
                if matches!(
                    key,
                    "g" | "\"" | "f" | "F" | "t" | "T" | "'" | "`" | "i" | "a"
                ) {
                    self.pending = single(key);
                    return done(false);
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

    fn step(&mut self, doc: &mut OpenDocument, key: &str, ctrl: bool) -> VimOutcome {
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
                ('"', name) => {
                    self.choose_register(name);
                    return done(false);
                }
                ('m', name) => {
                    if let Some(name) = single(name).filter(char::is_ascii_lowercase) {
                        self.marks.insert(name, doc.cursor);
                    }
                }
                ('\'' | '`', name) => {
                    let mark = single(name)
                        .and_then(|name| self.marks.get(&name))
                        .map(|mark| doc.clamp(*mark));
                    let operator = self.operator.take();
                    self.count.clear();
                    if let Some(mark) = mark {
                        match (operator, pending) {
                            (Some(operator), '\'') => {
                                let (first, last) = (
                                    doc.cursor.line.min(mark.line),
                                    doc.cursor.line.max(mark.line),
                                );
                                return self.line_operator(doc, operator, first, last);
                            }
                            (Some(operator), _) => {
                                let edited = self.apply_operator(doc, operator, mark, false);
                                self.clamp_normal(doc);
                                return done(edited);
                            }
                            (None, '\'') => {
                                doc.cursor = Cursor {
                                    line: mark.line,
                                    column: first_non_blank(doc, mark.line),
                                };
                            }
                            (None, _) => doc.cursor = mark,
                        }
                        doc.clear_selection();
                        self.clamp_normal(doc);
                        self.selected = None;
                        return done(false);
                    }
                }
                ('f' | 'F' | 't' | 'T', target) => {
                    let count = self.take_count();
                    let operator = self.operator.take();
                    if let Some(target) = single(target) {
                        self.last_find = Some((pending, target));
                        if let Some(found) =
                            find_char(doc, doc.cursor, pending, target, count, false)
                        {
                            return match operator {
                                Some(operator) => {
                                    let inclusive = matches!(pending, 'f' | 't');
                                    let edited =
                                        self.apply_operator(doc, operator, found, inclusive);
                                    self.clamp_normal(doc);
                                    done(edited)
                                }
                                None => {
                                    doc.clear_selection();
                                    doc.cursor = found;
                                    self.selected = None;
                                    done(false)
                                }
                            };
                        }
                    }
                }
                ('i' | 'a', object) => {
                    let operator = self.operator.take();
                    self.count.clear();
                    if let Some(operator) = operator {
                        match text_object(doc, doc.cursor, pending == 'a', object) {
                            Some(Object::Lines(first, last)) => {
                                return self.line_operator(doc, operator, first, last);
                            }
                            Some(Object::Span(start, end)) => {
                                doc.cursor = start;
                                let edited = self.apply_operator(doc, operator, end, false);
                                self.clamp_normal(doc);
                                return done(edited);
                            }
                            None => {}
                        }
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
            if matches!(key, "f" | "F" | "t" | "T" | "i" | "a" | "'" | "`") {
                self.pending = single(key);
                return done(false);
            }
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
            "g" | "r" | "f" | "F" | "t" | "T" | "m" | "'" | "`" | "\"" => {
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

    #[test]
    fn text_objects_pick_words_quotes_brackets_and_paragraphs() {
        let mut doc = document("where name = 'a b' and (y in (1, 2))\nand z\n\nlimit 5");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "wdiw");
        assert_eq!(doc.line_text(0), "where  = 'a b' and (y in (1, 2))");
        run(&mut vim, &mut doc, "ciwcol\u{1b}");
        assert_eq!(doc.line_text(0), "wherecol= 'a b' and (y in (1, 2))");
        run(&mut vim, &mut doc, "0daw");
        assert_eq!(doc.line_text(0), "= 'a b' and (y in (1, 2))");
        run(&mut vim, &mut doc, "ci'x y z\u{1b}");
        assert_eq!(doc.line_text(0), "= 'x y z' and (y in (1, 2))");
        run(&mut vim, &mut doc, "da'");
        assert_eq!(doc.line_text(0), "=  and (y in (1, 2))");
        run(&mut vim, &mut doc, "$hhdi(");
        assert_eq!(doc.line_text(0), "=  and (y in ())");
        run(&mut vim, &mut doc, "hhhyibP");
        assert_eq!(doc.line_text(0), "=  and (y in ()y in ())");
        run(&mut vim, &mut doc, "0fyda(");
        assert_eq!(doc.line_text(0), "=  and ");
        run(&mut vim, &mut doc, "yapGp");
        assert_eq!(
            doc.doc.text.as_ref(),
            "=  and \nand z\n\nlimit 5\n=  and \nand z\n"
        );
        run(&mut vim, &mut doc, "ggdip");
        assert_eq!(doc.doc.text.as_ref(), "\nlimit 5\n=  and \nand z\n");
        run(&mut vim, &mut doc, "jviwd");
        assert_eq!(doc.line_text(1), " 5");
        run(&mut vim, &mut doc, "jvipd");
        assert_eq!(doc.doc.text.as_ref(), "\n");
    }

    #[test]
    fn find_motions_work_alone_and_with_operators() {
        let mut doc = document("select a, b, c from t where a = b");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "fa");
        assert_eq!(doc.cursor, at(0, 7));
        run(&mut vim, &mut doc, ";");
        assert_eq!(doc.cursor, at(0, 28));
        run(&mut vim, &mut doc, ",");
        assert_eq!(doc.cursor, at(0, 7));
        run(&mut vim, &mut doc, "0t,");
        assert_eq!(doc.cursor, at(0, 7));
        run(&mut vim, &mut doc, ";");
        assert_eq!(doc.cursor, at(0, 10));
        run(&mut vim, &mut doc, "$Fw");
        assert_eq!(doc.cursor, at(0, 22));
        run(&mut vim, &mut doc, "02f,");
        assert_eq!(doc.cursor, at(0, 11));
        run(&mut vim, &mut doc, "0dfa");
        assert_eq!(doc.line_text(0), ", b, c from t where a = b");
        run(&mut vim, &mut doc, "ctfx \u{1b}");
        assert_eq!(doc.line_text(0), "x from t where a = b");
        run(&mut vim, &mut doc, "$dTw");
        assert_eq!(doc.line_text(0), "x from t wb");
        run(&mut vim, &mut doc, "0fzx");
        assert_eq!(doc.line_text(0), " from t wb");
        run(&mut vim, &mut doc, "0vftd");
        assert_eq!(doc.line_text(0), " wb");
    }

    #[test]
    fn dot_repeats_the_last_change() {
        let mut doc = document("one two three four five\nsix\nseven\neight");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "dw.");
        assert_eq!(doc.line_text(0), "three four five");
        run(&mut vim, &mut doc, "2.");
        assert_eq!(doc.line_text(0), "five");
        run(&mut vim, &mut doc, "ciwV\u{1b}j.");
        assert_eq!(doc.doc.text.as_ref(), "V\nV\nseven\neight");
        run(&mut vim, &mut doc, "A;\u{1b}j.");
        assert_eq!(doc.doc.text.as_ref(), "V\nV;\nseven;\neight");
        run(&mut vim, &mut doc, "ggdd.");
        assert_eq!(doc.doc.text.as_ref(), "seven;\neight");
        run(&mut vim, &mut doc, "x..");
        assert_eq!(doc.line_text(0), "en;");
        run(&mut vim, &mut doc, "j.");
        assert_eq!(doc.line_text(1), "ight");
        run(&mut vim, &mut doc, "onew\u{1b}.");
        assert_eq!(doc.doc.text.as_ref(), "en;\night\nnew\nnew");
        run(&mut vim, &mut doc, "ggrZl.");
        assert_eq!(doc.line_text(0), "ZZ;");
        let mut empty = document("a");
        let mut fresh = Vim::default();
        run(&mut fresh, &mut empty, ".");
        assert_eq!(empty.doc.text.as_ref(), "a");
    }

    #[test]
    fn marks_remember_positions() {
        let mut doc = document("one\n  two\nthree\nfour");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "jllmaGmb'a");
        assert_eq!(doc.cursor, at(1, 2));
        run(&mut vim, &mut doc, "gg`a");
        assert_eq!(doc.cursor, at(1, 2));
        run(&mut vim, &mut doc, "0'a");
        assert_eq!(doc.cursor, at(1, 2));
        run(&mut vim, &mut doc, "'b");
        assert_eq!(doc.cursor, at(3, 0));
        run(&mut vim, &mut doc, "'z");
        assert_eq!(doc.cursor, at(3, 0));
        run(&mut vim, &mut doc, "d'a");
        assert_eq!(doc.doc.text.as_ref(), "one");
        let mut doc = document("abcdef");
        run(&mut vim, &mut doc, "llmqlld`q");
        assert_eq!(doc.line_text(0), "abef");
    }

    #[test]
    fn named_registers_keep_text_apart() {
        let mut doc = document("alpha beta\ngamma\ndelta");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "\"ayiwj\"byyjdd");
        assert_eq!(doc.doc.text.as_ref(), "alpha beta\ngamma");
        run(&mut vim, &mut doc, "gg\"aP");
        assert_eq!(doc.line_text(0), "alphaalpha beta");
        run(&mut vim, &mut doc, "\"bp");
        assert_eq!(doc.doc.text.as_ref(), "alphaalpha beta\ngamma\ngamma");
        run(&mut vim, &mut doc, "p");
        assert_eq!(
            doc.doc.text.as_ref(),
            "alphaalpha beta\ngamma\ndelta\ngamma"
        );
        run(&mut vim, &mut doc, "\"0p");
        assert_eq!(doc.line_text(3), "gamma");
        assert_eq!(doc.lines.len(), 5);
        run(&mut vim, &mut doc, "gg\"_ddp");
        assert_eq!(doc.line_text(1), "delta");
        run(&mut vim, &mut doc, "gg\"cyiwj\"Cyiw\"cP");
        assert_eq!(doc.line_text(1), "gammadeltadelta");
        run(&mut vim, &mut doc, "\"zp");
        assert_eq!(doc.line_text(1), "gammadeltadelta");
    }

    #[test]
    fn a_change_can_follow_a_repeat() {
        let mut doc = document("select name, city from (people) where x = 1");
        let mut vim = Vim::default();
        run(&mut vim, &mut doc, "0wciwZZ\u{1b}ww.");
        assert_eq!(doc.line_text(0), "select ZZ, ZZ from (people) where x = 1");
        assert_eq!(vim.mode, VimMode::Normal);
        run(&mut vim, &mut doc, "f(");
        assert_eq!(vim.mode, VimMode::Normal);
        run(&mut vim, &mut doc, "di(");
        assert_eq!(doc.line_text(0), "select ZZ, ZZ from () where x = 1");
        run(&mut vim, &mut doc, "$ma0dt,");
        assert_eq!(doc.line_text(0), ", ZZ from () where x = 1");
    }
}
