use std::time::Duration;

use serde_json::Value;

use crate::config::{AiConfig, WireFormat};
use crate::endpoint::resolve_endpoint;
use crate::error::AiError;
use crate::providers::ANTHROPIC_API_VERSION;

const LIST_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const NON_CHAT_MARKERS: [&str; 11] = [
    "embed",
    "whisper",
    "tts",
    "dall-e",
    "moderation",
    "transcribe",
    "davinci",
    "babbage",
    "gpt-image",
    "rerank",
    "search",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModelsFormat {
    Anthropic,
    OpenAi,
    Ollama,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ModelsRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub format: ModelsFormat,
}

impl std::fmt::Debug for ModelsRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelsRequest")
            .field("url", &self.url)
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

fn sibling(url: &str, suffixes: &[&str], replacement: &str) -> String {
    let trimmed = url.trim_end_matches('/');
    for suffix in suffixes {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            return format!("{prefix}{replacement}");
        }
    }
    format!("{trimmed}{replacement}")
}

pub fn models_request(config: &AiConfig) -> Result<ModelsRequest, AiError> {
    let endpoint = resolve_endpoint(config)?;
    let key = config.api_key.trim();
    if config.provider.requires_api_key() && key.is_empty() {
        return Err(AiError::NotConfigured(format!(
            "{} needs an API key before its models can be listed.",
            config.provider
        )));
    }
    let mut headers = Vec::new();
    let (url, format) = match endpoint.wire {
        WireFormat::AnthropicMessages => {
            headers.push((
                String::from("anthropic-version"),
                String::from(ANTHROPIC_API_VERSION),
            ));
            if !key.is_empty() {
                headers.push((String::from("x-api-key"), key.to_string()));
            }
            (
                sibling(&endpoint.url, &["/messages"], "/models?limit=1000"),
                ModelsFormat::Anthropic,
            )
        }
        WireFormat::OpenAiChat | WireFormat::OpenAiResponses => {
            if !key.is_empty() {
                headers.push((String::from("authorization"), format!("Bearer {key}")));
            }
            (
                sibling(
                    &endpoint.url,
                    &["/chat/completions", "/responses"],
                    "/models",
                ),
                ModelsFormat::OpenAi,
            )
        }
        WireFormat::OllamaChat => {
            if !key.is_empty() {
                headers.push((String::from("authorization"), format!("Bearer {key}")));
            }
            (
                sibling(&endpoint.url, &["/chat"], "/tags"),
                ModelsFormat::Ollama,
            )
        }
    };
    headers.extend(config.extra_headers.iter().cloned());
    Ok(ModelsRequest {
        url,
        headers,
        format,
    })
}

fn is_chat_model(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    !NON_CHAT_MARKERS.iter().any(|marker| lower.contains(marker))
}

pub fn parse_models(format: ModelsFormat, body: &str) -> Result<Vec<String>, AiError> {
    let value: Value =
        serde_json::from_str(body).map_err(|error| AiError::Parse(error.to_string()))?;
    let mut models = match format {
        ModelsFormat::Anthropic | ModelsFormat::OpenAi => value
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| AiError::Parse(String::from("the model list has no `data` array")))?
            .iter()
            .filter_map(|model| model.get("id").and_then(Value::as_str))
            .filter(|id| format == ModelsFormat::Anthropic || is_chat_model(id))
            .map(str::to_string)
            .collect::<Vec<_>>(),
        ModelsFormat::Ollama => value
            .get("models")
            .and_then(Value::as_array)
            .ok_or_else(|| AiError::Parse(String::from("the model list has no `models` array")))?
            .iter()
            .filter(|model| {
                model
                    .get("capabilities")
                    .and_then(Value::as_array)
                    .is_none_or(|capabilities| {
                        capabilities
                            .iter()
                            .any(|capability| capability.as_str() == Some("completion"))
                    })
            })
            .filter_map(|model| {
                model
                    .get("name")
                    .or_else(|| model.get("model"))
                    .and_then(Value::as_str)
            })
            .map(str::to_string)
            .collect::<Vec<_>>(),
    };
    if format != ModelsFormat::Anthropic {
        models.sort_by_key(|model| model.to_ascii_lowercase());
    }
    models.dedup();
    Ok(models)
}

