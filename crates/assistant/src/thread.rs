use std::{rc::Rc, sync::Arc, time::Instant};

use domain::{ChatRole, ConnectionId, ToolCall, ToolCategory, ToolOutput, ToolStatus};
use syntax::HighlightedLine;
use ui::prelude::*;

use crate::{
    markdown::{self, Block},
    panel::ASSISTANT_NAME,
    tools::{display_arguments, tool_info},
};

pub(crate) type Lines = Rc<[HighlightedLine]>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Feedback {
    Up,
    Down,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Usage {
    pub input: u64,
    pub output: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Compaction {
    pub text: SharedString,
    pub covered: usize,
    pub at: i64,
}

pub(crate) struct Thread {
    pub summary: Option<Compaction>,
    pub id: u32,
    pub key: String,
    pub title: SharedString,
    pub created_at: i64,
    pub updated_at: i64,
    pub connection: Option<ConnectionId>,
    pub pinned: bool,
    pub title_locked: bool,
    pub loaded: bool,
    pub messages: Vec<Message>,
}

impl Thread {
    pub fn empty(id: u32, connection: Option<ConnectionId>) -> Self {
        let now = session::now_unix();
        Self {
            id,
            key: session::storage::new_conversation_id(),
            title: SharedString::from(t("New chat")),
            created_at: now,
            updated_at: now,
            connection,
            pinned: false,
            title_locked: false,
            loaded: true,
            messages: Vec::new(),
            summary: None,
        }
    }

    pub fn from_meta(id: u32, meta: &session::storage::ConversationMeta) -> Self {
        Self {
            id,
            key: meta.id.clone(),
            title: SharedString::from(if meta.title.trim().is_empty() {
                String::from(t("Untitled chat"))
            } else {
                meta.title.clone()
            }),
            created_at: meta.created_at,
            updated_at: meta.updated_at,
            connection: meta.connection_id.map(ConnectionId),
            pinned: meta.pinned,
            title_locked: meta.title_locked,
            loaded: false,
            messages: Vec::new(),
            summary: None,
        }
    }

    pub fn meta(&self) -> session::storage::ConversationMeta {
        session::storage::ConversationMeta {
            id: self.key.clone(),
            title: self.title.to_string(),
            created_at: self.created_at,
            updated_at: self.updated_at,
            connection_id: self.connection.map(|id| id.0),
            pinned: self.pinned,
            title_locked: self.title_locked,
            model: None,
        }
    }

    pub fn updated_label(&self, now: i64) -> SharedString {
        SharedString::from(session::relative_time(self.updated_at, now).to_string())
    }

    pub fn is_today(&self, now: i64) -> bool {
        session::history_day(self.updated_at, now) == domain::HistoryDay::Today
    }

    pub fn message_index(&self, id: u32) -> Option<usize> {
        self.messages.iter().position(|message| message.id == id)
    }

    pub fn message_mut(&mut self, id: u32) -> Option<&mut Message> {
        self.messages.iter_mut().find(|message| message.id == id)
    }

    pub fn summarized(&self, index: usize) -> usize {
        self.summary
            .as_ref()
            .map_or(0, |summary| summary.covered)
            .min(index)
    }

    pub fn history_before(&self, index: usize) -> Vec<ai::ChatMessage> {
        self.messages
            .iter()
            .take(index)
            .skip(self.summarized(index))
            .flat_map(|message| message.history.iter().cloned())
            .collect()
    }

    pub fn first_user_text(&self) -> Option<String> {
        self.messages
            .iter()
            .find(|message| message.role == ChatRole::User)
            .map(Message::plain_text)
    }
}

pub(crate) struct Message {
    pub id: u32,
    pub role: ChatRole,
    pub time: SharedString,
    pub timestamp: i64,
    pub parts: Vec<Part>,
    pub feedback: Option<Feedback>,
    pub history: Vec<ai::ChatMessage>,
    pub usage: Option<Usage>,
    pub attachments: Vec<(crate::context::ContextKind, SharedString)>,
    stream: Option<(usize, String)>,
}

impl Message {
    pub fn new(id: u32, role: ChatRole, parts: Vec<Part>) -> Self {
        let timestamp = session::now_unix();
        Self {
            id,
            role,
            time: clock_label(timestamp),
            timestamp,
            parts,
            feedback: None,
            history: Vec::new(),
            usage: None,
            attachments: Vec::new(),
            stream: None,
        }
    }

    pub fn reset(&mut self) {
        self.parts.clear();
        self.history.clear();
        self.usage = None;
        self.feedback = None;
        self.stream = None;
        self.timestamp = session::now_unix();
        self.time = clock_label(self.timestamp);
    }

    pub fn push_text(&mut self, delta: &str) {
        self.finish_thinking();
        let (start, buffer) = self
            .stream
            .get_or_insert_with(|| (self.parts.len(), String::new()));
        buffer.push_str(delta);
        let start = *start;
        let parts = split_markdown(buffer);
        self.parts.truncate(start);
        self.parts.extend(parts);
    }

    pub fn end_text(&mut self) {
        self.stream = None;
    }

    pub fn retract_text(&mut self) {
        if let Some((start, _)) = self.stream.take() {
            self.parts.truncate(start);
        }
    }

    pub fn push_reasoning(&mut self, delta: &str) {
        self.end_text();
        if let Some(Part::Thinking(thinking)) = self.parts.last_mut()
            && thinking.is_active()
        {
            thinking.append(delta);
            return;
        }
        self.parts
            .push(Part::Thinking(ThinkingPart::active(Arc::from(delta))));
    }

    pub fn finish_thinking(&mut self) {
        for part in &mut self.parts {
            if let Part::Thinking(thinking) = part {
                thinking.finish();
            }
        }
    }

    pub fn add_usage(&mut self, input: u64, output: u64) {
        let usage = self.usage.get_or_insert_with(Usage::default);
        usage.input += input;
        usage.output += output;
    }

    pub fn tool_mut(&mut self, tool_id: u32) -> Option<&mut ToolPart> {
        self.parts.iter_mut().find_map(|part| match part {
            Part::Tool(tool) if tool.call.id == tool_id => Some(tool),
            _ => None,
        })
    }

    pub fn has_error(&self) -> bool {
        self.parts.iter().any(|part| matches!(part, Part::Error(_)))
    }

    pub fn tool_summary(&self) -> Option<(usize, u32)> {
        let (count, total) = self
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Tool(tool) => Some(tool.call.duration_ms.unwrap_or(0)),
                _ => None,
            })
            .fold((0usize, 0u32), |(count, total), ms| (count + 1, total + ms));
        (count > 0).then_some((count, total))
    }

    pub fn plain_text(&self) -> String {
        let mut out = Vec::new();
        for part in &self.parts {
            match part {
                Part::Text(rich) => out.push(rich.source.to_string()),
                Part::Code(code) => out.push(format!(
                    "```{}\n{}\n```",
                    code.language,
                    code.code.trim_end()
                )),
                _ => {}
            }
        }
        out.join("\n\n")
    }

    pub fn markdown(&self) -> String {
        let author = match self.role {
            ChatRole::User => ChatRole::User.label(),
            ChatRole::Assistant => ASSISTANT_NAME,
        };
        let mut out = vec![format!("**{author}** · {}", self.time)];
        for part in &self.parts {
            match part {
                Part::Text(rich) => out.push(rich.source.to_string()),
                Part::Code(code) => out.push(format!(
                    "```{}\n{}\n```",
                    code.language,
                    code.code.trim_end()
                )),
                Part::Thinking(thinking) => out.push(format!("> {}", thinking.text)),
                Part::Tool(tool) => out.push(format!(
                    "- tool `{}` ({}): {}",
                    tool.call.tool,
                    tool.call.status.label(),
                    tool.call.title
                )),
                Part::Error(error) => out.push(format!("> Error: {}", error.message)),
            }
        }
        out.join("\n\n")
    }

    pub fn first_code(&self) -> Option<Arc<str>> {
        self.parts.iter().find_map(|part| match part {
            Part::Code(code) => Some(code.code.clone()),
            Part::Tool(tool) => match &tool.call.output {
                Some(ToolOutput::Sql(sql)) => Some(sql.clone()),
                _ => None,
            },
            _ => None,
        })
    }
}

