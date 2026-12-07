use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::mpsc;

use super::{AgentConfig, ApprovalDecision};
use crate::cancel::CancelToken;
use crate::endpoint::resolve_endpoint;
use crate::engine::{EventSink, StepContext, StepFailure, run_step};
use crate::error::AiError;
use crate::event::{AgentEvent, StopReason};
use crate::message::{ChatMessage, ContentBlock};
use crate::providers::{build_request, generated_call_id};
use crate::text_calls::recover;
use crate::tokens::fit_history;
use crate::tool::{ToolExecutor, ToolInvocation, ToolResult, ToolSpec};
use crate::transport::Transport;

pub(crate) struct Driver {
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) config: AgentConfig,
    pub(crate) system: String,
    pub(crate) messages: Vec<ChatMessage>,
    pub(crate) tools: Vec<ToolSpec>,
    pub(crate) executor: Arc<dyn ToolExecutor>,
    pub(crate) cancel: CancelToken,
    pub(crate) decisions: mpsc::UnboundedReceiver<(String, ApprovalDecision)>,
    pub(crate) sink: EventSink,
}

enum Approval {
    Run(ToolInvocation),
    Rejected(ToolResult),
    Cancelled,
}

impl Driver {
    pub(super) async fn run(mut self) {
        let stop_reason = self.run_loop().await;
        self.sink.emit(AgentEvent::Done { stop_reason });
    }

    async fn run_loop(&mut self) -> StopReason {
        if self.config.ai.provider == crate::config::Provider::LocalCli {
            return crate::cli::run_turn(self).await;
        }
        if let Err(error) = self.config.ai.validate() {
            return self.fail(error);
        }
        let endpoint = match resolve_endpoint(&self.config.ai) {
            Ok(endpoint) => endpoint,
            Err(error) => return self.fail(error),
        };
        if let Some(budget) = self.config.history_token_budget {
            let messages = std::mem::take(&mut self.messages);
            self.messages = fit_history(messages, budget);
        }
        let max_steps = self.config.max_steps.max(1);
        for step in 1..=max_steps {
            if self.cancel.is_cancelled() || self.sink.is_closed() {
                return StopReason::Cancelled;
            }
            self.sink.emit(AgentEvent::StepStarted { step });
            let request = build_request(
                &self.config.ai,
                &endpoint,
                &self.system,
                &self.messages,
                &self.tools,
            );
            let context = StepContext {
                transport: self.transport.as_ref(),
                config: &self.config.ai,
                wire: endpoint.wire,
                cancel: &self.cancel,
                sink: &self.sink,
            };
            let outcome = run_step(&context, &request).await;
            drop(request);
            let turn = match outcome {
                Ok(turn) => turn,
                Err(StepFailure::Cancelled(turn)) => {
                    self.commit(turn.into_partial_message());
                    return StopReason::Cancelled;
                }
                Err(StepFailure::Failed(error, turn)) => {
                    self.commit(turn.into_partial_message());
                    return self.fail(error);
                }
            };
            let stop_reason = turn.stop_reason();
            let message = self.recover_text_calls(turn.into_message());
            let calls = message
                .tool_uses()
                .map(|(id, name, arguments)| ToolInvocation {
                    id: id.to_string(),
                    name: name.to_string(),
                    arguments: arguments.clone(),
                })
                .collect::<Vec<_>>();
            self.commit(message);
            if calls.is_empty() {
                return match stop_reason {
                    StopReason::ToolUse => StopReason::EndTurn,
                    other => other,
                };
            }
            let (results, cancelled) = self.execute_calls(calls).await;
            self.commit(ChatMessage::tool_results(results));
            if cancelled {
                return StopReason::Cancelled;
            }
        }
        self.sink
            .emit(AgentEvent::Error(AiError::MaxSteps(max_steps)));
        StopReason::MaxSteps
    }

    fn recover_text_calls(&self, message: ChatMessage) -> ChatMessage {
        if message.has_tool_uses() {
            return message;
        }
        let text = message
            .content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>();
        let Some(recovered) = recover(&text, &self.tools) else {
            return message;
        };
        self.sink.emit(AgentEvent::TextRetracted);
        let mut content = message
            .content
            .into_iter()
            .filter(|block| !matches!(block, ContentBlock::Text { .. }))
            .collect::<Vec<_>>();
        if !recovered.prose.is_empty() {
            self.sink
                .emit(AgentEvent::TextDelta(recovered.prose.clone()));
            content.push(ContentBlock::text(recovered.prose));
        }
        for call in recovered.calls {
            let id = generated_call_id();
            self.sink.emit(AgentEvent::ToolCallStarted {
                id: id.clone(),
                name: call.name.clone(),
            });
            self.sink.emit(AgentEvent::ToolCallReady {
                id: id.clone(),
                name: call.name.clone(),
                arguments: call.arguments.clone(),
            });
            content.push(ContentBlock::ToolUse {
                id,
                name: call.name,
                arguments: call.arguments,
            });
        }
        ChatMessage::new(message.role, content)
    }

