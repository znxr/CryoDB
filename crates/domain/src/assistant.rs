use std::sync::Arc;

use crate::ConnectionId;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ChatRole {
    User,
    Assistant,
}

impl ChatRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => i18n::t("You"),
            Self::Assistant => i18n::t("Assistant"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ToolStatus {
    AwaitingApproval,
    Running,
    Succeeded,
    Failed,
}

impl ToolStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::AwaitingApproval => i18n::t("Awaiting approval"),
            Self::Running => i18n::t("Running"),
            Self::Succeeded => i18n::t("Succeeded"),
            Self::Failed => i18n::t("Failed"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChartKind {
    Bar,
    Line,
    Pie,
}

#[derive(Clone, Debug)]
pub struct ChartSeries {
    pub name: Arc<str>,
    pub values: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct Chart {
    pub kind: ChartKind,
    pub title: Arc<str>,
    pub labels: Vec<Arc<str>>,
    pub series: Vec<ChartSeries>,
}

impl PartialEq for ChartSeries {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.values.len() == other.values.len()
            && self
                .values
                .iter()
                .zip(&other.values)
                .all(|(a, b)| a.to_bits() == b.to_bits())
    }
}

impl Eq for ChartSeries {}

impl PartialEq for Chart {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.title == other.title
            && self.labels == other.labels
            && self.series == other.series
    }
}

impl Eq for Chart {}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ToolOutput {
    Text(Arc<str>),
    Sql(Arc<str>),
    Table {
        columns: Vec<Arc<str>>,
        rows: Vec<Vec<Arc<str>>>,
    },
    Chart(Arc<Chart>),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ToolCall {
    pub id: u32,
    pub tool: Arc<str>,
    pub title: Arc<str>,
    pub arguments: Arc<str>,
    pub status: ToolStatus,
    pub duration_ms: Option<u32>,
    pub output: Option<ToolOutput>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MessagePart {
    Text(Arc<str>),
    Code { language: Arc<str>, code: Arc<str> },
    ToolCall(ToolCall),
    Thinking(Arc<str>),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ChatMessage {
    pub id: u32,
    pub role: ChatRole,
    pub parts: Vec<MessagePart>,
    pub time: Arc<str>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Conversation {
    pub id: u32,
    pub title: Arc<str>,
    pub updated: Arc<str>,
    pub connection: Option<ConnectionId>,
    pub messages: Vec<ChatMessage>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ToolCategory {
    Schema,
    Read,
    Write,
    Export,
    Diagram,
    Docs,
}

impl ToolCategory {
    pub const ALL: [Self; 6] = [
        Self::Schema,
        Self::Read,
        Self::Write,
        Self::Export,
        Self::Diagram,
        Self::Docs,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Schema => "Schema",
            Self::Read => "Read",
            Self::Write => "Write",
            Self::Export => "Export",
            Self::Diagram => "Diagram",
            Self::Docs => "Docs",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AssistantTool {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub category: ToolCategory,
    pub enabled_by_default: bool,
    pub requires_approval: bool,
}
