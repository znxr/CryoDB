use std::time::Duration;

use ai::{ChatMessage, Provider};
use domain::QueryLanguage;
use gpui::Task;
use session::Session;
use settings::{AiStore, Settings};
use ui::prelude::*;

use crate::QueryItem;

const IDLE: Duration = Duration::from_millis(700);
const CLI_IDLE: Duration = Duration::from_millis(1_500);
const BEFORE_CHARS: usize = 3_000;
const AFTER_CHARS: usize = 600;
const SCHEMA_CHARS: usize = 4_000;
const MAX_LINES: usize = 6;
const OUTPUT_TOKENS: u32 = 160;

const SYSTEM: &str = "You are an SQL autocomplete engine inside a database client. \
You receive SQL with the marker <CURSOR>. Reply with ONLY the text to insert at the cursor: \
no markdown, no code fences, no explanations, no repetition of text before the cursor. \
Prefer finishing the current statement. Use only tables and columns from the schema. \
If nothing useful fits, reply with an empty message.";

#[derive(Clone, Debug)]
pub(crate) struct Ghost {
    pub offset: usize,
    pub text: String,
}

#[derive(Default)]
pub(crate) struct GhostState {
    pub ghost: Option<Ghost>,
    pub task: Option<Task<()>>,
    pub generation: u64,
}

fn char_tail(text: &str, chars: usize) -> &str {
    let count = text.chars().count();
    if count <= chars {
        return text;
    }
    let skip = text
        .char_indices()
        .nth(count - chars)
        .map_or(0, |(index, _)| index);
    &text[skip..]
}

fn char_head(text: &str, chars: usize) -> &str {
    match text.char_indices().nth(chars) {
        Some((index, _)) => &text[..index],
        None => text,
    }
}

pub(crate) fn clean_suggestion(raw: &str, before: &str) -> Option<String> {
    let mut text = raw.trim_end().to_string();
    if let Some(stripped) = text.strip_prefix("```") {
        let body = stripped
            .split_once('\n')
            .map_or("", |(_, body)| body)
            .trim_end_matches("```");
        text = body.trim_end().to_string();
    }
    text = strip_overlap(before, &text);
    let text: String = text.lines().take(MAX_LINES).collect::<Vec<_>>().join("\n");
    if text.trim().is_empty() {
        return None;
    }
    if before.ends_with(char::is_whitespace) {
        Some(text.trim_start().to_string())
    } else {
        Some(text)
    }
}

fn strip_overlap(before: &str, suggestion: &str) -> String {
    let typed = before.trim_end();
    let candidate = suggestion.trim_start();
    let lower_candidate = candidate.to_lowercase();
    let starts: Vec<usize> = typed
        .char_indices()
        .map(|(index, _)| index)
        .filter(|index| typed.len() - index <= 200)
        .collect();
    for start in starts {
        let tail = &typed[start..];
        let at_boundary = start == 0
            || typed[..start]
                .chars()
                .last()
                .is_some_and(|ch| !ch.is_alphanumeric() && ch != '_');
        if tail.chars().count() >= 3
            && at_boundary
            && lower_candidate.starts_with(&tail.to_lowercase())
        {
            return candidate[tail.len()..].to_string();
        }
    }
    suggestion.to_string()
}

fn next_word(text: &str) -> usize {
    let mut chars = text.char_indices().peekable();
    while let Some((_, ch)) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
        } else {
            break;
        }
    }
    match chars.peek().copied() {
        Some((_, ch)) if ch.is_alphanumeric() || ch == '_' => {
            while let Some((_, ch)) = chars.peek() {
                if ch.is_alphanumeric() || *ch == '_' {
                    chars.next();
                } else {
                    break;
                }
            }
        }
        Some(_) => {
            chars.next();
        }
        None => {}
    }
    chars.peek().map_or(text.len(), |(index, _)| *index)
}

fn inside_literal(before: &str) -> bool {
    let (mut single, mut double) = (false, false);
    for ch in before.chars() {
        match ch {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            _ => {}
        }
    }
    single || double || before.rsplit('\n').next().unwrap_or("").contains("--")
}

impl QueryItem {
    pub(crate) fn clear_ghost(&mut self) -> bool {
        self.ghost.generation += 1;
        self.ghost.task = None;
        self.ghost.ghost.take().is_some()
    }

    pub(crate) fn ghost_text(&self) -> Option<SharedString> {
        let ghost = self.ghost.ghost.as_ref()?;
        (ghost.offset == self.document.cursor_offset()
            && !self.document.has_selection()
            && !self.document.has_extra())
        .then(|| SharedString::from(ghost.text.clone()))
    }

    pub(crate) fn accept_ghost_word(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.ghost_text() else {
            return false;
        };
        let end = next_word(&text);
        if end == 0 {
            return false;
        }
        self.document.insert(&text[..end]);
        self.edited(cx);
        true
    }

