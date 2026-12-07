use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub(crate) const AI_FILE: &str = "ai.json";
pub(crate) const AI_VERSION: u32 = 1;

pub mod providers {
    pub const ANTHROPIC: &str = "anthropic";
    pub const OPENAI: &str = "openai";
    pub const OPENROUTER: &str = "openrouter";
    pub const GROQ: &str = "groq";
    pub const LMSTUDIO: &str = "lmstudio";
    pub const VLLM: &str = "vllm";
    pub const OLLAMA: &str = "ollama";
    pub const LOCAL_CLI: &str = "local-cli";
    pub const CUSTOM: &str = "custom";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiProviderConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autocomplete_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedding_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedding_model: Option<String>,
    pub providers: BTreeMap<String, AiProviderConfig>,
}

fn slug(provider: &str) -> String {
    provider.trim().to_ascii_lowercase()
}

impl AiConfig {
    pub fn provider(&self, provider: &str) -> Option<&AiProviderConfig> {
        self.providers.get(&slug(provider))
    }

    pub fn provider_mut(&mut self, provider: &str) -> &mut AiProviderConfig {
        self.providers.entry(slug(provider)).or_default()
    }

    pub fn active(&self) -> Option<(&str, &AiProviderConfig)> {
        let active = self.active_provider.as_deref()?;
        self.providers
            .get_key_value(&slug(active))
            .map(|(name, config)| (name.as_str(), config))
    }

    pub fn set_active(&mut self, provider: &str) {
        let provider = slug(provider);
        self.providers.entry(provider.clone()).or_default();
        self.active_provider = Some(provider);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_are_keyed_by_slug() {
        let mut config = AiConfig::default();
        config.provider_mut("OpenAI").model = Some("gpt".into());
        config.set_active(" openai ");
        let (name, active) = config.active().unwrap();
        assert_eq!(name, "openai");
        assert_eq!(active.model.as_deref(), Some("gpt"));
        assert!(config.provider("OPENAI").is_some());
    }
}
