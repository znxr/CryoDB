mod connect_screen;
mod drivers;
mod fill;
mod form;
mod guard;
mod link;
mod model;
mod ops;
mod profile;
mod sidebar;
mod state;
mod url;
mod validate;

use actions::{
    menu::Cancel,
    workspace::{SignOut, ToggleLeftDock},
};
use connect_screen::ConnectScreen;
use domain::ConnectionId;
use gpui::{App, AppContext, Context, KeyBinding, Window, actions};
use state::ConnectStore;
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
        SelectNextConnection,
        SelectPreviousConnection,
        NextDriver,
        PreviousDriver,
        ToggleSections,
    ]
);

const CONTEXT: Option<&str> = Some("ConnectScreen");

pub fn init(cx: &mut App) {
    cx.set_global(ConnectStore::default());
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
                workspace.reset(window, cx);
                gate(workspace, window, cx);
            })
            .register_action(
                |workspace, action: &actions::workspace::ActivateConnection, window, cx| {
                    let connection = action.connection;
                    let connected = workspace.session().read(cx).client(connection).is_some();
                    match workspace.gate_view::<ConnectScreen>() {
                        Some(screen) if !connected => {
                            workspace.show_gate(window, cx);
                            screen.update(cx, |screen, cx| {
                                screen.connect_to(connection, None, window, cx)
                            });
                        }
                        _ => cx.propagate(),
                    }
                },
            )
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
    let Some(id) = session.read(cx).active_id() else {
        return;
    };
    session
        .update(cx, |session, cx| session.disconnect(id, cx))
        .detach();
}

fn gate(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let handle = workspace.weak_handle();
    let screen = cx.new(|cx| ConnectScreen::new(handle, window, cx));
    workspace.set_gate(screen, cx);
}

pub fn open_editor(
    workspace: &mut Workspace,
    connection: Option<ConnectionId>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let screen = match workspace.gate_view::<ConnectScreen>() {
        Some(screen) => {
            workspace.show_gate(window, cx);
            screen
        }
        None => {
            gate(workspace, window, cx);
            let Some(screen) = workspace.gate_view::<ConnectScreen>() else {
                return;
            };
            screen.update(cx, |screen, _| screen.allow_return());
            screen
        }
    };
    screen.update(cx, |screen, cx| match connection {
        Some(id) => screen.edit(id, window, cx),
        None => screen.new_draft(window, cx),
    });
}
