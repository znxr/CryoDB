use actions::workspace::OpenSql;
use domain::QueryLanguage;
use gpui::{Action, KeyDownEvent};
use results::copy_to_clipboard;
use ui::prelude::*;
use workspace::ItemEvent;

use crate::{
    QueryItem,
    completion::completion_for,
    document::{Cursor, OpenDocument},
    sql::{
        SNIPPETS, comment, file_name, format_sql_with, is_commented, split_extension,
        toggle_comment, uncomment,
    },
};

const PAGE_LINES: isize = 10;

impl QueryItem {
    pub(crate) fn refresh_completion(&mut self, cx: &App) {
        let doc = &self.document;
        if doc.has_selection() || !crate::editor_settings(cx).autocomplete {
            self.completion = None;
            return;
        }
        let session = self.session.read(cx);
        self.completion = completion_for(
            doc.text_before_cursor(),
            &doc.doc.text,
            session.connection(doc.doc.connection),
        );
    }

    pub(crate) fn scroll_to_cursor(&self) {
        let row = crate::code_view::visual_row(
            &self.document.lines,
            self.wrap.cols.get(),
            self.document.cursor,
        );
        self.scroll.scroll_to_item(row);
    }

    pub(crate) fn cursor_moved(&mut self, cx: &mut Context<Self>) {
        self.pristine = false;
        self.clear_ghost();
        self.refresh_completion(cx);
        self.scroll_to_cursor();
        cx.notify();
    }

    pub(crate) fn edited(&mut self, cx: &mut Context<Self>) {
        self.pristine = false;
        self.confirm_run = None;
        self.refresh_completion(cx);
        self.schedule_ghost(cx);
        self.scroll_to_cursor();
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    pub(crate) fn mouse_down(
        &mut self,
        at: Cursor,
        click_count: usize,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let at = self.document.clamp(at);
        self.completion = None;
        match click_count {
            2 => {
                self.dragging = false;
                self.document.select_word_at(at);
            }
            count if count >= 3 => {
                self.dragging = false;
                self.document.select_line(at.line);
            }
            _ => {
                self.dragging = true;
                if extend {
                    self.document.begin_selection();
                    self.document.cursor = at;
                } else {
                    self.document.select(at, at);
                }
            }
        }
        self.cursor_moved(cx);
    }

    pub(crate) fn drag_to(&mut self, at: Cursor, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        let at = self.document.clamp(at);
        if at == self.document.cursor {
            return;
        }
        self.document.begin_selection();
        self.document.cursor = at;
        self.cursor_moved(cx);
    }

    pub(crate) fn end_drag(&mut self) {
        self.dragging = false;
    }

    pub(crate) fn secondary_click(&mut self, at: Cursor, cx: &mut Context<Self>) {
        let at = self.document.clamp(at);
        let inside = self
            .document
            .selection()
            .is_some_and(|(start, end)| start <= at && at <= end);
        if inside || at == self.document.cursor {
            return;
        }
        self.document.select(at, at);
        self.cursor_moved(cx);
    }

    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.document.select_all();
        self.completion = None;
        self.pristine = false;
        cx.notify();
    }

    pub(crate) fn copy(&self, cx: &mut App) {
        if let Some(text) = self.document.selected_text() {
            copy_to_clipboard(cx, text.to_string());
        } else {
            let mut line = self.document.active_line().to_string();
            line.push('\n');
            copy_to_clipboard(cx, line);
        }
    }

