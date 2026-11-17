mod anthropic;
mod ollama;
mod openai_chat;
mod openai_responses;

pub(crate) use anthropic::API_VERSION as ANTHROPIC_API_VERSION;

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::config::{AiConfig, WireFormat};
use crate::endpoint::Endpoint;
use crate::error::AiError;
use crate::event::StopReason;
use crate::message::{ChatMessage, ContentBlock};
use crate::tool::ToolSpec;
use crate::transport::HttpRequest;

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum ProviderEvent {
    Text(String),
    Reasoning(String),
    ReasoningSignature(String),
    RedactedReasoning(String),
    ToolStart {
        id: String,
        name: String,
    },
    ToolArgs {
        id: String,
        json: String,
    },
    ToolReady {
        id: String,
        name: String,
        arguments: Value,
    },
    Usage {
        input: Option<u64>,
        output: Option<u64>,
    },
    Stop(StopReason),
    Error(AiError),
}

pub(crate) trait StreamParser: Send {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<ProviderEvent>, AiError>;
    fn finish(&mut self) -> Vec<ProviderEvent>;
}

pub use ollama::OLLAMA_MAX_CONTEXT;

pub(crate) struct Prompt<'a> {
    pub(crate) system: &'a str,
    pub(crate) messages: &'a [ChatMessage],
    pub(crate) tools: &'a [ToolSpec],
}

pub fn build_request(
    config: &AiConfig,
    endpoint: &Endpoint,
    system: &str,
    messages: &[ChatMessage],
    tools: &[ToolSpec],
) -> HttpRequest {
    let prompt = Prompt {
        system,
        messages,
        tools,
    };
    let (body, mut headers) = match endpoint.wire {
        WireFormat::AnthropicMessages => {
            (anthropic::body(config, &prompt), anthropic::headers(config))
        }
        WireFormat::OpenAiChat => (openai_chat::body(config, &prompt), bearer_headers(config)),
        WireFormat::OpenAiResponses => (
            openai_responses::body(config, &prompt),
            bearer_headers(config),
        ),
        WireFormat::OllamaChat => (ollama::body(config, &prompt), bearer_headers(config)),
    };
    headers.extend(config.extra_headers.iter().cloned());
    HttpRequest {
        url: endpoint.url.clone(),
        headers,
        body,
    }
}

pub(crate) fn parser_for(wire: WireFormat) -> Box<dyn StreamParser> {
    match wire {
        WireFormat::AnthropicMessages => Box::<anthropic::Parser>::default(),
        WireFormat::OpenAiChat => Box::<openai_chat::Parser>::default(),
        WireFormat::OpenAiResponses => Box::<openai_responses::Parser>::default(),
        WireFormat::OllamaChat => Box::<ollama::Parser>::default(),
    }
}

fn bearer_headers(config: &AiConfig) -> Vec<(String, String)> {
    let mut headers = vec![(
        String::from("accept"),
        String::from("text/event-stream, application/x-ndjson"),
    )];
    let key = config.api_key.trim();
    if !key.is_empty() {
        headers.push((String::from("authorization"), format!("Bearer {key}")));
    }
    if config.provider == crate::config::Provider::OpenRouter {
        headers.push((String::from("x-title"), String::from("Cryo")));
    }
    headers
}

pub(crate) fn parse_arguments(raw: &str) -> Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Value::Object(Default::default());
    }
    serde_json::from_str(trimmed).unwrap_or_else(|_| Value::String(raw.to_string()))
}

pub(crate) fn generated_call_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("call_cryo_{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

pub(crate) fn joined_text(blocks: &[ContentBlock]) -> String {
    let mut text = String::new();
    for block in blocks {
        if let ContentBlock::Text { text: part } = block {
            if part.trim().is_empty() {
                continue;
            }
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(part);
        }
    }
    text
}

pub(crate) fn object_arguments(arguments: &Value) -> Value {
    if arguments.is_object() {
        arguments.clone()
    } else {
        Value::Object(Default::default())
    }
}

pub(crate) fn str_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

pub(crate) fn u64_at(value: &Value, pointer: &str) -> Option<u64> {
    value.pointer(pointer).and_then(Value::as_u64)
}

#[cfg(test)]
pub(crate) fn collect(parser: &mut dyn StreamParser, chunks: &[&str]) -> Vec<ProviderEvent> {
    let mut events = Vec::new();
    for chunk in chunks {
        events.extend(parser.push(chunk.as_bytes()).unwrap());
    }
    events.extend(parser.finish());
    events
}

#[cfg(test)]
pub(crate) fn collect_chunked(
    parser: &mut dyn StreamParser,
    text: &str,
    size: usize,
) -> Vec<ProviderEvent> {
    let mut events = Vec::new();
    for chunk in text.as_bytes().chunks(size) {
        events.extend(parser.push(chunk).unwrap());
    }
    events.extend(parser.finish());
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn arguments_parse_leniently() {
        assert_eq!(parse_arguments(""), json!({}));
        assert_eq!(parse_arguments(" {\"a\":1} "), json!({"a": 1}));
        assert_eq!(parse_arguments("{\"a\":"), json!("{\"a\":"));
    }

    #[test]
    fn generated_ids_are_unique() {
        assert_ne!(generated_call_id(), generated_call_id());
    }
}