    pub(crate) async fn run_tool(
        &mut self,
        call: ToolInvocation,
        pending: &mut HashMap<String, ApprovalDecision>,
    ) -> (ToolResult, bool) {
        let started = Instant::now();
        let id = call.id.clone();
        let name = call.name.clone();
        let (result, cancelled) = if self.cancel.is_cancelled() {
            (cancelled_result(), true)
        } else {
            match self.gate(call, pending).await {
                Approval::Run(call) => match self.invoke(call).await {
                    Some(result) => (result, false),
                    None => (cancelled_result(), true),
                },
                Approval::Rejected(result) => (result, false),
                Approval::Cancelled => (cancelled_result(), true),
            }
        };
        self.sink.emit(AgentEvent::ToolCallFinished {
            id,
            name,
            result: result.clone(),
            duration_ms: started.elapsed().as_millis() as u64,
        });
        (result, cancelled)
    }

    pub(crate) fn fail(&self, error: AiError) -> StopReason {
        let reason = if error == AiError::Cancelled {
            StopReason::Cancelled
        } else {
            StopReason::Error
        };
        self.sink.emit(AgentEvent::Error(error));
        reason
    }

    pub(crate) fn commit(&mut self, message: ChatMessage) {
        if message.is_empty() {
            return;
        }
        self.sink
            .emit(AgentEvent::MessageCommitted(message.clone()));
        self.messages.push(message);
    }

    async fn execute_calls(&mut self, calls: Vec<ToolInvocation>) -> (Vec<ContentBlock>, bool) {
        let mut results = Vec::with_capacity(calls.len());
        let mut pending_decisions = HashMap::new();
        let mut cancelled = false;
        for call in calls {
            let started = Instant::now();
            let id = call.id.clone();
            let name = call.name.clone();
            let result = if cancelled || self.cancel.is_cancelled() {
                cancelled = true;
                cancelled_result()
            } else {
                match self.gate(call, &mut pending_decisions).await {
                    Approval::Run(call) => match self.invoke(call).await {
                        Some(result) => result,
                        None => {
                            cancelled = true;
                            cancelled_result()
                        }
                    },
                    Approval::Rejected(result) => result,
                    Approval::Cancelled => {
                        cancelled = true;
                        cancelled_result()
                    }
                }
            };
            let rendered = result.render_for_model(self.config.max_tool_output_chars);
            results.push(ContentBlock::tool_result(
                id.clone(),
                rendered,
                result.is_error,
            ));
            self.sink.emit(AgentEvent::ToolCallFinished {
                id,
                name,
                result,
                duration_ms: started.elapsed().as_millis() as u64,
            });
        }
        (results, cancelled)
    }

    async fn gate(
        &mut self,
        call: ToolInvocation,
        pending: &mut HashMap<String, ApprovalDecision>,
    ) -> Approval {
        let Some(spec) = self.tools.iter().find(|spec| spec.name == call.name) else {
            let available = self
                .tools
                .iter()
                .map(|spec| spec.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Approval::Rejected(ToolResult::error(format!(
                "Unknown tool `{}`. Available tools: {available}.",
                call.name
            )));
        };
        if let Err(message) = spec.validate_arguments(&call.arguments) {
            return Approval::Rejected(ToolResult::error(format!(
                "{message} Fix the arguments and call the tool again."
            )));
        }
        if !(spec.requires_approval || self.executor.requires_approval(&call)) {
            return Approval::Run(call);
        }
        self.sink.emit(AgentEvent::ApprovalRequired {
            id: call.id.clone(),
            name: call.name.clone(),
            arguments: call.arguments.clone(),
        });
        let decision = match pending.remove(&call.id) {
            Some(decision) => Some(decision),
            None => await_decision(&self.cancel, &mut self.decisions, &call.id, pending).await,
        };
        match decision {
            None => Approval::Cancelled,
            Some(ApprovalDecision::Approve) => Approval::Run(call),
            Some(ApprovalDecision::ApproveWithArguments(arguments)) => {
                match spec.validate_arguments(&arguments) {
                    Ok(()) => Approval::Run(ToolInvocation { arguments, ..call }),
                    Err(message) => Approval::Rejected(ToolResult::error(format!(
                        "The edited arguments are invalid: {message}"
                    ))),
                }
            }
            Some(ApprovalDecision::Deny { reason }) => {
                let reason = reason
                    .map(|reason| reason.trim().to_string())
                    .filter(|reason| !reason.is_empty())
                    .map(|reason| format!(" Reason: {reason}"))
                    .unwrap_or_default();
                Approval::Rejected(ToolResult::error(format!(
                    "The user denied this tool call.{reason} Do not retry it unless the user asks; continue without it."
                )))
            }
        }
    }

    async fn invoke(&self, call: ToolInvocation) -> Option<ToolResult> {
        let timeout = self.config.tool_timeout();
        let name = call.name.clone();
        let execution = tokio::time::timeout(timeout, self.executor.execute(call));
        match self.cancel.run(execution).await? {
            Ok(result) => Some(result),
            Err(_) => Some(ToolResult::error(format!(
                "Tool `{name}` timed out after {} seconds.",
                timeout.as_secs()
            ))),
        }
    }
}

async fn await_decision(
    cancel: &CancelToken,
    decisions: &mut mpsc::UnboundedReceiver<(String, ApprovalDecision)>,
    id: &str,
    pending: &mut HashMap<String, ApprovalDecision>,
) -> Option<ApprovalDecision> {
    loop {
        match cancel.run(decisions.recv()).await? {
            Some((decided, decision)) if decided == id => return Some(decision),
            Some((other, decision)) => {
                pending.insert(other, decision);
            }
            None => {
                return Some(ApprovalDecision::Deny {
                    reason: Some(String::from("approval is no longer possible")),
                });
            }
        }
    }
}

fn cancelled_result() -> ToolResult {
    ToolResult::error("Cancelled by the user.")
}
