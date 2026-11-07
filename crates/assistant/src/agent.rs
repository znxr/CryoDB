use std::{
    collections::{HashSet, hash_map::Entry},
    fmt::Write,
    path::Path,
    sync::Arc,
};

use ai::{
    AgentConfig, AgentEvent, AgentRun, AiError, ChatMessage, ContentBlock, PromptContext, Role,
    StopReason, ToolContent, ToolResult,
};
use domain::{
    ChatRole, ConnectionId, Environment, NotificationLevel, TableStructure, ToolCall, ToolCategory,
    ToolOutput, ToolStatus,
};
use futures::StreamExt;
use query_editor::QueryItem;
use session::Session;
use settings::{AiStore, ChatMode, Settings};
use ui::prelude::*;

use crate::{
    context::{ContextKind, connection_context, schema_summary},
    dbtools::{self, ToolEnv},
    executor::ChannelExecutor,
    panel::{AssistantPanel, Mode, Run},
    thread::{ErrorKind, Message, Part, Thread, ToolPart},
    tools::{self, ToolPolicy, tool_info, tool_title},
};

const MAX_STEPS: usize = 16;
const HISTORY_TOKENS: usize = 48_000;
const SCHEMA_CHARS: usize = 8_000;
const MAX_CONTEXT_TABLES: usize = 6;
const FILE_CHARS: usize = 24_000;
const TITLE_RETRY_TOKENS: u32 = 1_024;
const TITLE_PROMPT: &str = "Name this chat. Reply with a title of at most five words that summarizes the user's request, and nothing else.";

pub(crate) fn normalize_history(messages: Vec<ChatMessage>) -> Vec<ChatMessage> {
    let mut out: Vec<ChatMessage> = Vec::with_capacity(messages.len());
    for message in messages {
        if message.is_empty() {
            continue;
        }
        if message.is_tool_results() {
            let Some(open) = out
                .last()
                .filter(|last| last.role == Role::Assistant)
                .map(|last| {
                    last.tool_uses()
                        .map(|(id, _, _)| id.to_string())
                        .collect::<HashSet<_>>()
                })
            else {
                continue;
            };
            let content: Vec<ContentBlock> = message
                .content
                .into_iter()
                .filter(|block| match block {
                    ContentBlock::ToolResult { tool_use_id, .. } => open.contains(tool_use_id),
                    _ => false,
                })
                .collect();
            if !content.is_empty() {
                out.push(ChatMessage::tool_results(content));
            }
            continue;
        }
        close_open_calls(&mut out);
        if out.is_empty() && message.role != Role::User {
            continue;
        }
        out.push(message);
    }
    close_open_calls(&mut out);
    out
}

fn close_open_calls(out: &mut Vec<ChatMessage>) {
    let Some(last) = out.last() else {
        return;
    };
    let pending: Vec<String> = if last.role == Role::Assistant {
        last.tool_uses().map(|(id, _, _)| id.to_string()).collect()
    } else if last.is_tool_results() && out.len() >= 2 {
        let answered: HashSet<&str> = last
            .content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::ToolResult { tool_use_id, .. } => Some(tool_use_id.as_str()),
                _ => None,
            })
            .collect();
        out[out.len() - 2]
            .tool_uses()
            .map(|(id, _, _)| id)
            .filter(|id| !answered.contains(id))
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    };
    if pending.is_empty() {
        return;
    }
    let blocks = pending
        .into_iter()
        .map(|id| ContentBlock::tool_result(id, "Not run: the turn was interrupted.", true));
    match out.last_mut() {
        Some(last) if last.is_tool_results() => last.content.extend(blocks),
        _ => out.push(ChatMessage::tool_results(blocks.collect())),
    }
}

fn result_output(result: &ToolResult) -> ToolOutput {
    match &result.content {
        ToolContent::Text { text } => ToolOutput::Text(Arc::from(text.as_str())),
        ToolContent::Json { value } => ToolOutput::Text(Arc::from(
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string()),
        )),
        ToolContent::Table { columns, rows, .. } => ToolOutput::Table {
            columns: columns
                .iter()
                .map(|column| Arc::from(column.as_str()))
                .collect(),
            rows: rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|cell| Arc::from(cell.as_deref().unwrap_or("NULL")))
                        .collect()
                })
                .collect(),
        },
    }
}

