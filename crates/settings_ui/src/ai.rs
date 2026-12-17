use ai::{CliAgent, Provider, ReasoningEffort};
use domain::NotificationLevel;
use settings::{AiStore, AssistantSettings, CliDetection, KeyStatus, ModelList};
use ui::prelude::*;

use crate::{
    controls::{segmented, switch},
    row::SettingRow,
};

const INPUT_WIDTH: Pixels = px(260.);
const TEMPERATURES: &[(&str, f32)] = &[("0.0", 0.0), ("0.2", 0.2), ("0.5", 0.5), ("1.0", 1.0)];
const EFFORTS: [ReasoningEffort; 4] = [
    ReasoningEffort::Off,
    ReasoningEffort::Low,
    ReasoningEffort::Medium,
    ReasoningEffort::High,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AiField {
    ApiKey,
    BaseUrl,
    Model,
    FastModel,
    EmbeddingModel,
}

impl AiField {
    pub(crate) const ALL: [AiField; 5] = [
        AiField::ApiKey,
        AiField::BaseUrl,
        AiField::Model,
        AiField::FastModel,
        AiField::EmbeddingModel,
    ];

    fn index(self) -> usize {
        self as usize
    }

    pub(crate) fn build(
        self,
        text: String,
        placeholder: SharedString,
        cx: &mut Context<TextInput>,
    ) -> TextInput {
        let input = TextInput::new(cx)
            .compact()
            .mono()
            .placeholder(placeholder)
            .with_text(text);
        match self {
            AiField::ApiKey => input.masked(),
            AiField::BaseUrl | AiField::Model | AiField::FastModel | AiField::EmbeddingModel => {
                input
            }
        }
    }

    pub(crate) fn snapshot(self, store: Option<&AiStore>) -> (String, SharedString) {
        store.map_or_else(Default::default, |store| {
            (self.current(store), self.placeholder(store))
        })
    }

    pub(crate) fn current(self, store: &AiStore) -> String {
        match self {
            AiField::ApiKey => String::new(),
            AiField::BaseUrl if store.provider() == Provider::LocalCli => {
                store.cli_command().to_string()
            }
            AiField::BaseUrl => store.base_url().to_string(),
            AiField::Model => store.model().to_string(),
            AiField::FastModel => store.cli_fast_model().to_string(),
            AiField::EmbeddingModel => store.embedding_model().to_string(),
        }
    }

    pub(crate) fn placeholder(self, store: &AiStore) -> SharedString {
        let provider = store.provider();
        if provider == Provider::LocalCli {
            return match self {
                AiField::BaseUrl => store
                    .cli_probe()
                    .map(|probe| SharedString::from(probe.path.display().to_string()))
                    .unwrap_or_else(|| SharedString::from(store.cli_agent().binary())),
                AiField::Model => t("The CLI's default model").into(),
                AiField::FastModel => match store.cli_agent().fast_model() {
                    "" => t("Same as the chat model").into(),
                    model => SharedString::new_static(model),
                },
                AiField::ApiKey => SharedString::default(),
                AiField::EmbeddingModel => "nomic-embed-text".into(),
            };
        }
        match self {
            AiField::ApiKey => match store.key_status() {
                KeyStatus::Saved => t("Saved in the system keyring").into(),
                KeyStatus::SessionOnly(_) => t("Kept until Cryo quits").into(),
                _ if provider.requires_api_key() => t("Paste an API key").into(),
                _ => t("Optional").into(),
            },
            AiField::BaseUrl => match provider.default_base_url() {
                "" => "https://host/v1".into(),
                url => url.into(),
            },
            AiField::FastModel => SharedString::default(),
            AiField::EmbeddingModel => {
                match ai::default_embedding_model(store.embedding_provider()) {
                    "" => t("Embedding model id").into(),
                    model => SharedString::new_static(model),
                }
            }
            AiField::Model => provider
                .suggested_models()
                .first()
                .map_or(t("Model id").into(), |model| {
                    SharedString::new_static(model)
                }),
        }
    }

    pub(crate) fn apply(self, text: &str, store: &Entity<AiStore>, cx: &mut App) {
        match self {
            AiField::ApiKey => {
                if text.trim().is_empty() {
                    return;
                }
                let key = text.trim().to_string();
                let result = store.update(cx, |store, cx| store.set_api_key(Some(key), cx));
                if let Err(message) = result {
                    session::notify(
                        cx,
                        NotificationLevel::Warning,
                        t("Could not save the API key"),
                        message,
                    );
                }
            }
            AiField::BaseUrl if store.read(cx).provider() == Provider::LocalCli => {
                let path = text.trim().to_string();
                store.update(cx, |store, cx| store.set_cli_command(path, cx));
            }
            AiField::BaseUrl => {
                let url = text.trim().to_string();
                if !(url.is_empty() || url.starts_with("http://") || url.starts_with("https://")) {
                    session::notify(
                        cx,
                        NotificationLevel::Warning,
                        t("Invalid base URL"),
                        t("The base URL must start with http:// or https://."),
                    );
                    return;
                }
                store.update(cx, |store, cx| store.set_base_url(url, cx));
            }
            AiField::Model => {
                let model = text.trim().to_string();
                if model.is_empty() {
                    return;
                }
                store.update(cx, |store, cx| store.set_model(model, cx));
            }
            AiField::FastModel => {
                let model = text.trim().to_string();
                store.update(cx, |store, cx| store.set_cli_fast_model(model, cx));
            }
            AiField::EmbeddingModel => {
                let model = text.trim().to_string();
                store.update(cx, |store, cx| store.set_embedding_model(model, cx));
            }
        }
    }
}

fn embedding_rows(
    store: &Entity<AiStore>,
    state: &AiStore,
    inputs: &[Entity<TextInput>],
) -> Vec<SettingRow> {
    let current = state.embedding_provider();
    let select = Select::new("ai-embedding-provider", current.label())
        .icon(IconName::Sparkles)
        .size(ButtonSize::Compact)
        .options(
            Provider::ALL
                .into_iter()
                .filter(|provider| ai::supports_embeddings(*provider))
                .map(|provider| {
                    let store = store.clone();
                    SelectOption::new(provider.label())
                        .selected(provider == current)
                        .on_select(move |_, cx| {
                            store
                                .update(cx, |store, cx| store.set_embedding_provider(provider, cx));
                        })
                }),
        );
    vec![
        SettingRow::new(
            "assistant.embedding_provider",
            t("Embeddings"),
            t(
                "Turns text into vectors for semantic search over vector columns. Uses that provider's key and base URL.",
            ),
            select,
        ),
        SettingRow::new(
            "assistant.embedding_model",
            t("Embedding model"),
            t(
                "Its vectors must have as many dimensions as the column you search. Press Enter to save.",
            ),
            input(inputs, AiField::EmbeddingModel),
        ),
    ]
}

fn input(inputs: &[Entity<TextInput>], field: AiField) -> Div {
    div()
        .w(INPUT_WIDTH)
        .children(inputs.get(field.index()).cloned())
}

fn effort_label(effort: ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::Off => t("Off"),
        ReasoningEffort::Low => t("Low"),
        ReasoningEffort::Medium => t("Medium"),
        ReasoningEffort::High => t("High"),
    }
}

