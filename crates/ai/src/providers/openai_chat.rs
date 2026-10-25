use serde_json::{Map, Value, json};

use super::{
    Prompt, ProviderEvent, StreamParser, generated_call_id, joined_text, parse_arguments, str_at,
    u64_at,
};
use crate::config::{AiConfig, Provider};
use crate::decode::SseDecoder;
use crate::error::AiError;
use crate::event::StopReason;
use crate::message::{ChatMessage, ContentBlock, Role};
use crate::reasoning::{Piece, ReasoningSplitter};

pub(super) fn body(config: &AiConfig, prompt: &Prompt<'_>) -> Value {
    let mut body = Map::new();
    body.insert(String::from("model"), json!(config.model.trim()));
    body.insert(String::from("messages"), Value::Array(messages(prompt)));
    body.insert(String::from("stream"), json!(true));
    if config.stream_usage {
        body.insert(
            String::from("stream_options"),
            json!({"include_usage": true}),
        );
    }
    if !prompt.tools.is_empty() {
        body.insert(String::from("tools"), Value::Array(tools(prompt)));
    }
    if let Some(temperature) = config.temperature {
        body.insert(String::from("temperature"), json!(temperature));
    }
    let tokens_key = match config.provider {
        Provider::OpenAi | Provider::Groq => "max_completion_tokens",
        _ => "max_tokens",
    };
    body.insert(String::from(tokens_key), json!(config.max_output_tokens));
    if config.reasoning.is_enabled() {
        let effort = config.reasoning.as_str();
        match config.provider {
            Provider::OpenRouter => {
                body.insert(String::from("reasoning"), json!({"effort": effort}));
            }
            _ => {
                body.insert(String::from("reasoning_effort"), json!(effort));
            }
        }
    }
    Value::Object(body)
}

pub(super) fn tools(prompt: &Prompt<'_>) -> Vec<Value> {
    prompt
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                }
            })
        })
        .collect()
}

fn messages(prompt: &Prompt<'_>) -> Vec<Value> {
    let mut output = Vec::new();
    if !prompt.system.trim().is_empty() {
        output.push(json!({"role": "system", "content": prompt.system}));
    }
    for message in prompt.messages {
        match message.role {
            Role::User => user_messages(message, &mut output),
            Role::Assistant => {
                if let Some(value) = assistant_message(message) {
                    output.push(value);
                }
            }
        }
    }
    output
}

fn user_messages(message: &ChatMessage, output: &mut Vec<Value>) {
    for block in &message.content {
        if let ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
        } = block
        {
            let content = if *is_error {
                format!("Error: {content}")
            } else {
                content.clone()
            };
            output.push(json!({"role": "tool", "tool_call_id": tool_use_id, "content": content}));
        }
    }
    let text = joined_text(&message.content);
    if !text.is_empty() {
        output.push(json!({"role": "user", "content": text}));
    }
}

fn assistant_message(message: &ChatMessage) -> Option<Value> {
    let text = joined_text(&message.content);
    let calls = message
        .tool_uses()
        .map(|(id, name, arguments)| {
            json!({
                "id": id,
                "type": "function",
                "function": {"name": name, "arguments": arguments.to_string()},
            })
        })
        .collect::<Vec<_>>();
    if text.is_empty() && calls.is_empty() {
        return None;
    }
    let mut value = json!({
        "role": "assistant",
        "content": if text.is_empty() { Value::Null } else { Value::String(text) },
    });
    if !calls.is_empty() {
        value["tool_calls"] = Value::Array(calls);
    }
    Some(value)
}

#[derive(Debug)]
struct PendingCall {
    index: u64,
    id: String,
    name: String,
    arguments: String,
    started: bool,
}

#[derive(Default)]
pub(super) struct Parser {
    decoder: SseDecoder,
    splitter: ReasoningSplitter,
    calls: Vec<PendingCall>,
}