pub(crate) fn split_markdown(source: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut prose = String::new();
    let mut code: Option<(String, String)> = None;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_start();
        match code.as_mut() {
            Some(_) if trimmed.trim() == "```" => {
                if let Some((language, body)) = code.take() {
                    parts.push(Part::code(Arc::from(language), Arc::from(body.trim_end())));
                }
            }
            Some((_, body)) => body.push_str(line),
            None => match trimmed.strip_prefix("```") {
                Some(info) => {
                    if !prose.trim().is_empty() {
                        parts.push(Part::text(Arc::from(prose.trim())));
                    }
                    prose.clear();
                    let language = info.split_whitespace().next().unwrap_or("").to_string();
                    code = Some((language, String::new()));
                }
                None => prose.push_str(line),
            },
        }
    }
    if let Some((language, body)) = code {
        parts.push(Part::code(Arc::from(language), Arc::from(body.trim_end())));
    } else if !prose.trim().is_empty() {
        parts.push(Part::text(Arc::from(prose.trim())));
    }
    parts
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ErrorKind {
    Retry,
    Settings,
}

pub(crate) struct ErrorPart {
    pub message: SharedString,
    pub kind: ErrorKind,
}

pub(crate) enum Part {
    Text(Rich),
    Code(CodePart),
    Thinking(ThinkingPart),
    Tool(ToolPart),
    Error(ErrorPart),
}

