use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use crate::document::{Caret, Cursor, OpenDocument};

const MAX_STEPS: usize = 300;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const TYPING_GAP: Duration = Duration::from_millis(900);

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Snapshot {
    text: Arc<str>,
    cursor: Cursor,
    anchor: Option<Cursor>,
    extra: Vec<Caret>,
}

impl Snapshot {
    fn of(document: &OpenDocument) -> Self {
        Self {
            text: document.doc.text.clone(),
            cursor: document.cursor,
            anchor: document.anchor,
            extra: document.extra.clone(),
        }
    }

    fn apply(self, document: &mut OpenDocument) {
        document.set_text(self.text);
        document.cursor = document.clamp(self.cursor);
        document.anchor = self.anchor.map(|anchor| document.clamp(anchor));
        document.extra = self.extra;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Typed,
    Erased,
    Other,
}

fn step(before: &str, after: &str, carets: usize) -> Step {
    let grew = after.len() > before.len();
    let (long, short) = if grew {
        (after, before)
    } else {
        (before, after)
    };
    let difference = long.len() - short.len();
    let single = difference > 0
        && difference <= 4 * carets
        && long.chars().count() == short.chars().count() + carets;
    let breaks = || {
        let prefix = long
            .bytes()
            .zip(short.bytes())
            .take_while(|(left, right)| left == right)
            .count();
        let mut start = prefix.min(long.len());
        while !long.is_char_boundary(start) {
            start -= 1;
        }
        long[start..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
    };
    match (single, grew) {
        (true, _) if breaks() => Step::Other,
        (true, true) => Step::Typed,
        (true, false) => Step::Erased,
        _ => Step::Other,
    }
}

pub(crate) struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    current: Snapshot,
    last: Option<(Step, Instant)>,
}

impl History {
    pub fn new(document: &OpenDocument) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            current: Snapshot::of(document),
            last: None,
        }
    }

    pub fn moved(&mut self, document: &OpenDocument) {
        if document.doc.text != self.current.text {
            self.record(document);
            return;
        }
        self.current = Snapshot::of(document);
        self.last = None;
    }

    pub fn record(&mut self, document: &OpenDocument) {
        self.record_at(document, Instant::now());
    }

    fn record_at(&mut self, document: &OpenDocument, now: Instant) {
        if document.doc.text == self.current.text {
            self.current = Snapshot::of(document);
            return;
        }
        let kind = step(
            &self.current.text,
            &document.doc.text,
            document.extra.len() + 1,
        );
        let joins = kind != Step::Other
            && !self.undo.is_empty()
            && self.last.is_some_and(|(last, at)| {
                last == kind && now.saturating_duration_since(at) < TYPING_GAP
            });
        let previous = std::mem::replace(&mut self.current, Snapshot::of(document));
        if !joins {
            self.undo.push(previous);
            self.trim();
        }
        self.redo.clear();
        self.last = Some((kind, now));
    }

    fn trim(&mut self) {
        let mut bytes: usize = self.undo.iter().map(|step| step.text.len()).sum();
        while self.undo.len() > 1 && (self.undo.len() > MAX_STEPS || bytes > MAX_BYTES) {
            bytes -= self.undo.remove(0).text.len();
        }
    }

    pub fn undo(&mut self, document: &mut OpenDocument) -> bool {
        self.record(document);
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo
            .push(std::mem::replace(&mut self.current, previous.clone()));
        previous.apply(document);
        self.last = None;
        true
    }

    pub fn redo(&mut self, document: &mut OpenDocument) -> bool {
        if document.doc.text != self.current.text {
            self.record(document);
            return false;
        }
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo
            .push(std::mem::replace(&mut self.current, next.clone()));
        next.apply(document);
        self.last = None;
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use domain::{ConnectionId, DocumentId, DocumentKind, QueryDocument};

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

    #[test]
    fn typing_a_word_is_one_step_and_a_space_starts_another() {
        let mut doc = document("");
        let mut history = History::new(&doc);
        let start = Instant::now();
        for (index, ch) in "select 1".chars().enumerate() {
            doc.insert(&ch.to_string());
            history.record_at(&doc, start + Duration::from_millis(index as u64 * 50));
        }
        assert!(history.undo(&mut doc));
        assert_eq!(doc.doc.text.as_ref(), "select ");
        assert!(history.undo(&mut doc));
        assert_eq!(doc.doc.text.as_ref(), "select");
        assert!(history.undo(&mut doc));
        assert_eq!(doc.doc.text.as_ref(), "");
        assert!(!history.undo(&mut doc));
        assert!(history.redo(&mut doc));
        assert_eq!(doc.doc.text.as_ref(), "select");
    }

    #[test]
    fn a_pause_or_a_paste_starts_a_new_step() {
        let mut doc = document("a");
        let mut history = History::new(&doc);
        let start = Instant::now();
        doc.insert("b");
        history.record_at(&doc, start);
        doc.insert("c");
        history.record_at(&doc, start + Duration::from_secs(5));
        doc.insert("pasted text");
        history.record_at(&doc, start + Duration::from_secs(5));
        assert!(history.undo(&mut doc));
        assert_eq!(doc.doc.text.as_ref(), "abc");
        assert!(history.undo(&mut doc));
        assert_eq!(doc.doc.text.as_ref(), "ab");
        assert!(history.undo(&mut doc));
        assert_eq!(doc.doc.text.as_ref(), "a");
    }

    #[test]
    fn a_new_edit_drops_the_redo_steps_and_the_cursor_comes_back() {
        let mut doc = document("one");
        let mut history = History::new(&doc);
        doc.move_document_start();
        history.moved(&doc);
        doc.insert("zero ");
        history.record(&doc);
        assert!(history.undo(&mut doc));
        assert_eq!(doc.cursor, Cursor { line: 0, column: 0 });
        assert!(history.can_redo());
        doc.insert("x");
        history.record(&doc);
        assert!(!history.can_redo());
        assert!(!history.redo(&mut doc));
        assert_eq!(doc.doc.text.as_ref(), "xone");
    }

    #[test]
    fn typing_with_several_carets_is_one_step() {
        let mut doc = document("a\nb");
        doc.cursor = Cursor { line: 0, column: 1 };
        doc.toggle_caret(Cursor { line: 1, column: 1 });
        let mut history = History::new(&doc);
        let start = Instant::now();
        for (index, ch) in "xyz".chars().enumerate() {
            doc.each_caret(|doc| doc.insert(&ch.to_string()));
            history.record_at(&doc, start + Duration::from_millis(index as u64 * 50));
        }
        assert_eq!(doc.doc.text.as_ref(), "axyz\nbxyz");
        assert!(history.undo(&mut doc));
        assert_eq!(doc.doc.text.as_ref(), "a\nb");
        assert_eq!(doc.extra.len(), 1);
    }
}