pub async fn list_models(config: &AiConfig) -> Result<Vec<String>, AiError> {
    let request = models_request(config)?;
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(LIST_TIMEOUT)
        .user_agent(concat!("Cryo/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| AiError::Network(error.to_string()))?;
    let mut builder = client.get(&request.url);
    for (name, value) in &request.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    let response = builder.send().await.map_err(|error| {
        if error.is_timeout() {
            AiError::Timeout
        } else {
            AiError::Network(error.to_string())
        }
    })?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|error| AiError::Network(error.to_string()))?;
    if !status.is_success() {
        return Err(AiError::from_status(status.as_u16(), &body, None));
    }
    parse_models(request.format, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Provider;

    #[test]
    fn urls_are_derived_from_the_chat_endpoint() {
        let anthropic =
            models_request(&AiConfig::new(Provider::Anthropic, "").with_api_key("sk-ant")).unwrap();
        assert_eq!(
            anthropic.url,
            "https://api.anthropic.com/v1/models?limit=1000"
        );
        assert!(
            anthropic
                .headers
                .contains(&(String::from("x-api-key"), String::from("sk-ant")))
        );
        let openai =
            models_request(&AiConfig::new(Provider::OpenAi, "").with_api_key("sk")).unwrap();
        assert_eq!(openai.url, "https://api.openai.com/v1/models");
        assert_eq!(openai.format, ModelsFormat::OpenAi);
        let ollama = models_request(&AiConfig::new(Provider::Ollama, "")).unwrap();
        assert_eq!(ollama.url, "http://localhost:11434/api/tags");
        let ollama_v1 = models_request(
            &AiConfig::new(Provider::Ollama, "").with_base_url("http://box:11434/v1"),
        )
        .unwrap();
        assert_eq!(ollama_v1.url, "http://box:11434/v1/models");
        assert_eq!(ollama_v1.format, ModelsFormat::OpenAi);
    }

    #[test]
    fn hosted_providers_need_a_key_to_list_models() {
        assert!(matches!(
            models_request(&AiConfig::new(Provider::OpenAi, "")),
            Err(AiError::NotConfigured(_))
        ));
        let debug = format!(
            "{:?}",
            models_request(&AiConfig::new(Provider::OpenAi, "").with_api_key("sk-secret")).unwrap()
        );
        assert!(!debug.contains("sk-secret"));
    }

    #[test]
    fn openai_lists_keep_chat_models_only() {
        let body = r#"{"data":[{"id":"gpt-5"},{"id":"text-embedding-3-small"},{"id":"gpt-4.1"},{"id":"whisper-1"},{"id":"gpt-5"}]}"#;
        assert_eq!(
            parse_models(ModelsFormat::OpenAi, body).unwrap(),
            vec![String::from("gpt-4.1"), String::from("gpt-5")]
        );
    }

    #[test]
    fn anthropic_lists_keep_provider_order() {
        let body =
            r#"{"data":[{"id":"claude-sonnet-4-5"},{"id":"claude-haiku-4-5"}],"has_more":false}"#;
        assert_eq!(
            parse_models(ModelsFormat::Anthropic, body).unwrap(),
            vec![
                String::from("claude-sonnet-4-5"),
                String::from("claude-haiku-4-5")
            ]
        );
    }

    #[test]
    fn ollama_lists_skip_embedding_only_models() {
        let body = r#"{"models":[
            {"name":"qwen3:8b","capabilities":["completion","tools"]},
            {"name":"bge-m3:latest","capabilities":["embedding"]},
            {"name":"llama3.1:latest"}
        ]}"#;
        assert_eq!(
            parse_models(ModelsFormat::Ollama, body).unwrap(),
            vec![String::from("llama3.1:latest"), String::from("qwen3:8b")]
        );
        assert!(parse_models(ModelsFormat::Ollama, "{}").is_err());
        assert!(parse_models(ModelsFormat::OpenAi, "nope").is_err());
    }
}