impl Part {
    pub fn text(source: Arc<str>) -> Self {
        Self::Text(Rich::new(source))
    }

    pub fn code(language: Arc<str>, code: Arc<str>) -> Self {
        let language = if language.trim().is_empty() {
            SharedString::from("text")
        } else {
            SharedString::from(language.trim().to_ascii_lowercase())
        };
        Self::Code(CodePart {
            language,
            lines: syntax::highlight(code.trim_end()).into(),
            code,
        })
    }

    pub fn error(message: impl Into<SharedString>, kind: ErrorKind) -> Self {
        Self::Error(ErrorPart {
            message: message.into(),
            kind,
        })
    }
}

pub(crate) struct Rich {
    pub source: Arc<str>,
    pub blocks: Rc<[Block]>,
}

impl Rich {
    pub fn new(source: Arc<str>) -> Self {
        Self {
            blocks: markdown::parse(&source).into(),
            source,
        }
    }
}

pub(crate) struct CodePart {
    pub language: SharedString,
    pub code: Arc<str>,
    pub lines: Lines,
}

pub(crate) struct ThinkingPart {
    pub text: SharedString,
    pub expanded: bool,
    pub started: Option<Instant>,
    pub duration_ms: Option<u32>,
}

impl ThinkingPart {
    pub fn new(text: Arc<str>) -> Self {
        Self {
            text: text.into(),
            expanded: false,
            started: None,
            duration_ms: None,
        }
    }

    pub fn active(text: Arc<str>) -> Self {
        Self {
            started: Some(Instant::now()),
            ..Self::new(text)
        }
    }

    pub fn is_active(&self) -> bool {
        self.started.is_some()
    }

    pub fn append(&mut self, delta: &str) {
        let mut text = self.text.to_string();
        text.push_str(delta);
        self.text = text.into();
    }

    pub fn finish(&mut self) {
        if let Some(started) = self.started.take() {
            self.duration_ms = Some(elapsed_ms(started));
        }
    }
}

pub(crate) fn elapsed_ms(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

pub(crate) fn format_duration(ms: u32) -> SharedString {
    SharedString::from(if ms >= 1000 {
        format!("{:.1} s", ms as f32 / 1000.)
    } else {
        format!("{ms} ms")
    })
}

pub(crate) fn format_tokens(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{:.1}k", count as f64 / 1_000.),
        _ => format!("{:.1}M", count as f64 / 1_000_000.),
    }
}

pub(crate) struct ToolPart {
    pub call: ToolCall,
    pub category: ToolCategory,
    pub expanded: bool,
    pub started: Option<Instant>,
    pub arguments: Lines,
    pub output: Option<OutputView>,
}

