use std::sync::Arc;

use crate::complete::complete_text_with;
use crate::config::{AiConfig, ReasoningEffort};
use crate::error::{AiError, truncate_chars};
use crate::message::ChatMessage;
use crate::reasoning::split_reasoning;
use crate::text::strip_code_fence;
use crate::transport::{Transport, shared_transport};

pub const TITLE_MAX_CHARS: usize = 48;
const TITLE_MAX_WORDS: usize = 6;
const TITLE_INPUT_CHARS: usize = 1_200;
const TITLE_SYSTEM_PROMPT: &str = "You name chat conversations. Reply with a title of at most five words that summarizes the user's request. Reply with the title only: no quotes, no trailing punctuation, no explanation.";

pub fn title_messages(first_message: &str) -> Vec<ChatMessage> {
    vec![ChatMessage::user(format!(
        "Request:\n{}",
        truncate_chars(first_message.trim(), TITLE_INPUT_CHARS)
    ))]
}

pub fn clean_title(raw: &str) -> String {
    let (_, answer) = split_reasoning(raw);
    let answer = strip_code_fence(&answer);
    let line = answer
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let line = strip_label(line);
    let line = line.trim_matches(|ch: char| {
        matches!(ch, '"' | '\'' | '`' | '*' | '#' | '.' | ':' | '“' | '”') || ch.is_whitespace()
    });
    limit_title(line)
}

pub fn fallback_title(first_message: &str) -> String {
    let line = first_message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let line = line.trim_end_matches(['?', '.', '!', ':']);
    let title = limit_title(line);
    if title.is_empty() {
        String::from("New chat")
    } else {
        title
    }
}

pub async fn generate_title(config: &AiConfig, first_message: &str) -> Result<String, AiError> {
    generate_title_with(shared_transport(), config, first_message).await
}

pub async fn generate_title_with(
    transport: Arc<dyn Transport>,
    config: &AiConfig,
    first_message: &str,
) -> Result<String, AiError> {
    let config = AiConfig {
        reasoning: ReasoningEffort::Off,
        max_output_tokens: 64,
        max_retries: config.max_retries.min(1),
        ..config.clone()
    };
    let raw = complete_text_with(
        transport,
        &config,
        TITLE_SYSTEM_PROMPT,
        title_messages(first_message),
    )
    .await?;
    let title = clean_title(&raw);
    if title.is_empty() {
        return Err(AiError::EmptyResponse);
    }
    Ok(title)
}

fn strip_label(line: &str) -> &str {
    let lower = line.to_ascii_lowercase();
    for label in ["title:", "chat title:", "**title:**"] {
        if lower.starts_with(label) {
            return line[label.len()..].trim();
        }
    }
    line
}

fn limit_title(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>();
    let mut title = words
        .iter()
        .take(TITLE_MAX_WORDS)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    if title.chars().count() > TITLE_MAX_CHARS {
        title = truncate_chars(&title, TITLE_MAX_CHARS - 1)
            .trim_end_matches('…')
            .trim_end()
            .to_string();
        title.push('…');
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_cleaned_of_quotes_labels_and_reasoning() {
        assert_eq!(
            clean_title("\"Monthly revenue by plan\"."),
            "Monthly revenue by plan"
        );
        assert_eq!(
            clean_title("Title: Orphaned orders check"),
            "Orphaned orders check"
        );
        assert_eq!(
            clean_title("<think>user wants indexes</think>\n\nIndex suggestions for orders"),
            "Index suggestions for orders"
        );
        assert_eq!(clean_title("```\nSlow query\n```"), "Slow query");
        assert_eq!(clean_title("  \n "), "");
    }

    #[test]
    fn titles_are_bounded() {
        let title = clean_title("one two three four five six seven eight");
        assert_eq!(title, "one two three four five six");
        let long = clean_title(&"supercalifragilistic ".repeat(5));
        assert!(long.chars().count() <= TITLE_MAX_CHARS);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn fallback_uses_the_first_line() {
        assert_eq!(
            fallback_title("\nWhich tables grew the most this week?\nmore"),
            "Which tables grew the most this"
        );
        assert_eq!(fallback_title("   "), "New chat");
    }
}
