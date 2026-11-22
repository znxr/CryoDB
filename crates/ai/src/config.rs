use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{cli::CliConfig, error::AiError};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    #[default]
    Anthropic,
    OpenAi,
    OpenRouter,
    Groq,
    LmStudio,
    Vllm,
    Ollama,
    Custom,
    LocalCli,
}

impl Provider {
    pub const ALL: [Self; 9] = [
        Self::Anthropic,
        Self::OpenAi,
        Self::OpenRouter,
        Self::Groq,
        Self::LmStudio,
        Self::Vllm,
        Self::Ollama,
        Self::Custom,
        Self::LocalCli,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::OpenAi => "OpenAI",
            Self::OpenRouter => "OpenRouter",
            Self::Groq => "Groq",
            Self::LmStudio => "LM Studio",
            Self::Vllm => "vLLM",
            Self::Ollama => "Ollama",
            Self::Custom => "OpenAI-compatible",
            Self::LocalCli => "Local CLI",
        }
    }

    pub const fn default_base_url(self) -> &'static str {
        match self {
            Self::Anthropic => "https://api.anthropic.com",
            Self::OpenAi => "https://api.openai.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Groq => "https://api.groq.com/openai/v1",
            Self::LmStudio => "http://localhost:1234/v1",
            Self::Vllm => "http://localhost:8000/v1",
            Self::Ollama => "http://localhost:11434",
            Self::Custom | Self::LocalCli => "",
        }
    }

    pub const fn default_wire(self) -> WireFormat {
        match self {
            Self::Anthropic => WireFormat::AnthropicMessages,
            Self::Ollama => WireFormat::OllamaChat,
            _ => WireFormat::OpenAiChat,
        }
    }

    pub const fn requires_api_key(self) -> bool {
        matches!(
            self,
            Self::Anthropic | Self::OpenAi | Self::OpenRouter | Self::Groq
        )
    }

    pub const fn suggested_models(self) -> &'static [&'static str] {
        match self {
            Self::Anthropic => &[
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
                "claude-fable-5-2",
            ],
            Self::OpenAi => &["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6-luna"],
            Self::OpenRouter => &["anthropic/claude-opus-5.5", "openai/gpt-6.2-sol"],
            Self::Groq => &["openai/gpt-oss-120b", "llama-3.3-70b-versatile"],
            Self::Ollama => &["qwen3", "llama3.1", "gpt-oss"],
            Self::LmStudio | Self::Vllm | Self::Custom | Self::LocalCli => &[],
        }
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireFormat {
    AnthropicMessages,
    OpenAiChat,
    OpenAiResponses,
    OllamaChat,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    #[default]
    Off,
    Low,
    Medium,
    High,
}

impl ReasoningEffort {
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub const fn anthropic_budget(self) -> Option<u32> {
        match self {
            Self::Off => None,
            Self::Low => Some(2_048),
            Self::Medium => Some(8_192),
            Self::High => Some(16_384),
        }
    }
}

pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 4_096;
pub const DEFAULT_MAX_RETRIES: u32 = 2;
pub const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 90;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub provider: Provider,
    pub base_url: String,
    #[serde(skip)]
    pub api_key: String,
    pub model: String,
    pub wire: Option<WireFormat>,
    pub temperature: Option<f32>,
    pub max_output_tokens: u32,
    pub reasoning: ReasoningEffort,
    pub prompt_caching: bool,
    pub stream_usage: bool,
    pub max_retries: u32,
    pub idle_timeout_secs: u64,
    pub extra_headers: Vec<(String, String)>,
    pub cli: CliConfig,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: Provider::default(),
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            wire: None,
            temperature: None,
            max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
            reasoning: ReasoningEffort::Off,
            prompt_caching: true,
            stream_usage: true,
            max_retries: DEFAULT_MAX_RETRIES,
            idle_timeout_secs: DEFAULT_IDLE_TIMEOUT_SECS,
            extra_headers: Vec::new(),
            cli: CliConfig::default(),
        }
    }
}

