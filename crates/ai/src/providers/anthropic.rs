use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{
    Prompt, ProviderEvent, StreamParser, object_arguments, parse_arguments, str_at, u64_at,
};
use crate::config::AiConfig;
use crate::decode::SseDecoder;
use crate::error::AiError;
use crate::event::StopReason;
use crate::message::{ChatMessage, ContentBlock, Role};

pub(crate) const API_VERSION: &str = "2023-06-01";
const THINKING_HEADROOM: u32 = 2_048;

pub(super) fn headers(config: &AiConfig) -> Vec<(String, String)> {
    let mut headers = vec![
        (String::from("anthropic-version"), String::from(API_VERSION)),
        (String::from("accept"), String::from("text/event-stream")),
    ];
    let key = config.api_key.trim();
    if !key.is_empty() {
        headers.push((String::from("x-api-key"), key.to_string()));
    }
    headers
}

pub(super) fn body(config: &AiConfig, prompt: &Prompt<'_>) -> Value {
    let budget = config.reasoning.anthropic_budget();
    let max_tokens = match budget {
        Some(budget) => config.max_output_tokens.max(budget + THINKING_HEADROOM),
        None => config.max_output_tokens,
    };
    let mut body = Map::new();
    body.insert(String::from("model"), json!(config.model.trim()));
    body.insert(String::from("max_tokens"), json!(max_tokens));
    body.insert(String::from("stream"), json!(true));
    let cache = config.prompt_caching;
    if !prompt.system.trim().is_empty() {
        let mut block = json!({"type": "text", "text": prompt.system});
        if cache {
            block["cache_control"] = json!({"type": "ephemeral"});
        }
        body.insert(String::from("system"), json!([block]));
    }
    body.insert(
        String::from("messages"),
        Value::Array(messages(prompt.messages, cache)),
    );
    if !prompt.tools.is_empty() {
        let mut tools = prompt
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "input_schema": tool.parameters,
                })
            })
            .collect::<Vec<_>>();
        if cache && let Some(last) = tools.last_mut() {
            last["cache_control"] = json!({"type": "ephemeral"});
        }
        body.insert(String::from("tools"), Value::Array(tools));
    }
    match budget {
        Some(budget) => {
            body.insert(
                String::from("thinking"),
                json!({"type": "enabled", "budget_tokens": budget}),
            );
        }
        None => {
            if let Some(temperature) = config.temperature {
                body.insert(String::from("temperature"), json!(temperature));
            }
        }
    }
    Value::Object(body)
}

fn messages(history: &[ChatMessage], cache: bool) -> Vec<Value> {
    let mut output: Vec<(Role, Vec<Value>)> = Vec::new();
    for message in history {
        let blocks = message.content.iter().filter_map(block).collect::<Vec<_>>();
        if blocks.is_empty() {
            continue;
        }
        match output.last_mut() {
            Some((role, existing)) if *role == message.role => existing.extend(blocks),
            _ => output.push((message.role, blocks)),
        }
    }
    if cache
        && let Some((_, blocks)) = output.last_mut()
        && let Some(last) = blocks.iter_mut().rev().find(|block| {
            !matches!(
                block["type"].as_str(),
                Some("thinking" | "redacted_thinking")
            )
        })
    {
        last["cache_control"] = json!({"type": "ephemeral"});
    }
    output
        .into_iter()
        .map(|(role, content)| {
            json!({
                "role": match role {
                    Role::User => "user",
                    Role::Assistant => "assistant",
                },
                "content": content,
            })
        })
        .collect()
}

fn block(block: &ContentBlock) -> Option<Value> {
    match block {
        ContentBlock::Text { text } if text.trim().is_empty() => None,
        ContentBlock::Text { text } => Some(json!({"type": "text", "text": text})),
        ContentBlock::Reasoning {
            text,
            signature: Some(signature),
        } if !signature.is_empty() => Some(json!({
            "type": "thinking",
            "thinking": text,
            "signature": signature,
        })),
        ContentBlock::Reasoning { .. } => None,
        ContentBlock::RedactedReasoning { data } => {
            Some(json!({"type": "redacted_thinking", "data": data}))
        }
        ContentBlock::ToolUse {
            id,
            name,
            arguments,
        } => Some(json!({
            "type": "tool_use",
            "id": id,
            "name": name,
            "input": object_arguments(arguments),
        })),
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => {
            let mut value = json!({
                "type": "tool_result",
                "tool_use_id": tool_use_id,
                "content": content,
            });
            if *is_error {
                value["is_error"] = json!(true);
            }
            Some(value)
        }
    }
}

