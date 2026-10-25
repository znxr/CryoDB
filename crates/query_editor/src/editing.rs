use actions::workspace::OpenSql;
use domain::{NotificationLevel, QueryLanguage};
use gpui::{Action, ClipboardItem, KeyDownEvent};
use ui::prelude::*;
use workspace::ItemEvent;

use crate::{
    QueryItem,
    completion::completion_for,
    sql::{SNIPPETS, format_sql, toggle_comment},
};

const PAGE_LINES: isize = 10;

impl QueryItem {
    pub(crate) fn refresh_completion(&mut self, cx: &App) {
        let doc = &self.document;
        let session = self.session.read(cx);
        self.completion = completion_for(
            doc.text_before_cursor(),
            &doc.doc.text,
            session.connection(doc.doc.connection),
        );
    }

    pub(crate) fn cursor_moved(&mut self, cx: &mut Context<Self>) {
        self.refresh_completion(cx);
        self.scroll.scroll_to_item(self.document.cursor.line);
        cx.notify();
    }

    pub(crate) fn edited(&mut self, cx: &mut Context<Self>) {
        self.refresh_completion(cx);
        self.scroll.scroll_to_item(self.document.cursor.line);
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    pub(crate) fn click_line(&mut self, line: usize, cx: &mut Context<Self>) {
        self.document.move_to_line(line);
        self.cursor_moved(cx);
    }

    pub(crate) fn handle_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = &keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt || modifiers.function {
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
            "escape" if completing => {
                self.completion = None;
                cx.notify();
            }
            "up" => self.move_and_refresh(|doc| doc.move_lines(-1), cx),
            "down" => self.move_and_refresh(|doc| doc.move_lines(1), cx),
            "pageup" => self.move_and_refresh(|doc| doc.move_lines(-PAGE_LINES), cx),
            "pagedown" => self.move_and_refresh(|doc| doc.move_lines(PAGE_LINES), cx),
            "left" => self.move_and_refresh(|doc| doc.move_columns(-1), cx),
            "right" => self.move_and_refresh(|doc| doc.move_columns(1), cx),
            "home" => self.move_and_refresh(|doc| doc.move_home(), cx),
            "end" => self.move_and_refresh(|doc| doc.move_end(), cx),
            "enter" => {
                self.document.newline();
                self.edited(cx);
            }
            "tab" => {
                self.document.insert("    ");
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
        movement: impl FnOnce(&mut crate::document::OpenDocument),
        cx: &mut Context<Self>,
    ) {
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

    fn language(&self, cx: &App) -> QueryLanguage {
        self.language_of(cx).unwrap_or(QueryLanguage::Sql)
    }

    pub fn format(&mut self, cx: &mut Context<Self>) {
        let title = SharedString::from(&self.document.doc.title);
        let language = self.language(cx);
        if !matches!(language, QueryLanguage::Sql | QueryLanguage::Cql) {
            session::notify(
                cx,
                NotificationLevel::Info,
                "Formatter unavailable",
                format!(
                    "{} documents keep their layout as written.",
                    language.label()
                ),
            );
            return;
        }
        let formatted = format_sql(&self.document.doc.text);
        if formatted.as_str() == self.document.doc.text.as_ref() {
            session::notify(
                cx,
                NotificationLevel::Success,
                "Already formatted",
                format!("{title} already follows the house style."),
            );
            return;
        }
        let lines = formatted.lines().count();
        self.document.set_text(formatted);
        self.edited(cx);
        session::notify(
            cx,
            NotificationLevel::Success,
            "Statement formatted",
            format!("{title}: keywords uppercased and {lines} lines re-indented."),
        );
    }

    pub(crate) fn toggle_comment(&mut self, cx: &mut Context<Self>) {
        let line = toggle_comment(self.document.active_line());
        self.document.replace_active_line(line);
        self.edited(cx);
    }

    pub(crate) fn insert_snippet(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((name, body)) = SNIPPETS.get(index) else {
            return;
        };
        self.document.append_block(body);
        self.edited(cx);
        session::notify(
            cx,
            NotificationLevel::Info,
            "Snippet inserted",
            format!("{name} template appended at the end of the editor."),
        );
    }

    pub(crate) fn copy_line(&self, cx: &mut App) {
        let line = self.document.active_line().to_string();
        let number = self.document.cursor.line + 1;
        cx.write_to_clipboard(ClipboardItem::new_string(line));
        session::notify(
            cx,
            NotificationLevel::Success,
            "Line copied",
            format!("Line {number} is on your clipboard."),
        );
    }

    pub(crate) fn copy_all(&self, cx: &mut App) {
        let text = self.document.doc.text.to_string();
        let lines = self.document.lines.len();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        session::notify(
            cx,
            NotificationLevel::Success,
            "SQL copied",
            format!("{lines} lines are on your clipboard."),
        );
    }

    pub(crate) fn toggle_auto_commit(&mut self, cx: &mut Context<Self>) {
        self.auto_commit = !self.auto_commit;
        let (title, body) = if self.auto_commit {
            (
                "Auto-commit on",
                "Each statement commits as soon as it finishes.",
            )
        } else {
            (
                "Auto-commit off",
                "Statements run inside a transaction until you commit.",
            )
        };
        session::notify(cx, NotificationLevel::Info, title, body);
        cx.notify();
    }

    pub(crate) fn set_database(&mut self, database: SharedString, cx: &mut Context<Self>) {
        if self.database.as_ref() == Some(&database) {
            return;
        }
        session::notify(
            cx,
            NotificationLevel::Info,
            "Database switched",
            format!("Statements in this tab now run against {database}."),
        );
        self.database = Some(database);
        cx.notify();
    }

    pub(crate) fn duplicate(&self, window: &mut Window, cx: &mut App) {
        let doc = &self.document.doc;
        let stem = doc.title.trim_end_matches(".sql");
        let action = OpenSql {
            connection: Some(doc.connection),
            title: SharedString::from(format!("{stem} (copy).sql")),
            sql: SharedString::from(doc.text.to_string()),
        };
        window.dispatch_action(action.boxed_clone(), cx);
    }
}
