use domain::{ConnectionId, NotificationLevel};
use gpui::ClipboardItem;
use session::SessionError;
use ui::prelude::*;

use crate::{
    connect_screen::{ConnectScreen, Pending, TestResult},
    model::{Field, Method},
    state::ConnectStore,
};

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

    pub(crate) fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.connect_with(None, window, cx);
    }

    pub(crate) fn cancel_pending(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(pending) = self.pending.take() else {
            return false;
        };
        self.task = None;
        if let Pending::Connect(id) = pending {
            self.session
                .update(cx, |session, cx| session.cancel_connect(id, cx));
        }
        cx.notify();
        true
    }

    pub(crate) fn connect_with(
        &mut self,
        read_only: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prepare(window, cx) {
            return;
        }
        let id = match self.commit(cx) {
            Ok(id) => id,
            Err(error) => {
                self.result = Some(TestResult {
                    ok: false,
                    title: t("Couldn't save the connection").into(),
                    detail: error.to_string().into(),
                });
                cx.notify();
                return;
            }
        };
        let password = (!self.form.save_password)
            .then(|| self.password_value(cx))
            .flatten();
        let ssh_secret = (!self.form.save_password)
            .then(|| self.ssh_secret_value(cx))
            .flatten();
        self.pending = Some(Pending::Connect(id));
        cx.notify();
        let task = self.session.update(cx, |session, cx| {
            session.connect_with_secrets(id, read_only, password, ssh_secret, cx)
        });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                this.pending = None;
                match result {
                    Ok(()) => {
                        this.session
                            .update(cx, |session, cx| session.activate(id, cx));
                        this.enter_workspace(window, cx);
                    }
                    Err(error) if error.is_cancelled() => {}
                    Err(error) => {
                        let name = this.connection_name(cx);
                        session::notify(
                            cx,
                            NotificationLevel::Error,
                            ui::tf("Couldn't connect to {}", &[&name]),
                            error.to_string(),
                        );
                        this.result = Some(TestResult {
                            ok: false,
                            title: t("Connection failed").into(),
                            detail: error.to_string().into(),
                        });
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare(window, cx) {
            return;
        }
        let profile = self.connection_profile(cx);
        let password = self.password_value(cx);
        let ssh_secret = self.ssh_secret_value(cx);
        let saved = self.selected;
        self.pending = Some(Pending::Test);
        cx.notify();
        let task = self.session.update(cx, |session, cx| {
            session.test_connection(profile, password, ssh_secret, saved, cx)
        });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, _, cx| {
                this.pending = None;
                this.result = Some(match result {
                    Ok(test) => TestResult {
                        ok: true,
                        title: t("Connection OK").into(),
                        detail: format!(
                            "{} · {} ms round trip",
                            test.version,
                            test.latency.as_millis()
                        )
                        .into(),
                    },
                    Err(error) => TestResult {
                        ok: false,
                        title: t("Connection failed").into(),
                        detail: error.to_string().into(),
                    },
                });
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare(window, cx) {
            return;
        }
        self.result = Some(match self.commit(cx) {
            Ok(_) => TestResult {
                ok: true,
                title: t("Saved").into(),
                detail: t("Saved without connecting.").into(),
            },
            Err(error) => TestResult {
                ok: false,
                title: t("Couldn't save the connection").into(),
                detail: error.to_string().into(),
            },
        });
        cx.notify();
    }

    fn commit(&mut self, cx: &mut Context<Self>) -> Result<ConnectionId, SessionError> {
        let profile = self.connection_profile(cx);
        let password = if self.form.save_password {
            self.password_value(cx)
        } else {
            Some(String::new())
        };
        let selected = self.selected;
        let ssh_secret = self
            .ssh_secret_value(cx)
            .filter(|_| self.form.save_password);
        let id = self.session.update(cx, |session, cx| {
            session.save_connection(selected, profile, password, cx)
        })?;
        if ssh_secret.is_some() {
            self.session
                .read(cx)
                .store_ssh_secret(id, ssh_secret.as_deref());
        }
        self.selected = Some(id);
        let profile = self.profile(cx);
        ConnectStore::save_profile(id, profile, cx);
        Ok(id)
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
        read_only: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some() {
            return;
        }
        if self.selected != Some(id) {
            self.load(id, window, cx);
        }
        self.connect_with(read_only, window, cx);
    }

    pub(crate) fn edit(&mut self, id: ConnectionId, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.load(id, window, cx);
        self.focus_field(Field::Name, window, cx);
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
        let Some(new_id) = self
            .session
            .update(cx, |session, cx| session.duplicate_connection(id, cx))
        else {
            return;
        };
        let name = self
            .session
            .read(cx)
            .connection(new_id)
            .map(|connection| connection.name.to_string())
            .unwrap_or_default();
        if let Some(mut profile) = ConnectStore::global(cx).profile(id).cloned() {
            profile.values.retain(|(field, _)| *field != Field::Name);
            profile.values.push((Field::Name, name));
            ConnectStore::save_profile(new_id, profile, cx);
        }
        self.load(new_id, window, cx);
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
            ui::tf("Removed {}", &[&removed.name]),
            removed.endpoint.to_string(),
        );
        cx.notify();
    }

    pub(crate) fn copy_url(&self, id: ConnectionId, cx: &mut App) {
        if let Some(url) = self
            .session
            .read(cx)
            .connection(id)
            .map(session::connection_url)
        {
            cx.write_to_clipboard(ClipboardItem::new_string(url));
        }
    }

    pub(crate) fn parse_url_into_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(method) = self.parse_url(window, cx) {
            self.form.method = method;
            cx.notify();
        }
    }
}
