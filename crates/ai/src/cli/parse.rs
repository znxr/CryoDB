use serde_json::Value;

use super::CliAgent;

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum CliEvent {
    Text(String),
    Reasoning(String),
    Usage { input: u64, output: u64 },
    Failed(String),
    Finished,
}

pub(crate) struct LineParser {
    agent: CliAgent,
    started_message: bool,
    wrote_text: bool,
    streamed: String,
    last_part: Option<String>,
    usage: (u64, u64),
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn text_of(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|text| !text.is_empty())
}

impl LineParser {
    pub(crate) fn new(agent: CliAgent) -> Self {
        Self {
            agent,
            started_message: false,
            wrote_text: false,
            streamed: String::new(),
            last_part: None,
            usage: (0, 0),
        }
    }

    pub(crate) fn push(&mut self, line: &str) -> Vec<CliEvent> {
        let line = line.trim_end_matches(['\r', '\n']);
        match self.agent {
            CliAgent::Claude | CliAgent::Qwen => self.claude(line),
            CliAgent::Codex => self.codex(line),
            CliAgent::OpenCode => self.opencode(line),
            CliAgent::Cursor => self.cursor(line),
            CliAgent::Copilot => self.copilot(line),
        }
    }

    pub(crate) fn wrote_text(&self) -> bool {
        self.wrote_text
    }

    fn text(&mut self, text: String) -> CliEvent {
        self.wrote_text = true;
        CliEvent::Text(text)
    }

    fn claude(&mut self, line: &str) -> Vec<CliEvent> {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        match value.get("type").and_then(Value::as_str) {
            Some("stream_event") => {
                let event = &value["event"];
                match event.get("type").and_then(Value::as_str) {
                    Some("message_start") => {
                        let separate = self.started_message && self.wrote_text;
                        self.started_message = true;
                        if separate {
                            vec![self.text(String::from("\n\n"))]
                        } else {
                            Vec::new()
                        }
                    }
                    Some("content_block_delta") => {
                        let delta = &event["delta"];
                        match delta.get("type").and_then(Value::as_str) {
                            Some("text_delta") => text_of(delta, "text")
                                .map(|text| vec![self.text(text)])
                                .unwrap_or_default(),
                            Some("thinking_delta") => text_of(delta, "thinking")
                                .map(|text| vec![CliEvent::Reasoning(text)])
                                .unwrap_or_default(),
                            _ => Vec::new(),
                        }
                    }
                    _ => Vec::new(),
                }
            }
            Some("result") => {
                let usage = &value["usage"];
                let input = number(usage, "input_tokens")
                    + number(usage, "cache_creation_input_tokens")
                    + number(usage, "cache_read_input_tokens");
                let mut events = vec![CliEvent::Usage {
                    input,
                    output: number(usage, "output_tokens"),
                }];
                let failed = value.get("is_error").and_then(Value::as_bool) == Some(true)
                    || value
                        .get("subtype")
                        .and_then(Value::as_str)
                        .is_some_and(|subtype| subtype != "success");
                if failed {
                    let message = text_of(&value, "result")
                        .or_else(|| text_of(&value["error"], "message"))
                        .or_else(|| text_of(&value, "subtype"))
                        .unwrap_or_else(|| String::from("The CLI reported an error."));
                    events.push(CliEvent::Failed(message));
                } else {
                    if !self.wrote_text
                        && let Some(text) = text_of(&value, "result")
                    {
                        events.push(self.text(text));
                    }
                    events.push(CliEvent::Finished);
                }
                events
            }
            _ => Vec::new(),
        }
    }

    fn plain(&mut self, line: &str) -> Vec<CliEvent> {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with("mise ") || trimmed.starts_with('{') {
            return Vec::new();
        }
        vec![self.text(format!("{line}\n"))]
    }

    fn cumulative(&mut self, text: &str) -> Vec<CliEvent> {
        if text.is_empty() {
            return Vec::new();
        }
        if let Some(rest) = text.strip_prefix(self.streamed.as_str())
            && !self.streamed.is_empty()
        {
            if rest.is_empty() {
                return Vec::new();
            }
            let rest = rest.to_string();
            self.streamed.push_str(&rest);
            return vec![self.text(rest)];
        }
        self.streamed.push_str(text);
        vec![self.text(text.to_string())]
    }

