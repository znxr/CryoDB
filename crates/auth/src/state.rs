use std::{cmp::Reverse, collections::HashMap};

use domain::ConnectionId;
use gpui::{App, Global, SharedString};
use session::Session;

use crate::model::{Field, FormState};

#[derive(Clone, Debug)]
pub(crate) struct Profile {
    pub form: FormState,
    pub values: Vec<(Field, String)>,
    pub params: Vec<(String, String)>,
}

#[derive(Default)]
pub(crate) struct ConnectStore {
    profiles: HashMap<ConnectionId, Profile>,
}

impl Global for ConnectStore {}

pub(crate) struct ConnectView<'a> {
    store: &'a ConnectStore,
    session: &'a Session,
    now: i64,
}

impl ConnectStore {
    pub(crate) fn global(cx: &App) -> ConnectView<'_> {
        ConnectView {
            store: cx.global::<Self>(),
            session: Session::global(cx).read(cx),
            now: session::now_unix(),
        }
    }

    pub(crate) fn toggle_star(id: ConnectionId, cx: &mut App) -> bool {
        Session::global(cx).update(cx, |session, cx| session.toggle_favorite(id, cx))
    }

    pub(crate) fn save_profile(id: ConnectionId, profile: Profile, cx: &mut App) {
        cx.global_mut::<Self>().profiles.insert(id, profile);
    }

    pub(crate) fn forget(id: ConnectionId, cx: &mut App) {
        cx.global_mut::<Self>().profiles.remove(&id);
    }
}

impl ConnectView<'_> {
    pub(crate) fn is_starred(&self, id: ConnectionId) -> bool {
        self.session
            .connection(id)
            .is_some_and(|connection| connection.is_favorite())
    }

    pub(crate) fn last_used(&self, id: ConnectionId) -> Option<SharedString> {
        let used = self.session.connection(id)?.last_used()?;
        Some(SharedString::from(
            session::relative_time(used, self.now).to_string(),
        ))
    }

    pub(crate) fn recency(&self, id: ConnectionId) -> Reverse<i64> {
        Reverse(
            self.session
                .connection(id)
                .and_then(|connection| connection.last_used())
                .unwrap_or(i64::MIN),
        )
    }

    pub(crate) fn profile(&self, id: ConnectionId) -> Option<&Profile> {
        self.store.profiles.get(&id)
    }
}
