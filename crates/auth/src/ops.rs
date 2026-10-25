use std::time::Duration;

use domain::{Connection, ConnectionId, ConnectionStatus, NotificationLevel};
use gpui::{ClipboardItem, Timer};
use ui::prelude::*;

use crate::{
    connect_screen::{ConnectScreen, Pending, TestResult},
    drivers,
    model::{Field, Method, environment_name},
    state::ConnectStore,
};

const TEST_DELAY: Duration = Duration::from_millis(1000);
const CONNECT_DELAY: Duration = Duration::from_millis(800);

impl ConnectScreen {
    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.pending.is_some() {
            return false;
        }
        self.result = None;
        if self.form.method == Method::Url && !self.is_file() {
            match self.parse_url(window, cx) {
                Some(Method::Socket) => self.form.method = Method::Socket,
                Some(_) => {}
                None => return false,
            }
        }
        self.validate(window, cx)
    }

    fn schedule(
        &mut self,
        pending: Pending,
        delay: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending = Some(pending);
        cx.notify();
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            Timer::after(delay).await;
            this.update_in(cx, |this, window, cx| {
                this.pending = None;
                match pending {
                    Pending::Test => this.finish_test(cx),
                    Pending::Connect => this.finish_connect(window, cx),
                }
            })
            .ok();
        }));
    }

    pub(crate) fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prepare(window, cx) {
            self.schedule(Pending::Connect, CONNECT_DELAY, window, cx);
        }
    }

    pub(crate) fn test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prepare(window, cx) {
            self.schedule(Pending::Test, TEST_DELAY, window, cx);
        }
    }

    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare(window, cx) {
            return;
        }
        let (_, name) = self.commit(None, cx);
        session::notify(
            cx,
            NotificationLevel::Success,
            format!("Saved {name}"),
            format!("Stored in {} without connecting.", self.form.group),
        );
        cx.notify();
    }

    fn failure(&self, cx: &App) -> Option<TestResult> {
        let endpoint = self.endpoint(cx);
        endpoint
            .to_lowercase()
            .contains("fail")
            .then(|| TestResult {
                ok: false,
                title: "Connection refused".into(),
                detail: format!("Could not reach {endpoint} after 3 attempts.").into(),
            })
    }

    fn finish_test(&mut self, cx: &mut Context<Self>) {
        if let Some(failure) = self.failure(cx) {
            self.result = Some(failure);
            cx.notify();
            return;
        }
        let endpoint = self.endpoint(cx);
        let latency = 8 + endpoint.bytes().map(u32::from).sum::<u32>() % 37;
        let transport = if self.is_file() {
            "Opened the file directly".to_string()
        } else {
            let tls = if !self.form.ssl {
                "plain TCP"
            } else if self.form.tls13 {
                "TLS 1.3"
            } else {
                "TLS 1.2"
            };
            let ssh = if self.form.ssh { " through SSH" } else { "" };
            format!("Reached {endpoint} over {tls}{ssh}")
        };
        self.result = Some(TestResult {
            ok: true,
            title: format!(
                "{} · {latency} ms",
                drivers::server_version(self.form.driver)
            )
            .into(),
            detail: transport.into(),
        });
        cx.notify();
    }

    fn finish_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(failure) = self.failure(cx) {
            if let Some(id) = self.selected {
                self.session.update(cx, |session, cx| {
                    session.set_status(id, ConnectionStatus::Failed, cx)
                });
            }
            let name = self.connection_name(cx);
            session::notify(
                cx,
                NotificationLevel::Error,
                format!("Couldn't connect to {name}"),
                failure.detail.clone(),
            );
            self.result = Some(failure);
            cx.notify();
            return;
        }
        let driver = self.form.driver;
        let environment = self.form.environment;
        let endpoint = self.endpoint(cx);
        let (id, name) = self.commit(Some(ConnectionStatus::Connected), cx);
        self.session
            .update(cx, |session, cx| session.activate(id, cx));
        ConnectStore::touch(id, cx);
        self.enter_workspace(window, cx);
        session::notify(
            cx,
            NotificationLevel::Success,
            format!("Connected to {name}"),
            format!(
                "{} · {} · {endpoint}",
                drivers::server_version(driver),
                environment_name(environment)
            ),
        );
    }

    fn commit(
        &mut self,
        status: Option<ConnectionStatus>,
        cx: &mut Context<Self>,
    ) -> (ConnectionId, SharedString) {
        let name = SharedString::from(self.connection_name(cx));
        let driver = self.form.driver;
        let environment = self.form.environment;
        let endpoint = self.endpoint(cx);
        let user = (self.form.auth.uses_user() && !self.is_file())
            .then(|| self.text(Field::User, cx))
            .filter(|user| !user.is_empty());
        let version = drivers::server_version(driver);
        let session = self.session.clone();
        let existing = self
            .selected
            .filter(|id| session.read(cx).connection(*id).is_some());
        let id = match existing {
            Some(id) => {
                let name = name.clone();
                session.update(cx, |session, cx| {
                    session.update_connection(id, cx, |connection| {
                        connection.name = name.as_ref().into();
                        connection.driver = driver;
                        connection.endpoint = endpoint.into();
                        connection.user = user.map(Into::into);
                        connection.environment = environment;
                        connection.server_version = version.into();
                        if let Some(status) = status {
                            connection.status = status;
                        }
                    })
                });
                id
            }
            None => {
                let id = session.read(cx).next_connection_id();
                let connection = Connection {
                    id,
                    name: name.as_ref().into(),
                    driver,
                    endpoint: endpoint.into(),
                    user: user.map(Into::into),
                    server_version: version.into(),
                    environment,
                    status: status.unwrap_or(ConnectionStatus::Disconnected),
                    objects: Vec::new(),
                };
                session.update(cx, |session, cx| session.add_connection(connection, cx));
                id
            }
        };
        self.selected = Some(id);
        let profile = self.profile(cx);
        ConnectStore::save_profile(id, profile, cx);
        (id, name)
    }

    pub(crate) fn enter_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.clear_gate(window, cx);
            if let Some(item) = workspace.active_item() {
                window.focus(&item.focus_handle(cx));
            }
        });
    }

    pub(crate) fn select(&mut self, id: ConnectionId, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.selected == Some(id) {
            return;
        }
        self.load(id, window, cx);
    }

    pub(crate) fn connect_to(
        &mut self,
        id: ConnectionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some() {
            return;
        }
        if self.selected != Some(id) {
            self.load(id, window, cx);
        }
        self.connect(window, cx);
    }

    pub(crate) fn edit(&mut self, id: ConnectionId, window: &mut Window, cx: &mut Context<Self>) {
        self.select(id, window, cx);
        self.advanced_open = false;
        self.external_edit = Some(id);
        cx.notify();
    }

    pub(crate) fn ordered_ids(&self, cx: &App) -> Vec<ConnectionId> {
        let (favorites, recent) = self.entries(cx);
        favorites
            .into_iter()
            .chain(recent)
            .map(|entry| entry.id)
            .collect()
    }

    pub(crate) fn select_relative(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.ordered_ids(cx);
        if ids.is_empty() {
            return;
        }
        let len = ids.len() as isize;
        let next = match self
            .selected
            .and_then(|id| ids.iter().position(|candidate| *candidate == id))
        {
            Some(ix) => (ix as isize + delta).rem_euclid(len) as usize,
            None if delta < 0 => ids.len() - 1,
            None => 0,
        };
        self.select(ids[next], window, cx);
    }

    pub(crate) fn open_first_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.ordered_ids(cx).first().copied() {
            self.select(id, window, cx);
        }
    }

    pub(crate) fn toggle_star(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        ConnectStore::toggle_star(id, cx);
        cx.notify();
    }

    pub(crate) fn duplicate(
        &mut self,
        id: ConnectionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.session.clone();
        let Some(mut copy) = session.read(cx).connection(id).cloned() else {
            return;
        };
        let new_id = session.read(cx).next_connection_id();
        let name = format!("{} copy", copy.name);
        copy.id = new_id;
        copy.name = name.as_str().into();
        copy.status = ConnectionStatus::Disconnected;
        session.update(cx, |session, cx| session.add_connection(copy, cx));
        if let Some(mut profile) = ConnectStore::global(cx).profile(id).cloned() {
            for (field, value) in &mut profile.values {
                if *field == Field::Name {
                    *value = name.clone();
                }
            }
            ConnectStore::save_profile(new_id, profile, cx);
        }
        self.load(new_id, window, cx);
        session::notify(
            cx,
            NotificationLevel::Success,
            "Connection duplicated",
            format!("{name} is ready to edit."),
        );
    }

    pub(crate) fn remove(&mut self, id: ConnectionId, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(removed) = self
            .session
            .update(cx, |session, cx| session.remove_connection(id, cx))
        else {
            return;
        };
        ConnectStore::forget(id, cx);
        if self.selected == Some(id) {
            self.reset(removed.driver, window, cx);
        }
        session::notify(
            cx,
            NotificationLevel::Info,
            format!("Removed {}", removed.name),
            "The connection and its saved settings were deleted from this device.",
        );
        cx.notify();
    }

    pub(crate) fn copy_url(&self, id: ConnectionId, cx: &mut App) {
        let Some(url) = self.session.read(cx).connection(id).map(|connection| {
            let user = connection
                .user
                .as_deref()
                .map(|user| format!("{user}@"))
                .unwrap_or_default();
            format!(
                "{}://{user}{}",
                connection.driver.info().scheme,
                connection.endpoint
            )
        }) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
        session::notify(cx, NotificationLevel::Success, "Connection URL copied", url);
    }

    pub(crate) fn import_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if self.is_file() {
            self.reset(domain::DriverKind::Postgres, window, cx);
        } else {
            self.reset(self.form.driver, window, cx);
        }
        self.form.method = Method::Url;
        self.focus_field(Field::Url, window, cx);
        session::notify(
            cx,
            NotificationLevel::Info,
            "Import from URL",
            "Paste a connection URL and press Parse to fill the form.",
        );
        cx.notify();
    }

    pub(crate) fn parse_url_into_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(method) = self.parse_url(window, cx) else {
            return;
        };
        self.form.method = method;
        session::notify(
            cx,
            NotificationLevel::Success,
            "Connection URL parsed",
            format!(
                "Filled the {} fields from the URL.",
                self.form.driver.name()
            ),
        );
        cx.notify();
    }
}