    fn opencode(&mut self, line: &str) -> Vec<CliEvent> {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return self.plain(line);
        };
        let part = &value["part"];
        match value.get("type").and_then(Value::as_str) {
            Some("text") => {
                let Some(text) = text_of(part, "text") else {
                    return Vec::new();
                };
                let id = text_of(part, "id");
                let separator = if self.wrote_text && id != self.last_part {
                    "\n\n"
                } else {
                    ""
                };
                self.last_part = id;
                vec![self.text(format!("{separator}{text}"))]
            }
            Some("reasoning") => text_of(part, "text")
                .map(|text| vec![CliEvent::Reasoning(text)])
                .unwrap_or_default(),
            Some("step_finish") => {
                let tokens = &part["tokens"];
                self.usage.0 += number(tokens, "input") + number(&tokens["cache"], "read");
                self.usage.1 += number(tokens, "output") + number(tokens, "reasoning");
                vec![CliEvent::Usage {
                    input: self.usage.0,
                    output: self.usage.1,
                }]
            }
            Some("error") => {
                let error = &value["error"];
                let message = text_of(&error["data"], "message")
                    .or_else(|| text_of(error, "message"))
                    .or_else(|| text_of(error, "name"))
                    .unwrap_or_else(|| String::from("OpenCode reported an error."));
                vec![CliEvent::Failed(message)]
            }
            _ => Vec::new(),
        }
    }

    fn cursor(&mut self, line: &str) -> Vec<CliEvent> {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return self.plain(line);
        };
        match value.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                let text: String = value["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|block| block.get("text").and_then(Value::as_str))
                    .collect();
                self.cumulative(&text)
            }
            Some("thinking") => text_of(&value, "text")
                .map(|text| vec![CliEvent::Reasoning(text)])
                .unwrap_or_default(),
            Some("result") => self.claude(line),
            _ => Vec::new(),
        }
    }

    fn copilot(&mut self, line: &str) -> Vec<CliEvent> {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return self.plain(line);
        };
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let data = &value["data"];
        if kind.starts_with("assistant.") && kind.contains("reasoning") {
            return text_of(data, "deltaContent")
                .or_else(|| text_of(data, "content"))
                .map(|text| vec![CliEvent::Reasoning(text)])
                .unwrap_or_default();
        }
        if kind.starts_with("assistant.message") {
            if let Some(delta) = text_of(data, "deltaContent") {
                self.streamed.push_str(&delta);
                return vec![self.text(delta)];
            }
            return text_of(data, "content")
                .map(|text| self.cumulative(&text))
                .unwrap_or_default();
        }
        if kind.contains("usage") {
            let input = number(data, "inputTokens") + number(data, "input_tokens");
            let output = number(data, "outputTokens") + number(data, "output_tokens");
            if input + output > 0 {
                return vec![CliEvent::Usage { input, output }];
            }
        }
        if kind.contains("error") {
            let message = text_of(data, "message")
                .or_else(|| text_of(&value, "message"))
                .unwrap_or_else(|| String::from("Copilot reported an error."));
            return vec![CliEvent::Failed(message)];
        }
        Vec::new()
    }

    fn codex(&mut self, line: &str) -> Vec<CliEvent> {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        match value.get("type").and_then(Value::as_str) {
            Some("item.completed") => {
                let item = &value["item"];
                let kind = item
                    .get("type")
                    .or_else(|| item.get("item_type"))
                    .and_then(Value::as_str);
                match kind {
                    Some("agent_message" | "assistant_message") => {
                        let Some(text) = text_of(item, "text") else {
                            return Vec::new();
                        };
                        let separator = if self.wrote_text { "\n\n" } else { "" };
                        vec![self.text(format!("{separator}{text}"))]
                    }
                    Some("reasoning") => text_of(item, "text")
                        .map(|text| vec![CliEvent::Reasoning(format!("{text}\n"))])
                        .unwrap_or_default(),
                    _ => Vec::new(),
                }
            }
            Some("turn.completed") => {
                let usage = &value["usage"];
                vec![
                    CliEvent::Usage {
                        input: number(usage, "input_tokens") + number(usage, "cached_input_tokens"),
                        output: number(usage, "output_tokens"),
                    },
                    CliEvent::Finished,
                ]
            }
            Some("turn.failed") => vec![CliEvent::Failed(
                text_of(&value["error"], "message")
                    .unwrap_or_else(|| String::from("The CLI turn failed.")),
            )],
            Some("error") => text_of(&value, "message")
                .map(|message| vec![CliEvent::Failed(message)])
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(agent: CliAgent, lines: &[&str]) -> Vec<CliEvent> {
        let mut parser = LineParser::new(agent);
        lines.iter().flat_map(|line| parser.push(line)).collect()
    }

    #[test]
    fn claude_stream_json_yields_deltas_and_usage() {
        let events = parse(
            CliAgent::Claude,
            &[
                r#"{"type":"system","subtype":"init","tools":[]}"#,
                r#"{"type":"stream_event","event":{"type":"message_start","message":{}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hmm"}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"po"}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"ng"}}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"pong"}]}}"#,
                r#"{"type":"stream_event","event":{"type":"message_start","message":{}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"done"}}}"#,
                r#"{"type":"result","subtype":"success","result":"pong","usage":{"input_tokens":2,"cache_creation_input_tokens":949,"cache_read_input_tokens":0,"output_tokens":4}}"#,
            ],
        );
        assert_eq!(
            events,
            vec![
                CliEvent::Reasoning("hmm".into()),
                CliEvent::Text("po".into()),
                CliEvent::Text("ng".into()),
                CliEvent::Text("\n\n".into()),
                CliEvent::Text("done".into()),
                CliEvent::Usage {
                    input: 951,
                    output: 4
                },
                CliEvent::Finished,
            ]
        );
    }

    #[test]
    fn claude_errors_are_reported() {
        let events = parse(
            CliAgent::Claude,
            &[
                r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Not logged in","usage":{}}"#,
            ],
        );
        assert_eq!(
            events.last(),
            Some(&CliEvent::Failed("Not logged in".into()))
        );
    }

    #[test]
    fn codex_json_yields_messages_and_failures() {
        let events = parse(
            CliAgent::Codex,
            &[
                r#"{"type":"thread.started","thread_id":"x"}"#,
                r#"{"type":"item.completed","item":{"id":"i0","type":"reasoning","text":"think"}}"#,
                r#"{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"pong"}}"#,
                r#"{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":5,"output_tokens":3}}"#,
            ],
        );
        assert_eq!(
            events,
            vec![
                CliEvent::Reasoning("think\n".into()),
                CliEvent::Text("pong".into()),
                CliEvent::Usage {
                    input: 15,
                    output: 3
                },
                CliEvent::Finished,
            ]
        );
        let failed = parse(
            CliAgent::Codex,
            &[r#"{"type":"turn.failed","error":{"message":"You've hit your usage limit."}}"#],
        );
        assert_eq!(
            failed,
            vec![CliEvent::Failed("You've hit your usage limit.".into())]
        );
    }

    #[test]
    fn opencode_json_yields_text_and_usage() {
        let events = parse(
            CliAgent::OpenCode,
            &[
                r#"{"type":"step_start","part":{"type":"step-start"}}"#,
                r#"{"type":"text","part":{"id":"a","type":"text","text":"OK"}}"#,
                r#"{"type":"text","part":{"id":"b","type":"text","text":"Done"}}"#,
                r#"{"type":"step_finish","part":{"type":"step-finish","tokens":{"input":10,"output":3,"reasoning":0,"cache":{"read":2,"write":0}}}}"#,
            ],
        );
        assert_eq!(
            events,
            vec![
                CliEvent::Text(String::from("OK")),
                CliEvent::Text(String::from("\n\nDone")),
                CliEvent::Usage {
                    input: 12,
                    output: 3
                },
            ]
        );
    }

    #[test]
    fn qwen_errors_use_the_error_message() {
        let events = parse(
            CliAgent::Qwen,
            &[
                r#"{"type":"result","subtype":"error_during_execution","is_error":true,"usage":{"input_tokens":0,"output_tokens":0},"error":{"message":"No auth type is selected."}}"#,
            ],
        );
        assert_eq!(
            events.last(),
            Some(&CliEvent::Failed(String::from("No auth type is selected.")))
        );
    }

    #[test]
    fn cursor_dedupes_cumulative_messages() {
        let events = parse(
            CliAgent::Cursor,
            &[
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hel"}]}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"lo"}]}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hello"}]}}"#,
                r#"{"type":"result","subtype":"success","is_error":false,"result":"Hello","usage":{}}"#,
            ],
        );
        let text: String = events
            .iter()
            .filter_map(|event| match event {
                CliEvent::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Hello");
        assert_eq!(events.last(), Some(&CliEvent::Finished));
    }
}
