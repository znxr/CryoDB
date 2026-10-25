use std::{sync::Arc, time::Duration};

use domain::{
    ChatRole, ConnectionId, NotificationLevel, ToolCall, ToolOutput, ToolStatus, fixtures,
};
use gpui::Timer;
use session::Session;
use ui::prelude::*;

use crate::{
    context::{ContextKind, queryable_objects},
    panel::{AssistantPanel, Mode, Run},
    thread::{Message, Part, ThinkingPart, Thread},
};

const THINK_DELAY: Duration = Duration::from_millis(300);
const TOOL_DELAY: Duration = Duration::from_millis(850);
const APPROVAL_DELAY: Duration = Duration::from_millis(1200);
const STREAM_DELAY: Duration = Duration::from_millis(220);

pub(crate) enum Event {
    EndThinking,
    StartTool(ToolCall),
    FinishTool {
        id: u32,
        duration_ms: u32,
        output: ToolOutput,
    },
    Text(Arc<str>),
    Code(Arc<str>, Arc<str>),
}

struct Step {
    tool: &'static str,
    title: String,
    arguments: String,
    output: ToolOutput,
    duration_ms: u32,
}

struct Plan {
    thinking: String,
    steps: Vec<Step>,
    answer: String,
    code: Option<(Arc<str>, Arc<str>)>,
}

fn table_output(columns: &[&str], rows: &[&[&str]]) -> ToolOutput {
    ToolOutput::Table {
        columns: columns.iter().map(|column| Arc::from(*column)).collect(),
        rows: rows
            .iter()
            .map(|row| row.iter().map(|cell| Arc::from(*cell)).collect())
            .collect(),
    }
}

fn describe_output(connection: ConnectionId, table: &str) -> ToolOutput {
    let structure = fixtures::structure_for(connection, table);
    if structure.columns.is_empty() {
        return ToolOutput::Text(Arc::from(format!(
            "No structure found for {table}; the table may live in another schema."
        )));
    }
    ToolOutput::Table {
        columns: ["column", "type", "nullable", "key"]
            .into_iter()
            .map(Arc::from)
            .collect(),
        rows: structure
            .columns
            .iter()
            .take(10)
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
    }
}

impl AssistantPanel {
    fn pick_table(&self, prompt: &str, cx: &App) -> SharedString {
        let lower = prompt.to_lowercase();
        let tables = self
            .sql_connection()
            .and_then(|id| {
                Session::global(cx)
                    .read(cx)
                    .connection(id)
                    .map(|connection| queryable_objects(connection, 200))
            })
            .unwrap_or_default();
        tables
            .iter()
            .find(|table| lower.contains(&table.to_lowercase()))
            .cloned()
            .or_else(|| {
                self.context
                    .chips
                    .iter()
                    .find(|chip| chip.kind == ContextKind::Table)
                    .map(|chip| chip.label.clone())
            })
            .or_else(|| tables.first().cloned())
            .unwrap_or_else(|| SharedString::from("users"))
    }