fn error_kind(error: &AiError) -> ErrorKind {
    match error {
        AiError::NotConfigured(_) => ErrorKind::Settings,
        error if error.is_auth() => ErrorKind::Settings,
        AiError::Http { status: 404, .. } => ErrorKind::Settings,
        _ => ErrorKind::Retry,
    }
}

fn read_attachment(path: &Path, budget: usize) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let mut text = text.trim().to_string();
    if text.chars().count() > budget {
        text = text.chars().take(budget).collect();
        text.push_str("\n[truncated]");
    }
    Some(text)
}

impl AssistantPanel {
    pub(crate) fn is_generating(&self) -> bool {
        self.active_thread()
            .is_some_and(|thread| self.run_of_thread(thread.id).is_some())
    }

    pub(crate) fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).text().trim().to_string();
        if text.is_empty() || self.is_generating() {
            return;
        }
        if !self.is_ready(cx) {
            let message = AiStore::global(cx)
                .and_then(|store| store.read(cx).chat_config(0.0).err())
                .unwrap_or_else(|| {
                    SharedString::from(t("Set up a provider in Settings > Cryo AI."))
                });
            session::notify(
                cx,
                NotificationLevel::Warning,
                t("Cryo AI is not set up"),
                message,
            );
            return;
        }
        self.composer.update(cx, |input, cx| input.clear(cx));
        self.submit(Arc::from(text), cx);
    }

    pub(crate) fn submit(&mut self, text: Arc<str>, cx: &mut Context<Self>) {
        if text.trim().is_empty() || !self.is_ready(cx) {
            return;
        }
        if self.is_generating() {
            self.abort_run(cx);
        }
        if self.threads.is_empty() {
            let id = self.next_id();
            let connection = self.snapshot.connection.as_ref().map(|(id, _)| *id);
            self.threads.push(Thread::empty(id, connection));
            self.active = 0;
        }
        self.ensure_loaded(self.active);
        let user_id = self.next_id();
        let assistant_id = self.next_id();
        let snapshot_connection = self.snapshot.connection.as_ref().map(|(id, _)| *id);
        let Some(thread) = self.threads.get_mut(self.active) else {
            return;
        };
        if thread.messages.is_empty() && !thread.title_locked {
            thread.title = SharedString::from(ai::fallback_title(&text));
        }
        if thread.connection.is_none() {
            thread.connection = snapshot_connection;
        }
        thread.updated_at = session::now_unix();
        let attachments: Vec<_> = self
            .context
            .chips
            .iter()
            .map(|chip| (chip.kind, chip.label.clone()))
            .collect();
        let Some(thread) = self.threads.get_mut(self.active) else {
            return;
        };
        let mut user = Message::new(user_id, ChatRole::User, vec![Part::text(text.clone())]);
        user.attachments = attachments;
        user.history.push(ChatMessage::user(text.to_string()));
        thread.messages.push(user);
        thread
            .messages
            .push(Message::new(assistant_id, ChatRole::Assistant, Vec::new()));
        let thread_id = thread.id;
        if self.active != 0 {
            let thread = self.threads.remove(self.active);
            self.threads.insert(0, thread);
            self.active = 0;
        }
        self.reset_list();
        self.scroll_to_end();
        self.persist(thread_id, cx);
        self.start_run(thread_id, assistant_id, cx);
        cx.notify();
    }

    fn table_chips(&self) -> Vec<SharedString> {
        self.context
            .chips
            .iter()
            .filter(|chip| chip.kind == ContextKind::Table)
            .map(|chip| chip.label.clone())
            .take(MAX_CONTEXT_TABLES)
            .collect()
    }

    fn start_run(&mut self, thread_id: u32, message_id: u32, cx: &mut Context<Self>) {
        let assistant = Settings::get(cx).assistant.clone();
        let config = match AiStore::global(cx)
            .map(|store| store.read(cx).chat_config(assistant.temperature))
        {
            Some(Ok(config)) => config,
            Some(Err(message)) => {
                self.fail_message(thread_id, message_id, message, ErrorKind::Settings, cx);
                return;
            }
            None => {
                self.fail_message(
                    thread_id,
                    message_id,
                    t("Cryo AI could not read its settings.").into(),
                    ErrorKind::Settings,
                    cx,
                );
                return;
            }
        };
        let connection = self.sql_connection();
        let tables = self.table_chips();
        let structures = match connection.filter(|_| !tables.is_empty()) {
            Some(id) => Session::global(cx).update(cx, |session, cx| {
                if session.client(id).is_none() {
                    return Vec::new();
                }
                tables
                    .iter()
                    .map(|table| session.structure(id, String::new(), table.to_string(), cx))
                    .collect::<Vec<_>>()
            }),
            None => Vec::new(),
        };
        let mut run = Run::new(thread_id, message_id);
        run.config = Some(config.clone());
        if !structures.is_empty() {
            run.status = Some(SharedString::from(t("Reading attached tables…")));
        }
        let prep = cx.spawn(async move |this, cx| {
            let mut described = Vec::new();
            for task in structures {
                if let Ok(structure) = task.await {
                    described.push(structure);
                }
            }
            this.update(cx, |this, cx| {
                this.launch(thread_id, message_id, config, described, cx)
            })
            .ok();
        });
        run._tasks.push(prep);
        self.runs.retain(|existing| existing.thread != run.thread);
        self.runs.push(run);
        cx.notify();
    }

    fn editor_sql(&self, cx: &App) -> Option<String> {
        let workspace = self.workspace.upgrade()?;
        let item = workspace.read(cx).active_item_as::<QueryItem>()?;
        let text = item.read(cx).document().text.clone();
        (!text.trim().is_empty()).then(|| text.to_string())
    }

    fn attachments(&self) -> Option<String> {
        let mut out = String::new();
        let mut budget = FILE_CHARS;
        for chip in &self.context.chips {
            let Some(path) = chip
                .path
                .as_deref()
                .filter(|_| chip.kind == ContextKind::File)
            else {
                continue;
            };
            if budget < 200 {
                break;
            }
            match read_attachment(path, budget) {
                Some(text) => {
                    budget = budget.saturating_sub(text.chars().count());
                    let _ = write!(out, "\n### {}\n```\n{text}\n```\n", chip.label);
                }
                None => {
                    let _ = write!(
                        out,
                        "\n### {}\n(The file could not be read as text.)\n",
                        chip.label
                    );
                }
            }
        }
        (!out.is_empty()).then(|| format!("## Files the user attached{out}"))
    }

    fn prompt_context(
        &self,
        connection: Option<ConnectionId>,
        described: &[TableStructure],
        tools_on: bool,
        writes: bool,
        cx: &App,
    ) -> PromptContext {
        let assistant = &Settings::get(cx).assistant;
        let session = Session::global(cx).read(cx);
        let found = connection.and_then(|id| session.connection(id));
        let chips = self.table_chips();
        let share_catalog = assistant.share_schema && !self.context.hide_connection;
        let schema = found
            .and_then(|connection| schema_summary(connection, &chips, described, share_catalog));
        let editor_sql = (!self.context.hide_tab)
            .then(|| self.editor_sql(cx))
            .flatten();
        let mut notes = Vec::new();
        if let Some(rows) = self.snapshot.rows
            && self
                .context
                .chips
                .iter()
                .any(|chip| chip.kind == ContextKind::Results)
        {
            notes.push(format!(
                "The user attached the result grid of the active editor tab ({rows} rows). Its SQL is shown above; re-run it with run_query to read the rows."
            ));
        }
        if self
            .context
            .chips
            .iter()
            .any(|chip| chip.kind == ContextKind::Schema)
            && !share_catalog
        {
            notes.push(String::from(t(
                "The user asked you to consider the whole schema; call list_tables to read it.",
            )));
        }
        notes.extend(self.attachments());
        PromptContext {
            connection: found.map(connection_context),
            schema,
            selected_table: chips.first().map(|table| table.to_string()),
            editor_sql,
            last_error: None,
            tools_enabled: tools_on,
            writes_enabled: writes,
            custom_instructions: (!notes.is_empty()).then(|| notes.join("\n\n")),
            feedback: if assistant.learn_from_feedback {
                self.feedback_notes(found.map(|connection| connection.name.as_ref()))
            } else {
                Vec::new()
            },
            current_date: Some(chrono::Local::now().format("%Y-%m-%d (%A)").to_string()),
            max_schema_chars: SCHEMA_CHARS,
            app_facts: Some(app_facts(cx)),
        }
    }

    fn launch(
        &mut self,
        thread_id: u32,
        message_id: u32,
        config: ai::AiConfig,
        described: Vec<TableStructure>,
        cx: &mut Context<Self>,
    ) {
        let Some(stopping) = self.run_of_message(message_id).map(|run| run.stopping) else {
            return;
        };
        if stopping {
            self.finish_run(thread_id, message_id, Some(StopReason::Cancelled), cx);
            return;
        }
        let Some(thread) = self.threads.iter().find(|thread| thread.id == thread_id) else {
            self.runs.retain(|run| run.message != message_id);
            return;
        };
        let Some(index) = thread.message_index(message_id) else {
            self.runs.retain(|run| run.message != message_id);
            return;
        };
        let history = normalize_history(thread.history_before(index));
        let connection = thread
            .connection
            .filter(|id| Session::global(cx).read(cx).connection(*id).is_some())
            .or(self.snapshot.connection.as_ref().map(|(id, _)| *id));
        let assistant = Settings::get(cx).assistant.clone();
        let (read_only, production) = connection
            .and_then(|id| Session::global(cx).read(cx).connection(id))
            .map_or((false, false), |found| {
                (
                    found.read_only,
                    found.environment == Environment::Production,
                )
            });
        let tools_on = self.mode == Mode::Agent && assistant.allow_tools;
        let policy = ToolPolicy {
            writes: !read_only,
            approve_writes: assistant.require_approval_for_writes || production,
        };
        let specs = if tools_on {
            tools::specs(&self.enabled_tools, &policy)
        } else {
            Vec::new()
        };
        let writes = specs.iter().any(|spec| {
            tool_info(&spec.name).is_some_and(|tool| tool.category == ToolCategory::Write)
        });
        let prompt = self.prompt_context(
            connection,
            &described,
            tools_on && !specs.is_empty(),
            writes,
            cx,
        );
        let system = ai::build_system_prompt(&prompt);
        let protected: std::collections::HashSet<String> = Session::global(cx)
            .read(cx)
            .connections()
            .iter()
            .filter(|found| found.environment == Environment::Production)
            .flat_map(|found| {
                [
                    found.id.0.to_string(),
                    crate::executor::target_key(&found.name),
                ]
            })
            .collect();
        let (executor, mut requests) = ChannelExecutor::new(policy.approve_writes, protected);
        let agent = AgentConfig {
            max_steps: MAX_STEPS,
            history_token_budget: Some(HISTORY_TOKENS),
            ..AgentConfig::from(config)
        };
        let AgentRun { handle, events } = ai::run_agent(agent, system, history, specs, executor);
        let (driver, mut receiver) = events.into_parts();
        runtime::spawn(driver);
        let Some(run) = self.runs.iter_mut().find(|run| run.message == message_id) else {
            handle.cancel();
            return;
        };
        let env = ToolEnv {
            connection,
            cancel: run.cancel.clone(),
            share_rows: assistant.share_rows,
            window: self.window,
            zoomed: self.snapshot.zoomed,
        };
        let events = cx.spawn(async move |this, cx| {
            while let Some(first) = receiver.next().await {
                let mut batch = vec![first];
                while let Ok(event) = receiver.try_recv() {
                    batch.push(event);
                }
                let applied = this.update(cx, |this, cx| {
                    for event in batch {
                        this.apply_event(thread_id, message_id, event, cx);
                    }
                });
                if applied.is_err() {
                    return;
                }
            }
            this.update(cx, |this, cx| {
                this.finish_run(thread_id, message_id, None, cx)
            })
            .ok();
        });
        let tools = cx.spawn(async move |this, cx| {
            while let Some(request) = requests.next().await {
                let call_id = request.call.id.clone();
                let outcome = dbtools::run_tool(request.call, env.clone(), cx).await;
                if let Some(output) = outcome.output {
                    this.update(cx, |this, _| {
                        if let Some(run) = this.run_of_message_mut(message_id) {
                            run.outputs.insert(call_id, output);
                        }
                    })
                    .ok();
                }
                let _ = request.reply.send(outcome.result);
            }
        });
        run.handle = Some(handle);
        run.status = None;
        run._tasks.push(events);
        run._tasks.push(tools);
        cx.notify();
    }

    fn fail_message(
        &mut self,
        thread_id: u32,
        message_id: u32,
        message: SharedString,
        kind: ErrorKind,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.message_mut(thread_id, message_id) {
            target.parts.push(Part::error(message, kind));
        }
        self.remeasure(thread_id, message_id, true);
        self.persist(thread_id, cx);
        cx.notify();
    }

    pub(crate) fn message_mut(&mut self, thread_id: u32, message_id: u32) -> Option<&mut Message> {
        self.threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)?
            .message_mut(message_id)
    }

    fn apply_event(
        &mut self,
        thread_id: u32,
        message_id: u32,
        event: AgentEvent,
        cx: &mut Context<Self>,
    ) {
        if let AgentEvent::Done { stop_reason } = event {
            self.finish_run(thread_id, message_id, Some(stop_reason), cx);
            return;
        }
        let next_id = if matches!(
            event,
            AgentEvent::ToolCallStarted { .. } | AgentEvent::ToolCallReady { .. }
        ) {
            self.next_id()
        } else {
            0
        };
        let Some(run) = self.runs.iter_mut().find(|run| run.message == message_id) else {
            return;
        };
        let Some(message) = self
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
            .and_then(|thread| thread.message_mut(message_id))
        else {
            return;
        };
        match event {
            AgentEvent::StepStarted { .. } => {
                if !run.stopping {
                    run.status = None;
                }
            }
            AgentEvent::TextDelta(delta) => message.push_text(&delta),
            AgentEvent::ReasoningDelta(delta) => message.push_reasoning(&delta),
            AgentEvent::ToolCallStarted { id, name } => {
                message.end_text();
                message.finish_thinking();
                if let Entry::Vacant(slot) = run.tool_ids.entry(id) {
                    slot.insert(next_id);
                    let mut tool = ToolPart::new(ToolCall {
                        id: next_id,
                        title: Arc::from(tool_title(&name, &serde_json::Value::Null)),
                        tool: Arc::from(name),
                        arguments: Arc::from(""),
                        status: ToolStatus::Running,
                        duration_ms: None,
                        output: None,
                    });
                    tool.start();
                    message.parts.push(Part::Tool(tool));
                }
            }
            AgentEvent::ToolCallArgumentsDelta { id, json } => {
                if let Some(tool) = run
                    .tool_ids
                    .get(&id)
                    .copied()
                    .and_then(|ui| message.tool_mut(ui))
                {
                    let raw = format!("{}{json}", tool.call.arguments);
                    tool.set_arguments(Arc::from(raw));
                }
            }
            AgentEvent::ToolCallReady {
                id,
                name,
                arguments,
            } => {
                message.end_text();
                message.finish_thinking();
                let ui = *run.tool_ids.entry(id).or_insert(next_id);
                if message.tool_mut(ui).is_none() {
                    let mut tool = ToolPart::new(ToolCall {
                        id: ui,
                        tool: Arc::from(name.as_str()),
                        title: Arc::from(""),
                        arguments: Arc::from(""),
                        status: ToolStatus::Running,
                        duration_ms: None,
                        output: None,
                    });
                    tool.start();
                    message.parts.push(Part::Tool(tool));
                }
                if let Some(tool) = message.tool_mut(ui) {
                    tool.call.title = Arc::from(tool_title(&name, &arguments));
                    tool.set_arguments(Arc::from(arguments.to_string()));
                }
            }
            AgentEvent::ApprovalRequired { id, .. } => {
                if let Some(tool) = run
                    .tool_ids
                    .get(&id)
                    .copied()
                    .and_then(|ui| message.tool_mut(ui))
                {
                    tool.call.status = ToolStatus::AwaitingApproval;
                    tool.expanded = true;
                }
                run.status = Some(SharedString::from(t("Waiting for your approval")));
            }
            AgentEvent::ToolCallFinished {
                id,
                result,
                duration_ms,
                ..
            } => {
                let output = run
                    .outputs
                    .remove(&id)
                    .filter(|_| !result.is_error)
                    .unwrap_or_else(|| result_output(&result));
                if let Some(tool) = run
                    .tool_ids
                    .get(&id)
                    .copied()
                    .and_then(|ui| message.tool_mut(ui))
                {
                    let status = if result.is_error {
                        ToolStatus::Failed
                    } else {
                        ToolStatus::Succeeded
                    };
                    tool.finish(
                        status,
                        output,
                        Some(u32::try_from(duration_ms).unwrap_or(u32::MAX)),
                    );
                    if status == ToolStatus::Succeeded {
                        tool.expanded = false;
                    }
                }
                if !run.stopping {
                    run.status = None;
                }
            }
            AgentEvent::MessageCommitted(committed) => message.history.push(committed),
            AgentEvent::Usage { input, output } => message.add_usage(input, output),
            AgentEvent::Retrying {
                attempt,
                delay_ms,
                reason,
            } => {
                run.status = Some(SharedString::from(format!(
                    "Retrying in {:.0} s (attempt {attempt}) · {reason}",
                    (delay_ms as f64 / 1000.).ceil()
                )));
            }
            AgentEvent::Error(AiError::Cancelled) => {}
            AgentEvent::Error(error) => {
                message.end_text();
                message.finish_thinking();
                let kind = error_kind(&error);
                message.parts.push(Part::error(error.to_string(), kind));
            }
            AgentEvent::Done { .. } => {}
        }
        self.remeasure(thread_id, message_id, true);
        cx.notify();
    }

    fn draft_for(
        &self,
        message: &crate::thread::Message,
        cx: &App,
    ) -> Option<(SqlDraft, &'static str)> {
        let mode = Settings::get(cx).assistant.chat_mode;
        if mode == ChatMode::Ask {
            return None;
        }
        let editor_tools = ["open_in_editor", "run_query", "open_table"];
        if message.parts.iter().any(
            |part| matches!(part, Part::Tool(tool) if editor_tools.contains(&&*tool.call.tool)),
        ) {
            return None;
        }
        let sql = message.parts.iter().rev().find_map(|part| match part {
            Part::Code(code) if is_sql_block(&code.language) => Some(code.code.trim().to_string()),
            _ => None,
        })?;
        if sql.is_empty() {
            return None;
        }
        let connection = self.sql_connection();
        let read_only_connection = connection
            .and_then(|id| {
                Session::global(cx)
                    .read(cx)
                    .connection(id)
                    .map(|c| c.read_only)
            })
            .unwrap_or(false);
        let reads = ai::is_read_only_sql(&sql);
        if read_only_connection && !reads {
            return Some((
                SqlDraft {
                    connection,
                    sql,
                    run: false,
                },
                t(
                    "This connection is read-only, so the statement was put in the editor but not run.",
                ),
            ));
        }
        let (run, note) = match mode {
            ChatMode::RunReadOnly if reads => (
                true,
                t("Read-only, so it was opened in the editor and run."),
            ),
            ChatMode::RunReadOnly => (
                false,
                t(
                    "Not read-only, so it was put in the editor instead of run. Review it and run it yourself.",
                ),
            ),
            _ => (false, t("Put in the editor. It was not run.")),
        };
        Some((
            SqlDraft {
                connection,
                sql,
                run,
            },
            note,
        ))
    }

    pub(crate) fn finish_run(
        &mut self,
        thread_id: u32,
        message_id: u32,
        stop: Option<StopReason>,
        cx: &mut Context<Self>,
    ) {
        let Some(position) = self.runs.iter().position(|run| run.message == message_id) else {
            return;
        };
        let run = self.runs.remove(position);
        run.cancel.cancel();
        if let Some(handle) = &run.handle {
            handle.cancel();
        }
        let stopped = run.stopping || stop == Some(StopReason::Cancelled);
        let config = run.config.clone();
        if let Some(message) = self.message_mut(thread_id, message_id) {
            message.end_text();
            message.finish_thinking();
            for part in &mut message.parts {
                if let Part::Tool(tool) = part
                    && matches!(
                        tool.call.status,
                        ToolStatus::Running | ToolStatus::AwaitingApproval
                    )
                {
                    tool.finish(
                        ToolStatus::Failed,
                        ToolOutput::Text(Arc::from(if stopped {
                            t("Cancelled")
                        } else {
                            t("Not run")
                        })),
                        None,
                    );
                }
            }
            let note = match stop {
                _ if stopped => Some(t("Stopped.")),
                Some(StopReason::MaxTokens) => Some(t(
                    "The reply reached the output token limit. Ask me to continue and I'll pick up where I stopped.",
                )),
                Some(StopReason::Refusal) => Some(t("The model declined to answer this request.")),
                _ => None,
            };
            if let Some(note) = note {
                message.parts.push(Part::text(Arc::from(note)));
            } else if message.parts.is_empty() {
                message.parts.push(Part::error(
                    t("The model returned an empty answer."),
                    ErrorKind::Retry,
                ));
            }
        }
        if !stopped && stop != Some(StopReason::MaxTokens) {
            let draft = self
                .threads
                .iter()
                .find(|thread| thread.id == thread_id)
                .and_then(|thread| {
                    thread
                        .messages
                        .iter()
                        .find(|message| message.id == message_id)
                })
                .filter(|message| !message.has_error())
                .and_then(|message| self.draft_for(message, cx));
            if let Some((draft, note)) = draft {
                if let Some(message) = self.message_mut(thread_id, message_id) {
                    message
                        .parts
                        .push(Part::text(Arc::from(format!("_{note}_"))));
                }
                self.pending_draft = Some(draft);
            }
        }
        let mut title_request = None;
        if let Some(thread) = self
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        {
            thread.updated_at = session::now_unix();
            let first_exchange = thread
                .messages
                .iter()
                .filter(|message| message.role == ChatRole::Assistant)
                .count()
                == 1;
            let clean = thread
                .message_mut(message_id)
                .is_some_and(|message| !message.has_error());
            if first_exchange && clean && !thread.title_locked && !stopped {
                title_request = thread.first_user_text();
            }
        }
        if let (Some(first), Some(mut config)) = (title_request, config) {
            if config.provider == ai::Provider::LocalCli {
                config.model = config.cli.fast_model().to_string();
                config.reasoning = ai::ReasoningEffort::Off;
            }
            self.generate_title(thread_id, config, first, cx);
        }
        self.remeasure(thread_id, message_id, true);
        self.persist(thread_id, cx);
        cx.notify();
    }

    fn generate_title(
        &mut self,
        thread_id: u32,
        config: ai::AiConfig,
        first: String,
        cx: &mut Context<Self>,
    ) {
        let receiver = runtime::spawn_result(async move {
            match ai::generate_title(&config, &first).await {
                Err(AiError::EmptyResponse) => {
                    let roomy = ai::AiConfig {
                        max_output_tokens: TITLE_RETRY_TOKENS,
                        max_retries: 0,
                        ..config
                    };
                    let raw =
                        ai::complete_text(&roomy, TITLE_PROMPT, ai::title_messages(&first)).await?;
                    Some(ai::clean_title(&raw))
                        .filter(|title| !title.is_empty())
                        .ok_or(AiError::EmptyResponse)
                }
                other => other,
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let title = receiver.await.ok().and_then(Result::ok);
            this.update(cx, |this, cx| {
                this.title_tasks.remove(&thread_id);
                let Some(thread) = this
                    .threads
                    .iter_mut()
                    .find(|thread| thread.id == thread_id)
                else {
                    return;
                };
                if thread.title_locked {
                    return;
                }
                if let Some(title) = title {
                    thread.title = SharedString::from(title);
                }
                thread.title_locked = true;
                this.persist(thread_id, cx);
                cx.notify();
            })
            .ok();
        });
        self.title_tasks.insert(thread_id, task);
    }

    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_thread().map(|thread| thread.id) else {
            return;
        };
        let Some(run) = self.runs.iter_mut().find(|run| run.thread == active) else {
            return;
        };
        let (thread_id, message_id) = (run.thread, run.message);
        if run.stopping || run.handle.is_none() {
            run.stopping = true;
            self.finish_run(thread_id, message_id, Some(StopReason::Cancelled), cx);
            return;
        }
        run.stopping = true;
        run.status = Some(SharedString::from(t("Stopping…")));
        run.cancel.cancel();
        if let Some(handle) = &run.handle {
            handle.cancel();
        }
        cx.notify();
    }

    pub(crate) fn abort_run(&mut self, cx: &mut Context<Self>) {
        if let Some(active) = self.active_thread().map(|thread| thread.id) {
            self.abort_thread(active, cx);
        }
    }

    pub(crate) fn abort_thread(&mut self, thread: u32, cx: &mut Context<Self>) {
        if let Some(run) = self.runs.iter_mut().find(|run| run.thread == thread) {
            run.stopping = true;
            let (thread_id, message_id) = (run.thread, run.message);
            self.finish_run(thread_id, message_id, Some(StopReason::Cancelled), cx);
        }
    }

    pub(crate) fn retry(&mut self, message_id: u32, cx: &mut Context<Self>) {
        if !self.is_ready(cx) {
            return;
        }
        if self.is_generating() {
            self.abort_run(cx);
        }
        let Some(thread) = self.threads.get_mut(self.active) else {
            return;
        };
        let Some(index) = thread.message_index(message_id) else {
            return;
        };
        if thread.messages[index].role != ChatRole::Assistant
            || !thread.messages[..index]
                .iter()
                .any(|message| message.role == ChatRole::User)
        {
            return;
        }
        let thread_id = thread.id;
        thread.messages[index].reset();
        self.remeasure(thread_id, message_id, true);
        self.start_run(thread_id, message_id, cx);
        cx.notify();
    }

    pub(crate) fn resolve_approval(
        &mut self,
        message_id: u32,
        tool_id: u32,
        approved: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.run_of_message_mut(message_id) else {
            return;
        };
        let thread_id = run.thread;
        let (Some(key), Some(handle)) = (
            run.tool_key(tool_id).map(str::to_string),
            run.handle.clone(),
        ) else {
            return;
        };
        let sent = if approved {
            handle.approve(key)
        } else {
            handle.deny(key, None)
        };
        if !sent {
            return;
        }
        run.status = None;
        if let Some(tool) = self
            .message_mut(thread_id, message_id)
            .and_then(|message| message.tool_mut(tool_id))
            .filter(|tool| tool.call.status == ToolStatus::AwaitingApproval)
        {
            tool.start();
            if !approved {
                tool.call.title = Arc::from(format!("{} (rejected)", tool.call.title));
            }
        }
        self.remeasure(thread_id, message_id, true);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str) -> ChatMessage {
        ChatMessage::new(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: id.into(),
                name: "list_tables".into(),
                arguments: json!({}),
            }],
        )
    }

    #[test]
    fn interrupted_tool_calls_get_results() {
        let history = normalize_history(vec![ChatMessage::user("hi"), call("a")]);
        assert_eq!(history.len(), 3);
        assert!(history[2].is_tool_results());
    }

    #[test]
    fn orphaned_results_and_leading_replies_are_dropped() {
        let history = normalize_history(vec![
            ChatMessage::assistant("hello"),
            ChatMessage::tool_results(vec![ContentBlock::tool_result("x", "ok", false)]),
            ChatMessage::user("question"),
            ChatMessage::assistant("  "),
        ]);
        assert_eq!(history, vec![ChatMessage::user("question")]);
    }

    #[test]
    fn partially_answered_calls_are_completed() {
        let mut both = call("a");
        both.content.push(ContentBlock::ToolUse {
            id: "b".into(),
            name: "list_tables".into(),
            arguments: json!({}),
        });
        let history = normalize_history(vec![
            ChatMessage::user("q"),
            both,
            ChatMessage::tool_results(vec![ContentBlock::tool_result("a", "ok", false)]),
            ChatMessage::user("next"),
        ]);
        assert_eq!(history.len(), 4);
        assert_eq!(history[2].content.len(), 2);
        assert!(history[3].starts_user_turn());
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SqlDraft {
    pub connection: Option<ConnectionId>,
    pub sql: String,
    pub run: bool,
}

fn is_sql_block(language: &str) -> bool {
    matches!(
        language.trim().to_ascii_lowercase().as_str(),
        "sql"
            | "postgres"
            | "postgresql"
            | "pgsql"
            | "mysql"
            | "mariadb"
            | "sqlite"
            | "tsql"
            | "plsql"
    )
}

fn app_facts(cx: &App) -> String {
    let folder = session::storage::config_dir()
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|| String::from("(unknown)"));
    let (provider, model) = AiStore::global(cx)
        .map(|store| {
            let store = store.read(cx);
            (
                store.provider().label().to_string(),
                store.model().to_string(),
            )
        })
        .unwrap_or_default();
    let settings = Settings::get(cx);
    format!(
        "Facts about this install: Cryo {version}; configuration folder {folder}; chats are in {folder}/conversations; Cryo AI provider {provider}{model}; interface language {language}.",
        version = env!("CARGO_PKG_VERSION"),
        model = if model.is_empty() {
            String::new()
        } else {
            format!(", model {model}")
        },
        language = settings.appearance.resolved_language(),
    )
}
