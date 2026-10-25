use std::{sync::Arc, time::Duration};

use domain::{
    ChatRole, ConnectionId, ObjectKind, QueryLanguage, ToolCall, ToolOutput, ToolStatus, Value,
    fixtures,
};
use gpui::Timer;
use session::Session;
use ui::prelude::*;

use crate::{
    context::{ContextKind, queryable},
    panel::{AssistantPanel, Mode, Run},
    thread::{Message, Part, ThinkingPart, Thread, ToolPart},
};

const THINK_DELAY: Duration = Duration::from_millis(300);
const TOOL_DELAY: Duration = Duration::from_millis(850);
const APPROVAL_DELAY: Duration = Duration::from_millis(1200);
const STREAM_DELAY: Duration = Duration::from_millis(220);
const TABLE_LIMIT: usize = 200;
const LISTED_TABLES: usize = 12;
const DESCRIBED_COLUMNS: usize = 10;
const SAMPLE_ROWS: usize = 3;
const QUERY_PREVIEW_ROWS: usize = 5;
const TITLE_CHARS: usize = 48;

pub(crate) enum Event {
    EndThinking,
    StartTool(ToolCall),
    FinishTool { id: u32, output: ToolOutput },
    Text(Arc<str>),
    Code(Arc<str>, Arc<str>),
}

struct Step {
    tool: &'static str,
    title: String,
    arguments: String,
    output: ToolOutput,
}

#[derive(Default)]
struct Plan {
    thinking: String,
    steps: Vec<Step>,
    answer: String,
    code: Option<(Arc<str>, Arc<str>)>,
}

struct Target {
    id: ConnectionId,
    name: SharedString,
    language: QueryLanguage,
    tables: Vec<(SharedString, ObjectKind, Option<Arc<str>>)>,
}

fn kind_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::View => "view",
        ObjectKind::MaterializedView => "materialized view",
        ObjectKind::Collection => "collection",
        ObjectKind::Key => "key",
        _ => "table",
    }
}

fn value_text(value: Value) -> Arc<str> {
    match value {
        Value::Null => Arc::from("NULL"),
        Value::Bool(value) => Arc::from(value.to_string()),
        Value::Int(value) => Arc::from(value.to_string()),
        Value::Float(value) => Arc::from(value.to_string()),
        Value::Text(text) => Arc::from(text.as_ref()),
    }
}

fn sample_output(table: &str, limit: usize) -> ToolOutput {
    let data = fixtures::dataset_for(table);
    ToolOutput::Table {
        columns: data
            .columns()
            .iter()
            .map(|column| column.name.clone())
            .collect(),
        rows: (0..data.row_count().min(limit))
            .map(|row| {
                (0..data.columns().len())
                    .map(|column| value_text(data.value(row, column)))
                    .collect()
            })
            .collect(),
    }
}

fn describe(connection: ConnectionId, table: &str) -> (ToolOutput, String) {
    let structure = fixtures::structure_for(connection, table);
    if structure.columns.is_empty() {
        return (
            ToolOutput::Text(Arc::from(format!("No structure found for {table}."))),
            format!("I couldn't find the structure of **{table}**."),
        );
    }
    let output = ToolOutput::Table {
        columns: ["column", "type", "nullable", "key"]
            .into_iter()
            .map(Arc::from)
            .collect(),
        rows: structure
            .columns
            .iter()
            .take(DESCRIBED_COLUMNS)
            .map(|column| {
                let key = if column.primary_key {
                    "PK"
                } else if column.foreign_key.is_some() {
                    "FK"
                } else if column.unique {
                    "UQ"
                } else {
                    ""
                };
                vec![
                    column.name.clone(),
                    column.data_type.clone(),
                    Arc::from(if column.nullable { "yes" } else { "no" }),
                    Arc::from(key),
                ]
            })
            .collect(),
    };
    let names = |filter: fn(&domain::ColumnDefinition) -> bool| {
        structure
            .columns
            .iter()
            .filter(|column| filter(column))
            .map(|column| format!("`{}`", column.name))
            .collect::<Vec<_>>()
    };
    let mut lines = vec![format!(
        "**{table}** has {} columns.",
        structure.columns.len()
    )];
    let keys = names(|column| column.primary_key);
    if !keys.is_empty() {
        lines.push(format!("- Primary key: {}", keys.join(", ")));
    }
    let references: Vec<String> = structure
        .columns
        .iter()
        .filter_map(|column| {
            let target = column.foreign_key.as_ref()?;
            Some(format!("`{}` → `{}`", column.name, target.table))
        })
        .collect();
    if !references.is_empty() {
        lines.push(format!("- References: {}", references.join(", ")));
    }
    let required = names(|column| !column.nullable && !column.primary_key);
    if !required.is_empty() {
        lines.push(format!("- Required: {}", required.join(", ")));
    }
    (output, lines.join("\n"))
}