#[derive(Debug)]
enum Block {
    Text,
    Thinking,
    ToolUse {
        id: String,
        name: String,
        json: String,
    },
    Other,
}

#[derive(Default)]
pub(super) struct Parser {
    decoder: SseDecoder,
    blocks: HashMap<u64, Block>,
}

impl Parser {
    fn event(&mut self, data: &str, out: &mut Vec<ProviderEvent>) {
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            return;
        };
        match str_at(&value, "/type").unwrap_or_default() {
            "message_start" => {
                let usage = value.pointer("/message/usage");
                if let Some(usage) = usage {
                    out.push(ProviderEvent::Usage {
                        input: input_tokens(usage),
                        output: u64_at(usage, "/output_tokens"),
                    });
                }
            }
            "content_block_start" => self.start(&value, out),
            "content_block_delta" => self.delta(&value, out),
            "content_block_stop" => {
                let index = u64_at(&value, "/index").unwrap_or_default();
                if let Some(Block::ToolUse { id, name, json }) = self.blocks.remove(&index) {
                    out.push(ProviderEvent::ToolReady {
                        id,
                        name,
                        arguments: parse_arguments(&json),
                    });
                }
            }
            "message_delta" => {
                if let Some(reason) = str_at(&value, "/delta/stop_reason") {
                    out.push(ProviderEvent::Stop(StopReason::from_anthropic(reason)));
                }
                if let Some(usage) = value.get("usage") {
                    out.push(ProviderEvent::Usage {
                        input: input_tokens(usage),
                        output: u64_at(usage, "/output_tokens"),
                    });
                }
            }
            "error" => out.push(ProviderEvent::Error(AiError::Provider {
                code: str_at(&value, "/error/type")
                    .unwrap_or_default()
                    .to_string(),
                message: str_at(&value, "/error/message")
                    .unwrap_or("unknown error")
                    .to_string(),
            })),
            _ => {}
        }
    }

    fn start(&mut self, value: &Value, out: &mut Vec<ProviderEvent>) {
        let index = u64_at(value, "/index").unwrap_or_default();
        let Some(block) = value.get("content_block") else {
            return;
        };
        let kind = str_at(block, "/type").unwrap_or_default();
        let state = match kind {
            "text" => {
                if let Some(text) = str_at(block, "/text").filter(|text| !text.is_empty()) {
                    out.push(ProviderEvent::Text(text.to_string()));
                }
                Block::Text
            }
            "thinking" => {
                if let Some(text) = str_at(block, "/thinking").filter(|text| !text.is_empty()) {
                    out.push(ProviderEvent::Reasoning(text.to_string()));
                }
                Block::Thinking
            }
            "redacted_thinking" => {
                if let Some(data) = str_at(block, "/data") {
                    out.push(ProviderEvent::RedactedReasoning(data.to_string()));
                }
                Block::Other
            }
            "tool_use" | "server_tool_use" => {
                let id = str_at(block, "/id").unwrap_or_default().to_string();
                let name = str_at(block, "/name").unwrap_or_default().to_string();
                let initial = block
                    .get("input")
                    .filter(|input| input.as_object().is_some_and(|map| !map.is_empty()))
                    .map(Value::to_string)
                    .unwrap_or_default();
                out.push(ProviderEvent::ToolStart {
                    id: id.clone(),
                    name: name.clone(),
                });
                Block::ToolUse {
                    id,
                    name,
                    json: initial,
                }
            }
            _ => Block::Other,
        };
        self.blocks.insert(index, state);
    }

    fn delta(&mut self, value: &Value, out: &mut Vec<ProviderEvent>) {
        let index = u64_at(value, "/index").unwrap_or_default();
        let Some(delta) = value.get("delta") else {
            return;
        };
        match str_at(delta, "/type").unwrap_or_default() {
            "text_delta" => {
                if let Some(text) = str_at(delta, "/text").filter(|text| !text.is_empty()) {
                    out.push(ProviderEvent::Text(text.to_string()));
                }
            }
            "thinking_delta" => {
                if let Some(text) = str_at(delta, "/thinking").filter(|text| !text.is_empty()) {
                    out.push(ProviderEvent::Reasoning(text.to_string()));
                }
            }
            "signature_delta" => {
                if let Some(signature) = str_at(delta, "/signature") {
                    out.push(ProviderEvent::ReasoningSignature(signature.to_string()));
                }
            }
            "input_json_delta" => {
                let Some(partial) = str_at(delta, "/partial_json").filter(|text| !text.is_empty())
                else {
                    return;
                };
                if let Some(Block::ToolUse { id, json, .. }) = self.blocks.get_mut(&index) {
                    json.push_str(partial);
                    out.push(ProviderEvent::ToolArgs {
                        id: id.clone(),
                        json: partial.to_string(),
                    });
                }
            }
            _ => {}
        }
    }
}

