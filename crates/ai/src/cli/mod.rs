mod bridge;
mod detect;
mod parse;
mod run;

use std::fmt;

use serde::{Deserialize, Serialize};

pub use detect::{CliProbe, detect_clis, find_binary, probe_cli};
pub(crate) use run::run_turn;

use crate::config::ReasoningEffort;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CliAgent {
    #[default]
    Claude,
    Codex,
    OpenCode,
    Cursor,
    Qwen,
    Copilot,
}

impl CliAgent {
    pub const ALL: [Self; 6] = [
        Self::Claude,
        Self::Codex,
        Self::OpenCode,
        Self::Cursor,
        Self::Qwen,
        Self::Copilot,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Cursor => "cursor",
            Self::Qwen => "qwen",
            Self::Copilot => "copilot",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let slug = slug.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|agent| agent.slug() == slug || agent.binary() == slug)
    }

    pub fn from_command(command: &str) -> Option<Self> {
        let first = command.split_whitespace().next()?;
        let name = first.rsplit(['/', '\\']).next()?;
        Self::from_slug(name.trim_end_matches(".exe"))
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::Cursor => "Cursor Agent",
            Self::Qwen => "Qwen Code",
            Self::Copilot => "GitHub Copilot",
        }
    }

    pub const fn binary(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Cursor => "cursor-agent",
            Self::Qwen => "qwen",
            Self::Copilot => "copilot",
        }
    }

    pub const fn login_hint(self) -> &'static str {
        match self {
            Self::Claude => "claude auth login",
            Self::Codex => "codex login",
            Self::OpenCode => "opencode auth login",
            Self::Cursor => "cursor-agent login",
            Self::Qwen => "qwen",
            Self::Copilot => "copilot login",
        }
    }

    pub const fn supports_tools(self) -> bool {
        matches!(self, Self::Claude | Self::Codex)
    }

    pub const fn streams(self) -> bool {
        matches!(self, Self::Claude)
    }

    pub const fn suggested_models(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &["sonnet", "opus", "haiku"],
            Self::Codex => &["gpt-6-luna", "gpt-5.5"],
            Self::OpenCode | Self::Cursor | Self::Qwen | Self::Copilot => &[],
        }
    }

    pub const fn fast_model(self) -> &'static str {
        match self {
            Self::Claude => "haiku",
            Self::Codex => "gpt-6-luna",
            Self::OpenCode | Self::Cursor | Self::Qwen | Self::Copilot => "",
        }
    }

    pub(crate) fn effort_args(self, effort: ReasoningEffort) -> Vec<String> {
        let level = match effort {
            ReasoningEffort::Off => return Vec::new(),
            other => other.as_str(),
        };
        match self {
            Self::Claude => vec![String::from("--effort"), level.to_string()],
            Self::Codex => vec![
                String::from("-c"),
                format!("model_reasoning_effort=\"{level}\""),
            ],
            Self::OpenCode | Self::Cursor | Self::Qwen | Self::Copilot => Vec::new(),
        }
    }
}

impl fmt::Display for CliAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CliConfig {
    pub agent: CliAgent,
    pub command: String,
    pub fast_model: String,
}

impl CliConfig {
    pub fn fast_model(&self) -> &str {
        match self.fast_model.trim() {
            "" => self.agent.fast_model(),
            model => model,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_are_recognized_from_commands() {
        assert_eq!(CliAgent::from_command("claude -p"), Some(CliAgent::Claude));
        assert_eq!(
            CliAgent::from_command("/usr/local/bin/codex exec"),
            Some(CliAgent::Codex)
        );
        assert_eq!(
            CliAgent::from_command("cursor-agent"),
            Some(CliAgent::Cursor)
        );
        assert_eq!(CliAgent::from_command("unknown"), None);
    }

    #[test]
    fn effort_maps_to_each_cli() {
        assert_eq!(
            CliAgent::Claude.effort_args(ReasoningEffort::High),
            vec!["--effort", "high"]
        );
        assert_eq!(
            CliAgent::Codex.effort_args(ReasoningEffort::Low),
            vec!["-c", "model_reasoning_effort=\"low\""]
        );
        assert!(
            CliAgent::Claude
                .effort_args(ReasoningEffort::Off)
                .is_empty()
        );
    }
}
