use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::openai_chat::provider_error;
use super::{Prompt, ProviderEvent, StreamParser, joined_text, parse_arguments, str_at, u64_at};
use crate::config::AiConfig;
use crate::decode::SseDecoder;
use crate::error::AiError;
use crate::event::StopReason;
use crate::message::{ContentBlock, Role};

pub(super) fn body(config: &AiConfig, prompt: &Prompt<'_>) -> Value {
    let mut body = Map::new();
    body.insert(String::from("model"), json!(config.model.trim()));
    if !prompt.system.trim().is_empty() {
        body.insert(String::from("instructions"), json!(prompt.system));
    }
    body.insert(String::from("input"), Value::Array(input(prompt)));
    body.insert(String::from("stream"), json!(true));
    body.insert(String::from("store"), json!(false));
    body.insert(
        String::from("max_output_tokens"),
        json!(config.max_output_tokens),
    );
    if !prompt.tools.is_empty() {
        let tools = prompt
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                    "strict": false,
                })
            })
            .collect();
        body.insert(String::from("tools"), Value::Array(tools));
    }
    if let Some(temperature) = config.temperature {
        body.insert(String::from("temperature"), json!(temperature));
    }
    if config.reasoning.is_enabled() {
        body.insert(
            String::from("reasoning"),
            json!({"effort": config.reasoning.as_str(), "summary": "auto"}),
        );
    }
    Value::Object(body)
}

fn input(prompt: &Prompt<'_>) -> Vec<Value> {
    let mut items = Vec::new();
    for message in prompt.messages {
        let role = match message.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        for block in &message.content {
            if let ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } = block
            {
                let output = if *is_error {
                    format!("Error: {content}")
                } else {
                    content.clone()
                };
                items.push(json!({"type": "function_call_output", "call_id": tool_use_id, "output": output}));
            }
        }
        let text = joined_text(&message.content);
        if !text.is_empty() {
            items.push(json!({"role": role, "content": text}));
        }
        for (id, name, arguments) in message.tool_uses() {
            items.push(json!({
                "type": "function_call",
                "call_id": id,
                "name": name,
                "arguments": arguments.to_string(),
            }));
        }
    }
    items
}

#[derive(Debug)]
struct Call {
    call_id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
pub(super) struct Parser {
    decoder: SseDecoder,
    calls: HashMap<String, Call>,
    saw_call: bool,
}

impl Parser {
    fn event(&mut self, data: &str, out: &mut Vec<ProviderEvent>) {
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            return;
        };
        match str_at(&value, "/type").unwrap_or_default() {
            "response.output_text.delta" | "response.refusal.delta" => {
                if let Some(delta) = str_at(&value, "/delta").filter(|text| !text.is_empty()) {
                    out.push(ProviderEvent::Text(delta.to_string()));
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                if let Some(delta) = str_at(&value, "/delta").filter(|text| !text.is_empty()) {
                    out.push(ProviderEvent::Reasoning(delta.to_string()));
                }
            }
            "response.output_item.added" => self.item_added(&value, out),
            "response.function_call_arguments.delta" => {
                let item = str_at(&value, "/item_id").unwrap_or_default();
                let delta = str_at(&value, "/delta").unwrap_or_default();
                if let Some(call) = self.calls.get_mut(item).filter(|_| !delta.is_empty()) {
                    call.arguments.push_str(delta);
                    out.push(ProviderEvent::ToolArgs {
                        id: call.call_id.clone(),
                        json: delta.to_string(),
                    });
                }
            }
            "response.output_item.done" => self.item_done(&value, out),
            "response.completed" | "response.incomplete" => {
                self.flush(out);
                if let Some(usage) = value.pointer("/response/usage") {
                    out.push(ProviderEvent::Usage {
                        input: u64_at(usage, "/input_tokens"),
                        output: u64_at(usage, "/output_tokens"),
                    });
                }
                let reason = match str_at(&value, "/response/incomplete_details/reason") {
                    Some(reason) => StopReason::from_openai(reason),
                    None if self.saw_call => StopReason::ToolUse,
                    None => StopReason::EndTurn,
                };
                out.push(ProviderEvent::Stop(reason));
            }
            "response.failed" => {
                let error = value
                    .pointer("/response/error")
                    .map(provider_error)
                    .unwrap_or(AiError::Provider {
                        code: String::new(),
                        message: String::from("The response failed."),
                    });
                out.push(ProviderEvent::Error(error));
            }
            "error" => out.push(ProviderEvent::Error(provider_error(
                value.get("error").unwrap_or(&value),
            ))),
            _ => {}
        }
    }

    fn item_added(&mut self, value: &Value, out: &mut Vec<ProviderEvent>) {
        let Some(item) = value.get("item") else {
            return;
        };
        if str_at(item, "/type") != Some("function_call") {
            return;
        }
        let item_id = str_at(item, "/id").unwrap_or_default().to_string();
        let call_id = str_at(item, "/call_id")
            .map(str::to_string)
            .unwrap_or_else(|| item_id.clone());
        let name = str_at(item, "/name").unwrap_or_default().to_string();
        let arguments = str_at(item, "/arguments").unwrap_or_default().to_string();
        self.saw_call = true;
        out.push(ProviderEvent::ToolStart {
            id: call_id.clone(),
            name: name.clone(),
        });
        if !arguments.is_empty() {
            out.push(ProviderEvent::ToolArgs {
                id: call_id.clone(),
                json: arguments.clone(),
            });
        }
        self.calls.insert(
            item_id,
            Call {
                call_id,
                name,
                arguments,
            },
        );
    }

