use actions::{
    menu::Cancel,
    workspace::{
        ActivateConnection, ActivateNextItem, ActivatePreviousItem, CloseActiveItem, CloseAllItems,
        CloseItemsToTheRight, CloseOtherItems, ToggleLeftDock, ToggleRightDock,
    },
};

use crate::{DockPosition, Workspace};

pub(crate) fn register(workspace: &mut Workspace) {
    workspace
        .register_action(|workspace, _: &ToggleLeftDock, window, cx| {
            if workspace.is_gated() {
                cx.propagate();
                return;
            }
            workspace.toggle_dock(DockPosition::Left, window, cx)
        })
        .register_action(|workspace, _: &ToggleRightDock, window, cx| {
            workspace.toggle_dock(DockPosition::Right, window, cx)
        })
        .register_action(|workspace, _: &Cancel, window, cx| {
            if workspace.is_gate_pane_visible() {
                workspace.show_gate(window, cx);
            } else {
                cx.propagate();
            }
        })
        .register_action(|workspace, _: &CloseActiveItem, window, cx| {
            workspace.close_active_item(window, cx)
        })
        .register_action(|workspace, _: &CloseOtherItems, window, cx| {
            if let Some(item) = workspace.pane.active_handle() {
                let keep = item.item_id();
                workspace.close_other_items(keep, window, cx);
            }
        })
        .register_action(|workspace, _: &CloseItemsToTheRight, window, cx| {
            if let Some(item) = workspace.pane.active_handle() {
                let of = item.item_id();
                workspace.close_items_to_the_right(of, window, cx);
            }
        })
        .register_action(|workspace, _: &CloseAllItems, window, cx| {
            workspace.close_all_items(window, cx)
        })
        .register_action(|workspace, _: &ActivateNextItem, window, cx| {
            workspace.activate_next_item(window, cx)
        })
        .register_action(|workspace, _: &ActivatePreviousItem, window, cx| {
            workspace.activate_previous_item(window, cx)
        })
        .register_action(|workspace, action: &ActivateConnection, window, cx| {
            let connection = action.connection;
            let connected = workspace.session.update(cx, |session, cx| {
                session.activate(connection, cx);
                session.client(connection).is_some()
            });
            if connected && workspace.is_gated() {
                workspace.clear_gate(window, cx);
                if let Some(item) = workspace.active_item() {
                    window.focus(&item.focus_handle(cx));
                }
            }
            if !connected && workspace.is_gated() {
                cx.propagate();
            }
            if !connected && !workspace.is_gated() {
                let session = workspace.session.clone();
                let task = session.update(cx, |session, cx| session.connect(connection, None, cx));
                cx.spawn(async move |_, cx| {
                    let result = task.await;
                    cx.update(|cx| match result {
                        Ok(()) => {
                            session.update(cx, |session, cx| session.activate(connection, cx))
                        }
                        Err(error) if error.is_cancelled() => {}
                        Err(error) => {
                            let name = session
                                .read(cx)
                                .connection(connection)
                                .map(|found| found.name.to_string())
                                .unwrap_or_default();
                            session::notify(
                                cx,
                                domain::NotificationLevel::Error,
                                ui::tf("Couldn't connect to {}", &[&name]),
                                error.to_string(),
                            );
                        }
                    })
                    .ok();
                })
                .detach();
            }
        });
}
