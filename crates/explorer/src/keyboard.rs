use domain::ConnectionStatus;
use gpui::{KeyDownEvent, ScrollStrategy};
use ui::{input_actions::MoveDown, prelude::*};

use crate::{
    Explorer,
    tree::{NodeKey, Row, RowKind},
};

impl Explorer {
    fn selected_ix(&self) -> Option<usize> {
        let key = self.selected?;
        self.rows.iter().position(|row| row.key == key)
    }

    fn select_ix(&mut self, ix: usize, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        let Some(key) = self.rows.get(ix).map(|row| row.key) else {
            return;
        };
        self.selected = Some(key);
        self.scroll.scroll_to_item(ix, strategy);
        if let Some(connection) = key.connection() {
            self.session
                .update(cx, |session, cx| session.activate(connection, cx));
        }
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let last = self.rows.len().saturating_sub(1);
        let ix = match (self.selected_ix(), forward) {
            (Some(ix), true) => (ix + 1).min(last),
            (Some(ix), false) => ix.saturating_sub(1),
            (None, true) => 0,
            (None, false) => last,
        };
        let strategy = if forward {
            ScrollStrategy::Bottom
        } else {
            ScrollStrategy::Top
        };
        self.select_ix(ix, strategy, cx);
    }

    fn current(&mut self, cx: &mut Context<Self>) -> Option<(usize, Row)> {
        match self.selected_ix() {
            Some(ix) => Some((ix, self.rows[ix].clone())),
            None => {
                self.select_ix(0, ScrollStrategy::Top, cx);
                None
            }
        }
    }

    fn expand_or_child(&mut self, cx: &mut Context<Self>) {
        let Some((ix, row)) = self.current(cx) else {
            return;
        };
        if row.expandable && !row.expanded {
            self.set_expanded(&row, true, cx);
        } else if self
            .rows
            .get(ix + 1)
            .is_some_and(|next| next.depth > row.depth)
        {
            self.select_ix(ix + 1, ScrollStrategy::Bottom, cx);
        }
    }

    fn collapse_or_parent(&mut self, cx: &mut Context<Self>) {
        let Some((ix, row)) = self.current(cx) else {
            return;
        };
        if row.expanded && self.expanded.contains(&row.key) {
            self.set_expanded(&row, false, cx);
            return;
        }
        let parent = self.rows[..ix]
            .iter()
            .rposition(|candidate| candidate.depth < row.depth);
        if let Some(parent) = parent {
            self.select_ix(parent, ScrollStrategy::Top, cx);
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some((_, row)) = self.current(cx) else {
            return;
        };
        let Some(connection) = row.key.connection() else {
            self.set_expanded(&row, !row.expanded, cx);
            return;
        };
        self.session
            .update(cx, |session, cx| session.activate(connection, cx));
        match (row.key, row.kind) {
            (
                _,
                RowKind::Connection {
                    status: ConnectionStatus::Disconnected | ConnectionStatus::Failed,
                    ..
                },
            ) => {
                self.expanded.insert(row.key);
                crate::ops::connect(connection, None, cx);
            }
            (NodeKey::Object(_, object), RowKind::Object(kind)) if kind.is_queryable() => {
                self.open_object(connection, object, kind, cx);
            }
            _ if row.expandable => self.set_expanded(&row, !row.expanded, cx),
            _ => {}
        }
    }

    fn jump_to(&mut self, ch: char, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let start = self.selected_ix().map_or(0, |ix| ix + 1);
        let len = self.rows.len();
        let found = (0..len).map(|offset| (start + offset) % len).find(|ix| {
            self.rows[*ix]
                .label
                .chars()
                .next()
                .is_some_and(|first| first.to_lowercase().eq(ch.to_lowercase()))
        });
        if let Some(ix) = found {
            self.select_ix(ix, ScrollStrategy::Center, cx);
        }
    }

    pub(crate) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_handle.is_focused(window) || self.rows.is_empty() {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        match keystroke.key.as_str() {
            "up" => self.step(false, cx),
            "down" => self.step(true, cx),
            "right" => self.expand_or_child(cx),
            "left" => self.collapse_or_parent(cx),
            "enter" => self.confirm(cx),
            "home" => self.select_ix(0, ScrollStrategy::Top, cx),
            "end" => self.select_ix(self.rows.len() - 1, ScrollStrategy::Bottom, cx),
            _ => {
                let mut chars = keystroke.key_char.as_deref().unwrap_or_default().chars();
                match (chars.next(), chars.next()) {
                    (Some(ch), None) if ch.is_alphanumeric() => self.jump_to(ch, cx),
                    _ => return,
                }
            }
        }
        cx.stop_propagation();
    }

    pub(crate) fn filter_down(
        &mut self,
        _: &MoveDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.filter.read(cx).is_focused(window) || self.rows.is_empty() {
            return;
        }
        window.focus(&self.focus_handle);
        let query = &self.options.query;
        let ix = if query.is_empty() {
            self.selected_ix().unwrap_or(0)
        } else {
            self.rows
                .iter()
                .position(|row| row.label.to_lowercase().contains(query.as_str()))
                .unwrap_or(0)
        };
        self.select_ix(ix, ScrollStrategy::Center, cx);
        cx.stop_propagation();
    }
}
