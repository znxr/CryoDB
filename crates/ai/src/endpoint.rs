use crate::config::{AiConfig, Provider, WireFormat};
use crate::error::AiError;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Endpoint {
    pub wire: WireFormat,
    pub url: String,
}

pub fn resolve_endpoint(config: &AiConfig) -> Result<Endpoint, AiError> {
    let base = config.effective_base_url().trim_end_matches('/');
    if base.is_empty() {
        return Err(AiError::NotConfigured(String::from(
            "The AI endpoint is empty. Set a base URL in Settings > AI.",
        )));
    }
    if let Some(endpoint) = explicit_endpoint(base) {
        return Ok(endpoint);
    }
    let wire = config
        .wire
        .unwrap_or_else(|| implied_wire(config.provider, base));
    let url = match wire {
        WireFormat::AnthropicMessages if ends_with_version(base) => format!("{base}/messages"),
        WireFormat::AnthropicMessages => format!("{base}/v1/messages"),
        WireFormat::OpenAiChat => openai_url(base, "chat/completions"),
        WireFormat::OpenAiResponses => openai_url(base, "responses"),
        WireFormat::OllamaChat if base.ends_with("/api") => format!("{base}/chat"),
        WireFormat::OllamaChat => format!("{base}/api/chat"),
    };
    Ok(Endpoint { wire, url })
}

fn explicit_endpoint(base: &str) -> Option<Endpoint> {
    let endpoint = |wire, url: String| Some(Endpoint { wire, url });
    if base.contains("/chat/completions") {
        return endpoint(WireFormat::OpenAiChat, base.to_string());
    }
    if base.ends_with("/responses") {
        return endpoint(WireFormat::OpenAiResponses, base.to_string());
    }
    if base.contains("/v1/messages") || base.ends_with("/messages") {
        return endpoint(WireFormat::AnthropicMessages, base.to_string());
    }
    if base.contains("/api/chat") {
        return endpoint(WireFormat::OllamaChat, base.to_string());
    }
    if let Some(prefix) = base.strip_suffix("/api/generate") {
        return endpoint(WireFormat::OllamaChat, format!("{prefix}/api/chat"));
    }
    None
}

fn implied_wire(provider: Provider, base: &str) -> WireFormat {
    if provider == Provider::Ollama && ends_with_version(base) {
        return WireFormat::OpenAiChat;
    }
    provider.default_wire()
}

fn openai_url(base: &str, path: &str) -> String {
    if ends_with_version(base) || base.ends_with("/api") {
        format!("{base}/{path}")
    } else {
        format!("{base}/v1/{path}")
    }
}

fn ends_with_version(base: &str) -> bool {
    let Some(segment) = base.rsplit('/').next() else {
        return false;
    };
    let Some(rest) = segment.strip_prefix('v') else {
        return false;
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && rest[digits..].chars().all(|ch| ch.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(provider: Provider, base: &str) -> Endpoint {
        resolve_endpoint(&AiConfig::new(provider, "m").with_base_url(base)).unwrap()
    }

    #[test]
    fn provider_defaults_resolve_to_their_native_endpoints() {
        assert_eq!(
            resolve(Provider::Anthropic, ""),
            Endpoint {
                wire: WireFormat::AnthropicMessages,
                url: String::from("https://api.anthropic.com/v1/messages"),
            }
        );
        assert_eq!(
            resolve(Provider::OpenAi, "").url,
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            resolve(Provider::OpenRouter, "").url,
            "https://openrouter.ai/api/v1/chat/completions"
        );
        assert_eq!(
            resolve(Provider::Groq, "").url,
            "https://api.groq.com/openai/v1/chat/completions"
        );
        assert_eq!(
            resolve(Provider::Ollama, ""),
            Endpoint {
                wire: WireFormat::OllamaChat,
                url: String::from("http://localhost:11434/api/chat"),
            }
        );
    }

    #[test]
    fn explicit_paths_win_over_the_provider() {
        assert_eq!(
            resolve(Provider::Anthropic, "http://proxy/v1/chat/completions/").wire,
            WireFormat::OpenAiChat
        );
        assert_eq!(
            resolve(Provider::Custom, "https://api.openai.com/v1/responses").wire,
            WireFormat::OpenAiResponses
        );
        assert_eq!(
            resolve(Provider::Custom, "https://gw.example/v1/messages").wire,
            WireFormat::AnthropicMessages
        );
        assert_eq!(
            resolve(Provider::Custom, "http://box:11434/api/generate"),
            Endpoint {
                wire: WireFormat::OllamaChat,
                url: String::from("http://box:11434/api/chat"),
            }
        );
    }

    #[test]
    fn bare_hosts_and_version_suffixes_are_completed() {
        assert_eq!(
            resolve(Provider::Vllm, "http://gpu:8000").url,
            "http://gpu:8000/v1/chat/completions"
        );
        assert_eq!(
            resolve(Provider::Anthropic, "https://gw.example/v1").url,
            "https://gw.example/v1/messages"
        );
        assert_eq!(
            resolve(Provider::Ollama, "http://localhost:11434/api").url,
            "http://localhost:11434/api/chat"
        );
        assert_eq!(
            resolve(Provider::Ollama, "http://localhost:11434/v1"),
            Endpoint {
                wire: WireFormat::OpenAiChat,
                url: String::from("http://localhost:11434/v1/chat/completions"),
            }
        );
        assert_eq!(
            resolve(Provider::Custom, "https://g.example/v1beta").url,
            "https://g.example/v1beta/chat/completions"
        );
    }

    #[test]
    fn wire_override_selects_responses_api() {
        let mut config = AiConfig::new(Provider::OpenAi, "gpt-5");
        config.wire = Some(WireFormat::OpenAiResponses);
        assert_eq!(
            resolve_endpoint(&config).unwrap().url,
            "https://api.openai.com/v1/responses"
        );
    }

    #[test]
    fn custom_without_base_url_is_an_error() {
        assert!(resolve_endpoint(&AiConfig::new(Provider::Custom, "m")).is_err());
    }
}
