use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub(crate) const WORKSPACE_FILE: &str = "workspace.json";
pub(crate) const WORKSPACE_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabState {
    pub title: String,
    pub query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_query_id: Option<u32>,
    pub pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceState {
    pub tabs: Vec<TabState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_tab: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_connection: Option<u32>,
    pub panel_sizes: BTreeMap<String, f32>,
    pub collapsed_panels: BTreeSet<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowState>,
    pub onboarded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_version: Option<String>,
}

impl WorkspaceState {
    pub fn active(&self) -> Option<&TabState> {
        self.active_tab.and_then(|index| self.tabs.get(index))
    }

    pub fn sanitized(mut self) -> Self {
        self.active_tab = self
            .active_tab
            .filter(|index| *index < self.tabs.len())
            .or_else(|| (!self.tabs.is_empty()).then_some(0));
        self.panel_sizes
            .retain(|_, size| size.is_finite() && *size >= 0.0);
        self
    }

    pub fn forget_connection(&mut self, connection_id: u32) {
        for tab in &mut self.tabs {
            if tab.connection_id == Some(connection_id) {
                tab.connection_id = None;
                tab.database = None;
            }
        }
        if self.active_connection == Some(connection_id) {
            self.active_connection = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitized_clamps_active_tab_and_bad_sizes() {
        let mut state = WorkspaceState {
            tabs: vec![TabState::default()],
            active_tab: Some(4),
            ..WorkspaceState::default()
        };
        state.panel_sizes.insert("sidebar".into(), f32::NAN);
        state.panel_sizes.insert("results".into(), 320.0);
        let state = state.sanitized();
        assert_eq!(state.active_tab, Some(0));
        assert_eq!(state.panel_sizes.len(), 1);
    }
}
