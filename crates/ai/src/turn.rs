use crate::event::{AgentEvent, StopReason};
use crate::message::{ChatMessage, ContentBlock, Role};
use crate::providers::ProviderEvent;

#[derive(Default, Debug)]
pub(crate) struct TurnBuilder {
    blocks: Vec<ContentBlock>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    stop: Option<StopReason>,
    produced_output: bool,
}

impl TurnBuilder {
    pub(crate) fn apply(&mut self, event: ProviderEvent) -> Option<AgentEvent> {
        match event {
            ProviderEvent::Text(text) => {
                self.produced_output = true;
                self.push_text(&text);
                Some(AgentEvent::TextDelta(text))
            }
            ProviderEvent::Reasoning(text) => {
                self.produced_output = true;
                self.push_reasoning(&text);
                Some(AgentEvent::ReasoningDelta(text))
            }
            ProviderEvent::ReasoningSignature(signature) => {
                self.attach_signature(signature);
                None
            }
            ProviderEvent::RedactedReasoning(data) => {
                self.produced_output = true;
                self.blocks.push(ContentBlock::RedactedReasoning { data });
                None
            }
            ProviderEvent::ToolStart { id, name } => {
                self.produced_output = true;
                Some(AgentEvent::ToolCallStarted { id, name })
            }
            ProviderEvent::ToolArgs { id, json } => {
                Some(AgentEvent::ToolCallArgumentsDelta { id, json })
            }
            ProviderEvent::ToolReady {
                id,
                name,
                arguments,
            } => {
                self.produced_output = true;
                self.blocks.push(ContentBlock::ToolUse {
                    id: id.clone(),
                    name: name.clone(),
                    arguments: arguments.clone(),
                });
                Some(AgentEvent::ToolCallReady {
                    id,
                    name,
                    arguments,
                })
            }
            ProviderEvent::Usage { input, output } => {
                if input.is_some() {
                    self.input_tokens = input;
                }
                if output.is_some() {
                    self.output_tokens = output;
                }
                None
            }
            ProviderEvent::Stop(reason) => {
                self.stop = Some(reason);
                None
            }
            ProviderEvent::Error(error) => Some(AgentEvent::Error(error)),
        }
    }

    pub(crate) fn produced_output(&self) -> bool {
        self.produced_output
    }

    pub(crate) fn finished(&self) -> bool {
        self.stop.is_some() || self.produced_output
    }

    pub(crate) fn usage_event(&self) -> Option<AgentEvent> {
        if self.input_tokens.is_none() && self.output_tokens.is_none() {
            return None;
        }
        Some(AgentEvent::Usage {
            input: self.input_tokens.unwrap_or_default(),
            output: self.output_tokens.unwrap_or_default(),
        })
    }

    pub(crate) fn stop_reason(&self) -> StopReason {
        self.stop.clone().unwrap_or_default()
    }

    pub(crate) fn into_message(self) -> ChatMessage {
        ChatMessage::new(Role::Assistant, self.blocks)
    }

    pub(crate) fn into_partial_message(self) -> ChatMessage {
        let blocks = self
            .blocks
            .into_iter()
            .filter(|block| {
                matches!(
                    block,
                    ContentBlock::Text { .. } | ContentBlock::Reasoning { .. }
                )
            })
            .collect();
        ChatMessage::new(Role::Assistant, blocks)
    }

    fn push_text(&mut self, text: &str) {
        if let Some(ContentBlock::Text { text: existing }) = self.blocks.last_mut() {
            existing.push_str(text);
        } else {
            self.blocks.push(ContentBlock::text(text));
        }
    }

    fn push_reasoning(&mut self, text: &str) {
        if let Some(ContentBlock::Reasoning {
            text: existing,
            signature: None,
        }) = self.blocks.last_mut()
        {
            existing.push_str(text);
        } else {
            self.blocks.push(ContentBlock::Reasoning {
                text: text.to_string(),
                signature: None,
            });
        }
    }

    fn attach_signature(&mut self, signature: String) {
        let last = self
            .blocks
            .iter_mut()
            .rev()
            .find(|block| matches!(block, ContentBlock::Reasoning { .. }));
        match last {
            Some(ContentBlock::Reasoning {
                signature: existing,
                ..
            }) => {
                existing
                    .get_or_insert_with(String::new)
                    .push_str(&signature);
            }
            _ => self.blocks.push(ContentBlock::Reasoning {
                text: String::new(),
                signature: Some(signature),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deltas_accumulate_into_ordered_blocks() {
        let mut turn = TurnBuilder::default();
        for event in [
            ProviderEvent::Reasoning(String::from("a")),
            ProviderEvent::Reasoning(String::from("b")),
            ProviderEvent::ReasoningSignature(String::from("sig")),
            ProviderEvent::Text(String::from("Hel")),
            ProviderEvent::Text(String::from("lo")),
            ProviderEvent::ToolReady {
                id: String::from("t"),
                name: String::from("x"),
                arguments: json!({}),
            },
            ProviderEvent::Usage {
                input: Some(3),
                output: None,
            },
            ProviderEvent::Usage {
                input: None,
                output: Some(4),
            },
            ProviderEvent::Stop(StopReason::ToolUse),
        ] {
            turn.apply(event);
        }
        assert_eq!(
            turn.usage_event(),
            Some(AgentEvent::Usage {
                input: 3,
                output: 4
            })
        );
        assert_eq!(turn.stop_reason(), StopReason::ToolUse);
        let message = turn.into_message();
        assert_eq!(
            message.content,
            vec![
                ContentBlock::Reasoning {
                    text: String::from("ab"),
                    signature: Some(String::from("sig"))
                },
                ContentBlock::text("Hello"),
                ContentBlock::ToolUse {
                    id: String::from("t"),
                    name: String::from("x"),
                    arguments: json!({})
                },
            ]
        );
    }

    #[test]
    fn partial_messages_drop_tool_uses() {
        let mut turn = TurnBuilder::default();
        turn.apply(ProviderEvent::Text(String::from("partial")));
        turn.apply(ProviderEvent::ToolReady {
            id: String::from("t"),
            name: String::from("x"),
            arguments: json!({}),
        });
        assert_eq!(
            turn.into_partial_message().content,
            vec![ContentBlock::text("partial")]
        );
    }
}