pub(crate) fn rows(
    assistant: &AssistantSettings,
    inputs: &[Entity<TextInput>],
    cx: &App,
) -> Vec<SettingRow> {
    let mut rows = vec![
        SettingRow::new(
            "assistant.enabled",
            t("Cryo AI"),
            t("Show the assistant panel and let Cryo AI answer questions about your data."),
            switch("assistant-enabled", assistant.enabled, |s| {
                s.assistant.enabled = !s.assistant.enabled
            }),
        )
        .reset(|s| s.assistant.enabled = AssistantSettings::default().enabled),
    ];
    if !assistant.enabled {
        return rows;
    }
    let Some(store) = AiStore::global(cx) else {
        return rows;
    };
    let state = store.read(cx);
    if state.has_provider() && state.provider() == Provider::LocalCli {
        rows.extend([
            provider_row(&store, state),
            agent_row(&store, state),
            SettingRow::new(
                "assistant.cli_path",
                t("Executable"),
                t("Leave empty to use the one found on your PATH. Press Enter to save a custom path."),
                input(inputs, AiField::BaseUrl),
            ),
            model_row(&store, state, cx),
            SettingRow::new(
                "assistant.model_id",
                t("Model ID"),
                t("Any model name the CLI accepts. Leave empty to use the CLI's default."),
                input(inputs, AiField::Model),
            ),
            SettingRow::new(
                "assistant.cli_fast_model",
                t("Fast model"),
                t("Used for quick jobs like conversation titles, without thinking or tools. Leave empty for the default shown."),
                input(inputs, AiField::FastModel),
            ),
            reasoning_row(&store, state),
            cli_status_row(&store, state, cx),
        ]);
        rows.extend(embedding_rows(&store, state, inputs));
        rows.extend(behaviour_rows(assistant));
        return rows;
    }
    rows.extend([
        provider_row(&store, state),
        key_row(&store, state, inputs, cx),
        SettingRow::new(
            "assistant.base_url",
            t("Base URL"),
            t("Leave empty to use the provider's default endpoint. Point it at a proxy or a self-hosted server."),
            input(inputs, AiField::BaseUrl),
        ),
        model_row(&store, state, cx),
        SettingRow::new(
            "assistant.model_id",
            t("Model ID"),
            t("Type any model id the provider accepts, including ones the list does not show."),
            input(inputs, AiField::Model),
        ),
        reasoning_row(&store, state),
        connection_row(&store, state, cx),
    ]);
    rows.extend(embedding_rows(&store, state, inputs));
    rows.extend(behaviour_rows(assistant));
    rows
}

