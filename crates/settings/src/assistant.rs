#[derive(Clone, PartialEq, Debug)]
pub struct AssistantSettings {
    pub enabled: bool,
    pub allow_tools: bool,
    pub require_approval_for_writes: bool,
    pub share_schema: bool,
    pub share_rows: bool,
    pub temperature: f32,
    pub learn_from_feedback: bool,
    pub auto_compact: bool,
}

impl Default for AssistantSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_tools: true,
            require_approval_for_writes: true,
            share_schema: true,
            share_rows: true,
            learn_from_feedback: true,
            auto_compact: true,
            temperature: 0.2,
        }
    }
}
