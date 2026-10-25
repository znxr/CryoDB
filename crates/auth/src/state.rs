use std::collections::{HashMap, HashSet};

use domain::{ConnectionId, DriverKind, Environment};
use gpui::{App, Global, SharedString};

use crate::model::{Field, FormState};

const RECENT_SEED: [(u32, &str); 8] = [
    (1, "2 min ago"),
    (2, "18 min ago"),
    (3, "1 h ago"),
    (6, "3 h ago"),
    (4, "Yesterday"),
    (7, "Yesterday"),
    (5, "3 days ago"),
    (8, "Oct 12"),
];

#[derive(Clone, Debug)]
pub(crate) struct Profile {
    pub form: FormState,
    pub values: Vec<(Field, String)>,
    pub params: Vec<(String, String)>,
}

#[derive(Default)]
pub struct ConnectStore {
    starred: HashSet<ConnectionId>,
    recent: Vec<(ConnectionId, SharedString)>,
    profiles: HashMap<ConnectionId, Profile>,
}

impl Global for ConnectStore {}

impl ConnectStore {
    pub(crate) fn seeded() -> Self {
        Self {
            starred: [ConnectionId(1), ConnectionId(2)].into_iter().collect(),
            recent: RECENT_SEED
                .iter()
                .map(|(id, label)| (ConnectionId(*id), SharedString::new_static(label)))
                .collect(),
            profiles: HashMap::new(),
        }
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn is_starred(&self, id: ConnectionId) -> bool {
        self.starred.contains(&id)
    }

    pub fn last_used(&self, id: ConnectionId) -> Option<SharedString> {
        self.recent
            .iter()
            .find(|(recent, _)| *recent == id)
            .map(|(_, label)| label.clone())
    }

    pub(crate) fn recency(&self, id: ConnectionId) -> usize {
        self.recent
            .iter()
            .position(|(recent, _)| *recent == id)
            .unwrap_or(usize::MAX)
    }

    pub(crate) fn profile(&self, id: ConnectionId) -> Option<&Profile> {
        self.profiles.get(&id)
    }

    pub(crate) fn toggle_star(id: ConnectionId, cx: &mut App) -> bool {
        let store = cx.global_mut::<Self>();
        if store.starred.remove(&id) {
            false
        } else {
            store.starred.insert(id);
            true
        }
    }

    pub(crate) fn touch(id: ConnectionId, cx: &mut App) {
        let store = cx.global_mut::<Self>();
        store.recent.retain(|(recent, _)| *recent != id);
        store
            .recent
            .insert(0, (id, SharedString::new_static("Just now")));
    }

    pub(crate) fn save_profile(id: ConnectionId, profile: Profile, cx: &mut App) {
        cx.global_mut::<Self>().profiles.insert(id, profile);
    }

    pub(crate) fn sync_profile(
        id: ConnectionId,
        values: Vec<(Field, String)>,
        driver: DriverKind,
        environment: Environment,
        cx: &mut App,
    ) {
        let store = cx.global_mut::<Self>();
        let Some(profile) = store.profiles.get_mut(&id) else {
            return;
        };
        if profile.form.driver != driver {
            store.profiles.remove(&id);
            return;
        }
        profile.form.environment = environment;
        for (field, value) in values {
            profile.values.retain(|(existing, _)| *existing != field);
            profile.values.push((field, value));
        }
    }

    pub(crate) fn forget(id: ConnectionId, cx: &mut App) {
        let store = cx.global_mut::<Self>();
        store.starred.remove(&id);
        store.recent.retain(|(recent, _)| *recent != id);
        store.profiles.remove(&id);
    }
}