fn provider_row(store: &Entity<AiStore>, state: &AiStore) -> SettingRow {
    let current = state.has_provider().then(|| state.provider());
    let label = current.map_or(SharedString::from(t("Choose a provider")), |provider| {
        SharedString::from(provider.label())
    });
    let select = Select::new("ai-provider", label)
        .icon(if current == Some(Provider::LocalCli) {
            IconName::Terminal
        } else {
            IconName::Globe
        })
        .size(ButtonSize::Compact)
        .placeholder(current.is_none())
        .options(Provider::ALL.into_iter().map(|provider| {
            let store = store.clone();
            SelectOption::new(provider.label())
                .detail(match (provider, provider.default_base_url()) {
                    (Provider::LocalCli, _) => t("Claude Code, Codex and others on this computer"),
                    (_, "") => t("Any OpenAI-compatible endpoint"),
                    (_, url) => url,
                })
                .selected(current == Some(provider))
                .on_select(move |_, cx| {
                    store.update(cx, |store, cx| store.set_provider(provider, cx));
                })
        }));
    SettingRow::new(
        "assistant.provider",
        t("Provider"),
        t("Where Cryo AI requests are sent. Each provider keeps its own key, endpoint and model."),
        select,
    )
}

fn key_row(
    store: &Entity<AiStore>,
    state: &AiStore,
    inputs: &[Entity<TextInput>],
    cx: &App,
) -> SettingRow {
    let colors = cx.theme().colors;
    let status = state.key_status();
    let required = state.provider().requires_api_key();
    let (text, color) = match &status {
        KeyStatus::Saved => (
            SharedString::from(t("Saved in the system keyring")),
            colors.text_placeholder,
        ),
        KeyStatus::SessionOnly(reason) => (
            SharedString::from(ui::tf(
                "The keyring is unavailable, so the key is kept until Cryo quits ({})",
                &[&reason],
            )),
            colors.warning,
        ),
        KeyStatus::Unreadable(reason) => (
            SharedString::from(ui::tf("Could not read the keyring: {}", &[&reason])),
            colors.danger,
        ),
        KeyStatus::Missing if required => (
            SharedString::from(ui::tf("{} needs a key", &[&state.provider()])),
            colors.warning,
        ),
        KeyStatus::Missing => (
            SharedString::from(t("Not needed for local servers")),
            colors.text_placeholder,
        ),
    };
    let remove = status.is_present().then(|| {
        let store = store.clone();
        IconButton::new("ai-key-remove", IconName::Trash)
            .size(ButtonSize::Compact)
            .tooltip(t("Remove the saved key"))
            .on_click(move |_, _, cx| {
                let result = store.update(cx, |store, cx| store.set_api_key(None, cx));
                if let Err(message) = result {
                    session::notify(
                        cx,
                        NotificationLevel::Warning,
                        t("Could not remove the API key"),
                        message,
                    );
                }
            })
    });
    let control = v_flex()
        .items_end()
        .gap_1()
        .child(
            h_flex()
                .gap_1()
                .child(input(inputs, AiField::ApiKey))
                .children(remove),
        )
        .child(
            div()
                .max_w(INPUT_WIDTH)
                .text_size(LabelSize::XSmall.px())
                .line_height(rems_from_px(15.))
                .text_color(color)
                .child(text),
        );
    SettingRow::new(
        "assistant.api_key",
        t("API key"),
        t("Stored in the system keyring, never in Cryo's settings files. Press Enter to save."),
        control,
    )
}

