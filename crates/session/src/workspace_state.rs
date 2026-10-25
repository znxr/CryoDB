use std::sync::Arc;

use domain::ConnectionId;
use storage::{TabState, WorkspaceState};

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct OpenTab {
    pub title: Arc<str>,
    pub connection: Option<ConnectionId>,
    pub sql: Arc<str>,
    pub database: Option<Arc<str>>,
    pub saved_query: Option<u32>,
    pub pinned: bool,
    pub cursor: Option<usize>,
}

impl From<&TabState> for OpenTab {
    fn from(tab: &TabState) -> Self {
        Self {
            title: tab.title.as_str().into(),
            connection: tab.connection_id.map(ConnectionId),
            sql: tab.query.as_str().into(),
            database: tab.database.as_deref().map(Arc::from),
            saved_query: tab.saved_query_id,
            pinned: tab.pinned,
            cursor: tab.cursor,
        }
    }
}

impl From<&OpenTab> for TabState {
    fn from(tab: &OpenTab) -> Self {
        Self {
            title: tab.title.to_string(),
            query: tab.sql.to_string(),
            connection_id: tab.connection.map(|id| id.0),
            database: tab.database.as_deref().map(str::to_string),
            saved_query_id: tab.saved_query,
            pinned: tab.pinned,
            cursor: tab.cursor,
        }
    }
}

pub(crate) fn tabs(state: &WorkspaceState) -> Vec<OpenTab> {
    state.tabs.iter().map(OpenTab::from).collect()
}

pub(crate) fn set_tabs(state: &mut WorkspaceState, tabs: &[OpenTab], active: Option<usize>) {
    state.tabs = tabs.iter().map(TabState::from).collect();
    state.active_tab = active.filter(|index| *index < state.tabs.len());
}
