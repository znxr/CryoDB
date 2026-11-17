mod agent;
mod apptools;
mod compact;
mod composer;
mod context;
mod dbtools;
mod empty;
mod executor;
mod feedback;
mod filetools;
mod followups;
mod header;
mod markdown;
mod mention;
mod message;
mod motion;
mod ops;
mod panel;
mod parts;
mod sidebar;
mod store;
mod thread;
mod tools;

pub use panel::AssistantPanel;
use ui::t;

use actions::{
    assistant::{Ask, FocusComposer, NewChat, ToggleAssistant, ToggleAssistantFullscreen},
    menu::Cancel,
};
use gpui::{App, AppContext, KeyBinding};
use workspace::{DockPosition, Workspace};

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some("AssistantPanel")),
        KeyBinding::new("secondary-n", NewChat, Some("AssistantPanel")),
    ]);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        let handle = cx.entity();
        let panel = cx.new(|cx| AssistantPanel::new(handle, window, cx));
        workspace.add_panel(panel, window, cx);
        workspace
            .register_action(|workspace, _: &ToggleAssistant, window, cx| {
                if ai_off(cx) {
                    return;
                }
                workspace.toggle_panel::<AssistantPanel>(window, cx);
            })
            .register_action(|workspace, _: &ToggleAssistantFullscreen, window, cx| {
                if ai_off(cx) {
                    return;
                }
                workspace.toggle_zoom(DockPosition::Right, window, cx);
            })
            .register_action(|workspace, _: &NewChat, window, cx| {
                if ai_off(cx) {
                    return;
                }
                if let Some(panel) = workspace.activate_panel::<AssistantPanel>(window, cx) {
                    panel.update(cx, |panel, cx| panel.new_chat(window, cx));
                }
            })
            .register_action(
                |workspace, _: &actions::assistant::CompactChat, window, cx| {
                    if ai_off(cx) {
                        return;
                    }
                    if let Some(panel) = workspace.activate_panel::<AssistantPanel>(window, cx) {
                        panel.update(cx, |panel, cx| panel.compact_now(cx));
                    }
                },
            )
            .register_action(|workspace, action: &Ask, window, cx| {
                if ai_off(cx) {
                    return;
                }
                if let Some(panel) = workspace.activate_panel::<AssistantPanel>(window, cx) {
                    let prompt = std::sync::Arc::from(action.prompt.as_ref());
                    panel.update(cx, |panel, cx| {
                        panel.new_chat(window, cx);
                        panel.submit(prompt, cx);
                    });
                }
            })
            .register_action(|workspace, _: &FocusComposer, window, cx| {
                if ai_off(cx) {
                    return;
                }
                if let Some(panel) = workspace.activate_panel::<AssistantPanel>(window, cx) {
                    panel.read(cx).focus_composer(window, cx);
                }
            });
    })
    .detach();
}

fn ai_off(cx: &mut App) -> bool {
    if workspace::ai_enabled(cx) {
        return false;
    }
    session::notify(
        cx,
        domain::NotificationLevel::Info,
        t("Cryo AI is turned off"),
        t("Turn it on in Settings › Cryo AI."),
    );
    true
}
