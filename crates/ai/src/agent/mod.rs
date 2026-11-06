pub(crate) mod driver;
#[cfg(test)]
mod tests;

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use futures::future::BoxFuture;
use futures::{FutureExt, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::cancel::CancelToken;
use crate::config::AiConfig;
use crate::engine::EventSink;
use crate::event::AgentEvent;
use crate::message::ChatMessage;
use crate::tool::{DEFAULT_TOOL_OUTPUT_CHARS, ToolExecutor, ToolSpec};
use crate::transport::{Transport, shared_transport};

pub const DEFAULT_MAX_STEPS: usize = 12;
pub const DEFAULT_TOOL_TIMEOUT_SECS: u64 = 120;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    pub ai: AiConfig,
    pub max_steps: usize,
    pub tool_timeout_secs: u64,
    pub max_tool_output_chars: usize,
    pub history_token_budget: Option<usize>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self::from(AiConfig::default())
    }
}

impl From<AiConfig> for AgentConfig {
    fn from(ai: AiConfig) -> Self {
        Self {
            ai,
            max_steps: DEFAULT_MAX_STEPS,
            tool_timeout_secs: DEFAULT_TOOL_TIMEOUT_SECS,
            max_tool_output_chars: DEFAULT_TOOL_OUTPUT_CHARS,
            history_token_budget: None,
        }
    }
}

impl AgentConfig {
    pub fn tool_timeout(&self) -> Duration {
        Duration::from_secs(self.tool_timeout_secs.max(1))
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum ApprovalDecision {
    Approve,
    ApproveWithArguments(Value),
    Deny { reason: Option<String> },
}

#[derive(Clone, Debug)]
pub struct AgentHandle {
    cancel: CancelToken,
    decisions: mpsc::UnboundedSender<(String, ApprovalDecision)>,
}

impl AgentHandle {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn decide(&self, id: impl Into<String>, decision: ApprovalDecision) -> bool {
        self.decisions.send((id.into(), decision)).is_ok()
    }

    pub fn approve(&self, id: impl Into<String>) -> bool {
        self.decide(id, ApprovalDecision::Approve)
    }

    pub fn deny(&self, id: impl Into<String>, reason: Option<String>) -> bool {
        self.decide(id, ApprovalDecision::Deny { reason })
    }
}

pub struct AgentEventStream {
    driver: Option<BoxFuture<'static, ()>>,
    receiver: UnboundedReceiver<AgentEvent>,
}

impl AgentEventStream {
    pub fn into_parts(self) -> (BoxFuture<'static, ()>, UnboundedReceiver<AgentEvent>) {
        let driver = self
            .driver
            .unwrap_or_else(|| futures::future::ready(()).boxed());
        (driver, self.receiver)
    }
}

impl Stream for AgentEventStream {
    type Item = AgentEvent;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<AgentEvent>> {
        let this = self.get_mut();
        if let Some(driver) = this.driver.as_mut()
            && driver.as_mut().poll(cx).is_ready()
        {
            this.driver = None;
        }
        this.receiver.poll_next_unpin(cx)
    }
}

pub struct AgentRun {
    pub handle: AgentHandle,
    pub events: AgentEventStream,
}

pub fn run_agent(
    config: AgentConfig,
    system_prompt: impl Into<String>,
    history: Vec<ChatMessage>,
    tools: Vec<ToolSpec>,
    executor: impl ToolExecutor + 'static,
) -> AgentRun {
    run_agent_with(
        shared_transport(),
        config,
        system_prompt,
        history,
        tools,
        Arc::new(executor),
    )
}

pub fn run_agent_with(
    transport: Arc<dyn Transport>,
    config: AgentConfig,
    system_prompt: impl Into<String>,
    history: Vec<ChatMessage>,
    tools: Vec<ToolSpec>,
    executor: Arc<dyn ToolExecutor>,
) -> AgentRun {
    let cancel = CancelToken::new();
    let (decision_sender, decisions) = mpsc::unbounded_channel();
    let (event_sender, receiver) = unbounded();
    let driver = driver::Driver {
        transport,
        config,
        system: system_prompt.into(),
        messages: history,
        tools,
        executor,
        cancel: cancel.clone(),
        decisions,
        sink: EventSink::new(event_sender),
    };
    AgentRun {
        handle: AgentHandle {
            cancel,
            decisions: decision_sender,
        },
        events: AgentEventStream {
            driver: Some(driver.run().boxed()),
            receiver,
        },
    }
}