impl Parser {
    fn event(&mut self, data: &str, out: &mut Vec<ProviderEvent>) {
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            return;
        }
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            return;
        };
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
            out.push(ProviderEvent::Error(provider_error(error)));
            return;
        }
        if let Some(usage) = value.get("usage").filter(|usage| usage.is_object()) {
            out.push(ProviderEvent::Usage {
                input: u64_at(usage, "/prompt_tokens"),
                output: u64_at(usage, "/completion_tokens"),
            });
        }
        let Some(choice) = value.pointer("/choices/0") else {
            return;
        };
        if let Some(delta) = choice.get("delta") {
            self.delta(delta, out);
        }
        if let Some(reason) = str_at(choice, "/finish_reason") {
            self.flush_text(out);
            self.flush_calls(out);
            out.push(ProviderEvent::Stop(StopReason::from_openai(reason)));
        }
    }

    fn delta(&mut self, delta: &Value, out: &mut Vec<ProviderEvent>) {
        for pointer in ["/reasoning_content", "/reasoning"] {
            if let Some(text) = str_at(delta, pointer).filter(|text| !text.is_empty()) {
                out.push(ProviderEvent::Reasoning(text.to_string()));
                break;
            }
        }
        if let Some(text) = str_at(delta, "/content").filter(|text| !text.is_empty()) {
            for piece in self.splitter.push(text) {
                out.push(piece_event(piece));
            }
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for (position, call) in calls.iter().enumerate() {
                self.tool_delta(position as u64, call, out);
            }
        }
    }

    fn tool_delta(&mut self, position: u64, call: &Value, out: &mut Vec<ProviderEvent>) {
        let index = u64_at(call, "/index").unwrap_or(position);
        let id = str_at(call, "/id").filter(|id| !id.is_empty());
        let name = str_at(call, "/function/name").unwrap_or_default();
        let arguments = str_at(call, "/function/arguments").unwrap_or_default();
        let existing = self
            .calls
            .iter()
            .rposition(|pending| pending.index == index && id.is_none_or(|id| pending.id == id));
        let slot = match existing {
            Some(slot) => slot,
            None => {
                self.calls.push(PendingCall {
                    index,
                    id: id.map(str::to_string).unwrap_or_else(generated_call_id),
                    name: String::new(),
                    arguments: String::new(),
                    started: false,
                });
                self.calls.len() - 1
            }
        };
        let pending = &mut self.calls[slot];
        if pending.name.is_empty() && !name.is_empty() {
            pending.name = name.to_string();
        }
        pending.arguments.push_str(arguments);
        if !pending.started && !pending.name.is_empty() {
            pending.started = true;
            out.push(ProviderEvent::ToolStart {
                id: pending.id.clone(),
                name: pending.name.clone(),
            });
            if !pending.arguments.is_empty() {
                out.push(ProviderEvent::ToolArgs {
                    id: pending.id.clone(),
                    json: pending.arguments.clone(),
                });
            }
        } else if pending.started && !arguments.is_empty() {
            out.push(ProviderEvent::ToolArgs {
                id: pending.id.clone(),
                json: arguments.to_string(),
            });
        }
    }

    fn flush_text(&mut self, out: &mut Vec<ProviderEvent>) {
        for piece in self.splitter.flush() {
            out.push(piece_event(piece));
        }
    }

    fn flush_calls(&mut self, out: &mut Vec<ProviderEvent>) {
        for call in self.calls.drain(..) {
            if call.name.is_empty() {
                continue;
            }
            out.push(ProviderEvent::ToolReady {
                arguments: parse_arguments(&call.arguments),
                id: call.id,
                name: call.name,
            });
        }
    }
}

pub(super) fn piece_event(piece: Piece) -> ProviderEvent {
    match piece {
        Piece::Text(text) => ProviderEvent::Text(text),
        Piece::Reasoning(text) => ProviderEvent::Reasoning(text),
    }
}

pub(super) fn provider_error(error: &Value) -> AiError {
    if let Some(message) = error.as_str() {
        return AiError::Provider {
            code: String::new(),
            message: message.to_string(),
        };
    }
    let code = error
        .get("code")
        .map(|code| match code {
            Value::String(text) => text.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        })
        .filter(|code| !code.is_empty())
        .or_else(|| str_at(error, "/type").map(str::to_string))
        .unwrap_or_default();
    AiError::Provider {
        code,
        message: str_at(error, "/message")
            .unwrap_or("unknown error")
            .to_string(),
    }
}