fn model_row(store: &Entity<AiStore>, state: &AiStore, cx: &App) -> SettingRow {
    let colors = cx.theme().colors;
    let current = state.model();
    let models = state.models();
    let label = if current.is_empty() {
        SharedString::from(t("Choose a model"))
    } else {
        SharedString::from(settings::short_model_label(&current, 36))
    };
    let select = Select::new("ai-model", label)
        .when(!current.is_empty(), |select| {
            select.tooltip(current.clone())
        })
        .icon(IconName::Brain)
        .size(ButtonSize::Compact)
        .placeholder(current.is_empty())
        .options(state.model_options().into_iter().map(|model| {
            let store = store.clone();
            let selected = model == current;
            let name = model.clone();
            SelectOption::new(model)
                .selected(selected)
                .on_select(move |_, cx| {
                    let name = name.to_string();
                    store.update(cx, |store, cx| store.set_model(name, cx));
                })
        }));
    let refresh_store = store.clone();
    let refresh = if models == ModelList::Loading {
        Spinner::new()
            .id("ai-models-loading")
            .size(IconSize::Small)
            .into_any_element()
    } else {
        IconButton::new("ai-models-refresh", IconName::RefreshCcw)
            .size(ButtonSize::Compact)
            .tooltip(t("Fetch the provider's model list"))
            .on_click(move |_, _, cx| {
                refresh_store.update(cx, |store, cx| store.refresh_models(cx));
            })
            .into_any_element()
    };
    let detail = match &models {
        ModelList::Loaded(list) => Some((
            SharedString::from(ui::tf("{} models available", &[&list.len()])),
            colors.text_placeholder,
        )),
        ModelList::Failed(_) => Some((
            SharedString::from(t("Could not fetch the list, showing suggestions")),
            colors.warning,
        )),
        ModelList::Idle | ModelList::Loading => None,
    };
    let control = v_flex()
        .items_end()
        .gap_1()
        .child(h_flex().gap_1().child(select).child(refresh))
        .children(detail.map(|(text, color)| {
            div()
                .text_size(LabelSize::XSmall.px())
                .text_color(color)
                .child(text)
        }));
    SettingRow::new(
        "assistant.model",
        t("Model"),
        if state.provider() == Provider::LocalCli {
            t("Model the CLI uses for chat and tools.")
        } else {
            t("Model used for chat, tools and titles.")
        },
        control,
    )
}

fn reasoning_row(store: &Entity<AiStore>, state: &AiStore) -> SettingRow {
    let current = state.reasoning();
    let store = store.clone();
    let control = EFFORTS
        .into_iter()
        .fold(
            SegmentedControl::new("ai-reasoning").size(ButtonSize::Compact),
            |control, effort| control.option(effort_label(effort), None),
        )
        .selected(
            EFFORTS
                .iter()
                .position(|effort| *effort == current)
                .unwrap_or(0),
        )
        .on_select(move |ix, _, cx| {
            if let Some(effort) = EFFORTS.get(ix).copied() {
                store.update(cx, |store, cx| store.set_reasoning(effort, cx));
            }
        });
    SettingRow::new(
        "assistant.reasoning",
        t("Thinking"),
        t("Let models that support it reason before answering. Uses more tokens and time."),
        control,
    )
}