fn disabled_note(skipped: &[&str]) -> Option<String> {
    (!skipped.is_empty()).then(|| {
        format!(
            "`{}` is turned off in Tools, so I skipped it.",
            skipped.join("`, `")
        )
    })
}

impl AssistantPanel {
    fn target(&self, cx: &App) -> Option<Target> {
        let id = self.sql_connection()?;
        let connection = Session::global(cx).read(cx).connection(id)?;
        Some(Target {
            id,
            name: SharedString::from(connection.name.to_string()),
            language: connection.driver.info().language,
            tables: queryable(connection, TABLE_LIMIT)
                .into_iter()
                .map(|object| {
                    (
                        SharedString::from(object.name.to_string()),
                        object.kind,
                        object.detail.clone(),
                    )
                })
                .collect(),
        })
    }

    fn pick_table(&self, prompt: &str, target: &Target) -> Option<SharedString> {
        let lower = prompt.to_lowercase();
        target
            .tables
            .iter()
            .map(|(name, _, _)| name)
            .find(|name| lower.contains(&name.to_lowercase()))
            .cloned()
            .or_else(|| {
                self.context
                    .chips
                    .iter()
                    .find(|chip| chip.kind == ContextKind::Table)
                    .map(|chip| chip.label.clone())
            })
            .or_else(|| target.tables.first().map(|(name, _, _)| name.clone()))
    }

    fn plan(&self, prompt: &str, cx: &App) -> Plan {
        let Some(target) = self.target(cx) else {
            return Plan {
                thinking: String::from("No connection is active, so there is no schema to read."),
                answer: String::from(
                    "Connect to a database first. I need its schema to answer questions or write queries.",
                ),
                ..Plan::default()
            };
        };
        let Some(table) = self.pick_table(prompt, &target) else {
            return Plan {
                thinking: format!("{} has no queryable objects.", target.name),
                answer: format!(
                    "**{}** has no tables or collections I can query.",
                    target.name
                ),
                ..Plan::default()
            };
        };
        let lower = prompt.to_lowercase();
        let schema_question = ["table", "schema", "column", "structure"]
            .iter()
            .any(|word| lower.contains(word));
        let query = fixtures::select_all(&table, target.language);
        let code = Some((
            Arc::from(target.language.label().to_lowercase()),
            Arc::from(query.as_str()),
        ));
        let name = &target.name;

        if self.mode == Mode::Ask {
            let answer = if schema_question {
                format!(
                    "Ask mode doesn't call tools, so I can't inspect **{table}** live. The query below is a starting point; switch to Agent mode and I'll describe it."
                )
            } else {
                format!(
                    "Ask mode doesn't call tools, so I haven't run anything. The query below reads **{table}**; run it from the editor and I can help with the results."
                )
            };
            return Plan {
                thinking: String::from("Ask mode: answer without calling tools."),
                answer,
                code,
                ..Plan::default()
            };
        }

        let enabled = |tool: &str| self.enabled_tools.contains(tool);
        let mut steps = Vec::new();
        let mut skipped = Vec::new();
        let mut answer = Vec::new();

        if schema_question {
            if enabled("describe_table") {
                let (output, summary) = describe(target.id, &table);
                steps.push(Step {
                    tool: "describe_table",
                    title: format!("Describe {table}"),
                    arguments: format!(
                        "{{\n  \"connection\": \"{name}\",\n  \"table\": \"{table}\"\n}}"
                    ),
                    output,
                });
                answer.push(summary);
            } else {
                skipped.push("describe_table");
            }
            if enabled("sample_rows") {
                steps.push(Step {
                    tool: "sample_rows",
                    title: format!("Sample {SAMPLE_ROWS} rows from {table}"),
                    arguments: format!(
                        "{{\n  \"table\": \"{table}\",\n  \"limit\": {SAMPLE_ROWS}\n}}"
                    ),
                    output: sample_output(&table, SAMPLE_ROWS),
                });
            }
            answer.push(String::from("The query below reads its rows."));
        } else {
            if enabled("list_tables") {
                steps.push(Step {
                    tool: "list_tables",
                    title: format!("List tables in {name}"),
                    arguments: format!("{{\n  \"connection\": \"{name}\"\n}}"),
                    output: ToolOutput::Table {
                        columns: ["name", "kind", "rows"]
                            .into_iter()
                            .map(Arc::from)
                            .collect(),
                        rows: target
                            .tables
                            .iter()
                            .take(LISTED_TABLES)
                            .map(|(table, kind, detail)| {
                                vec![
                                    Arc::from(table.as_ref()),
                                    Arc::from(kind_label(*kind)),
                                    detail.clone().unwrap_or_else(|| Arc::from("")),
                                ]
                            })
                            .collect(),
                    },
                });
            }
            if enabled("run_query") {
                steps.push(Step {
                    tool: "run_query",
                    title: format!("Query {table}"),
                    arguments: format!(
                        "{{\n  \"connection\": \"{name}\",\n  \"read_only\": true,\n  \"query\": \"{}\"\n}}",
                        query.replace('\n', " ")
                    ),
                    output: sample_output(&table, QUERY_PREVIEW_ROWS),
                });
                answer.push(format!(
                    "I read the first {QUERY_PREVIEW_ROWS} rows of **{table}** on {name}. Open the query below in the editor for the full result."
                ));
            } else {
                skipped.push("run_query");
                answer.push(format!(
                    "I haven't run anything. The query below reads **{table}** on {name}."
                ));
            }
        }
        answer.extend(disabled_note(&skipped));
        let thinking = if steps.is_empty() {
            String::from("No tools available for this, so I'll suggest a query.")
        } else {
            format!(
                "Plan: {}.",
                steps
                    .iter()
                    .map(|step| step.title.to_lowercase())
                    .collect::<Vec<_>>()
                    .join(", then ")
            )
        };
        Plan {
            thinking,
            steps,
            answer: answer.join("\n\n"),
            code,
        }
    }

