use serde_json::Value;

use crate::message::{ChatMessage, ContentBlock, Role};

pub const SUMMARY_PROMPT: &str = "You are compacting a conversation between a user and a database assistant so the assistant can keep working with less text. Write a summary with these headings, in the user's language: Goal, Tables and columns, Findings, SQL that worked, User preferences, Open points. Keep names, numbers and SQL exact. Leave out a heading that has nothing. At most 220 words. Reply with the summary only.";

const ARGUMENT_CHARS: usize = 400;
const RESULT_CHARS: usize = 240;
const DIGEST_TABLES: usize = 12;
const DIGEST_SQL_CHARS: usize = 600;

fn clip(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

pub fn transcript(messages: &[ChatMessage], max_chars: usize) -> String {
    let mut lines = Vec::new();
    for message in messages {
        for block in &message.content {
            match block {
                ContentBlock::Text { text } if !text.trim().is_empty() => {
                    let who = match message.role {
                        Role::User => "User",
                        Role::Assistant => "Assistant",
                    };
                    lines.push(format!("{who}: {}", text.trim()));
                }
                ContentBlock::ToolUse {
                    name, arguments, ..
                } => lines.push(format!(
                    "Assistant used {name}: {}",
                    clip(&arguments.to_string(), ARGUMENT_CHARS)
                )),
                ContentBlock::ToolResult {
                    content, is_error, ..
                } => lines.push(format!(
                    "{}: {}",
                    if *is_error {
                        "Tool error"
                    } else {
                        "Tool result"
                    },
                    clip(content, RESULT_CHARS)
                )),
                _ => {}
            }
        }
    }
    let mut kept = Vec::new();
    let mut used = 0usize;
    for line in lines.into_iter().rev() {
        let size = line.chars().count() + 1;
        if used + size > max_chars && !kept.is_empty() {
            break;
        }
        used += size;
        kept.push(clip(&line, max_chars));
    }
    kept.reverse();
    kept.join("\n")
}

fn strings<'a>(value: &'a Value, keys: &[&str], out: &mut Vec<&'a str>) {
    let Some(object) = value.as_object() else {
        return;
    };
    for key in keys {
        match object.get(*key) {
            Some(Value::String(text)) => out.push(text),
            Some(Value::Array(items)) => {
                out.extend(items.iter().filter_map(Value::as_str));
            }
            _ => {}
        }
    }
}

pub fn digest(messages: &[ChatMessage]) -> String {
    let mut tables: Vec<String> = Vec::new();
    let mut last_sql = None;
    for message in messages {
        for block in &message.content {
            let ContentBlock::ToolUse { arguments, .. } = block else {
                continue;
            };
            let mut found = Vec::new();
            strings(arguments, &["table", "tables", "collection"], &mut found);
            for table in found {
                let table = table.trim();
                if !table.is_empty() && !tables.iter().any(|seen| seen == table) {
                    tables.push(table.to_string());
                }
            }
            let mut sql = Vec::new();
            strings(arguments, &["sql", "query", "statement"], &mut sql);
            if let Some(statement) = sql.into_iter().find(|text| !text.trim().is_empty()) {
                last_sql = Some(statement.trim().to_string());
            }
        }
    }
    let mut out = Vec::new();
    if !tables.is_empty() {
        tables.truncate(DIGEST_TABLES);
        out.push(format!("Tables looked at: {}", tables.join(", ")));
    }
    if let Some(sql) = last_sql {
        out.push(format!(
            "Last statement run:\n{}",
            clip(&sql, DIGEST_SQL_CHARS)
        ));
    }
    out.join("\n")
}

pub fn shrink_tool_results(
    mut messages: Vec<ChatMessage>,
    keep_turns: usize,
    max_chars: usize,
) -> Vec<ChatMessage> {
    let mut turns = 0usize;
    let mut boundary = 0usize;
    for (index, message) in messages.iter().enumerate().rev() {
        if message.starts_user_turn() {
            turns += 1;
            if turns == keep_turns {
                boundary = index;
                break;
            }
        }
    }
    if turns < keep_turns {
        return messages;
    }
    for message in &mut messages[..boundary] {
        for block in &mut message.content {
            if let ContentBlock::ToolResult { content, .. } = block
                && content.chars().count() > max_chars
            {
                let mut short: String = content.chars().take(max_chars).collect();
                short.push_str("\n[older output trimmed; run the tool again if you need it]");
                *content = short;
            }
        }
    }
    messages
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tool_turn(question: &str, sql: &str, output: &str) -> Vec<ChatMessage> {
        vec![
            ChatMessage::user(question),
            ChatMessage::new(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: String::from("c1"),
                    name: String::from("run_query"),
                    arguments: json!({"sql": sql, "table": "orders"}),
                }],
            ),
            ChatMessage::tool_results(vec![ContentBlock::tool_result("c1", output, false)]),
            ChatMessage::assistant("done"),
        ]
    }

    #[test]
    fn old_tool_output_is_trimmed_and_recent_turns_stay_whole() {
        let long = "x".repeat(900);
        let mut history = tool_turn("first", "select 1", &long);
        history.extend(tool_turn("second", "select 2", &long));
        history.extend(tool_turn("third", "select 3", &long));
        let shrunk = shrink_tool_results(history.clone(), 2, 100);
        assert!(shrunk[2].content.iter().any(|block| matches!(
            block,
            ContentBlock::ToolResult { content, .. } if content.len() < 200 && content.contains("trimmed")
        )));
        assert_eq!(shrunk[6], history[6]);
        assert_eq!(shrunk[10], history[10]);
        assert_eq!(shrink_tool_results(history.clone(), 5, 100), history);
    }

    #[test]
    fn the_digest_keeps_tables_and_the_last_statement() {
        let mut history = tool_turn("a", "select 1", "ok");
        history.extend(tool_turn("b", "select total from orders", "ok"));
        let digest = digest(&history);
        assert_eq!(
            digest,
            "Tables looked at: orders\nLast statement run:\nselect total from orders"
        );
        assert_eq!(super::digest(&[ChatMessage::user("hi")]), "");
    }

    #[test]
    fn the_transcript_keeps_the_newest_lines_within_the_limit() {
        let history = tool_turn("how many orders?", "select count(*) from orders", "240");
        let full = transcript(&history, 10_000);
        assert!(full.starts_with("User: how many orders?"));
        assert!(full.contains("Assistant used run_query"));
        assert!(full.contains("Tool result: 240"));
        assert!(full.ends_with("Assistant: done"));
        let short = transcript(&history, 40);
        assert_eq!(short, "Tool result: 240\nAssistant: done");
    }
}
