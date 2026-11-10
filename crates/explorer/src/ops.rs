use domain::{ConnectionId, Environment, NotificationLevel};
use gpui::{App, ClipboardItem};
use session::Session;
use ui::{t, tf};

pub(crate) fn copy_text(text: impl Into<String>, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
}

pub(crate) fn cancel_connect(id: ConnectionId, cx: &mut App) {
    Session::global(cx).update(cx, |session, cx| {
        session.cancel_connect(id, cx);
    });
}

pub(crate) fn connect(id: ConnectionId, read_only: Option<bool>, cx: &mut App) {
    let session = Session::global(cx);
    if session.read(cx).connection(id).is_none() {
        return;
    }
    let task = session.update(cx, |session, cx| session.connect(id, read_only, cx));
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok(()) => session.update(cx, |session, cx| session.activate(id, cx)),
            Err(error) if error.is_cancelled() => {}
            Err(error) => {
                let name = session
                    .read(cx)
                    .connection(id)
                    .map(|connection| connection.name.to_string())
                    .unwrap_or_default();
                session::notify(
                    cx,
                    NotificationLevel::Error,
                    tf("Couldn't connect to {}", &[&name]),
                    error.to_string(),
                );
            }
        })
        .ok();
    })
    .detach();
}

pub(crate) fn disconnect(id: ConnectionId, cx: &mut App) {
    Session::global(cx)
        .update(cx, |session, cx| session.disconnect(id, cx))
        .detach();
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
            tf("Removed {}", &[&removed.name]),
            removed.endpoint.to_string(),
        );
    }
}

pub(crate) fn set_environment(id: ConnectionId, environment: Environment, cx: &mut App) {
    Session::global(cx).update(cx, |session, cx| {
        session.set_environment(id, environment, cx)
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

pub(crate) fn import_connections(path: Option<std::path::PathBuf>, cx: &mut App) {
    let task = Session::global(cx).update(cx, |session, cx| {
        session.import_external_connections(path, cx)
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok((apps, report)) => {
                let mut body = ui::tf(
                    "{} added, {} were already here",
                    &[&report.added, &report.existing],
                );
                if !report.skipped.is_empty() {
                    body.push_str(" · ");
                    body.push_str(&ui::tf("{} could not be read", &[&report.skipped.len()]));
                }
                body.push_str(". ");
                body.push_str(t(
                    "Passwords are not imported; Cryo asks for them on first connect.",
                ));
                session::notify(
                    cx,
                    domain::NotificationLevel::Success,
                    ui::tf("Connections imported from {}", &[&apps]),
                    body,
                );
            }
            Err(error) => session::notify(
                cx,
                domain::NotificationLevel::Error,
                t("Couldn't import the connections"),
                error.to_string(),
            ),
        })
        .ok();
    })
    .detach();
}
