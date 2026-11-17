mod commands;
mod entry;
mod menu;
mod mode;
mod palette;
mod recent;
mod render;
mod sources;

pub use palette::CommandPalette;

#[derive(Clone, Copy, Debug)]
pub struct Scope {
    pub gated: bool,
    pub zoomed: bool,
    pub tabs: usize,
    pub query: bool,
    pub connected: bool,
}

impl Scope {
    pub(crate) fn allows(&self, title: &str) -> bool {
        if self.gated {
            return sources::at_the_gate(title);
        }
        match title {
            "Run query" | "Cancel query" | "Explain query" | "Format query" | "Save query"
            | "Toggle results" | "Chart the results" => self.query,
            "Next tab" | "Previous tab" | "Close other tabs" => self.tabs > 1 && !self.zoomed,
            "Close tab" | "Close all tabs" => self.tabs > 0 && !self.zoomed,
            "Open schema diagram" => self.connected,
            "Focus explorer" | "Focus search catalog" | "Focus history" | "Focus saved queries" => {
                !self.zoomed
            }
            _ => true,
        }
    }
}

use actions::workspace::ToggleCommandPalette;
use gpui::App;
use workspace::{ModalPlacement, Workspace};

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _window, _cx| {
        workspace.register_action(|workspace, _: &ToggleCommandPalette, window, cx| {
            let handle = workspace.weak_handle();
            let zoomed = workspace.any_zoomed();
            let scope = Scope {
                gated: workspace.is_gated(),
                zoomed,
                tabs: workspace.item_count(),
                query: !zoomed
                    && workspace
                        .active_item()
                        .is_some_and(|item| item.runs_queries(cx)),
                connected: {
                    let session = workspace.session().read(cx);
                    session
                        .active_id()
                        .is_some_and(|id| session.client(id).is_some())
                },
            };
            workspace.toggle_modal_placed(ModalPlacement::Top, window, cx, move |window, cx| {
                CommandPalette::new(handle, scope, window, cx)
            });
        });
    })
    .detach();
}
