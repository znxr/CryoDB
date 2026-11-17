use std::rc::Rc;

use actions::menu::{Cancel, Confirm, SelectFirst, SelectLast, SelectNext, SelectPrevious};
use gpui::{
    Action, DismissEvent, EventEmitter, FocusHandle, Focusable, ScrollStrategy, Subscription,
    UniformListScrollHandle, WeakEntity,
};
use ui::prelude::*;
use workspace::Workspace;

use crate::{
    commands,
    entry::{PaletteEntry, Section},
    mode::Mode,
    recent,
    sources::{self, Group},
};

const STAYS_FULL_SCREEN: [&str; 8] = [
    "Toggle notifications",
    "What's new in Cryo",
    "Welcome tour",
    "Quit Cryo",
    "Export settings to a file",
    "Import settings from a file",
    "Import connections from DBeaver, DataGrip or TablePlus",
    "Import connections from a file",
];

#[derive(Clone, Copy)]
pub(crate) enum Row {
    Header {
        section: Section,
        count: usize,
        more: Option<Mode>,
    },
    Entry(usize),
}

pub struct CommandPalette {
    pub(crate) input: Entity<TextInput>,
    workspace: WeakEntity<Workspace>,
    pub(crate) gated: bool,
    commands: Rc<[PaletteEntry]>,
    available: Rc<[bool]>,
    pub(crate) entries: Rc<[PaletteEntry]>,
    pub(crate) rows: Rc<[Row]>,
    entry_rows: Vec<usize>,
    pub(crate) selected: usize,
    pub(crate) mode: Mode,
    pub(crate) query: SharedString,
    pub(crate) scroll: UniformListScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for CommandPalette {}

impl Focusable for CommandPalette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl CommandPalette {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        scope: crate::Scope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let gated = scope.gated;
        let previous_focus = window.focused(cx);
        let commands: Rc<[PaletteEntry]> =
            commands::command_entries(window, previous_focus.as_ref()).into();
        let available: Rc<[bool]> = commands
            .iter()
            .map(|entry| {
                scope.allows(&entry.key)
                    && (window.is_action_available(&*entry.action, cx)
                        || cx.is_action_available(&*entry.action))
            })
            .collect();
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(if gated {
                    t("Search connections and commands…")
                } else {
                    t("Search commands, connections, tables, queries…")
                })
                .icon(IconName::Search)
                .borderless()
        });
        let subscription = cx.subscribe(&input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Changed) {
                this.refresh(cx);
            }
        });
        let mut palette = Self {
            input,
            workspace,
            gated,
            commands,
            available,
            entries: Rc::from(Vec::new()),
            rows: Rc::from(Vec::new()),
            entry_rows: Vec::new(),
            selected: 0,
            mode: Mode::All,
            query: SharedString::default(),
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
        };
        palette.refresh(cx);
        palette
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().to_string();
        let (mode, query) = if self.gated {
            (Mode::All, text.as_str())
        } else {
            Mode::parse(&text)
        };
        let groups = sources::collect(mode, query, &self.commands, &self.available, self.gated, cx);
        self.mode = mode;
        self.query = SharedString::from(query.trim().to_string());
        self.rebuild(groups);
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn rebuild(&mut self, groups: Vec<Group>) {
        let entry_count: usize = groups.iter().map(|group| group.entries.len()).sum();
        let mut entries = Vec::with_capacity(entry_count);
        let mut rows = Vec::with_capacity(entry_count + groups.len());
        let mut entry_rows = Vec::with_capacity(entry_count);
        for group in groups {
            rows.push(Row::Header {
                section: group.section,
                count: group.total,
                more: group.more,
            });
            for entry in group.entries {
                entry_rows.push(rows.len());
                rows.push(Row::Entry(entries.len()));
                entries.push(entry);
            }
        }
        self.entries = entries.into();
        self.rows = rows.into();
        self.entry_rows = entry_rows;
    }

    pub(crate) fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().to_string();
        let rest = Mode::parse(&text).1.to_string();
        let next = format!("{}{}", mode.prefix(), rest);
        self.input.update(cx, |input, cx| input.set_text(next, cx));
        self.input.read(cx).focus(window);
        self.refresh(cx);
    }

    pub(crate) fn clear_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_text("", cx));
        self.input.read(cx).focus(window);
        self.refresh(cx);
    }

    pub(crate) fn hover_entry(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.selected != ix && ix < self.entries.len() {
            self.selected = ix;
            cx.notify();
        }
    }

    fn select(&mut self, ix: usize, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        if self.entries.is_empty() {
            return;
        }
        self.selected = ix.min(self.entries.len() - 1);
        if let Some(&row) = self.entry_rows.get(self.selected) {
            let target = match (strategy, row.checked_sub(1)) {
                (ScrollStrategy::Top, Some(previous))
                    if matches!(self.rows.get(previous), Some(Row::Header { .. })) =>
                {
                    previous
                }
                _ => row,
            };
            self.scroll.scroll_to_item(target, strategy);
        }
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let len = self.entries.len();
        if len == 0 {
            return;
        }
        let next = (self.selected + 1) % len;
        let strategy = if next == 0 {
            ScrollStrategy::Top
        } else {
            ScrollStrategy::Bottom
        };
        self.select(next, strategy, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let len = self.entries.len();
        if len == 0 {
            return;
        }
        let previous = if self.selected == 0 {
            len - 1
        } else {
            self.selected - 1
        };
        let strategy = if previous == len - 1 {
            ScrollStrategy::Bottom
        } else {
            ScrollStrategy::Top
        };
        self.select(previous, strategy, cx);
    }

    fn select_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        self.select(0, ScrollStrategy::Top, cx);
    }

    fn select_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.entries.len().saturating_sub(1);
        self.select(last, ScrollStrategy::Bottom, cx);
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_entry(self.selected, window, cx);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    pub(crate) fn confirm_entry(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(ix) else {
            return;
        };
        recent::record(entry, cx);
        let action = entry.action.clone();
        let leaves_full_screen = match entry.kind {
            crate::entry::EntryKind::Connection { .. } => false,
            crate::entry::EntryKind::Command => {
                !action.name().starts_with("assistant::")
                    && !STAYS_FULL_SCREEN.contains(&entry.key.as_ref())
            }
            _ => true,
        };
        if leaves_full_screen && let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                if workspace.exit_zoom() {
                    cx.notify();
                }
            });
        }
        self.run(&*action, window, cx);
    }

    pub(crate) fn run(&mut self, action: &dyn Action, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        window.dispatch_action(action.boxed_clone(), cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.workspace.upgrade() {
            Some(workspace) => {
                workspace.update(cx, |workspace, cx| {
                    workspace.hide_modal(window, cx);
                });
            }
            None => cx.emit(DismissEvent),
        }
    }

    pub(crate) fn remove_recent(&mut self, key: SharedString, cx: &mut Context<Self>) {
        recent::remove(&key, cx);
        self.refresh(cx);
    }
}

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("Picker")
            .w(px(640.))
            .max_w_full()
            .max_h(rems_from_px(480.))
            .overflow_hidden()
            .elevation_3(cx)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .child(self.render_header(cx))
            .child(self.render_body(window, cx))
            .child(self.render_footer(cx))
    }
}
