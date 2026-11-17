use std::sync::Arc;

use domain::{Chart, ChartKind, ChartSeries, ChatRole, ToolCall, ToolOutput, ToolStatus};
use serde::{Deserialize, Serialize};

use crate::thread::{
    ErrorKind, ErrorPart, Feedback, Message, Part, ThinkingPart, ToolPart, Usage, clock_label,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredRole {
    User,
    Assistant,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredStatus {
    Succeeded,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StoredOutput {
    Text {
        text: String,
    },
    Sql {
        sql: String,
    },
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Chart {
        kind: String,
        title: String,
        labels: Vec<String>,
        series: Vec<(String, Vec<f64>)>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StoredPart {
    Text {
        text: String,
    },
    Code {
        language: String,
        code: String,
    },
    Thinking {
        text: String,
        #[serde(default)]
        duration_ms: Option<u32>,
    },
    Tool {
        name: String,
        title: String,
        arguments: String,
        status: StoredStatus,
        #[serde(default)]
        duration_ms: Option<u32>,
        #[serde(default)]
        output: Option<StoredOutput>,
    },
    Error {
        message: String,
        #[serde(default)]
        auth: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredMessage {
    role: StoredRole,
    timestamp: i64,
    #[serde(default)]
    parts: Vec<StoredPart>,
    #[serde(default)]
    history: Vec<ai::ChatMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    feedback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    usage: Option<(u64, u64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StoredConversation {
    messages: Vec<StoredMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<StoredSummary>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredSummary {
    text: String,
    covered: usize,
    #[serde(default)]
    at: i64,
}

fn output_out(output: &ToolOutput) -> StoredOutput {
    match output {
        ToolOutput::Text(text) => StoredOutput::Text {
            text: text.to_string(),
        },
        ToolOutput::Sql(sql) => StoredOutput::Sql {
            sql: sql.to_string(),
        },
        ToolOutput::Table { columns, rows } => StoredOutput::Table {
            columns: columns.iter().map(|column| column.to_string()).collect(),
            rows: rows
                .iter()
                .map(|row| row.iter().map(|cell| cell.to_string()).collect())
                .collect(),
        },
        ToolOutput::Chart(chart) => StoredOutput::Chart {
            kind: String::from(match chart.kind {
                ChartKind::Bar => "bar",
                ChartKind::Line => "line",
                ChartKind::Pie => "pie",
            }),
            title: chart.title.to_string(),
            labels: chart.labels.iter().map(|label| label.to_string()).collect(),
            series: chart
                .series
                .iter()
                .map(|series| (series.name.to_string(), series.values.clone()))
                .collect(),
        },
    }
}

fn output_in(output: StoredOutput) -> ToolOutput {
    match output {
        StoredOutput::Text { text } => ToolOutput::Text(Arc::from(text)),
        StoredOutput::Sql { sql } => ToolOutput::Sql(Arc::from(sql)),
        StoredOutput::Table { columns, rows } => ToolOutput::Table {
            columns: columns.into_iter().map(Arc::from).collect(),
            rows: rows
                .into_iter()
                .map(|row| row.into_iter().map(Arc::from).collect())
                .collect(),
        },
        StoredOutput::Chart {
            kind,
            title,
            labels,
            series,
        } => ToolOutput::Chart(Arc::new(Chart {
            kind: match kind.as_str() {
                "line" => ChartKind::Line,
                "pie" => ChartKind::Pie,
                _ => ChartKind::Bar,
            },
            title: Arc::from(title),
            labels: labels.into_iter().map(Arc::from).collect(),
            series: series
                .into_iter()
                .map(|(name, values)| ChartSeries {
                    name: Arc::from(name),
                    values: values
                        .into_iter()
                        .map(|value| if value.is_finite() { value } else { 0. })
                        .collect(),
                })
                .collect(),
        })),
    }
}

fn part_out(part: &Part) -> Option<StoredPart> {
    Some(match part {
        Part::Text(rich) => StoredPart::Text {
            text: rich.source.to_string(),
        },
        Part::Code(code) => StoredPart::Code {
            language: code.language.to_string(),
            code: code.code.to_string(),
        },
        Part::Thinking(thinking) => StoredPart::Thinking {
            text: thinking.text.to_string(),
            duration_ms: thinking.duration_ms,
        },
        Part::Tool(tool) => StoredPart::Tool {
            name: tool.call.tool.to_string(),
            title: tool.call.title.to_string(),
            arguments: tool.call.arguments.to_string(),
            status: if tool.call.status == ToolStatus::Succeeded {
                StoredStatus::Succeeded
            } else {
                StoredStatus::Failed
            },
            duration_ms: tool.call.duration_ms,
            output: tool.call.output.as_ref().map(output_out),
        },
        Part::Error(error) => StoredPart::Error {
            message: error.message.to_string(),
            auth: error.kind == ErrorKind::Settings,
        },
    })
}

fn part_in(part: StoredPart, next_id: &mut impl FnMut() -> u32) -> Part {
    match part {
        StoredPart::Text { text } => Part::text(Arc::from(text)),
        StoredPart::Code { language, code } => Part::code(Arc::from(language), Arc::from(code)),
        StoredPart::Thinking { text, duration_ms } => {
            let mut thinking = ThinkingPart::new(Arc::from(text));
            thinking.duration_ms = duration_ms;
            Part::Thinking(thinking)
        }
        StoredPart::Tool {
            name,
            title,
            arguments,
            status,
            duration_ms,
            output,
        } => Part::Tool(ToolPart::restored(ToolCall {
            id: next_id(),
            tool: Arc::from(name),
            title: Arc::from(title),
            arguments: Arc::from(arguments),
            status: match status {
                StoredStatus::Succeeded => ToolStatus::Succeeded,
                StoredStatus::Failed => ToolStatus::Failed,
            },
            duration_ms,
            output: output.map(output_in),
        })),
        StoredPart::Error { message, auth } => Part::Error(ErrorPart {
            message: message.into(),
            kind: if auth {
                ErrorKind::Settings
            } else {
                ErrorKind::Retry
            },
        }),
    }
}

impl StoredConversation {
    pub(crate) fn summary(&self) -> Option<crate::thread::Compaction> {
        let summary = self.summary.as_ref()?;
        (summary.covered <= self.messages.len() && !summary.text.trim().is_empty()).then(|| {
            crate::thread::Compaction {
                text: summary.text.clone().into(),
                covered: summary.covered,
                at: summary.at,
            }
        })
    }

    pub(crate) fn from_thread(
        messages: &[Message],
        summary: Option<&crate::thread::Compaction>,
    ) -> Self {
        Self {
            summary: summary.map(|summary| StoredSummary {
                text: summary.text.to_string(),
                covered: summary.covered,
                at: summary.at,
            }),
            messages: messages
                .iter()
                .map(|message| StoredMessage {
                    role: match message.role {
                        ChatRole::User => StoredRole::User,
                        ChatRole::Assistant => StoredRole::Assistant,
                    },
                    timestamp: message.timestamp,
                    parts: message.parts.iter().filter_map(part_out).collect(),
                    history: message.history.clone(),
                    attachments: message
                        .attachments
                        .iter()
                        .map(|(kind, label)| (kind.slug().to_string(), label.to_string()))
                        .collect(),
                    feedback: message.feedback.map(|feedback| {
                        String::from(match feedback {
                            Feedback::Up => "up",
                            Feedback::Down => "down",
                        })
                    }),
                    usage: message.usage.map(|usage| (usage.input, usage.output)),
                })
                .collect(),
        }
    }

    pub(crate) fn into_messages(self, mut next_id: impl FnMut() -> u32) -> Vec<Message> {
        self.messages
            .into_iter()
            .map(|stored| {
                let id = next_id();
                let parts = stored
                    .parts
                    .into_iter()
                    .map(|part| part_in(part, &mut next_id))
                    .collect();
                let mut message = Message::new(
                    id,
                    match stored.role {
                        StoredRole::User => ChatRole::User,
                        StoredRole::Assistant => ChatRole::Assistant,
                    },
                    parts,
                );
                message.timestamp = stored.timestamp;
                message.time = clock_label(stored.timestamp);
                message.history = stored.history;
                message.feedback = stored
                    .feedback
                    .as_deref()
                    .and_then(|feedback| match feedback {
                        "up" => Some(Feedback::Up),
                        "down" => Some(Feedback::Down),
                        _ => None,
                    });
                message.usage = stored.usage.map(|(input, output)| Usage { input, output });
                message.attachments = stored
                    .attachments
                    .into_iter()
                    .filter_map(|(kind, label)| {
                        Some((crate::context::ContextKind::from_slug(&kind)?, label.into()))
                    })
                    .collect();
                message
            })
            .collect()
    }
}
