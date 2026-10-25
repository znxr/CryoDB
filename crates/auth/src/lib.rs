mod connect_screen;
mod drivers;
mod fill;
mod form;
mod guard;
mod link;
mod model;
mod ops;
mod sidebar;
mod state;
mod url;
mod validate;

pub use connect_screen::ConnectScreen;
pub use state::ConnectStore;

use actions::{
    menu::Cancel,
    workspace::{SignOut, ToggleLeftDock},
};
use domain::{ConnectionStatus, NotificationLevel};
use gpui::{App, AppContext, Context, KeyBinding, SharedString, Window, actions};
use workspace::Workspace;

actions!(
    connect,
    [
        FocusNextField,
        FocusPreviousField,
        FocusSearch,
        Connect,
        TestConnection,
        SaveConnection,
        NewDraft,
        SelectNextConnection,
        SelectPreviousConnection,
        NextDriver,
        PreviousDriver,
        ToggleSections,
    ]
);

const CONTEXT: Option<&str> = Some("ConnectScreen");

pub fn init(cx: &mut App) {
    cx.set_global(ConnectStore::seeded());
    if let Ok(name) = std::env::var("CRYO_QA_THEME") {
        theme::set_theme(&name, cx);
    }
    cx.bind_keys([
        KeyBinding::new("tab", FocusNextField, CONTEXT),
        KeyBinding::new("shift-tab", FocusPreviousField, CONTEXT),
        KeyBinding::new("escape", Cancel, CONTEXT),
        KeyBinding::new("ctrl-f", FocusSearch, CONTEXT),
        KeyBinding::new("ctrl-enter", Connect, CONTEXT),
        KeyBinding::new("ctrl-t", TestConnection, CONTEXT),
        KeyBinding::new("ctrl-s", SaveConnection, CONTEXT),
        KeyBinding::new("ctrl-n", NewDraft, CONTEXT),
        KeyBinding::new("alt-down", SelectNextConnection, CONTEXT),
        KeyBinding::new("alt-up", SelectPreviousConnection, CONTEXT),
        KeyBinding::new("alt-right", NextDriver, CONTEXT),
        KeyBinding::new("alt-left", PreviousDriver, CONTEXT),
        KeyBinding::new("ctrl-alt-e", ToggleSections, CONTEXT),
        KeyBinding::new("ctrl-alt-d", SignOut, Some("Workspace")),
    ]);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        gate(workspace, window, cx);
        workspace
            .register_action(|workspace, _: &SignOut, window, cx| {
                if workspace.is_gated() {
                    return;
                }
                disconnect(workspace, cx);
                gate(workspace, window, cx);
            })
            .register_action(|workspace, _: &ToggleLeftDock, _, cx| {
                let Some(screen) = workspace.gate_view::<ConnectScreen>() else {
                    return;
                };
                let open = screen.update(cx, |screen, cx| screen.toggle_sidebar(cx));
                workspace.set_gate_sidebar_open(open, cx);
            });
    })
    .detach();
}

fn disconnect(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let session = workspace.session().clone();
    let active = session
        .read(cx)
        .active()
        .map(|connection| (connection.id, SharedString::from(&connection.name)));
    let body = match &active {
        Some((id, name)) => {
            let id = *id;
            session.update(cx, |session, cx| {
                session.set_status(id, ConnectionStatus::Disconnected, cx)
            });
            format!("{name} was closed. Pick a connection to continue.")
        }
        None => "Pick a connection to continue.".to_string(),
    };
    session::notify(cx, NotificationLevel::Info, "Disconnected", body);
}

fn gate(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let handle = workspace.weak_handle();
    let screen = cx.new(|cx| ConnectScreen::new(handle, window, cx));
    workspace.set_gate(screen, cx);
}