    fn item_done(&mut self, value: &Value, out: &mut Vec<ProviderEvent>) {
        let Some(item) = value.get("item") else {
            return;
        };
        if str_at(item, "/type") != Some("function_call") {
            return;
        }
        let item_id = str_at(item, "/id").unwrap_or_default();
        let Some(call) = self.calls.remove(item_id) else {
            return;
        };
        let arguments = str_at(item, "/arguments")
            .filter(|arguments| !arguments.is_empty())
            .unwrap_or(&call.arguments);
        out.push(ProviderEvent::ToolReady {
            arguments: parse_arguments(arguments),
            id: call.call_id,
            name: call.name,
        });
    }

    fn flush(&mut self, out: &mut Vec<ProviderEvent>) {
        let mut pending = self.calls.drain().map(|(_, call)| call).collect::<Vec<_>>();
        pending.sort_by(|left, right| left.call_id.cmp(&right.call_id));
        for call in pending {
            out.push(ProviderEvent::ToolReady {
                arguments: parse_arguments(&call.arguments),
                id: call.call_id,
                name: call.name,
            });
        }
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
        self.flush(&mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::{build_request, collect, collect_chunked};
    use super::*;
    use crate::config::{Provider, ReasoningEffort, WireFormat};
    use crate::endpoint::resolve_endpoint;
    use crate::message::ChatMessage;
    use crate::tool::ToolSpec;

    const STREAM: &str = concat!(
        "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{}}\n\n",
        "event: response.reasoning_summary_text.delta\ndata: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"Plan\"}\n\n",
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"Sure\"}\n\n",
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"sample_rows\",\"arguments\":\"\"}}\n\n",
        "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\"{\\\"table\\\":\"}\n\n",
        "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\"\\\"orders\\\"}\"}\n\n",
        "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"sample_rows\",\"arguments\":\"{\\\"table\\\":\\\"orders\\\"}\"}}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":50,\"output_tokens\":9}}}\n\n",
    );

    fn expected() -> Vec<ProviderEvent> {
        vec![
            ProviderEvent::Reasoning(String::from("Plan")),
            ProviderEvent::Text(String::from("Sure")),
            ProviderEvent::ToolStart {
                id: String::from("call_1"),
                name: String::from("sample_rows"),
            },
            ProviderEvent::ToolArgs {
                id: String::from("call_1"),
                json: String::from("{\"table\":"),
            },
            ProviderEvent::ToolArgs {
                id: String::from("call_1"),
                json: String::from("\"orders\"}"),
            },
            ProviderEvent::ToolReady {
                id: String::from("call_1"),
                name: String::from("sample_rows"),
                arguments: json!({"table": "orders"}),
            },
            ProviderEvent::Usage {
                input: Some(50),
                output: Some(9),
            },
            ProviderEvent::Stop(StopReason::ToolUse),
        ]
    }

    #[test]
    fn parses_function_call_streams() {
        assert_eq!(collect(&mut Parser::default(), &[STREAM]), expected());
        for size in [1, 4, 33] {
            assert_eq!(
                collect_chunked(&mut Parser::default(), STREAM, size),
                expected(),
                "chunk size {size}"
            );
        }
    }

    #[test]
    fn incomplete_responses_report_max_tokens() {
        let events = collect(
            &mut Parser::default(),
            &[
                "data: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
            ],
        );
        assert_eq!(events, vec![ProviderEvent::Stop(StopReason::MaxTokens)]);
    }

    #[test]
    fn failures_are_reported() {
        let events = collect(
            &mut Parser::default(),
            &[
                "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"server_error\",\"message\":\"boom\"}}}\n\n",
            ],
        );
        assert_eq!(
            events,
            vec![ProviderEvent::Error(AiError::Provider {
                code: String::from("server_error"),
                message: String::from("boom")
            })]
        );
    }

    #[test]
    fn serializes_input_items() {
        let mut config = AiConfig::new(Provider::OpenAi, "gpt-5").with_api_key("k");
        config.wire = Some(WireFormat::OpenAiResponses);
        config.reasoning = ReasoningEffort::Low;
        let endpoint = resolve_endpoint(&config).unwrap();
        let history = vec![
            ChatMessage::user("sample orders"),
            ChatMessage::new(
                Role::Assistant,
                vec![
                    ContentBlock::text("Sampling."),
                    ContentBlock::ToolUse {
                        id: String::from("call_1"),
                        name: String::from("sample_rows"),
                        arguments: json!({"table": "orders"}),
                    },
                ],
            ),
            ChatMessage::tool_results(vec![ContentBlock::tool_result("call_1", "id\n1", false)]),
        ];
        let tools = vec![ToolSpec::new(
            "sample_rows",
            "Sample",
            json!({"type": "object"}),
        )];
        let request = build_request(&config, &endpoint, "sys", &history, &tools);
        assert_eq!(request.url, "https://api.openai.com/v1/responses");
        assert_eq!(
            request.body,
            json!({
                "model": "gpt-5",
                "instructions": "sys",
                "input": [
                    {"role": "user", "content": "sample orders"},
                    {"role": "assistant", "content": "Sampling."},
                    {"type": "function_call", "call_id": "call_1", "name": "sample_rows", "arguments": "{\"table\":\"orders\"}"},
                    {"type": "function_call_output", "call_id": "call_1", "output": "id\n1"}
                ],
                "stream": true,
                "store": false,
                "max_output_tokens": 4096,
                "tools": [{"type": "function", "name": "sample_rows", "description": "Sample", "parameters": {"type": "object"}, "strict": false}],
                "reasoning": {"effort": "low", "summary": "auto"}
            })
        );
    }
}
