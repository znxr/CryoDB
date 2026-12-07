use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AiError;
use crate::message::ChatMessage;
use crate::tool::ToolResult;

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    #[default]
    EndTurn,
    ToolUse,
    MaxTokens,
    StopSequence,
    Refusal,
    Cancelled,
    MaxSteps,
    Error,
    Other(String),
}

impl StopReason {
    pub fn from_anthropic(value: &str) -> Self {
        match value {
            "end_turn" => Self::EndTurn,
            "tool_use" => Self::ToolUse,
            "max_tokens" | "model_context_window_exceeded" => Self::MaxTokens,
            "stop_sequence" => Self::StopSequence,
            "refusal" => Self::Refusal,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn from_openai(value: &str) -> Self {
        match value {
            "stop" | "end_turn" | "eos" => Self::EndTurn,
            "tool_calls" | "function_call" | "tool_use" => Self::ToolUse,
            "length" | "max_tokens" | "max_output_tokens" => Self::MaxTokens,
            "content_filter" => Self::Refusal,
            other => Self::Other(other.to_string()),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum AgentEvent {
    StepStarted {
        step: usize,
    },
    TextDelta(String),
    TextRetracted,
    ReasoningDelta(String),
    ToolCallStarted {
        id: String,
        name: String,
    },
    ToolCallArgumentsDelta {
        id: String,
        json: String,
    },
    ToolCallReady {
        id: String,
        name: String,
        arguments: Value,
    },
    ApprovalRequired {
        id: String,
        name: String,
        arguments: Value,
    },
    ToolCallFinished {
        id: String,
        name: String,
        result: ToolResult,
        duration_ms: u64,
    },
    MessageCommitted(ChatMessage),
    Usage {
        input: u64,
        output: u64,
    },
    Retrying {
        attempt: u32,
        delay_ms: u64,
        reason: String,
    },
    Error(AiError),
    Done {
        stop_reason: StopReason,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_stop_reasons_are_normalized() {
        assert_eq!(StopReason::from_anthropic("tool_use"), StopReason::ToolUse);
        assert_eq!(
            StopReason::from_anthropic("pause_turn"),
            StopReason::Other(String::from("pause_turn"))
        );
        assert_eq!(StopReason::from_openai("tool_calls"), StopReason::ToolUse);
        assert_eq!(StopReason::from_openai("length"), StopReason::MaxTokens);
        assert_eq!(StopReason::from_openai("stop"), StopReason::EndTurn);
    }
}
