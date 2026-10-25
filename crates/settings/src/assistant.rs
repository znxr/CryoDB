use gpui::SharedString;

#[derive(Clone, PartialEq, Debug)]
pub struct AssistantSettings {
    pub provider: SharedString,
    pub model: SharedString,
    pub allow_tools: bool,
    pub require_approval_for_writes: bool,
    pub share_schema: bool,
    pub share_results: bool,
    pub temperature: f32,
}

impl Default for AssistantSettings {
    fn default() -> Self {
        Self {
            provider: SharedString::new_static("Anthropic"),
            model: SharedString::new_static("Claude Sonnet 5.5"),
            allow_tools: true,
            require_approval_for_writes: true,
            share_schema: true,
            share_results: false,
            temperature: 0.2,
        }
    }
}