impl AiConfig {
    pub fn new(provider: Provider, model: impl Into<String>) -> Self {
        Self {
            provider,
            model: model.into(),
            ..Self::default()
        }
    }

    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = api_key.into();
        self
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    pub fn effective_base_url(&self) -> &str {
        let trimmed = self.base_url.trim();
        if trimmed.is_empty() {
            self.provider.default_base_url()
        } else {
            trimmed
        }
    }

    pub fn idle_timeout(&self) -> Duration {
        Duration::from_secs(self.idle_timeout_secs.max(1))
    }

    pub fn validate(&self) -> Result<(), AiError> {
        if self.provider == Provider::LocalCli {
            return Ok(());
        }
        if self.model.trim().is_empty() {
            return Err(AiError::NotConfigured(String::from(
                "No model selected. Pick one in Settings > AI.",
            )));
        }
        let base = self.effective_base_url();
        if base.is_empty() {
            return Err(AiError::NotConfigured(String::from(
                "The AI endpoint is empty. Set a base URL in Settings > AI.",
            )));
        }
        if !(base.starts_with("http://") || base.starts_with("https://")) {
            return Err(AiError::NotConfigured(format!(
                "The AI endpoint `{base}` must start with http:// or https://."
            )));
        }
        if self.provider.requires_api_key() && self.api_key.trim().is_empty() {
            return Err(AiError::NotConfigured(format!(
                "{} needs an API key. Add it in Settings > AI.",
                self.provider
            )));
        }
        Ok(())
    }

    pub fn is_usable(&self) -> bool {
        self.validate().is_ok()
    }
}

impl fmt::Debug for AiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = if self.api_key.is_empty() {
            "<empty>"
        } else {
            "<redacted>"
        };
        f.debug_struct("AiConfig")
            .field("provider", &self.provider)
            .field("base_url", &self.base_url)
            .field("api_key", &key)
            .field("model", &self.model)
            .field("wire", &self.wire)
            .field("temperature", &self.temperature)
            .field("max_output_tokens", &self.max_output_tokens)
            .field("reasoning", &self.reasoning)
            .field("prompt_caching", &self.prompt_caching)
            .field("max_retries", &self.max_retries)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_never_contains_the_api_key() {
        let config =
            AiConfig::new(Provider::Anthropic, "claude-sonnet-4-5").with_api_key("sk-secret");
        let rendered = format!("{config:?}");
        assert!(!rendered.contains("sk-secret"));
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn api_key_is_not_serialized() {
        let config = AiConfig::new(Provider::OpenAi, "gpt-5").with_api_key("sk-secret");
        let json = serde_json::to_string(&config).unwrap();
        assert!(!json.contains("sk-secret"));
        let back: AiConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.model, "gpt-5");
        assert!(back.api_key.is_empty());
    }

    #[test]
    fn validation_requires_model_and_key_for_hosted_providers() {
        assert!(AiConfig::new(Provider::Anthropic, "").validate().is_err());
        assert!(AiConfig::new(Provider::Anthropic, "m").validate().is_err());
        assert!(
            AiConfig::new(Provider::Anthropic, "m")
                .with_api_key("k")
                .validate()
                .is_ok()
        );
        assert!(AiConfig::new(Provider::Ollama, "qwen3").validate().is_ok());
        assert!(AiConfig::new(Provider::Custom, "m").validate().is_err());
        assert!(
            AiConfig::new(Provider::Custom, "m")
                .with_base_url("ftp://x")
                .validate()
                .is_err()
        );
    }

    #[test]
    fn empty_base_url_falls_back_to_provider_default() {
        let config = AiConfig::new(Provider::Groq, "m").with_base_url("  ");
        assert_eq!(
            config.effective_base_url(),
            "https://api.groq.com/openai/v1"
        );
    }
}
