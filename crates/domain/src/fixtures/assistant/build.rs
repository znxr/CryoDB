use std::sync::Arc;

use crate::{ChatMessage, ChatRole, MessagePart, ToolCall, ToolOutput, ToolStatus};

pub(super) fn text(content: &str) -> MessagePart {
    MessagePart::Text(content.into())
}

pub(super) fn thinking(content: &str) -> MessagePart {
    MessagePart::Thinking(content.into())
}

pub(super) fn code(language: &str, code: &str) -> MessagePart {
    MessagePart::Code {
        language: language.into(),
        code: code.into(),
    }
}

pub(super) fn user(id: u32, time: &str, content: &str) -> ChatMessage {
    ChatMessage {
        id,
        role: ChatRole::User,
        parts: vec![text(content)],
        time: time.into(),
    }
}

pub(super) fn assistant(id: u32, time: &str, parts: Vec<MessagePart>) -> ChatMessage {
    ChatMessage {
        id,
        role: ChatRole::Assistant,
        parts,
        time: time.into(),
    }
}

pub(super) fn tool_call(
    id: u32,
    tool: &str,
    title: &str,
    arguments: &str,
    status: ToolStatus,
    duration_ms: Option<u32>,
    output: Option<ToolOutput>,
) -> MessagePart {
    MessagePart::ToolCall(ToolCall {
        id,
        tool: tool.into(),
        title: title.into(),
        arguments: arguments.into(),
        status,
        duration_ms,
        output,
    })
}

pub(super) fn table(columns: &[&str], rows: &[&[&str]]) -> ToolOutput {
    ToolOutput::Table {
        columns: cells(columns),
        rows: rows.iter().map(|row| cells(row)).collect(),
    }
}

pub(super) fn json_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for character in value.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\t' => escaped.push_str("\\t"),
            other => escaped.push(other),
        }
    }
    escaped.push('"');
    escaped
}

fn cells(values: &[&str]) -> Vec<Arc<str>> {
    values.iter().map(|value| Arc::from(*value)).collect()
}
