use ai::{CliAgent, CliConfig, Provider, ReasoningEffort};
use storage::Storage;

pub const REASONING_KEY: &str = "reasoning";
pub const AGENT_KEY: &str = "agent";
pub const COMMAND_KEY: &str = "command";
pub const FAST_MODEL_KEY: &str = "fast_model";

pub const fn provider_slug(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => storage::providers::ANTHROPIC,
        Provider::OpenAi => storage::providers::OPENAI,
        Provider::OpenRouter => storage::providers::OPENROUTER,
        Provider::Groq => storage::providers::GROQ,
        Provider::LmStudio => storage::providers::LMSTUDIO,
        Provider::Vllm => storage::providers::VLLM,
        Provider::Ollama => storage::providers::OLLAMA,
        Provider::Custom => storage::providers::CUSTOM,
        Provider::LocalCli => storage::providers::LOCAL_CLI,
    }
}

pub fn provider_from_slug(slug: &str) -> Option<Provider> {
    let slug = slug.trim();
    Provider::ALL
        .into_iter()
        .find(|provider| provider_slug(*provider).eq_ignore_ascii_case(slug))
}

pub fn reasoning_from_slug(slug: &str) -> ReasoningEffort {
    match slug.trim().to_ascii_lowercase().as_str() {
        "low" => ReasoningEffort::Low,
        "medium" => ReasoningEffort::Medium,
        "high" => ReasoningEffort::High,
        _ => ReasoningEffort::Off,
    }
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

pub fn active_config(storage: &Storage) -> Option<ai::AiConfig> {
    let stored = storage.load_ai_config().value;
    let (slug, settings) = stored.active()?;
    let provider = provider_from_slug(slug)?;
    let mut config = ai::AiConfig::new(
        provider,
        non_empty(settings.model.as_deref())
            .unwrap_or_default()
            .to_string(),
    );
    config.base_url = non_empty(settings.base_url.as_deref())
        .unwrap_or_default()
        .to_string();
    config.api_key = storage
        .ai_api_key(provider_slug(provider))
        .ok()
        .flatten()
        .unwrap_or_default();
    config.reasoning = settings
        .extra
        .get(REASONING_KEY)
        .map_or(ReasoningEffort::Off, |slug| reasoning_from_slug(slug));
    if provider == Provider::LocalCli {
        let extra = |key: &str| non_empty(settings.extra.get(key).map(String::as_str));
        config.cli = CliConfig {
            agent: extra(AGENT_KEY)
                .and_then(CliAgent::from_slug)
                .or_else(|| extra(COMMAND_KEY).and_then(CliAgent::from_command))
                .unwrap_or_default(),
            command: extra(COMMAND_KEY)
                .and_then(|command| command.split_whitespace().next())
                .filter(|path| path.contains('/') || path.contains('\\'))
                .unwrap_or_default()
                .to_string(),
            fast_model: extra(FAST_MODEL_KEY).unwrap_or_default().to_string(),
        };
    }
    Some(config)
}
