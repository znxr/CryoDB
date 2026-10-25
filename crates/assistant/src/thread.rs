use std::{rc::Rc, sync::Arc};

use domain::{
    ChatMessage, ChatRole, ConnectionId, Conversation, MessagePart, ToolCall, ToolCategory,
    ToolOutput, fixtures,
};
use syntax::HighlightedLine;
use ui::prelude::*;

use crate::markdown::{self, Block};

pub(crate) type Lines = Rc<[HighlightedLine]>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Feedback {
    Up,
    Down,
}

pub(crate) struct Thread {
    pub id: u32,
    pub title: SharedString,
    pub updated: SharedString,
    pub connection: Option<ConnectionId>,
    pub pinned: bool,
    pub messages: Vec<Message>,
}

impl Thread {
    pub fn from_conversation(conversation: Conversation) -> Self {
        Self {
            id: conversation.id,
            title: conversation.title.into(),
            updated: conversation.updated.into(),
            connection: conversation.connection,
            pinned: false,
            messages: conversation
                .messages
                .into_iter()
                .map(Message::from_chat)
                .collect(),
        }
    }

    pub fn empty(id: u32, connection: Option<ConnectionId>) -> Self {
        Self {
            id,
            title: SharedString::from("New chat"),
            updated: SharedString::from("now"),
            connection,
            pinned: false,
            messages: Vec::new(),
        }
    }

    pub fn is_today(&self) -> bool {
        let updated = self.updated.as_ref();
        updated == "now" || updated.ends_with("m ago") || updated.ends_with("h ago")
    }

    pub fn message_index(&self, id: u32) -> Option<usize> {
        self.messages.iter().position(|message| message.id == id)
    }

    pub fn message_mut(&mut self, id: u32) -> Option<&mut Message> {
        self.messages.iter_mut().find(|message| message.id == id)
    }
}

pub(crate) struct Message {
    pub id: u32,
    pub role: ChatRole,
    pub time: SharedString,
    pub parts: Vec<Part>,
    pub feedback: Option<Feedback>,
}

impl Message {
    pub fn from_chat(message: ChatMessage) -> Self {
        Self {
            id: message.id,
            role: message.role,
            time: message.time.into(),
            parts: message.parts.into_iter().map(Part::from_domain).collect(),
            feedback: None,
        }
    }

    pub fn new(id: u32, role: ChatRole, parts: Vec<Part>) -> Self {
        Self {
            id,
            role,
            time: clock(),
            parts,
            feedback: None,
        }
    }

    pub fn tool_mut(&mut self, tool_id: u32) -> Option<&mut ToolPart> {
        self.parts.iter_mut().find_map(|part| match part {
            Part::Tool(tool) if tool.call.id == tool_id => Some(tool),
            _ => None,
        })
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
                Part::Code(code) => out.push(code.code.to_string()),
                _ => {}
            }
        }
        out.join("\n\n")
    }

    pub fn markdown(&self) -> String {
        let mut out = vec![format!("**{}** · {}", self.role.label(), self.time)];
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

pub(crate) enum Part {
    Text(Rich),
    Code(CodePart),
    Thinking(ThinkingPart),
    Tool(ToolPart),
}

impl Part {
    pub fn from_domain(part: MessagePart) -> Self {
        match part {
            MessagePart::Text(text) => Self::text(text),
            MessagePart::Code { language, code } => Self::code(language, code),
            MessagePart::Thinking(text) => Self::Thinking(ThinkingPart::new(text, false)),
            MessagePart::ToolCall(call) => Self::Tool(ToolPart::new(call)),
        }
    }

    pub fn text(source: Arc<str>) -> Self {
        Self::Text(Rich::new(source))
    }

    pub fn code(language: Arc<str>, code: Arc<str>) -> Self {
        Self::Code(CodePart {
            language: language.into(),
            lines: syntax::highlight(code.trim_end()).into(),
            code,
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
    pub seconds: u32,
    pub expanded: bool,
    pub active: bool,
}

impl ThinkingPart {
    pub fn new(text: Arc<str>, active: bool) -> Self {
        let seconds = 1 + (text.len() / 90) as u32;
        Self {
            text: text.into(),
            seconds,
            expanded: false,
            active,
        }
    }
}

pub(crate) struct ToolPart {
    pub call: ToolCall,
    pub category: ToolCategory,
    pub expanded: bool,
    pub arguments: Lines,
    pub output: Option<OutputView>,
}

impl ToolPart {
    pub fn new(call: ToolCall) -> Self {
        let category = tool_category(&call.tool);
        let arguments = syntax::highlight(&call.arguments).into();
        let output = call.output.as_ref().map(OutputView::from_output);
        Self {
            expanded: false,
            category,
            arguments,
            output,
            call,
        }
    }

    pub fn set_output(&mut self, output: Option<ToolOutput>) {
        self.output = output.as_ref().map(OutputView::from_output);
        self.call.output = output;
    }
}

pub(crate) enum OutputView {
    Text(SharedString),
    Sql(Lines),
    Table(Rc<TableView>),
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
        }
    }
}

pub(crate) struct TableView {
    pub columns: Vec<SharedString>,
    pub rows: Vec<Vec<SharedString>>,
}

pub(crate) fn tool_category(name: &str) -> ToolCategory {
    fixtures::assistant_tools()
        .iter()
        .find(|tool| tool.name == name)
        .map_or(ToolCategory::Read, |tool| tool.category)
}

pub(crate) fn category_icon(category: ToolCategory) -> IconName {
    match category {
        ToolCategory::Schema => IconName::ListTree,
        ToolCategory::Read => IconName::Table2,
        ToolCategory::Write => IconName::Pencil,
        ToolCategory::Export => IconName::Download,
        ToolCategory::Docs => IconName::FileText,
    }
}

pub(crate) fn clock() -> SharedString {
    let time = session::clock_time();
    SharedString::from(time.get(..5).unwrap_or(&time).to_string())
}

pub(crate) fn seed_threads() -> Vec<Thread> {
    fixtures::conversations()
        .into_iter()
        .map(Thread::from_conversation)
        .collect()
}