    fn reusable_ghost(&self) -> Option<Ghost> {
        let old = self.ghost.ghost.as_ref()?;
        if self.document.has_selection() {
            return None;
        }
        let offset = self.document.cursor_offset();
        if offset <= old.offset {
            return None;
        }
        let typed = self.document.doc.text.get(old.offset..offset)?;
        let rest = old.text.strip_prefix(typed)?;
        (!rest.is_empty()).then(|| Ghost {
            offset,
            text: rest.to_string(),
        })
    }

    pub(crate) fn accept_ghost(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.ghost_text() else {
            return false;
        };
        self.clear_ghost();
        self.document.insert(&text);
        self.edited(cx);
        true
    }

    fn ai_completions_enabled(&self, cx: &App) -> bool {
        let settings = Settings::get(cx);
        if !settings.editor.ai_completions || !settings.assistant.enabled {
            return false;
        }
        if self.language_of(cx) != Some(QueryLanguage::Sql) {
            return false;
        }
        AiStore::global(cx).is_some_and(|store| {
            let store = store.read(cx);
            store.is_ready()
                && (store.provider() != Provider::LocalCli || settings.editor.cli_completions)
        })
    }

    pub(crate) fn schedule_ghost(&mut self, cx: &mut Context<Self>) {
        let reused = self.reusable_ghost();
        self.clear_ghost();
        if let Some(ghost) = reused {
            self.ghost.ghost = Some(ghost);
            return;
        }
        if !self.ai_completions_enabled(cx)
            || self.document.has_selection()
            || self.vim_commands(cx)
        {
            return;
        }
        let text = self.document.doc.text.clone();
        let offset = self.document.cursor_offset().min(text.len());
        let before = &text[..offset];
        let after = &text[offset..];
        let rest_of_line = after.split('\n').next().unwrap_or("");
        if before.trim().is_empty() || !rest_of_line.trim().is_empty() || inside_literal(before) {
            return;
        }
        let Some(store) = AiStore::global(cx) else {
            return;
        };
        let Ok(mut config) = store.read(cx).chat_config(0.0) else {
            return;
        };
        config.max_output_tokens = OUTPUT_TOKENS;
        config.reasoning = ai::ReasoningEffort::Off;
        config.temperature = Some(0.0);
        config.max_retries = 0;
        let connection = self.document.doc.connection;
        let session = Session::global(cx).read(cx);
        let (dialect, schema) = match session.connection(connection) {
            Some(connection) => (
                connection.driver.info().name.to_string(),
                session.catalog_outline(connection.id, SCHEMA_CHARS),
            ),
            None => (String::from("SQL"), String::new()),
        };
        let prompt = format!(
            "Dialect: {dialect}\nSchema:\n{schema}\nSQL:\n{}<CURSOR>{}",
            char_tail(before, BEFORE_CHARS),
            char_head(after, AFTER_CHARS)
        );
        let before_owned = before.to_string();
        let generation = self.ghost.generation;
        let idle = if store.read(cx).provider() == Provider::LocalCli {
            CLI_IDLE
        } else {
            IDLE
        };
        self.ghost.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(idle).await;
            let still = this
                .update(cx, |this, _| this.ghost.generation == generation)
                .unwrap_or(false);
            if !still {
                return;
            }
            let reply = runtime::spawn_result(async move {
                ai::complete_text(&config, SYSTEM, vec![ChatMessage::user(prompt)]).await
            })
            .await;
            let Ok(Ok(raw)) = reply else {
                return;
            };
            let Some(text) = clean_suggestion(&raw, &before_owned) else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.ghost.generation != generation || this.document.cursor_offset() != offset {
                    return;
                }
                this.ghost.ghost = Some(Ghost { offset, text });
                cx.notify();
            })
            .ok();
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_model_replies() {
        assert_eq!(
            clean_suggestion("```sql\nFROM users;\n```", "SELECT * ").as_deref(),
            Some("FROM users;")
        );
        assert_eq!(
            clean_suggestion("SELECT id FROM t", "SELECT ").as_deref(),
            Some("id FROM t")
        );
        assert_eq!(clean_suggestion("   ", "SELECT ").as_deref(), None);
        assert_eq!(
            clean_suggestion("WHERE id = 1", "SELECT title FROM t WHERE ").as_deref(),
            Some("id = 1")
        );
        assert_eq!(
            clean_suggestion("FROM t", "SELECT a ").as_deref(),
            Some("FROM t")
        );
    }

    #[test]
    fn splits_ghost_text_by_word() {
        assert_eq!(next_word("FROM users"), 4);
        assert_eq!(next_word(" users WHERE"), 6);
        assert_eq!(next_word(", b"), 1);
        assert_eq!(next_word(""), 0);
    }

    #[test]
    fn skips_strings_and_comments() {
        assert!(inside_literal("SELECT 'abc"));
        assert!(inside_literal("SELECT 1 -- note"));
        assert!(!inside_literal("SELECT 'a' FROM t WHERE "));
    }
}
