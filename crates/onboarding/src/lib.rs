mod changelog;
mod modals;

use actions::workspace::{ShowWelcome, ShowWhatsNew};
use gpui::App;
use session::Session;
use workspace::Workspace;

pub use modals::{Welcome, WhatsNew};

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) fn mark_seen(cx: &mut App) {
    Session::global(cx).update(cx, |session, _| {
        session.update_workspace_state(|state| {
            state.onboarded = true;
            state.last_version = Some(VERSION.to_string());
        });
    });
}

fn show_whats_new(
    workspace: &mut Workspace,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<Workspace>,
) {
    let Some(release) = changelog::release(VERSION).or_else(changelog::latest) else {
        return;
    };
    workspace.toggle_modal(window, cx, move |_, cx| WhatsNew::new(release, cx));
}

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        workspace
            .register_action(|workspace, _: &ShowWhatsNew, window, cx| {
                show_whats_new(workspace, window, cx);
            })
            .register_action(|workspace, _: &ShowWelcome, window, cx| {
                workspace.toggle_modal(window, cx, |_, cx| Welcome::new(cx));
            });
        cx.defer_in(window, |workspace, window, cx| {
            let session = Session::global(cx).read(cx);
            let state = session.workspace_state().clone();
            let fresh = session
                .connections()
                .iter()
                .all(|connection| connection.demo);
            if !state.onboarded {
                if fresh {
                    workspace.toggle_modal(window, cx, |_, cx| Welcome::new(cx));
                } else {
                    mark_seen(cx);
                }
                return;
            }
            if state.last_version.as_deref() != Some(VERSION) {
                mark_seen(cx);
                if changelog::release(VERSION).is_some() {
                    show_whats_new(workspace, window, cx);
                }
            }
        });
    })
    .detach();
}
