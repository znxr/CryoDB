gpui::actions!(
    assistant,
    [
        ToggleAssistant,
        ToggleAssistantFullscreen,
        NewChat,
        SendMessage,
        FocusComposer,
        CompactChat,
    ]
);

#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = assistant, no_json)]
pub struct Ask {
    pub prompt: gpui::SharedString,
}
