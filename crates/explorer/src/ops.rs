use domain::{ConnectionId, ConnectionStatus, Environment, NotificationLevel};
use gpui::{App, ClipboardItem, Timer};
use session::{SIMULATED_LATENCY, Session};

pub(crate) fn copy_text(text: impl Into<String>, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
}

pub(crate) fn connect(id: ConnectionId, cx: &mut App) {
    let session = Session::global(cx);
    if session.read(cx).connection(id).is_none() {
        return;
    }
    session.update(cx, |session, cx| {
        session.set_status(id, ConnectionStatus::Connecting, cx)
    });
    cx.spawn(async move |cx| {
        Timer::after(SIMULATED_LATENCY).await;
        cx.update(|cx| {
            session.update(cx, |session, cx| {
                session.set_status(id, ConnectionStatus::Connected, cx);
                session.activate(id, cx);
            });
        })
        .ok();
    })
    .detach();
}

pub(crate) fn disconnect(id: ConnectionId, cx: &mut App) {
    Session::global(cx).update(cx, |session, cx| {
        session.set_status(id, ConnectionStatus::Disconnected, cx)
    });
}

pub(crate) fn duplicate(id: ConnectionId, cx: &mut App) {
    Session::global(cx).update(cx, |session, cx| session.duplicate_connection(id, cx));
}

pub(crate) fn remove(id: ConnectionId, cx: &mut App) {
    let removed = Session::global(cx).update(cx, |session, cx| session.remove_connection(id, cx));
    if let Some(removed) = removed {
        session::notify(
            cx,
            NotificationLevel::Info,
            format!("Removed {}", removed.name),
            removed.endpoint.to_string(),
        );
    }
}

pub(crate) fn set_environment(id: ConnectionId, environment: Environment, cx: &mut App) {
    Session::global(cx).update(cx, |session, cx| {
        session.update_connection(id, cx, |connection| connection.environment = environment)
    });
}

pub(crate) fn copy_url(id: ConnectionId, cx: &mut App) {
    let url = Session::global(cx)
        .read(cx)
        .connection(id)
        .map(session::connection_url);
    if let Some(url) = url {
        copy_text(url, cx);
    }
}