    fn plan(&self, prompt: &str, cx: &App) -> Plan {
        let lower = prompt.to_lowercase();
        let connection_name = self
            .connection_name(cx)
            .unwrap_or_else(|| SharedString::from("Production · Core"));
        let connection = self.sql_connection().unwrap_or(ConnectionId(1));
        let enabled = |tool: &str| self.enabled_tools.contains(tool);
        let schema_question = lower.contains("table") || lower.contains("schema");
        let mut steps = Vec::new();
        let mut skipped = Vec::new();

        if schema_question {
            let table = self.pick_table(prompt, cx);
            let thinking = format!(
                "The question is about the shape of `{table}`. I'll describe the table first and peek at a few rows so the answer is grounded in the real columns."
            );
            if self.mode == Mode::Agent {
                if enabled("describe_table") {
                    steps.push(Step {
                        tool: "describe_table",
                        title: format!("Describe {table}"),
                        arguments: format!(
                            "{{\n  \"connection\": \"{connection_name}\",\n  \"table\": \"public.{table}\"\n}}"
                        ),
                        output: describe_output(connection, &table),
                        duration_ms: 140,
                    });
                } else {
                    skipped.push("describe_table");
                }
                if enabled("sample_rows") {
                    steps.push(Step {
                        tool: "sample_rows",
                        title: format!("Sample 3 rows from {table}"),
                        arguments: format!(
                            "{{\n  \"table\": \"public.{table}\",\n  \"limit\": 3\n}}"
                        ),
                        output: table_output(
                            &["id", "created_at", "status"],
                            &[
                                &["1042", "2026-10-24 08:12", "active"],
                                &["1041", "2026-10-24 07:58", "active"],
                                &["1040", "2026-10-23 22:31", "paused"],
                            ],
                        ),
                        duration_ms: 95,
                    });
                }
            }
            let mut answer = format!(
                "Here's what I found about **{table}** on {connection_name}:\n\n- It has a surrogate primary key `id` and audit timestamps.\n- Foreign keys point back to the core entities, so joins are cheap on indexed columns.\n- Recent rows look healthy: no NULLs in required columns.\n\nA good starting query is below."
            );
            if self.mode == Mode::Ask {
                answer = format!(
                    "In **Ask** mode I can't call tools, but based on the cached schema **{table}** is a regular table you can explore with the query below. Switch to **Agent** mode and I'll describe it live."
                );
            }
            if !skipped.is_empty() {
                answer.push_str(&format!(
                    "\n\nNote: `{}` is disabled in Tools, so I skipped it.",
                    skipped.join("`, `")
                ));
            }
            return Plan {
                thinking,
                steps,
                answer,
                code: Some((
                    Arc::from("sql"),
                    Arc::from(format!(
                        "SELECT *\nFROM public.{table}\nORDER BY created_at DESC\nLIMIT 50;"
                    )),
                )),
            };
        }

        let sql = "SELECT date_trunc('day', created_at) AS day,\n       count(*) AS orders,\n       sum(total) AS revenue\nFROM public.orders\nWHERE created_at > now() - interval '5 days'\nGROUP BY 1\nORDER BY 1;";
        if self.mode == Mode::Agent {
            if enabled("list_tables") {
                steps.push(Step {
                    tool: "list_tables",
                    title: String::from("List tables in public"),
                    arguments: format!(
                        "{{\n  \"connection\": \"{connection_name}\",\n  \"schema\": \"public\"\n}}"
                    ),
                    output: table_output(
                        &["table", "rows", "size"],
                        &[
                            &["orders", "1.2M", "412 MB"],
                            &["users", "84k", "38 MB"],
                            &["subscriptions", "61k", "21 MB"],
                        ],
                    ),
                    duration_ms: 80,
                });
            }
            if enabled("run_query") {
                steps.push(Step {
                    tool: "run_query",
                    title: String::from("Run read-only query"),
                    arguments: format!(
                        "{{\n  \"connection\": \"{connection_name}\",\n  \"read_only\": true,\n  \"sql\": \"{}\"\n}}",
                        sql.replace('\n', " ")
                    ),
                    output: table_output(
                        &["day", "orders", "revenue"],
                        &[
                            &["2026-10-20", "3,412", "$182,940"],
                            &["2026-10-21", "3,587", "$191,204"],
                            &["2026-10-22", "3,301", "$176,511"],
                            &["2026-10-23", "3,876", "$204,388"],
                            &["2026-10-24", "1,209", "$63,072"],
                        ],
                    ),
                    duration_ms: 412,
                });
            } else {
                skipped.push("run_query");
            }
        }
        let mut answer = if self.mode == Mode::Agent && !skipped.contains(&"run_query") {
            String::from(
                "Orders over the last five days are **stable around 3.4k/day**, with revenue peaking on **Oct 23** at `$204,388`.\n\n- Today is partial (data up to 09:30).\n- Average order value holds at roughly `$53`.\n\nYou can re-run the query below to refresh the numbers.",
            )
        } else {
            String::from(
                "I didn't run anything against the database, but this query answers the question. Run it from the editor and I can help interpret the results.",
            )
        };
        if !skipped.is_empty() {
            answer.push_str(&format!(
                "\n\nNote: `{}` is disabled in Tools, so I skipped it.",
                skipped.join("`, `")
            ));
        }
        Plan {
            thinking: format!(
                "The user wants: \"{}\". I'll check which tables are relevant, then run a small read-only aggregate so the answer uses real numbers.",
                prompt.lines().next().unwrap_or(prompt)
            ),
            steps,
            answer,
            code: Some((Arc::from("sql"), Arc::from(sql))),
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
            let title: String = text.lines().next().unwrap_or("").chars().take(48).collect();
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
            vec![Part::Thinking(ThinkingPart::new(Arc::from(""), true))],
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
            *thinking = ThinkingPart::new(Arc::from(plan.thinking.as_str()), true);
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
                    duration_ms: step.duration_ms,
                    output: step.output,
                },
            ));
        }
        events.push((STREAM_DELAY, Event::Text(Arc::from(plan.answer))));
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
                        thinking.active = false;
                    }
                }
            }
            Event::StartTool(call) => message
                .parts
                .push(Part::Tool(crate::thread::ToolPart::new(call))),
            Event::FinishTool {
                id,
                duration_ms,
                output,
            } => {
                if let Some(tool) = message.tool_mut(id) {
                    tool.call.status = ToolStatus::Succeeded;
                    tool.call.duration_ms = Some(duration_ms);
                    tool.set_output(Some(output));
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
                    Part::Thinking(thinking) => thinking.active = false,
                    Part::Tool(tool) if tool.call.status == ToolStatus::Running => {
                        tool.call.status = ToolStatus::Failed;
                        tool.set_output(Some(ToolOutput::Text(Arc::from("Cancelled by user"))));
                    }
                    _ => {}
                }
            }
            message.parts.push(Part::text(Arc::from(
                "_Generation stopped._ Ask again whenever you're ready.",
            )));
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
            message.parts = vec![Part::Thinking(ThinkingPart::new(Arc::from(""), true))];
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
        let name = tool.call.tool.clone();
        if !approved {
            tool.call.status = ToolStatus::Failed;
            tool.set_output(Some(ToolOutput::Text(Arc::from("Rejected by user"))));
            if let Some(message) = self.message_mut(thread_id, message_id) {
                message.parts.push(Part::text(Arc::from(
                    "Understood, I left the database untouched. I can suggest a cheaper alternative if you like.",
                )));
            }
            self.remeasure(thread_id, message_id, true);
            session::notify(
                cx,
                NotificationLevel::Warning,
                "Tool call rejected",
                format!("{name} was not executed."),
            );
            cx.notify();
            return;
        }
        tool.call.status = ToolStatus::Running;
        self.remeasure(thread_id, message_id, true);
        cx.notify();
        cx.spawn(async move |this, cx| {
            Timer::after(APPROVAL_DELAY).await;
            this.update(cx, |this, cx| {
                let Some(message) = this.message_mut(thread_id, message_id) else {
                    return;
                };
                if let Some(tool) = message.tool_mut(tool_id) {
                    tool.call.status = ToolStatus::Succeeded;
                    tool.call.duration_ms = Some(1200);
                    tool.set_output(Some(ToolOutput::Text(Arc::from(
                        "Statement executed successfully in 1.2s. 0 rows affected; catalog updated.",
                    ))));
                }
                message.parts.push(Part::text(Arc::from(
                    "Done. The change is applied and the planner already picks it up.\n\n- Re-run the original query to compare timings.\n- I logged the statement to **History** so you can audit it later.",
                )));
                this.remeasure(thread_id, message_id, true);
                session::notify(
                    cx,
                    NotificationLevel::Success,
                    "Tool call finished",
                    format!("{name} completed after approval."),
                );
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
