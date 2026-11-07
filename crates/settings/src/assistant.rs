use i18n::t;
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ChatMode {
    #[default]
    Ask,
    Draft,
    RunReadOnly,
}

impl ChatMode {
    pub const ALL: [ChatMode; 3] = [Self::Ask, Self::Draft, Self::RunReadOnly];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Keep in reply",
            Self::Draft => "Draft to editor",
            Self::RunReadOnly => t("Run read-only"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Ask => "Open or run it from the code card",
            Self::Draft => "Opens in an editor tab, not run",
            Self::RunReadOnly => t("Opens and runs when it only reads"),
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Draft => "draft",
            Self::RunReadOnly => "run",
        }
    }

    pub fn from_slug(slug: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|mode| mode.slug() == slug)
            .unwrap_or_default()
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct AssistantSettings {
    pub enabled: bool,
    pub allow_tools: bool,
    pub require_approval_for_writes: bool,
    pub share_schema: bool,
    pub share_rows: bool,
    pub temperature: f32,
    pub learn_from_feedback: bool,
    pub chat_mode: ChatMode,
}

impl Default for AssistantSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_tools: true,
            chat_mode: ChatMode::Ask,
            require_approval_for_writes: true,
            share_schema: true,
            share_rows: true,
            learn_from_feedback: true,
            temperature: 0.2,
        }
    }
}
