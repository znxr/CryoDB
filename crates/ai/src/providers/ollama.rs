use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::openai_chat::{piece_event, tools};
use super::{
    Prompt, ProviderEvent, StreamParser, generated_call_id, joined_text, object_arguments,
    parse_arguments, str_at, u64_at,
};
use crate::config::AiConfig;
use crate::decode::LineBuffer;
use crate::error::AiError;
use crate::event::StopReason;
use crate::message::{ContentBlock, Role};
use crate::reasoning::ReasoningSplitter;

pub const OLLAMA_MAX_CONTEXT: usize = 32_768;
const CONTEXT_STEPS: [usize; 3] = [8_192, 16_384, OLLAMA_MAX_CONTEXT];

pub(crate) fn context_size(prompt_tokens: usize, output_tokens: usize) -> usize {
    let needed = prompt_tokens + prompt_tokens / 2 + output_tokens;
    CONTEXT_STEPS
        .into_iter()
        .find(|step| *step >= needed)
        .unwrap_or(OLLAMA_MAX_CONTEXT)
}

pub(super) fn body(config: &AiConfig, prompt: &Prompt<'_>) -> Value {
    let mut body = Map::new();
    body.insert(String::from("model"), json!(config.model.trim()));
    body.insert(String::from("messages"), Value::Array(messages(prompt)));
    body.insert(String::from("stream"), json!(true));
    if !prompt.tools.is_empty() {
        body.insert(String::from("tools"), Value::Array(tools(prompt)));
    }
    body.insert(String::from("think"), json!(config.reasoning.is_enabled()));
    let mut options = Map::new();
    options.insert(String::from("num_predict"), json!(config.max_output_tokens));
    let prompt_tokens =
        crate::tokens::estimate_request_tokens(prompt.system, prompt.messages, prompt.tools);
    options.insert(
        String::from("num_ctx"),
        json!(context_size(
            prompt_tokens,
            config.max_output_tokens as usize
        )),
    );
    if let Some(temperature) = config.temperature {
        options.insert(String::from("temperature"), json!(temperature));
    }
    body.insert(String::from("options"), Value::Object(options));
    Value::Object(body)
}

fn messages(prompt: &Prompt<'_>) -> Vec<Value> {
    let mut names = HashMap::new();
    let mut output = Vec::new();
    if !prompt.system.trim().is_empty() {
        output.push(json!({"role": "system", "content": prompt.system}));
    }
    for message in prompt.messages {
        match message.role {
            Role::User => {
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
                        let mut value = json!({"role": "tool", "content": content});
                        if let Some(name) = names.get(tool_use_id.as_str()) {
                            value["tool_name"] = json!(name);
                        }
                        output.push(value);
                    }
                }
                let text = joined_text(&message.content);
                if !text.is_empty() {
                    output.push(json!({"role": "user", "content": text}));
                }
            }
            Role::Assistant => {
                let text = joined_text(&message.content);
                let calls = message
                    .tool_uses()
                    .map(|(id, name, arguments)| {
                        names.insert(id, name);
                        json!({"function": {"name": name, "arguments": object_arguments(arguments)}})
                    })
                    .collect::<Vec<_>>();
                if text.is_empty() && calls.is_empty() {
                    continue;
                }
                let mut value = json!({"role": "assistant", "content": text});
                if !calls.is_empty() {
                    value["tool_calls"] = Value::Array(calls);
                }
                output.push(value);
            }
        }
    }
    output
}

#[derive(Default)]
pub(super) struct Parser {
    lines: LineBuffer,
    splitter: ReasoningSplitter,
    saw_call: bool,
}

impl Parser {
    fn line(&mut self, line: &str, out: &mut Vec<ProviderEvent>) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if let Some(error) = str_at(&value, "/error") {
            out.push(ProviderEvent::Error(AiError::Provider {
                code: String::new(),
                message: error.to_string(),
            }));
            return;
        }
        if let Some(thinking) = str_at(&value, "/message/thinking").filter(|text| !text.is_empty())
        {
            out.push(ProviderEvent::Reasoning(thinking.to_string()));
        }
        if let Some(content) = str_at(&value, "/message/content").filter(|text| !text.is_empty()) {
            for piece in self.splitter.push(content) {
                out.push(piece_event(piece));
            }
        }
        if let Some(calls) = value
            .pointer("/message/tool_calls")
            .and_then(Value::as_array)
        {
            for call in calls {
                self.tool_call(call, out);
            }
        }
        if value.get("done").and_then(Value::as_bool) == Some(true) {
            self.flush_text(out);
            out.push(ProviderEvent::Usage {
                input: u64_at(&value, "/prompt_eval_count"),
                output: u64_at(&value, "/eval_count"),
            });
            let reason = match str_at(&value, "/done_reason") {
                _ if self.saw_call => StopReason::ToolUse,
                Some(reason) => StopReason::from_openai(reason),
                None => StopReason::EndTurn,
            };
            out.push(ProviderEvent::Stop(reason));
        }
    }

    fn tool_call(&mut self, call: &Value, out: &mut Vec<ProviderEvent>) {
        let Some(name) = str_at(call, "/function/name").filter(|name| !name.is_empty()) else {
            return;
        };
        let id = str_at(call, "/id")
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(generated_call_id);
        let arguments = match call.pointer("/function/arguments") {
            Some(Value::String(raw)) => parse_arguments(raw),
            Some(value) => value.clone(),
            None => Value::Object(Default::default()),
        };
        self.saw_call = true;
        out.push(ProviderEvent::ToolStart {
            id: id.clone(),
            name: name.to_string(),
        });
        out.push(ProviderEvent::ToolArgs {
            id: id.clone(),
            json: arguments.to_string(),
        });
        out.push(ProviderEvent::ToolReady {
            id,
            name: name.to_string(),
            arguments,
        });
    }

    fn flush_text(&mut self, out: &mut Vec<ProviderEvent>) {
        for piece in self.splitter.flush() {
            out.push(piece_event(piece));
        }
    }
}

