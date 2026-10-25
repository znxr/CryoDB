use std::time::Duration;

use domain::{Connection, ConnectionId, ConnectionStatus, Environment, NotificationLevel};
use gpui::{App, ClipboardItem, SharedString, Timer};
use session::Session;

const CONNECT_DELAY: Duration = Duration::from_millis(800);

fn connection_name(id: ConnectionId, cx: &App) -> Option<SharedString> {
    Session::global(cx)
        .read(cx)
        .connection(id)
        .map(|connection| SharedString::from(&connection.name))
}

pub(crate) fn connection_url(connection: &Connection) -> String {
    let info = connection.driver.info();
    let user = connection
        .user
        .as_deref()
        .map(|user| format!("{user}@"))
        .unwrap_or_default();
    format!("{}://{user}{}", info.scheme, connection.endpoint)
}

pub(crate) fn notice(
    level: NotificationLevel,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
) -> impl Fn(&mut gpui::Window, &mut App) + 'static {
    let title = title.into();
    let body = body.into();
    move |_, cx| session::notify(cx, level, title.clone(), body.clone())
}

pub(crate) fn copy_text(text: SharedString, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    session::notify(cx, NotificationLevel::Success, "Copied to clipboard", text);
}

pub(crate) fn connect(id: ConnectionId, cx: &mut App) {
    let Some(name) = connection_name(id, cx) else {
        return;
    };
    let session = Session::global(cx);
    session.update(cx, |session, cx| {
        session.set_status(id, ConnectionStatus::Connecting, cx)
    });
    cx.spawn(async move |cx| {
        Timer::after(CONNECT_DELAY).await;
        cx.update(|cx| {
            session.update(cx, |session, cx| {
                session.set_status(id, ConnectionStatus::Connected, cx);
                session.activate(id, cx);
            });
            session::notify(
                cx,
                NotificationLevel::Success,
                "Connected",
                format!("{name} is ready for queries."),
            );
        })
        .ok();
    })
    .detach();
}

pub(crate) fn disconnect(id: ConnectionId, cx: &mut App) {
    let Some(name) = connection_name(id, cx) else {
        return;
    };
    Session::global(cx).update(cx, |session, cx| {
        session.set_status(id, ConnectionStatus::Disconnected, cx)
    });
    session::notify(
        cx,
        NotificationLevel::Info,
        "Disconnected",
        format!("{name} was disconnected. Open tabs keep their last results."),
    );
}

pub(crate) fn duplicate(id: ConnectionId, cx: &mut App) {
    let session = Session::global(cx);
    let Some(mut copy) = session.read(cx).connection(id).cloned() else {
        return;
    };
    copy.id = session.read(cx).next_connection_id();
    copy.name = format!("{} (copy)", copy.name).into();
    let new_id = copy.id;
    let name = SharedString::from(&copy.name);
    session.update(cx, |session, cx| {
        session.add_connection(copy, cx);
        session.activate(new_id, cx);
    });
    session::notify(
        cx,
        NotificationLevel::Success,
        "Connection duplicated",
        format!("{name} was added to the explorer."),
    );
}

pub(crate) fn remove(id: ConnectionId, cx: &mut App) {
    let removed = Session::global(cx).update(cx, |session, cx| session.remove_connection(id, cx));
    if let Some(removed) = removed {
        session::notify(
            cx,
            NotificationLevel::Warning,
            "Connection removed",
            format!("{} was removed from this workspace.", removed.name),
        );
    }
}

pub(crate) fn set_environment(id: ConnectionId, environment: Environment, cx: &mut App) {
    let Some(name) = connection_name(id, cx) else {
        return;
    };
    Session::global(cx).update(cx, |session, cx| {
        session.update_connection(id, cx, |connection| connection.environment = environment)
    });
    session::notify(
        cx,
        NotificationLevel::Info,
        "Environment changed",
        format!("{name} is now tagged {}.", environment.label()),
    );
}

pub(crate) fn copy_url(id: ConnectionId, cx: &mut App) {
    let url = Session::global(cx)
        .read(cx)
        .connection(id)
        .map(connection_url);
    if let Some(url) = url {
        copy_text(SharedString::from(url), cx);
    }
}