impl ToolPart {
    pub fn new(call: ToolCall) -> Self {
        let category = tool_category(&call.tool);
        let arguments = highlight_arguments(&call.arguments);
        let output = call.output.as_ref().map(OutputView::from_output);
        Self {
            expanded: matches!(call.output, Some(ToolOutput::Chart(_))),
            started: None,
            category,
            arguments,
            output,
            call,
        }
    }

    pub fn restored(call: ToolCall) -> Self {
        Self::new(call)
    }

    pub fn set_arguments(&mut self, raw: Arc<str>) {
        self.arguments = highlight_arguments(&raw);
        self.call.arguments = raw;
    }

    pub fn start(&mut self) {
        self.call.status = ToolStatus::Running;
        if self.started.is_none() {
            self.started = Some(Instant::now());
        }
    }

    pub fn finish(&mut self, status: ToolStatus, output: ToolOutput, duration_ms: Option<u32>) {
        self.call.status = status;
        let measured = self.started.take().map(elapsed_ms);
        self.call.duration_ms = duration_ms.or(measured);
        self.output = Some(OutputView::from_output(&output));
        self.call.output = Some(output);
    }
}

fn highlight_arguments(raw: &str) -> Lines {
    let shown = serde_json::from_str::<serde_json::Value>(raw)
        .map(|value| display_arguments(&value))
        .unwrap_or_else(|_| raw.to_string());
    syntax::highlight(shown.trim_end()).into()
}

pub(crate) enum OutputView {
    Text(SharedString),
    Sql(Lines),
    Table(Rc<TableView>),
    Chart(Arc<domain::Chart>),
}

impl OutputView {
    fn from_output(output: &ToolOutput) -> Self {
        match output {
            ToolOutput::Text(text) => Self::Text(text.clone().into()),
            ToolOutput::Sql(sql) => Self::Sql(syntax::highlight(sql.trim_end()).into()),
            ToolOutput::Table { columns, rows } => Self::Table(Rc::new(TableView {
                columns: columns.iter().cloned().map(SharedString::from).collect(),
                rows: rows
                    .iter()
                    .map(|row| row.iter().cloned().map(SharedString::from).collect())
                    .collect(),
            })),
            ToolOutput::Chart(chart) => Self::Chart(chart.clone()),
        }
    }
}

pub(crate) struct TableView {
    pub columns: Vec<SharedString>,
    pub rows: Vec<Vec<SharedString>>,
}

pub(crate) fn tool_category(name: &str) -> ToolCategory {
    tool_info(name).map_or(ToolCategory::Read, |tool| tool.category)
}

pub(crate) fn clock_label(timestamp: i64) -> SharedString {
    SharedString::from(session::clock_label(timestamp).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(parts: &[Part]) -> Vec<String> {
        parts
            .iter()
            .map(|part| match part {
                Part::Text(rich) => format!("text:{}", rich.source),
                Part::Code(code) => format!("code:{}:{}", code.language, code.code),
                _ => String::from("other"),
            })
            .collect()
    }

    #[test]
    fn markdown_splits_into_prose_and_code() {
        let parts = split_markdown("Here:\n```sql\nSELECT 1;\n```\nDone.");
        assert_eq!(
            kinds(&parts),
            ["text:Here:", "code:sql:SELECT 1;", "text:Done."]
        );
    }

    #[test]
    fn unfinished_fences_stream_as_code() {
        let parts = split_markdown("Query:\n```SQL\nSELECT *\nFROM t");
        assert_eq!(kinds(&parts), ["text:Query:", "code:sql:SELECT *\nFROM t"]);
        assert_eq!(kinds(&split_markdown("```")), ["code:text:"]);
    }

    #[test]
    fn streamed_text_rebuilds_its_segment() {
        let mut message = Message::new(1, ChatRole::Assistant, Vec::new());
        message.push_text("Hello ");
        message.push_text("world");
        assert_eq!(kinds(&message.parts), ["text:Hello world"]);
        message.end_text();
        message.push_text("Again");
        assert_eq!(kinds(&message.parts), ["text:Hello world", "text:Again"]);
    }
}
