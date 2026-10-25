use std::sync::Arc;
use std::time::Duration;

use crate::complete::complete_text_with;
use crate::config::{AiConfig, ReasoningEffort};
use crate::error::{AiError, truncate_chars};
use crate::message::ChatMessage;
use crate::prompt::dialect_notes;
use crate::reasoning::split_reasoning;
use crate::text::strip_code_fence;
use crate::transport::{Transport, shared_transport};

pub const INLINE_TIMEOUT: Duration = Duration::from_secs(10);
const INLINE_PREFIX_CHARS: usize = 2_400;
const INLINE_SUFFIX_CHARS: usize = 600;
const INLINE_CONTEXT_CHARS: usize = 2_400;

const SQL_GENERATOR_PROMPT: &str = "You generate SQL for a database client. Respond ONLY with SQL for the dialect below. Do not include explanations, markdown or code fences.";
const INLINE_PROMPT: &str = "You complete SQL inside a code editor, like an IDE inline completion. Return only the exact text to insert at the cursor. Never repeat text that already appears before the cursor, never restate the whole statement, and never add explanations, markdown or code fences. Keep the completion to a single line. Return nothing at all when no useful completion exists.";
const READ_ONLY_NOTE: &str = "This connection is READ-ONLY: only write statements that read data, such as SELECT, WITH ... SELECT, SHOW or EXPLAIN.";

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct InlineRequest {
    pub prefix: String,
    pub suffix: String,
    pub driver: String,
    pub read_only: bool,
    pub schema_hint: Option<String>,
}

fn dialect_line(driver: &str, read_only: bool) -> String {
    let mut line = match dialect_notes(driver) {
        Some(notes) => format!("Dialect: {notes}"),
        None => format!("Dialect: {}.", driver.trim()),
    };
    if read_only {
        line.push(' ');
        line.push_str(READ_ONLY_NOTE);
    }
    line
}

fn quick(config: &AiConfig, max_tokens: u32) -> AiConfig {
    AiConfig {
        reasoning: ReasoningEffort::Off,
        max_output_tokens: max_tokens,
        max_retries: config.max_retries.min(1),
        ..config.clone()
    }
}

pub async fn generate_sql(
    config: &AiConfig,
    request: &str,
    driver: &str,
    read_only: bool,
) -> Result<String, AiError> {
    generate_sql_with(shared_transport(), config, request, driver, read_only).await
}

pub async fn generate_sql_with(
    transport: Arc<dyn Transport>,
    config: &AiConfig,
    request: &str,
    driver: &str,
    read_only: bool,
) -> Result<String, AiError> {
    let system = format!(
        "{SQL_GENERATOR_PROMPT}\n{}",
        dialect_line(driver, read_only)
    );
    let config = quick(config, config.max_output_tokens.min(2_048));
    let response = complete_text_with(
        transport,
        &config,
        &system,
        vec![ChatMessage::user(request.trim())],
    )
    .await?;
    let sql = clean_completion(&response);
    if sql.is_empty() {
        return Err(AiError::EmptyResponse);
    }
    Ok(sql)
}

pub fn inline_messages(request: &InlineRequest) -> (String, Vec<ChatMessage>) {
    let system = format!(
        "{INLINE_PROMPT}\n{}",
        dialect_line(&request.driver, request.read_only)
    );
    let prefix = tail_chars(&request.prefix, INLINE_PREFIX_CHARS);
    let suffix = truncate_chars(&request.suffix, INLINE_SUFFIX_CHARS);
    let mut user = String::new();
    if let Some(hint) = request
        .schema_hint
        .as_deref()
        .map(str::trim)
        .filter(|hint| !hint.is_empty())
    {
        user.push_str("Schema:\n");
        user.push_str(&truncate_chars(hint, INLINE_CONTEXT_CHARS));
        user.push_str("\n\n");
    }
    user.push_str("Text before the cursor:\n");
    user.push_str(&prefix);
    user.push_str("\n<CURSOR>\nText after the cursor:\n");
    user.push_str(&suffix);
    (system, vec![ChatMessage::user(user)])
}

pub async fn inline_completion(
    config: &AiConfig,
    request: &InlineRequest,
) -> Result<String, AiError> {
    inline_completion_with(shared_transport(), config, request).await
}

pub async fn inline_completion_with(
    transport: Arc<dyn Transport>,
    config: &AiConfig,
    request: &InlineRequest,
) -> Result<String, AiError> {
    let (system, messages) = inline_messages(request);
    let config = quick(config, 96);
    let call = complete_text_with(transport, &config, &system, messages);
    match tokio::time::timeout(INLINE_TIMEOUT, call).await {
        Ok(Ok(text)) => Ok(clean_inline(&text, &request.prefix)),
        Ok(Err(AiError::EmptyResponse)) | Err(_) => Ok(String::new()),
        Ok(Err(error)) => Err(error),
    }
}

pub fn clean_completion(text: &str) -> String {
    let (_, answer) = split_reasoning(text);
    strip_code_fence(&answer)
}

pub fn clean_inline(text: &str, prefix: &str) -> String {
    let cleaned = clean_completion(text);
    let line = cleaned.lines().next().unwrap_or_default().trim_end();
    let tail = prefix.lines().last().unwrap_or_default();
    let trimmed_tail = tail.trim_start();
    if !trimmed_tail.is_empty()
        && let Some(rest) = line.strip_prefix(trimmed_tail)
    {
        return rest.to_string();
    }
    line.to_string()
}

fn tail_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    text.chars().skip(count - max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_output_drops_fences_reasoning_and_repeated_prefix() {
        assert_eq!(
            clean_inline("```sql\nFROM users\n```", "SELECT * "),
            "FROM users"
        );
        assert_eq!(
            clean_inline("<think>x</think>SELECT * FROM users", "SELECT * "),
            "FROM users"
        );
        assert_eq!(
            clean_inline("WHERE id = 1\nORDER BY 2", "SELECT 1 "),
            "WHERE id = 1"
        );
    }

    #[test]
    fn inline_prompt_is_bounded_and_marks_the_cursor() {
        let request = InlineRequest {
            prefix: "x".repeat(10_000),
            suffix: String::from(" LIMIT 5"),
            driver: String::from("SQLite"),
            read_only: true,
            schema_hint: Some(String::from("users(id, email)")),
        };
        let (system, messages) = inline_messages(&request);
        assert!(system.contains("SQLite"));
        assert!(system.contains("READ-ONLY"));
        let user = messages[0].text();
        assert!(user.contains("<CURSOR>"));
        assert!(user.contains("users(id, email)"));
        assert!(user.chars().count() < 3_500);
    }

    #[test]
    fn unknown_drivers_are_named_verbatim() {
        assert_eq!(dialect_line("Snowflake", false), "Dialect: Snowflake.");
    }
}
