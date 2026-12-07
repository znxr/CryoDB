use crate::message::{ChatMessage, ContentBlock};
use crate::tool::ToolSpec;

const MESSAGE_OVERHEAD: usize = 4;
const TOOL_OVERHEAD: usize = 8;

pub fn estimate_tokens(text: &str) -> usize {
    let mut ascii = 0usize;
    let mut wide = 0usize;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii += 1;
        } else {
            wide += 1;
        }
    }
    ascii.div_ceil(4) + wide
}

pub fn estimate_message_tokens(message: &ChatMessage) -> usize {
    MESSAGE_OVERHEAD
        + message
            .content
            .iter()
            .map(|block| match block {
                ContentBlock::Text { text } => estimate_tokens(text),
                ContentBlock::Reasoning { text, .. } => estimate_tokens(text),
                ContentBlock::RedactedReasoning { data } => data.len() / 8,
                ContentBlock::ToolUse {
                    name, arguments, ..
                } => {
                    estimate_tokens(name) + estimate_tokens(&arguments.to_string()) + TOOL_OVERHEAD
                }
                ContentBlock::ToolResult { content, .. } => {
                    estimate_tokens(content) + TOOL_OVERHEAD
                }
            })
            .sum::<usize>()
}

pub fn estimate_tools_tokens(tools: &[ToolSpec]) -> usize {
    tools
        .iter()
        .map(|tool| {
            estimate_tokens(&tool.name)
                + estimate_tokens(&tool.description)
                + estimate_tokens(&tool.parameters.to_string())
                + TOOL_OVERHEAD
        })
        .sum()
}

pub fn estimate_request_tokens(
    system: &str,
    messages: &[ChatMessage],
    tools: &[ToolSpec],
) -> usize {
    estimate_tokens(system)
        + messages.iter().map(estimate_message_tokens).sum::<usize>()
        + estimate_tools_tokens(tools)
}

pub fn fit_history(mut messages: Vec<ChatMessage>, budget: usize) -> Vec<ChatMessage> {
    let costs = messages
        .iter()
        .map(estimate_message_tokens)
        .collect::<Vec<_>>();
    let mut suffix = 0usize;
    let mut cut = None;
    let mut last_turn_start = None;
    for index in (0..messages.len()).rev() {
        suffix += costs[index];
        if !messages[index].starts_user_turn() {
            continue;
        }
        if last_turn_start.is_none() {
            last_turn_start = Some(index);
        }
        if suffix <= budget {
            cut = Some(index);
        } else {
            break;
        }
    }
    let start = cut.or(last_turn_start).unwrap_or(0);
    messages.drain(..start);
    messages
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Role;
    use serde_json::json;

    #[test]
    fn estimates_scale_with_text_length() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens("日本語です"), 5);
        assert!(estimate_tokens(&"word ".repeat(100)) >= 100);
    }

    fn exchange(index: usize) -> Vec<ChatMessage> {
        vec![
            ChatMessage::user(format!("question {index} {}", "x".repeat(200))),
            ChatMessage::new(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: format!("t{index}"),
                    name: String::from("run_query"),
                    arguments: json!({}),
                }],
            ),
            ChatMessage::tool_results(vec![ContentBlock::tool_result(
                format!("t{index}"),
                "y".repeat(200),
                false,
            )]),
            ChatMessage::assistant(format!("answer {index}")),
        ]
    }

    #[test]
    fn history_is_trimmed_at_user_turn_boundaries() {
        let history = (0..5).flat_map(exchange).collect::<Vec<_>>();
        let one = exchange(4)
            .iter()
            .map(estimate_message_tokens)
            .sum::<usize>();
        let trimmed = fit_history(history.clone(), one * 2 + 1);
        assert_eq!(trimmed.len(), 8);
        assert!(trimmed[0].text().starts_with("question 3"));
        assert!(trimmed.first().unwrap().starts_user_turn());

        let minimal = fit_history(history.clone(), 1);
        assert_eq!(minimal.len(), 4);
        assert!(minimal[0].text().starts_with("question 4"));

        assert_eq!(
            fit_history(history.clone(), usize::MAX).len(),
            history.len()
        );
    }

    #[test]
    fn tool_results_are_never_orphaned() {
        let history = (0..3).flat_map(exchange).collect::<Vec<_>>();
        for budget in [1, 50, 120, 200, 400, 10_000] {
            let trimmed = fit_history(history.clone(), budget);
            assert!(trimmed[0].starts_user_turn(), "budget {budget}");
        }
    }
}
