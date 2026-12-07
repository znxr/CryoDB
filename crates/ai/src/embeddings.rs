use std::time::Duration;

use serde_json::{Value, json};

use crate::{config::Provider, error::AiError};

const TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct EmbeddingConfig {
    pub provider: Provider,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

pub fn supports_embeddings(provider: Provider) -> bool {
    matches!(
        provider,
        Provider::OpenAi
            | Provider::Ollama
            | Provider::LmStudio
            | Provider::Vllm
            | Provider::Custom
    )
}

pub fn default_embedding_model(provider: Provider) -> &'static str {
    match provider {
        Provider::OpenAi => "text-embedding-3-small",
        Provider::Ollama => "nomic-embed-text",
        _ => "",
    }
}

fn default_base(provider: Provider) -> &'static str {
    match provider {
        Provider::OpenAi => "https://api.openai.com/v1",
        Provider::Ollama => "http://localhost:11434",
        Provider::LmStudio => "http://localhost:1234/v1",
        Provider::Vllm => "http://localhost:8000/v1",
        _ => "",
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct EmbeddingRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
    pub ollama: bool,
}

pub fn embedding_request(
    config: &EmbeddingConfig,
    text: &str,
) -> Result<EmbeddingRequest, AiError> {
    if !supports_embeddings(config.provider) {
        return Err(AiError::NotConfigured(format!(
            "{} has no embeddings API. Choose OpenAI, Ollama or an OpenAI-compatible server for embeddings.",
            config.provider
        )));
    }
    let model = config.model.trim();
    if model.is_empty() {
        return Err(AiError::NotConfigured(String::from(
            "Choose an embedding model in Settings › Cryo AI.",
        )));
    }
    let base = config.base_url.trim();
    let base = if base.is_empty() {
        default_base(config.provider)
    } else {
        base
    };
    if base.is_empty() {
        return Err(AiError::NotConfigured(String::from(
            "Set the base URL of the embeddings server.",
        )));
    }
    let base = base.trim_end_matches('/');
    let ollama = config.provider == Provider::Ollama;
    let url = if ollama {
        let root = base.trim_end_matches("/v1").trim_end_matches("/api");
        format!("{root}/api/embed")
    } else if base.ends_with("/embeddings") {
        base.to_string()
    } else {
        format!("{base}/embeddings")
    };
    let mut headers = Vec::new();
    let key = config.api_key.trim();
    if !key.is_empty() {
        headers.push((String::from("authorization"), format!("Bearer {key}")));
    } else if config.provider.requires_api_key() {
        return Err(AiError::NotConfigured(format!(
            "{} needs an API key for embeddings.",
            config.provider
        )));
    }
    Ok(EmbeddingRequest {
        url,
        headers,
        body: json!({ "model": model, "input": text }),
        ollama,
    })
}

pub fn parse_embedding(ollama: bool, body: &str) -> Result<Vec<f32>, AiError> {
    let value: Value =
        serde_json::from_str(body).map_err(|error| AiError::Parse(error.to_string()))?;
    let vector = if ollama {
        value
            .get("embeddings")
            .and_then(Value::as_array)
            .and_then(|list| list.first())
            .or_else(|| value.get("embedding"))
    } else {
        value
            .get("data")
            .and_then(Value::as_array)
            .and_then(|list| list.first())
            .and_then(|item| item.get("embedding"))
    };
    let vector = vector
        .and_then(Value::as_array)
        .ok_or_else(|| AiError::Parse(String::from("the response has no embedding")))?;
    vector
        .iter()
        .map(|number| {
            number
                .as_f64()
                .map(|number| number as f32)
                .ok_or_else(|| AiError::Parse(String::from("the embedding has a non-number")))
        })
        .collect()
}

pub async fn embed(config: &EmbeddingConfig, text: &str) -> Result<Vec<f32>, AiError> {
    let request = embedding_request(config, text)?;
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TIMEOUT)
        .user_agent(concat!("Cryo/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| AiError::Network(error.to_string()))?;
    let mut builder = client.post(&request.url).json(&request.body);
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
    parse_embedding(request.ollama, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(provider: Provider, base: &str) -> EmbeddingConfig {
        EmbeddingConfig {
            provider,
            base_url: base.into(),
            api_key: "k".into(),
            model: "m".into(),
        }
    }

    #[test]
    fn endpoints_per_provider() {
        assert_eq!(
            embedding_request(&config(Provider::Ollama, "http://box:11434/v1/"), "hi")
                .unwrap()
                .url,
            "http://box:11434/api/embed"
        );
        assert_eq!(
            embedding_request(&config(Provider::OpenAi, ""), "hi")
                .unwrap()
                .url,
            "https://api.openai.com/v1/embeddings"
        );
        assert!(embedding_request(&config(Provider::Anthropic, ""), "hi").is_err());
    }

    #[test]
    fn parses_both_shapes() {
        assert_eq!(
            parse_embedding(true, r#"{"embeddings":[[0.5,-1]]}"#).unwrap(),
            vec![0.5, -1.0]
        );
        assert_eq!(
            parse_embedding(false, r#"{"data":[{"embedding":[1,2]}]}"#).unwrap(),
            vec![1.0, 2.0]
        );
    }
}
