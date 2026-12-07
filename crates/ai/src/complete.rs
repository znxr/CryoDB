use std::sync::Arc;

use futures::StreamExt;

use crate::agent::{AgentConfig, AgentRun, run_agent_with};
use crate::config::AiConfig;
use crate::error::AiError;
use crate::event::AgentEvent;
use crate::message::ChatMessage;
use crate::tool::NoTools;
use crate::transport::{Transport, shared_transport};

pub fn stream_chat(
    config: AiConfig,
    system_prompt: impl Into<String>,
    history: Vec<ChatMessage>,
) -> AgentRun {
    stream_chat_with(shared_transport(), config, system_prompt, history)
}

pub fn stream_chat_with(
    transport: Arc<dyn Transport>,
    config: AiConfig,
    system_prompt: impl Into<String>,
    history: Vec<ChatMessage>,
) -> AgentRun {
    let config = AgentConfig {
        max_steps: 1,
        ..AgentConfig::from(config)
    };
    run_agent_with(
        transport,
        config,
        system_prompt,
        history,
        Vec::new(),
        Arc::new(NoTools),
    )
}

pub async fn complete_text(
    config: &AiConfig,
    system_prompt: &str,
    history: Vec<ChatMessage>,
) -> Result<String, AiError> {
    complete_text_with(shared_transport(), config, system_prompt, history).await
}

pub async fn complete_text_with(
    transport: Arc<dyn Transport>,
    config: &AiConfig,
    system_prompt: &str,
    history: Vec<ChatMessage>,
) -> Result<String, AiError> {
    let mut run = stream_chat_with(transport, config.clone(), system_prompt, history);
    let mut text = String::new();
    let mut failure = None;
    while let Some(event) = run.events.next().await {
        match event {
            AgentEvent::TextDelta(delta) => text.push_str(&delta),
            AgentEvent::Error(error) => failure = Some(error),
            _ => {}
        }
    }
    if let Some(error) = failure {
        return Err(error);
    }
    if text.trim().is_empty() {
        return Err(AiError::EmptyResponse);
    }
    Ok(text)
}