    pub(crate) fn is_generating(&self) -> bool {
        self.run.is_some()
    }

    pub(crate) fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).text().trim().to_string();
        if text.is_empty() || self.is_generating() {
            return;
        }
        self.composer.update(cx, |input, cx| input.clear(cx));
        self.submit(Arc::from(text), cx);
    }

    pub(crate) fn submit(&mut self, text: Arc<str>, cx: &mut Context<Self>) {
        if self.is_generating() {
            self.stop(cx);
        }
        if self.threads.is_empty() {
            let id = self.next_id();
            let connection = self.snapshot.connection.as_ref().map(|(id, _)| *id);
            self.threads.push(Thread::empty(id, connection));
            self.active = 0;
        }
        let user_id = self.next_id();
        let assistant_id = self.next_id();
        let Some(thread) = self.threads.get_mut(self.active) else {
            return;
        };
        if thread.messages.is_empty() {
            let title: String = text
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(TITLE_CHARS)
                .collect();
            thread.title = SharedString::from(title);
        }
        thread.updated = SharedString::from("now");
        thread.messages.push(Message::new(
            user_id,
            ChatRole::User,
            vec![Part::text(text.clone())],
        ));
        thread.messages.push(Message::new(
            assistant_id,
            ChatRole::Assistant,
            vec![Part::Thinking(ThinkingPart::active(Arc::from("")))],
        ));
        let thread_id = thread.id;
        if self.active != 0 {
            let thread = self.threads.remove(self.active);
            self.threads.insert(0, thread);
            self.active = 0;
        }
        self.reset_list();
        self.scroll_to_end();
        self.start_run(thread_id, assistant_id, &text, cx);
        cx.notify();
    }

    fn start_run(&mut self, thread_id: u32, message_id: u32, prompt: &str, cx: &mut Context<Self>) {
        let plan = self.plan(prompt, cx);
        if let Some(Part::Thinking(thinking)) = self
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
            .and_then(|thread| thread.message_mut(message_id))
            .and_then(|message| message.parts.first_mut())
        {
            *thinking = ThinkingPart::active(Arc::from(plan.thinking.as_str()));
        }
        let mut events: Vec<(Duration, Event)> = vec![(THINK_DELAY, Event::EndThinking)];
        for step in plan.steps {
            let id = self.next_id();
            events.push((
                STREAM_DELAY,
                Event::StartTool(ToolCall {
                    id,
                    tool: Arc::from(step.tool),
                    title: Arc::from(step.title),
                    arguments: Arc::from(step.arguments),
                    status: ToolStatus::Running,
                    duration_ms: None,
                    output: None,
                }),
            ));
            events.push((
                TOOL_DELAY,
                Event::FinishTool {
                    id,
                    output: step.output,
                },
            ));
        }
        if !plan.answer.is_empty() {
            events.push((STREAM_DELAY, Event::Text(Arc::from(plan.answer))));
        }
        if let Some((language, code)) = plan.code {
            events.push((STREAM_DELAY, Event::Code(language, code)));
        }
        let task = cx.spawn(async move |this, cx| {
            for (delay, event) in events {
                Timer::after(delay).await;
                let applied = this.update(cx, |this, cx| {
                    this.apply_event(thread_id, message_id, event, cx)
                });
                if applied.is_err() {
                    return;
                }
            }
            this.update(cx, |this, cx| {
                this.run = None;
                cx.notify();
            })
            .ok();
        });
        self.run = Some(Run {
            thread: thread_id,
            message: message_id,
            _task: task,
        });
    }

    fn message_mut(&mut self, thread_id: u32, message_id: u32) -> Option<&mut Message> {
        self.threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)?
            .message_mut(message_id)
    }

    fn apply_event(
        &mut self,
        thread_id: u32,
        message_id: u32,
        event: Event,
        cx: &mut Context<Self>,
    ) {
        let Some(message) = self.message_mut(thread_id, message_id) else {
            return;
        };
        match event {
            Event::EndThinking => {
                for part in &mut message.parts {
                    if let Part::Thinking(thinking) = part {
                        thinking.finish();
                    }
                }
            }
            Event::StartTool(call) => {
                let mut tool = ToolPart::new(call);
                tool.start();
                message.parts.push(Part::Tool(tool));
            }
            Event::FinishTool { id, output } => {
                if let Some(tool) = message.tool_mut(id) {
                    tool.finish(ToolStatus::Succeeded, output);
                }
            }
            Event::Text(text) => message.parts.push(Part::text(text)),
            Event::Code(language, code) => message.parts.push(Part::code(language, code)),
        }
        self.remeasure(thread_id, message_id, true);
        cx.notify();
    }

    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.run.take() else {
            return;
        };
        if let Some(message) = self.message_mut(run.thread, run.message) {
            for part in &mut message.parts {
                match part {
                    Part::Thinking(thinking) => thinking.finish(),
                    Part::Tool(tool) if tool.call.status == ToolStatus::Running => {
                        tool.finish(ToolStatus::Failed, ToolOutput::Text(Arc::from("Cancelled")));
                    }
                    _ => {}
                }
            }
            message.parts.push(Part::text(Arc::from("Stopped.")));
        }
        self.remeasure(run.thread, run.message, true);
        cx.notify();
    }

    pub(crate) fn retry(&mut self, message_id: u32, cx: &mut Context<Self>) {
        if self.is_generating() {
            self.stop(cx);
        }
        let Some(thread) = self.threads.get_mut(self.active) else {
            return;
        };
        let Some(index) = thread.message_index(message_id) else {
            return;
        };
        let prompt = thread.messages[..index]
            .iter()
            .rev()
            .find(|message| message.role == ChatRole::User)
            .map(|message| message.plain_text());
        let Some(prompt) = prompt else {
            return;
        };
        let thread_id = thread.id;
        if let Some(message) = thread.messages.get_mut(index) {
            message.parts = vec![Part::Thinking(ThinkingPart::active(Arc::from("")))];
            message.feedback = None;
        }
        self.remeasure(thread_id, message_id, true);
        self.start_run(thread_id, message_id, &prompt, cx);
        cx.notify();
    }

    pub(crate) fn resolve_approval(
        &mut self,
        message_id: u32,
        tool_id: u32,
        approved: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(thread_id) = self.active_thread().map(|thread| thread.id) else {
            return;
        };
        let Some(tool) = self
            .message_mut(thread_id, message_id)
            .and_then(|message| message.tool_mut(tool_id))
        else {
            return;
        };
        if tool.call.status != ToolStatus::AwaitingApproval {
            return;
        }
        if !approved {
            tool.finish(ToolStatus::Failed, ToolOutput::Text(Arc::from("Rejected")));
            if let Some(message) = self.message_mut(thread_id, message_id) {
                message
                    .parts
                    .push(Part::text(Arc::from("Skipped. Nothing was changed.")));
            }
            self.remeasure(thread_id, message_id, true);
            cx.notify();
            return;
        }
        tool.start();
        self.remeasure(thread_id, message_id, true);
        cx.notify();
        cx.spawn(async move |this, cx| {
            Timer::after(APPROVAL_DELAY).await;
            this.update(cx, |this, cx| {
                let Some(message) = this.message_mut(thread_id, message_id) else {
                    return;
                };
                if let Some(tool) = message.tool_mut(tool_id) {
                    tool.finish(
                        ToolStatus::Succeeded,
                        ToolOutput::Text(Arc::from("Executed after approval.")),
                    );
                }
                message.parts.push(Part::text(Arc::from(
                    "Done. Re-run the original query to compare.",
                )));
                this.remeasure(thread_id, message_id, true);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
