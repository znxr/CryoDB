use i18n::t;
use std::{collections::HashMap, sync::Arc};

use ai::{CliAgent, CliProbe, Provider, ReasoningEffort};
use gpui::{App, AppContext, Context, Entity, Global, SharedString, Task};
use storage::{SecretLocation, Storage};

use engine::ai_setup::{AGENT_KEY, COMMAND_KEY, FAST_MODEL_KEY, REASONING_KEY};
pub use engine::ai_setup::{provider_from_slug, provider_slug, reasoning_from_slug};

#[derive(Clone, PartialEq, Debug)]
pub enum ModelList {
    Idle,
    Loading,
    Loaded(Arc<[SharedString]>),
    Failed(SharedString),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CliDetection {
    Idle,
    Detecting,
    Done(Arc<[CliProbe]>),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum KeyStatus {
    Missing,
    Saved,
    SessionOnly(SharedString),
    Unreadable(SharedString),
}

impl KeyStatus {
    pub fn is_present(&self) -> bool {
        matches!(self, Self::Saved | Self::SessionOnly(_))
    }
}

struct CachedKey {
    secret: Option<String>,
    status: KeyStatus,
}

pub struct AiStore {
    storage: Storage,
    config: storage::AiConfig,
    keys: HashMap<&'static str, CachedKey>,
    models: HashMap<&'static str, ModelList>,
    refresh: Option<Task<()>>,
    clis: CliDetection,
    detect: Option<Task<()>>,
}

struct GlobalAiStore(Entity<AiStore>);

impl Global for GlobalAiStore {}

impl AiStore {
    pub(crate) fn init(storage: Storage, cx: &mut App) {
        let loaded = storage.load_ai_config();
        if let Some(issue) = loaded.issue {
            eprintln!("cryo: {issue}");
        }
        let store = cx.new(|_| {
            let mut store = Self {
                storage,
                config: loaded.value,
                keys: HashMap::new(),
                models: HashMap::new(),
                refresh: None,
                clis: CliDetection::Idle,
                detect: None,
            };
            store.load_key(store.provider());
            store
        });
        cx.set_global(GlobalAiStore(store));
    }

    pub fn global(cx: &App) -> Option<Entity<AiStore>> {
        cx.try_global::<GlobalAiStore>()
            .map(|global| global.0.clone())
    }

    pub fn has_provider(&self) -> bool {
        self.config
            .active()
            .is_some_and(|(slug, _)| provider_from_slug(slug).is_some())
    }

    pub fn provider(&self) -> Provider {
        self.config
            .active()
            .and_then(|(slug, _)| provider_from_slug(slug))
            .unwrap_or_default()
    }

    fn provider_config(&self) -> Option<&storage::AiProviderConfig> {
        self.config.provider(provider_slug(self.provider()))
    }

    pub fn model(&self) -> SharedString {
        self.provider_config()
            .and_then(|config| config.model.as_deref())
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(|model| SharedString::from(model.to_string()))
            .unwrap_or_default()
    }

    pub fn base_url(&self) -> SharedString {
        self.provider_config()
            .and_then(|config| config.base_url.as_deref())
            .map(|url| SharedString::from(url.trim().to_string()))
            .unwrap_or_default()
    }

    pub fn reasoning(&self) -> ReasoningEffort {
        self.provider_config()
            .and_then(|config| config.extra.get(REASONING_KEY))
            .map_or(ReasoningEffort::Off, |slug| reasoning_from_slug(slug))
    }

    fn cli_extra(&self, key: &str) -> Option<&str> {
        self.config
            .provider(storage::providers::LOCAL_CLI)
            .and_then(|config| config.extra.get(key))
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    }

    pub fn cli_agent(&self) -> CliAgent {
        self.cli_extra(AGENT_KEY)
            .and_then(CliAgent::from_slug)
            .or_else(|| self.cli_extra(COMMAND_KEY).and_then(CliAgent::from_command))
            .unwrap_or_default()
    }

    pub fn cli_command(&self) -> SharedString {
        self.cli_extra(COMMAND_KEY)
            .and_then(|command| command.split_whitespace().next())
            .filter(|path| path.contains('/') || path.contains('\\'))
            .map(|path| SharedString::from(path.to_string()))
            .unwrap_or_default()
    }

    pub fn cli_fast_model(&self) -> SharedString {
        self.cli_extra(FAST_MODEL_KEY)
            .map(|model| SharedString::from(model.to_string()))
            .unwrap_or_default()
    }

    pub fn set_cli_fast_model(&mut self, model: impl Into<String>, cx: &mut Context<Self>) {
        let model = model.into().trim().to_string();
        let slug = storage::providers::LOCAL_CLI;
        self.config.set_active(slug);
        let extra = &mut self.config.provider_mut(slug).extra;
        if model.is_empty() {
            extra.remove(FAST_MODEL_KEY);
        } else {
            extra.insert(FAST_MODEL_KEY.into(), model);
        }
        self.save();
        cx.notify();
    }

    pub fn cli_detection(&self) -> CliDetection {
        self.clis.clone()
    }

    pub fn cli_probe(&self) -> Option<CliProbe> {
        let agent = self.cli_agent();
        match &self.clis {
            CliDetection::Done(probes) => probes.iter().find(|probe| probe.agent == agent).cloned(),
            _ => None,
        }
    }

    pub fn set_cli_agent(&mut self, agent: CliAgent, cx: &mut Context<Self>) {
        let slug = storage::providers::LOCAL_CLI;
        self.config.set_active(slug);
        let entry = self.config.provider_mut(slug);
        let changed = entry.extra.get(AGENT_KEY).map(String::as_str) != Some(agent.slug());
        entry.extra.insert(AGENT_KEY.into(), agent.slug().into());
        if changed {
            entry.model = agent
                .suggested_models()
                .first()
                .map(|model| model.to_string());
        }
        self.save();
        cx.notify();
    }

    pub fn set_cli_command(&mut self, path: impl Into<String>, cx: &mut Context<Self>) {
        let path = path.into().trim().to_string();
        let slug = storage::providers::LOCAL_CLI;
        self.config.set_active(slug);
        let extra = &mut self.config.provider_mut(slug).extra;
        if path.is_empty() {
            extra.remove(COMMAND_KEY);
        } else {
            extra.insert(COMMAND_KEY.into(), path);
        }
        self.save();
        cx.notify();
        self.detect_clis(cx);
    }

    pub fn detect_clis(&mut self, cx: &mut Context<Self>) {
        self.clis = CliDetection::Detecting;
        cx.notify();
        let agent = self.cli_agent();
        let command = self.cli_command().to_string();
        let receiver = runtime::spawn_result(async move {
            let mut probes = ai::detect_clis().await;
            if !command.is_empty()
                && let Some(custom) = ai::probe_cli(agent, &command).await
            {
                probes.retain(|probe| probe.agent != agent);
                probes.push(custom);
            }
            probes
        });
        self.detect = Some(cx.spawn(async move |this, cx| {
            let probes = receiver.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                this.clis = CliDetection::Done(probes.into());
                this.detect = None;
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn key_status(&self) -> KeyStatus {
        self.keys
            .get(provider_slug(self.provider()))
            .map_or(KeyStatus::Missing, |key| key.status.clone())
    }

    pub fn models(&self) -> ModelList {
        self.models
            .get(provider_slug(self.provider()))
            .cloned()
            .unwrap_or(ModelList::Idle)
    }

    pub fn model_options(&self) -> Vec<SharedString> {
        let mut options: Vec<SharedString> = match self.models() {
            _ if self.provider() == Provider::LocalCli => match self.cli_probe() {
                Some(probe) if !probe.models.is_empty() => {
                    probe.models.into_iter().map(SharedString::from).collect()
                }
                _ => self
                    .cli_agent()
                    .suggested_models()
                    .iter()
                    .map(|model| SharedString::new_static(model))
                    .collect(),
            },
            ModelList::Loaded(models) if !models.is_empty() => models.to_vec(),
            _ => self
                .provider()
                .suggested_models()
                .iter()
                .map(|model| SharedString::new_static(model))
                .collect(),
        };
        let current = self.model();
        if !current.is_empty() && !options.contains(&current) {
            options.insert(0, current);
        }
        options
    }

    fn load_key(&mut self, provider: Provider) {
        let slug = provider_slug(provider);
        if self.keys.contains_key(slug) {
            return;
        }
        let key = match self.storage.ai_api_key(slug) {
            Ok(Some(secret)) => CachedKey {
                secret: Some(secret),
                status: KeyStatus::Saved,
            },
            Ok(None) => CachedKey {
                secret: None,
                status: KeyStatus::Missing,
            },
            Err(error) => CachedKey {
                secret: None,
                status: KeyStatus::Unreadable(error.to_string().into()),
            },
        };
        self.keys.insert(slug, key);
    }

    fn config_for(&self, provider: Provider) -> ai::AiConfig {
        let slug = provider_slug(provider);
        let stored = self.config.provider(slug);
        let mut config = ai::AiConfig::new(
            provider,
            stored
                .and_then(|config| config.model.clone())
                .unwrap_or_default(),
        );
        config.base_url = stored
            .and_then(|config| config.base_url.clone())
            .unwrap_or_default();
        config.api_key = self
            .keys
            .get(slug)
            .and_then(|key| key.secret.clone())
            .unwrap_or_default();
        config.reasoning = self.reasoning();
        if provider == Provider::LocalCli {
            config.cli = ai::CliConfig {
                agent: self.cli_agent(),
                command: self.cli_command().to_string(),
                fast_model: self.cli_fast_model().to_string(),
            };
        }
        config
    }

    pub fn embedding_provider(&self) -> Provider {
        self.config
            .embedding_provider
            .as_deref()
            .and_then(provider_from_slug)
            .filter(|provider| ai::supports_embeddings(*provider))
            .unwrap_or_else(|| {
                let active = self.provider();
                if self.has_provider() && ai::supports_embeddings(active) {
                    active
                } else {
                    Provider::Ollama
                }
            })
    }

    pub fn embedding_model(&self) -> SharedString {
        self.config
            .embedding_model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(|model| SharedString::from(model.to_string()))
            .unwrap_or_else(|| {
                SharedString::new_static(ai::default_embedding_model(self.embedding_provider()))
            })
    }

    pub fn set_embedding_provider(&mut self, provider: Provider, cx: &mut Context<Self>) {
        if self.embedding_provider() == provider && self.config.embedding_provider.is_some() {
            return;
        }
        self.config.embedding_provider = Some(provider_slug(provider).to_string());
        self.config.embedding_model = None;
        self.load_key(provider);
        self.save();
        cx.notify();
    }

    pub fn set_embedding_model(&mut self, model: impl Into<String>, cx: &mut Context<Self>) {
        let model = model.into().trim().to_string();
        if model == self.embedding_model().as_ref() {
            return;
        }
        self.config.embedding_model = (!model.is_empty()).then_some(model);
        self.save();
        cx.notify();
    }

    pub fn embedding_config(&mut self) -> ai::EmbeddingConfig {
        let provider = self.embedding_provider();
        self.load_key(provider);
        let base = self.config_for(provider);
        ai::EmbeddingConfig {
            provider,
            base_url: base.base_url,
            api_key: base.api_key,
            model: self.embedding_model().to_string(),
        }
    }

    pub fn chat_config(&self, temperature: f32) -> Result<ai::AiConfig, SharedString> {
        if !self.has_provider() {
            return Err(SharedString::from(t(
                "Choose an AI provider in Settings > Cryo AI.",
            )));
        }
        let mut config = self.config_for(self.provider());
        if !config.reasoning.is_enabled() {
            config.temperature = Some(temperature);
        }
        config
            .validate()
            .map_err(|error| SharedString::from(error.to_string()))?;
        Ok(config)
    }

    pub fn is_ready(&self) -> bool {
        self.chat_config(0.0).is_ok()
    }

    fn save(&mut self) {
        if let Err(error) = self.storage.save_ai_config(&self.config) {
            eprintln!("cryo: failed to save the AI configuration: {error}");
        }
    }

    pub fn set_provider(&mut self, provider: Provider, cx: &mut Context<Self>) {
        if self.has_provider() && self.provider() == provider {
            return;
        }
        let slug = provider_slug(provider);
        self.config.set_active(slug);
        let entry = self.config.provider_mut(slug);
        if entry
            .model
            .as_deref()
            .is_none_or(|model| model.trim().is_empty())
        {
            entry.model = provider
                .suggested_models()
                .first()
                .map(|model| model.to_string());
        }
        self.save();
        self.load_key(provider);
        cx.notify();
        if !matches!(self.models(), ModelList::Loaded(_)) {
            self.refresh_models(cx);
        }
    }

    pub fn set_model(&mut self, model: impl Into<String>, cx: &mut Context<Self>) {
        let model = model.into().trim().to_string();
        if model == self.model().as_ref() {
            return;
        }
        let slug = provider_slug(self.provider());
        self.config.set_active(slug);
        self.config.provider_mut(slug).model = (!model.is_empty()).then_some(model);
        self.save();
        cx.notify();
    }

    pub fn set_base_url(&mut self, url: impl Into<String>, cx: &mut Context<Self>) {
        let url = url.into().trim().trim_end_matches('/').to_string();
        if url == self.base_url().as_ref() {
            return;
        }
        let slug = provider_slug(self.provider());
        self.config.set_active(slug);
        self.config.provider_mut(slug).base_url = (!url.is_empty()).then_some(url);
        self.save();
        self.models.remove(slug);
        cx.notify();
        self.refresh_models(cx);
    }

    pub fn set_reasoning(&mut self, effort: ReasoningEffort, cx: &mut Context<Self>) {
        let slug = provider_slug(self.provider());
        self.config.set_active(slug);
        let extra = &mut self.config.provider_mut(slug).extra;
        if effort.is_enabled() {
            extra.insert(REASONING_KEY.into(), effort.as_str().into());
        } else {
            extra.remove(REASONING_KEY);
        }
        self.save();
        cx.notify();
    }

    pub fn set_api_key(
        &mut self,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        let provider = self.provider();
        let slug = provider_slug(provider);
        let key = key
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty());
        let current = self.keys.get(slug).and_then(|cached| cached.secret.clone());
        if key == current {
            return Ok(());
        }
        let location = self
            .storage
            .set_ai_api_key(slug, key.as_deref())
            .map_err(|error| SharedString::from(error.to_string()))?;
        let status = match location {
            None => KeyStatus::Missing,
            Some(SecretLocation::Keyring) => KeyStatus::Saved,
            Some(SecretLocation::Session { reason }) => KeyStatus::SessionOnly(reason.into()),
        };
        self.keys.insert(
            slug,
            CachedKey {
                secret: key,
                status,
            },
        );
        if !self.has_provider() {
            self.config.set_active(slug);
            self.save();
        }
        self.models.remove(slug);
        cx.notify();
        self.refresh_models(cx);
        Ok(())
    }

    pub fn refresh_models(&mut self, cx: &mut Context<Self>) {
        if self.provider() == Provider::LocalCli {
            self.detect_clis(cx);
            return;
        }
        let provider = self.provider();
        let slug = provider_slug(provider);
        let config = self.config_for(provider);
        if provider.requires_api_key() && config.api_key.trim().is_empty() {
            self.models.insert(slug, ModelList::Idle);
            self.refresh = None;
            cx.notify();
            return;
        }
        self.models.insert(slug, ModelList::Loading);
        cx.notify();
        let receiver = runtime::spawn_result(async move { ai::list_models(&config).await });
        self.refresh = Some(cx.spawn(async move |this, cx| {
            let state = match receiver.await {
                Ok(Ok(models)) => ModelList::Loaded(
                    models
                        .into_iter()
                        .map(SharedString::from)
                        .collect::<Vec<_>>()
                        .into(),
                ),
                Ok(Err(error)) => ModelList::Failed(error.to_string().into()),
                Err(_) => ModelList::Idle,
            };
            this.update(cx, |this, cx| {
                if this.provider() == provider
                    && let ModelList::Loaded(models) = &state
                    && let Some(model) = installed_default(provider, &this.model(), models)
                {
                    this.set_model(model.to_string(), cx);
                }
                this.models.insert(slug, state);
                this.refresh = None;
                cx.notify();
            })
            .ok();
        }));
    }
}

pub fn short_model_label(model: &str, max_chars: usize) -> String {
    let name = model.rsplit('/').next().unwrap_or(model);
    if name.chars().count() <= max_chars {
        return name.to_string();
    }
    let mut short: String = name.chars().take(max_chars.saturating_sub(1)).collect();
    short.push('…');
    short
}

fn installed_default(
    provider: Provider,
    current: &str,
    models: &[SharedString],
) -> Option<SharedString> {
    if provider.requires_api_key()
        || models.is_empty()
        || models.iter().any(|model| model.as_ref() == current)
        || !(current.is_empty() || provider.suggested_models().contains(&current))
    {
        return None;
    }
    models
        .iter()
        .find(|model| !model.ends_with(":cloud"))
        .or_else(|| models.first())
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_model_names_are_shortened() {
        assert_eq!(short_model_label("qwen3", 28), "qwen3");
        assert_eq!(short_model_label("anthropic/claude-x", 28), "claude-x");
        let short = short_model_label(
            "hf.co/yuxinlu1/gemma-4-12B-coder-fable5-composer2.5-v1-GGUF:Q2_K",
            28,
        );
        assert_eq!(short.chars().count(), 28);
        assert!(short.starts_with("gemma-4-12B"));
        assert!(short.ends_with('…'));
    }

    #[test]
    fn a_local_server_switches_from_a_missing_suggestion_to_an_installed_model() {
        let installed: Vec<SharedString> =
            vec!["deepseek-v4.1-flash:cloud".into(), "ministral-3:3b".into()];
        assert_eq!(
            installed_default(Provider::Ollama, "qwen3", &installed)
                .as_ref()
                .map(|model| model.as_ref()),
            Some("ministral-3:3b")
        );
        assert_eq!(
            installed_default(Provider::Ollama, "ministral-3:3b", &installed),
            None
        );
        assert_eq!(
            installed_default(Provider::Ollama, "my-own-model", &installed),
            None
        );
        assert_eq!(
            installed_default(Provider::Anthropic, "claude-opus-5-5", &installed),
            None
        );
        let only_cloud: Vec<SharedString> = vec!["minimax-m3.1-flash:cloud".into()];
        assert_eq!(
            installed_default(Provider::Ollama, "", &only_cloud)
                .as_ref()
                .map(|model| model.as_ref()),
            Some("minimax-m3.1-flash:cloud")
        );
    }

    #[test]
    fn provider_slugs_roundtrip() {
        for provider in Provider::ALL {
            assert_eq!(provider_from_slug(provider_slug(provider)), Some(provider));
        }
        assert_eq!(provider_from_slug(" OpenAI "), Some(Provider::OpenAi));
        assert_eq!(provider_from_slug("local-cli"), Some(Provider::LocalCli));
        assert_eq!(provider_from_slug("nope"), None);
    }

    #[test]
    fn reasoning_slugs_parse() {
        assert_eq!(reasoning_from_slug("High"), ReasoningEffort::High);
        assert_eq!(reasoning_from_slug("nope"), ReasoningEffort::Off);
        for effort in [
            ReasoningEffort::Off,
            ReasoningEffort::Low,
            ReasoningEffort::Medium,
            ReasoningEffort::High,
        ] {
            assert_eq!(reasoning_from_slug(effort.as_str()), effort);
        }
    }
}
