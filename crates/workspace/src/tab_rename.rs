use gpui::{EntityId, Focusable, KeyDownEvent, Subscription};
use ui::prelude::*;

use crate::Workspace;

pub(crate) struct TabRename {
    pub item_id: EntityId,
    pub input: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub(crate) fn can_rename_item(&self, item_id: EntityId, cx: &App) -> bool {
        self.pane
            .position(item_id)
            .and_then(|ix| self.pane.items.get(ix))
            .is_some_and(|item| item.handle.can_rename(cx))
    }

    pub fn start_rename(&mut self, item_id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .pane
            .position(item_id)
            .and_then(|ix| self.pane.items.get(ix))
        else {
            return;
        };
        if !item.handle.can_rename(cx) {
            return;
        }
        let label = item.handle.tab_content(cx).label;
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .compact()
                .with_text_selected(label.to_string())
        });
        let focus = input.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &TextInputEvent, window, cx| {
                    if *event == TextInputEvent::Submitted {
                        this.finish_rename(true, window, cx);
                    }
                },
            ),
            cx.on_blur(&focus, window, |this, window, cx| {
                if window.is_window_active() {
                    this.finish_rename(true, window, cx);
                }
            }),
        ];
        input.read(cx).focus(window);
        self.renaming = Some(TabRename {
            item_id,
            input,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    pub(crate) fn finish_rename(
        &mut self,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rename) = self.renaming.take() else {
            return;
        };
        if commit {
            let title = rename.input.read(cx).text().trim().to_string();
            if let Some(item) = self
                .pane
                .position(rename.item_id)
                .and_then(|ix| self.pane.items.get(ix))
                && !title.is_empty()
            {
                item.handle.rename(title.into(), cx);
            }
        }
        if let Some(item) = self.active_item() {
            window.focus(&item.focus_handle(cx));
        }
        cx.notify();
    }

    pub(crate) fn render_rename_input(
        &self,
        rename: &TabRename,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id("pane-tab-rename")
            .h_full()
            .flex_none()
            .w(rems_from_px(180.))
            .px_1()
            .flex()
            .items_center()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.finish_rename(false, window, cx);
                }
            }))
            .child(rename.input.clone())
            .into_any_element()
    }
}