fn input_tokens(usage: &Value) -> Option<u64> {
    let base = u64_at(usage, "/input_tokens")?;
    let cached = u64_at(usage, "/cache_read_input_tokens").unwrap_or_default()
        + u64_at(usage, "/cache_creation_input_tokens").unwrap_or_default();
    Some(base + cached)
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
        let mut pending = self.blocks.drain().collect::<Vec<_>>();
        pending.sort_by_key(|(index, _)| *index);
        for (_, block) in pending {
            if let Block::ToolUse { id, name, json } = block {
                out.push(ProviderEvent::ToolReady {
                    id,
                    name,
                    arguments: parse_arguments(&json),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::{build_request, collect, collect_chunked};
    use super::*;
    use crate::config::{Provider, ReasoningEffort};
    use crate::endpoint::resolve_endpoint;
    use crate::tool::ToolSpec;

    const STREAM: &str = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":10,\"cache_read_input_tokens\":5,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"check schema\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Let me look.\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "event: ping\ndata: {\"type\":\"ping\"}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"describe_table\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"table\\\":\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"users\\\"}\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":2}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":42}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );

    fn expected() -> Vec<ProviderEvent> {
        vec![
            ProviderEvent::Usage {
                input: Some(15),
                output: Some(1),
            },
            ProviderEvent::Reasoning(String::from("check schema")),
            ProviderEvent::ReasoningSignature(String::from("sig")),
            ProviderEvent::Text(String::from("Let me look.")),
            ProviderEvent::ToolStart {
                id: String::from("toolu_1"),
                name: String::from("describe_table"),
            },
            ProviderEvent::ToolArgs {
                id: String::from("toolu_1"),
                json: String::from("{\"table\":"),
            },
            ProviderEvent::ToolArgs {
                id: String::from("toolu_1"),
                json: String::from("\"users\"}"),
            },
            ProviderEvent::ToolReady {
                id: String::from("toolu_1"),
                name: String::from("describe_table"),
                arguments: json!({"table": "users"}),
            },
            ProviderEvent::Stop(StopReason::ToolUse),
            ProviderEvent::Usage {
                input: None,
                output: Some(42),
            },
        ]
    }

    #[test]
    fn parses_a_full_tool_use_stream() {
        assert_eq!(collect(&mut Parser::default(), &[STREAM]), expected());
    }

    #[test]
    fn parses_identically_when_split_into_tiny_chunks() {
        for size in [1, 3, 7, 64] {
            assert_eq!(
                collect_chunked(&mut Parser::default(), STREAM, size),
                expected(),
                "chunk size {size}"
            );
        }
    }

    #[test]
    fn stream_errors_become_provider_errors() {
        let events = collect(
            &mut Parser::default(),
            &[
                "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n",
            ],
        );
        assert_eq!(
            events,
            vec![ProviderEvent::Error(AiError::Provider {
                code: String::from("overloaded_error"),
                message: String::from("Overloaded"),
            })]
        );
    }

    #[test]
    fn truncated_tool_use_is_still_reported_on_finish() {
        let events = collect(
            &mut Parser::default(),
            &[
                "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t\",\"name\":\"list_tables\",\"input\":{}}}\n\n",
            ],
        );
        assert_eq!(
            events.last(),
            Some(&ProviderEvent::ToolReady {
                id: String::from("t"),
                name: String::from("list_tables"),
                arguments: json!({})
            })
        );
    }

    fn config() -> AiConfig {
        AiConfig::new(Provider::Anthropic, "claude-sonnet-4-5").with_api_key("key")
    }

    fn conversation() -> Vec<ChatMessage> {
        vec![
            ChatMessage::user("How many users?"),
            ChatMessage::new(
                Role::Assistant,
                vec![
                    ContentBlock::Reasoning {
                        text: String::from("think"),
                        signature: Some(String::from("sig")),
                    },
                    ContentBlock::Reasoning {
                        text: String::from("unsigned"),
                        signature: None,
                    },
                    ContentBlock::text(""),
                    ContentBlock::ToolUse {
                        id: String::from("toolu_1"),
                        name: String::from("run_query"),
                        arguments: json!({"sql": "SELECT count(*) FROM users"}),
                    },
                ],
            ),
            ChatMessage::tool_results(vec![ContentBlock::tool_result(
                "toolu_1",
                "count\n42",
                false,
            )]),
            ChatMessage::user("thanks"),
        ]
    }

    #[test]
    fn serializes_messages_with_tool_blocks_and_caching() {
        let config = config();
        let endpoint = resolve_endpoint(&config).unwrap();
        let tools = vec![ToolSpec::new(
            "run_query",
            "Run SQL",
            json!({"type": "object"}),
        )];
        let request = build_request(
            &config,
            &endpoint,
            "You are Cryo AI.",
            &conversation(),
            &tools,
        );
        assert_eq!(request.url, "https://api.anthropic.com/v1/messages");
        assert!(
            request
                .headers
                .contains(&(String::from("x-api-key"), String::from("key")))
        );
        assert!(
            request
                .headers
                .contains(&(String::from("anthropic-version"), String::from(API_VERSION)))
        );
        assert_eq!(
            request.body,
            json!({
                "model": "claude-sonnet-4-5",
                "max_tokens": 4096,
                "stream": true,
                "system": [{"type": "text", "text": "You are Cryo AI.", "cache_control": {"type": "ephemeral"}}],
                "messages": [
                    {"role": "user", "content": [{"type": "text", "text": "How many users?"}]},
                    {"role": "assistant", "content": [
                        {"type": "thinking", "thinking": "think", "signature": "sig"},
                        {"type": "tool_use", "id": "toolu_1", "name": "run_query", "input": {"sql": "SELECT count(*) FROM users"}}
                    ]},
                    {"role": "user", "content": [
                        {"type": "tool_result", "tool_use_id": "toolu_1", "content": "count\n42"},
                        {"type": "text", "text": "thanks", "cache_control": {"type": "ephemeral"}}
                    ]}
                ],
                "tools": [{"name": "run_query", "description": "Run SQL", "input_schema": {"type": "object"}, "cache_control": {"type": "ephemeral"}}]
            })
        );
    }

    #[test]
    fn thinking_raises_max_tokens_and_drops_temperature() {
        let mut config = config();
        config.reasoning = ReasoningEffort::Medium;
        config.temperature = Some(0.2);
        config.prompt_caching = false;
        let endpoint = resolve_endpoint(&config).unwrap();
        let request = build_request(&config, &endpoint, "", &[ChatMessage::user("hi")], &[]);
        assert_eq!(
            request.body["thinking"],
            json!({"type": "enabled", "budget_tokens": 8192})
        );
        assert_eq!(request.body["max_tokens"], json!(8192 + 2048));
        assert!(request.body.get("temperature").is_none());
        assert!(request.body.get("system").is_none());
        assert!(request.body.get("tools").is_none());
    }

    #[test]
    fn error_flags_are_sent_for_failed_tools() {
        let value = block(&ContentBlock::tool_result("t", "boom", true)).unwrap();
        assert_eq!(value["is_error"], json!(true));
    }
}