impl StreamParser for Parser {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<ProviderEvent>, AiError> {
        let mut out = Vec::new();
        for line in self.lines.push(bytes)? {
            self.line(&line, &mut out);
        }
        Ok(out)
    }

    fn finish(&mut self) -> Vec<ProviderEvent> {
        let mut out = Vec::new();
        if let Some(line) = self.lines.finish() {
            self.line(&line, &mut out);
        }
        self.flush_text(&mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::{build_request, collect, collect_chunked};
    use super::*;
    use crate::config::{Provider, ReasoningEffort};
    use crate::endpoint::resolve_endpoint;
    use crate::message::ChatMessage;
    use crate::tool::ToolSpec;

    const STREAM: &str = concat!(
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"thinking\":\"look up\"},\"done\":false}\n",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"Ok \"},\"done\":false}\n",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"describe_table\",\"arguments\":{\"table\":\"users\"}}}]},\"done\":false}\n",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":30,\"eval_count\":12}\n",
    );

    #[test]
    fn parses_ndjson_with_tool_calls_across_chunk_boundaries() {
        for size in [1, 9, 1000] {
            let events = collect_chunked(&mut Parser::default(), STREAM, size);
            assert_eq!(events[0], ProviderEvent::Reasoning(String::from("look up")));
            assert_eq!(events[1], ProviderEvent::Text(String::from("Ok ")));
            let (id, name) = match &events[2] {
                ProviderEvent::ToolStart { id, name } => (id.clone(), name.clone()),
                other => panic!("unexpected {other:?}"),
            };
            assert_eq!(name, "describe_table");
            assert_eq!(
                events[3..],
                [
                    ProviderEvent::ToolArgs {
                        id: id.clone(),
                        json: String::from("{\"table\":\"users\"}")
                    },
                    ProviderEvent::ToolReady {
                        id,
                        name,
                        arguments: json!({"table": "users"})
                    },
                    ProviderEvent::Usage {
                        input: Some(30),
                        output: Some(12)
                    },
                    ProviderEvent::Stop(StopReason::ToolUse),
                ]
            );
        }
    }

    #[test]
    fn error_lines_are_reported() {
        let events = collect(
            &mut Parser::default(),
            &["{\"error\":\"model 'x' not found\"}\n"],
        );
        assert_eq!(
            events,
            vec![ProviderEvent::Error(AiError::Provider {
                code: String::new(),
                message: String::from("model 'x' not found")
            })]
        );
    }

    #[test]
    fn serializes_tool_results_with_tool_names() {
        let mut config = AiConfig::new(Provider::Ollama, "qwen3");
        config.reasoning = ReasoningEffort::Low;
        let endpoint = resolve_endpoint(&config).unwrap();
        let history = vec![
            ChatMessage::user("users?"),
            ChatMessage::new(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: String::from("c1"),
                    name: String::from("list_tables"),
                    arguments: json!({}),
                }],
            ),
            ChatMessage::tool_results(vec![ContentBlock::tool_result("c1", "users", false)]),
        ];
        let tools = vec![ToolSpec::new(
            "list_tables",
            "List",
            json!({"type": "object"}),
        )];
        let request = build_request(&config, &endpoint, "sys", &history, &tools);
        assert_eq!(
            request.body,
            json!({
                "model": "qwen3",
                "messages": [
                    {"role": "system", "content": "sys"},
                    {"role": "user", "content": "users?"},
                    {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": "list_tables", "arguments": {}}}]},
                    {"role": "tool", "content": "users", "tool_name": "list_tables"}
                ],
                "stream": true,
                "tools": [{"type": "function", "function": {"name": "list_tables", "description": "List", "parameters": {"type": "object"}}}],
                "think": true,
                "options": {"num_predict": 4096, "num_ctx": 8192}
            })
        );
    }

    #[test]
    fn the_context_window_grows_with_the_conversation() {
        assert_eq!(context_size(100, 4096), 8_192);
        assert_eq!(context_size(3_400, 4096), 16_384);
        assert_eq!(context_size(8_000, 4096), 16_384);
        assert_eq!(context_size(12_000, 4096), 32_768);
        assert_eq!(context_size(90_000, 4096), OLLAMA_MAX_CONTEXT);
    }
}