fn connection_row(store: &Entity<AiStore>, state: &AiStore, cx: &App) -> SettingRow {
    let colors = cx.theme().colors;
    let ready = state.chat_config(0.0);
    let (text, color) = match (&ready, state.models()) {
        (Err(message), _) => (message.clone(), colors.warning),
        (Ok(_), ModelList::Loading) => (SharedString::from(t("Checking…")), colors.text_muted),
        (Ok(_), ModelList::Loaded(list)) => (
            SharedString::from(ui::tf("Connected · {} models", &[&list.len()])),
            colors.success,
        ),
        (Ok(_), ModelList::Failed(error)) => (error.clone(), colors.danger),
        (Ok(_), ModelList::Idle) => (SharedString::from(t("Ready")), colors.text_muted),
    };
    let check = store.clone();
    let control = v_flex()
        .items_end()
        .gap_1()
        .child(
            Button::new("ai-test", t("Test connection"))
                .icon(IconName::Plug)
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Outlined)
                .disabled(state.models() == ModelList::Loading)
                .on_click(move |_, _, cx| {
                    check.update(cx, |store, cx| store.refresh_models(cx));
                }),
        )
        .child(
            div()
                .max_w(INPUT_WIDTH)
                .text_size(LabelSize::XSmall.px())
                .line_height(rems_from_px(15.))
                .text_color(color)
                .child(text),
        );
    SettingRow::new(
        "assistant.status",
        t("Status"),
        t("Checks the endpoint and key by listing the provider's models."),
        control,
    )
}

fn agent_row(store: &Entity<AiStore>, state: &AiStore) -> SettingRow {
    let current = state.cli_agent();
    let detection = state.cli_detection();
    let found = |agent: CliAgent| match &detection {
        CliDetection::Done(probes) => probes.iter().find(|probe| probe.agent == agent).cloned(),
        _ => None,
    };
    let detail_for = |agent: CliAgent| -> SharedString {
        match (&detection, found(agent)) {
            (_, Some(probe)) => probe
                .version
                .clone()
                .map_or_else(|| SharedString::from(t("Installed")), SharedString::from),
            (CliDetection::Done(_), None) => SharedString::from(t("Not installed")),
            _ => SharedString::from(agent.binary()),
        }
    };
    let mut agents: Vec<CliAgent> = CliAgent::ALL.to_vec();
    agents.sort_by_key(|agent| found(*agent).is_none());
    let select = Select::new("ai-cli-agent", current.label())
        .icon(IconName::Terminal)
        .size(ButtonSize::Compact)
        .options(agents.into_iter().map(|agent| {
            let store = store.clone();
            let tools = if agent.supports_tools() {
                t(" · runs queries")
            } else {
                ""
            };
            SelectOption::new(agent.label())
                .detail(format!("{}{tools}", detail_for(agent)))
                .selected(agent == current)
                .on_select(move |_, cx| {
                    store.update(cx, |store, cx| store.set_cli_agent(agent, cx));
                })
        }));
    SettingRow::new(
        "assistant.cli_agent",
        t("Agent"),
        t(
            "The coding agent CLI Cryo AI drives. It runs in an empty folder with its own tools off and reaches your database only through Cryo's tools.",
        ),
        select,
    )
}

fn cli_status_row(store: &Entity<AiStore>, state: &AiStore, cx: &App) -> SettingRow {
    let colors = cx.theme().colors;
    let agent = state.cli_agent();
    let detecting = state.cli_detection() == CliDetection::Detecting;
    let (text, color) = match (state.cli_detection(), state.cli_probe()) {
        (CliDetection::Detecting, _) => (
            SharedString::from(t("Looking for installed CLIs…")),
            colors.text_muted,
        ),
        (CliDetection::Idle, _) => (
            SharedString::from(t("Press Detect to look for the CLI")),
            colors.text_muted,
        ),
        (CliDetection::Done(_), None) => (
            SharedString::from(ui::tf(
                "{} (`{}`) was not found on this computer",
                &[&agent.label(), &agent.binary()],
            )),
            colors.warning,
        ),
        (CliDetection::Done(_), Some(probe)) => {
            let version = probe
                .version
                .clone()
                .unwrap_or_else(|| String::from(t("installed")));
            match probe.signed_in {
                Some(false) => (
                    SharedString::from(ui::tf(
                        "{} · not signed in, run `{}` in a terminal",
                        &[&version, &agent.login_hint()],
                    )),
                    colors.warning,
                ),
                Some(true) => (
                    SharedString::from(ui::tf("{} · signed in", &[&version])),
                    colors.success,
                ),
                None => (SharedString::from(version), colors.success),
            }
        }
    };
    let detail = if agent.supports_tools() {
        t(
            "Database tools reach the CLI through a private local MCP server, with the same approvals as other providers.",
        )
    } else {
        t("This CLI answers from the schema in its prompt. It cannot run queries.")
    };
    let check = store.clone();
    let control = v_flex()
        .items_end()
        .gap_1()
        .child(
            Button::new("ai-cli-detect", t("Detect"))
                .icon(IconName::Search)
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Outlined)
                .disabled(detecting)
                .on_click(move |_, _, cx| {
                    check.update(cx, |store, cx| store.detect_clis(cx));
                }),
        )
        .child(
            div()
                .max_w(INPUT_WIDTH)
                .text_size(LabelSize::XSmall.px())
                .line_height(rems_from_px(15.))
                .text_color(color)
                .child(text),
        );
    SettingRow::new("assistant.cli_status", t("Status"), detail, control)
}