    pub(crate) fn cut(&mut self, cx: &mut Context<Self>) {
        self.copy(cx);
        if !self.document.delete_selection() {
            let line = self.document.cursor.line;
            self.document.select_line(line);
            self.document.delete_selection();
        }
        self.edited(cx);
    }

    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        self.completion = None;
        self.document.insert(text);
        self.edited(cx);
    }

    pub(crate) fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        self.completion = None;
        self.document.insert(&text);
        self.edited(cx);
    }

    pub(crate) fn handle_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = &keystroke.modifiers;
        let extend = modifiers.shift;
        if keystroke.key == "escape" && self.confirm_run.is_some() {
            self.cancel_confirm(cx);
            return;
        }
        if (modifiers.control || modifiers.platform) && !modifiers.alt && !modifiers.function {
            match keystroke.key.as_str() {
                "home" => self.move_and_refresh(extend, |doc| doc.move_document_start(), cx),
                "end" => self.move_and_refresh(extend, |doc| doc.move_document_end(), cx),
                "left" => self.move_and_refresh(extend, |doc| doc.move_words(false), cx),
                "right" if !extend && self.accept_ghost_word(cx) => {}
                "right" => self.move_and_refresh(extend, |doc| doc.move_words(true), cx),
                _ => {}
            }
            return;
        }
        if modifiers.alt || modifiers.function {
            return;
        }
        let completing = self.completion.is_some();
        match keystroke.key.as_str() {
            "up" if completing => {
                if let Some(completion) = self.completion.as_mut() {
                    completion.select_previous();
                }
                cx.notify();
            }
            "down" if completing => {
                if let Some(completion) = self.completion.as_mut() {
                    completion.select_next();
                }
                cx.notify();
            }
            "enter" | "tab" if completing => self.pick_completion(None, cx),
            "tab" if !extend && self.ghost_text().is_some() => {
                self.accept_ghost(cx);
            }
            "escape" if self.ghost_text().is_some() => {
                self.clear_ghost();
                cx.notify();
            }
            "escape" if completing => {
                self.completion = None;
                cx.notify();
            }
            "escape" if self.document.has_selection() => {
                self.document.clear_selection();
                cx.notify();
            }
            "up" => self.move_and_refresh(extend, |doc| doc.move_lines(-1), cx),
            "down" => self.move_and_refresh(extend, |doc| doc.move_lines(1), cx),
            "pageup" => self.move_and_refresh(extend, |doc| doc.move_lines(-PAGE_LINES), cx),
            "pagedown" => self.move_and_refresh(extend, |doc| doc.move_lines(PAGE_LINES), cx),
            "left" if !extend && self.document.collapse_selection(false) => self.cursor_moved(cx),
            "right" if !extend && self.document.collapse_selection(true) => self.cursor_moved(cx),
            "left" => self.move_and_refresh(extend, |doc| doc.move_columns(-1), cx),
            "right" => self.move_and_refresh(extend, |doc| doc.move_columns(1), cx),
            "home" => self.move_and_refresh(extend, |doc| doc.move_home(), cx),
            "end" => self.move_and_refresh(extend, |doc| doc.move_end(), cx),
            "delete" => {
                self.document.delete_forward();
                self.edited(cx);
            }
            "enter" => {
                self.document.newline();
                self.edited(cx);
            }
            "tab" => {
                let width = usize::from(crate::editor_settings(cx).tab_size.clamp(1, 8));
                self.document.insert(&" ".repeat(width));
                self.edited(cx);
            }
            "backspace" => {
                self.document.backspace();
                self.edited(cx);
            }
            _ => {
                let printable = keystroke
                    .key_char
                    .as_deref()
                    .filter(|text| !text.chars().any(char::is_control));
                let Some(text) = printable else {
                    return;
                };
                self.document.insert(text);
                self.edited(cx);
            }
        }
        cx.stop_propagation();
    }

    fn move_and_refresh(
        &mut self,
        extend: bool,
        movement: impl FnOnce(&mut OpenDocument),
        cx: &mut Context<Self>,
    ) {
        if extend {
            self.document.begin_selection();
        } else {
            self.document.clear_selection();
        }
        movement(&mut self.document);
        self.cursor_moved(cx);
    }

    pub(crate) fn pick_completion(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(mut completion) = self.completion.take() else {
            return;
        };
        if let Some(index) = index {
            completion.selected = index;
        }
        if let Some(name) = completion.current() {
            self.document.insert(&name);
            self.edited(cx);
        }
    }

    pub(crate) fn language(&self, cx: &App) -> QueryLanguage {
        self.language_of(cx).unwrap_or(QueryLanguage::Sql)
    }

    pub(crate) fn can_format(&self, cx: &App) -> bool {
        matches!(self.language(cx), QueryLanguage::Sql | QueryLanguage::Cql)
    }

    pub fn format(&mut self, cx: &mut Context<Self>) {
        if !self.can_format(cx) {
            return;
        }
        let uppercase = crate::editor_settings(cx).uppercase_keywords;
        let formatted = format_sql_with(&self.document.doc.text, uppercase);
        if formatted.as_str() == self.document.doc.text.as_ref() {
            return;
        }
        self.document.set_text(formatted);
        self.edited(cx);
    }

    pub(crate) fn toggle_comment(&mut self, cx: &mut Context<Self>) {
        let lines = self.document.selected_lines();
        if lines.len() <= 1 {
            self.document.replace_lines(lines, toggle_comment);
        } else {
            let commented = lines
                .clone()
                .map(|line| self.document.line_text(line))
                .filter(|text| !text.trim().is_empty())
                .all(is_commented);
            self.document.replace_lines(lines, |text| {
                if commented {
                    uncomment(text)
                } else if text.trim().is_empty() {
                    text.to_string()
                } else {
                    comment(text)
                }
            });
        }
        self.edited(cx);
    }

    pub(crate) fn insert_snippet(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((_, body)) = SNIPPETS.get(index) else {
            return;
        };
        self.document.append_block(body);
        self.edited(cx);
    }

    pub(crate) fn copy_all(&self, cx: &mut App) {
        let text = self.document.doc.text.to_string();
        copy_to_clipboard(cx, text);
    }

    pub(crate) fn export(&self, cx: &mut App) {
        let name = file_name(&self.document.doc.title, self.language(cx));
        results::save_text_as(name, self.document.doc.text.to_string(), cx);
    }

    pub(crate) fn duplicate(&self, window: &mut Window, cx: &mut App) {
        let doc = &self.document.doc;
        let title = match split_extension(&doc.title) {
            (stem, Some(extension)) => format!("{stem} (copy).{extension}"),
            (stem, None) => format!("{stem} (copy)"),
        };
        let action = OpenSql {
            connection: Some(doc.connection),
            title: SharedString::from(title),
            sql: SharedString::from(doc.text.to_string()),
        };
        window.dispatch_action(action.boxed_clone(), cx);
    }
}