impl StreamParser for Parser {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<ProviderEvent>, AiError> {
        let mut out = Vec::new();
        for event in self.decoder.push(bytes)? {
            self.event(&event.data, &mut out);
        }
        Ok(out)
    }

    fn finish(&mut self) -> Vec<ProviderEvent> {
        let mut out = Vec::new();
        for event in self.decoder.finish() {
            self.event(&event.data, &mut out);
        }
        self.flush_text(&mut out);
        self.flush_calls(&mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::{build_request, collect, collect_chunked};
    use super::*;
    use crate::config::ReasoningEffort;
    use crate::endpoint::resolve_endpoint;
    use crate::tool::ToolSpec;

    const STREAM: &str = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n",
        ": OPENROUTER PROCESSING\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"need rows\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Checking\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"type\":\"function\",\"function\":{\"name\":\"run_query\",\"arguments\":\"\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"sql\\\": \\\"SELE\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"CT 1\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"call_b\",\"function\":{\"name\":\"list_tables\",\"arguments\":\"{}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":30}}\n\n",
        "data: [DONE]\n\n",
    );

    fn expected() -> Vec<ProviderEvent> {
        vec![
            ProviderEvent::Reasoning(String::from("need rows")),
            ProviderEvent::Text(String::from("Checking")),
            ProviderEvent::ToolStart {
                id: String::from("call_a"),
                name: String::from("run_query"),
            },
            ProviderEvent::ToolArgs {
                id: String::from("call_a"),
                json: String::from("{\"sql\": \"SELE"),
            },
            ProviderEvent::ToolArgs {
                id: String::from("call_a"),
                json: String::from("CT 1\"}"),
            },
            ProviderEvent::ToolStart {
                id: String::from("call_b"),
                name: String::from("list_tables"),
            },
            ProviderEvent::ToolArgs {
                id: String::from("call_b"),
                json: String::from("{}"),
            },
            ProviderEvent::ToolReady {
                id: String::from("call_a"),
                name: String::from("run_query"),
                arguments: json!({"sql": "SELECT 1"}),
            },
            ProviderEvent::ToolReady {
                id: String::from("call_b"),
                name: String::from("list_tables"),
                arguments: json!({}),
            },
            ProviderEvent::Stop(StopReason::ToolUse),
            ProviderEvent::Usage {
                input: Some(120),
                output: Some(30),
            },
        ]
    }

    #[test]
    fn parses_parallel_tool_call_deltas() {
        assert_eq!(collect(&mut Parser::default(), &[STREAM]), expected());
    }

    #[test]
    fn parses_identically_across_any_chunking() {
        for size in [1, 2, 5, 13, 100] {
            assert_eq!(
                collect_chunked(&mut Parser::default(), STREAM, size),
                expected(),
                "chunk size {size}"
            );
        }
    }

    #[test]
    fn think_tags_in_content_become_reasoning() {
        let events = collect(
            &mut Parser::default(),
            &[
                "data: {\"choices\":[{\"delta\":{\"content\":\"<thi\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"nk>hmm</think>Hi\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            ],
        );
        assert_eq!(
            events,
            vec![
                ProviderEvent::Reasoning(String::from("hmm")),
                ProviderEvent::Text(String::from("Hi")),
                ProviderEvent::Stop(StopReason::EndTurn),
            ]
        );
    }

    #[test]
    fn calls_reusing_index_zero_with_new_ids_stay_separate() {
        let events = collect(
            &mut Parser::default(),
            &[
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"list_tables\",\"arguments\":\"{}\"}}]}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"b\",\"function\":{\"name\":\"list_connections\",\"arguments\":\"{}\"}}]}}]}\n\n",
            ],
        );
        let ready = events
            .iter()
            .filter_map(|event| match event {
                ProviderEvent::ToolReady { id, name, .. } => Some((id.as_str(), name.as_str())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(ready, vec![("a", "list_tables"), ("b", "list_connections")]);
    }

    #[test]
    fn missing_ids_are_generated_and_stream_end_flushes_calls() {
        let events = collect(
            &mut Parser::default(),
            &[
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"function\":{\"name\":\"list_tables\",\"arguments\":\"{\\\"schema\\\":\\\"public\\\"}\"}}]}}]}\n",
            ],
        );
        match events.last() {
            Some(ProviderEvent::ToolReady { id, arguments, .. }) => {
                assert!(id.starts_with("call_cryo_"));
                assert_eq!(arguments, &json!({"schema": "public"}));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn in_stream_errors_are_reported() {
        let events = collect(
            &mut Parser::default(),
            &["data: {\"error\":{\"message\":\"Rate limit reached\",\"code\":429}}\n\n"],
        );
        assert_eq!(
            events,
            vec![ProviderEvent::Error(AiError::Provider {
                code: String::from("429"),
                message: String::from("Rate limit reached")
            })]
        );
    }

    #[test]
    fn serializes_tool_conversations_in_chat_completions_format() {
        let config = AiConfig::new(Provider::OpenAi, "gpt-5").with_api_key("sk");
        let endpoint = resolve_endpoint(&config).unwrap();
        let history = vec![
            ChatMessage::user("count users"),
            ChatMessage::new(
                Role::Assistant,
                vec![
                    ContentBlock::Reasoning {
                        text: String::from("hidden"),
                        signature: None,
                    },
                    ContentBlock::ToolUse {
                        id: String::from("call_a"),
                        name: String::from("run_query"),
                        arguments: json!({"sql": "SELECT 1"}),
                    },
                ],
            ),
            ChatMessage::tool_results(vec![
                ContentBlock::tool_result("call_a", "1", false),
                ContentBlock::tool_result("call_b", "denied", true),
            ]),
        ];
        let tools = vec![ToolSpec::new("run_query", "Run", json!({"type": "object"}))];
        let request = build_request(&config, &endpoint, "sys", &history, &tools);
        assert!(
            request
                .headers
                .contains(&(String::from("authorization"), String::from("Bearer sk")))
        );
        assert_eq!(
            request.body,
            json!({
                "model": "gpt-5",
                "messages": [
                    {"role": "system", "content": "sys"},
                    {"role": "user", "content": "count users"},
                    {"role": "assistant", "content": null, "tool_calls": [
                        {"id": "call_a", "type": "function", "function": {"name": "run_query", "arguments": "{\"sql\":\"SELECT 1\"}"}}
                    ]},
                    {"role": "tool", "tool_call_id": "call_a", "content": "1"},
                    {"role": "tool", "tool_call_id": "call_b", "content": "Error: denied"}
                ],
                "stream": true,
                "stream_options": {"include_usage": true},
                "tools": [{"type": "function", "function": {"name": "run_query", "description": "Run", "parameters": {"type": "object"}}}],
                "max_completion_tokens": 4096
            })
        );
    }

    #[test]
    fn compatible_servers_get_max_tokens_and_provider_reasoning_fields() {
        let mut config = AiConfig::new(Provider::OpenRouter, "openai/gpt-5").with_api_key("k");
        config.reasoning = ReasoningEffort::High;
        config.temperature = Some(0.1);
        let endpoint = resolve_endpoint(&config).unwrap();
        let request = build_request(&config, &endpoint, "", &[ChatMessage::user("hi")], &[]);
        assert_eq!(request.body["max_tokens"], json!(4096));
        assert_eq!(request.body["reasoning"], json!({"effort": "high"}));
        assert!(request.body.get("tools").is_none());
        assert!(request.headers.iter().any(|(name, _)| name == "x-title"));

        let config = AiConfig::new(Provider::LmStudio, "local");
        let endpoint = resolve_endpoint(&config).unwrap();
        let request = build_request(&config, &endpoint, "", &[ChatMessage::user("hi")], &[]);
        assert!(
            !request
                .headers
                .iter()
                .any(|(name, _)| name == "authorization")
        );
        assert_eq!(request.url, "http://localhost:1234/v1/chat/completions");
    }
}