fn behaviour_rows(assistant: &AssistantSettings) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "assistant.temperature",
            t("Temperature"),
            t("Lower values give more predictable answers. Ignored while thinking is on."),
            segmented(
                "temperature",
                TEMPERATURES,
                assistant.temperature,
                |s, value| s.assistant.temperature = value,
            ),
        )
        .reset(|s| s.assistant.temperature = AssistantSettings::default().temperature),
        SettingRow::new(
            "assistant.learn_from_feedback",
            t("Learn from feedback"),
            t("Answers you rate with thumbs up or down, and the reasons you give, guide future answers. They stay on this computer."),
            switch("learn-feedback", assistant.learn_from_feedback, |s| {
                s.assistant.learn_from_feedback = !s.assistant.learn_from_feedback
            }),
        )
        .reset(|s| {
            s.assistant.learn_from_feedback = AssistantSettings::default().learn_from_feedback
        }),
        SettingRow::new(
            "assistant.auto_compact",
            t("Summarize long chats"),
            t("When a chat gets long, Cryo AI replaces its older messages with a summary so the model keeps the thread. You still see every message."),
            switch("auto-compact", assistant.auto_compact, |s| {
                s.assistant.auto_compact = !s.assistant.auto_compact
            }),
        )
        .reset(|s| s.assistant.auto_compact = AssistantSettings::default().auto_compact),
        SettingRow::new(
            "assistant.allow_tools",
            t("Allow tools"),
            t("Let Cryo AI inspect schemas and run read-only queries on the active connection."),
            switch("allow-tools", assistant.allow_tools, |s| {
                s.assistant.allow_tools = !s.assistant.allow_tools
            }),
        )
        .reset(|s| s.assistant.allow_tools = AssistantSettings::default().allow_tools),
        SettingRow::new(
            "assistant.require_approval_for_writes",
            t("Require approval for writes"),
            t("Statements that change data or schema wait for your confirmation. Always on for production connections."),
            switch(
                "approval-writes",
                assistant.require_approval_for_writes,
                |s| {
                    s.assistant.require_approval_for_writes =
                        !s.assistant.require_approval_for_writes
                },
            ),
        )
        .reset(|s| {
            s.assistant.require_approval_for_writes =
                AssistantSettings::default().require_approval_for_writes
        }),
        SettingRow::new(
            "assistant.share_schema",
            t("Share schema"),
            t("Send a compact list of tables and columns with each request."),
            switch("share-schema", assistant.share_schema, |s| {
                s.assistant.share_schema = !s.assistant.share_schema
            }),
        )
        .reset(|s| s.assistant.share_schema = AssistantSettings::default().share_schema),
        SettingRow::new(
            "assistant.share_rows",
            t("Share result rows"),
            t("Send row values returned by tools to the provider. When off, Cryo AI only sees column names and row counts."),
            switch("share-rows", assistant.share_rows, |s| {
                s.assistant.share_rows = !s.assistant.share_rows
            }),
        )
        .reset(|s| s.assistant.share_rows = AssistantSettings::default().share_rows),
    ]
}
