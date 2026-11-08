use actions::{
    assistant::ToggleAssistant,
    workspace::{NewConnection, NewQuery, ToggleCommandPalette, ToggleLeftDock},
};
use gpui::{Action, ClipboardItem, DragMoveEvent, EntityId, MouseButton, Point, canvas, point};
use settings::Settings;
use ui::{ContextMenu, Tab, Tooltip, prelude::*};

use crate::{TabContent, Workspace};

fn empty_shortcuts() -> [(&'static str, IconName, Box<dyn Action>); 5] {
    [
        (t("New query"), IconName::FilePlus, NewQuery.boxed_clone()),
        (
            t("New connection"),
            IconName::Plug,
            NewConnection.boxed_clone(),
        ),
        (
            t("Command palette"),
            IconName::Command,
            ToggleCommandPalette.boxed_clone(),
        ),
        (
            t("Toggle sidebar"),
            IconName::PanelLeft,
            ToggleLeftDock.boxed_clone(),
        ),
        (
            t("Ask Cryo AI"),
            IconName::Sparkles,
            ToggleAssistant.boxed_clone(),
        ),
    ]
}

#[derive(Clone)]
struct DraggedTab {
    ix: usize,
    label: SharedString,
    icon: Option<(IconName, Color)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct TabDrop {
    from: usize,
    target: usize,
    after: bool,
}

const TAB_EDGE_SCROLL: f32 = 36.;

struct DraggedTabView(DraggedTab, Point<Pixels>);

impl Render for DraggedTabView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let offset = self.1;
        div().size_0().child(
            h_flex()
                .absolute()
                .left(offset.x + px(10.))
                .top(offset.y + px(8.))
                .h(rems_from_px(28.))
                .px_3()
                .gap_1p5()
                .rounded_md()
                .border_1()
                .border_color(colors.border_focused)
                .bg(colors.elevated)
                .text_size(rems_from_px(12.5))
                .text_color(colors.text)
                .whitespace_nowrap()
                .shadow_lg()
                .cursor_grabbing()
                .children(
                    self.0
                        .icon
                        .map(|(icon, color)| Icon::new(icon).size(IconSize::Small).color(color)),
                )
                .child(self.0.label.clone()),
        )
    }
}

fn tab_menu(
    menu: ContextMenu,
    workspace: gpui::WeakEntity<Workspace>,
    item_id: EntityId,
    label: SharedString,
    renamable: bool,
    pinned: bool,
) -> ContextMenu {
    let pin = workspace.clone();
    let menu = menu
        .entry(
            if pinned { t("Unpin") } else { t("Pin") },
            Some(IconName::Pin),
            move |_, cx| {
                pin.update(cx, |workspace, cx| {
                    workspace.set_pinned(item_id, !pinned, cx)
                })
                .ok();
            },
        )
        .separator();
    let rename = workspace.clone();
    let menu = if renamable {
        menu.entry(t("Rename…"), Some(IconName::Pencil), move |window, cx| {
            rename
                .update(cx, |workspace, cx| {
                    workspace.start_rename(item_id, window, cx)
                })
                .ok();
        })
        .separator()
    } else {
        menu
    };
    let close = workspace.clone();
    let close_others = workspace.clone();
    let close_right = workspace.clone();
    let close_all = workspace;
    menu.entry(t("Close"), Some(IconName::Close), move |window, cx| {
        close
            .update(cx, |workspace, cx| {
                workspace.close_item(item_id, window, cx)
            })
            .ok();
    })
    .entry(t("Close others"), None, move |window, cx| {
        close_others
            .update(cx, |workspace, cx| {
                workspace.close_other_items(item_id, window, cx)
            })
            .ok();
    })
    .entry(t("Close to the right"), None, move |window, cx| {
        close_right
            .update(cx, |workspace, cx| {
                workspace.close_items_to_the_right(item_id, window, cx)
            })
            .ok();
    })
    .entry(t("Close all"), None, move |window, cx| {
        close_all
            .update(cx, |workspace, cx| workspace.close_all_items(window, cx))
            .ok();
    })
    .separator()
    .entry(t("Copy title"), Some(IconName::Copy), move |_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(label.to_string()))
    })
}

impl Workspace {
    fn render_tab(
        &self,
        ix: usize,
        item_id: EntityId,
        content: TabContent,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(rename) = self
            .renaming
            .as_ref()
            .filter(|rename| rename.item_id == item_id)
        {
            return self.render_rename_input(rename, cx);
        }
        let active = ix == self.pane.active;
        let weak = self.weak_handle();
        let label = content.label.clone();
        let renamable = self.can_rename_item(item_id, cx);
        let pinned = self.is_pinned(item_id);
        let tab = Tab::new(("pane-tab", ix), content.label.clone())
            .active(active)
            .pinned(pinned)
            .dirty(content.dirty)
            .when_some(content.icon, |tab, (icon, color)| tab.icon(icon, color))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    if event.click_count() >= 2 && renamable {
                        this.start_rename(item_id, window, cx);
                    } else {
                        this.activate_item(ix, window, cx);
                    }
                }),
            )
            .when(!pinned, |tab| {
                tab.on_close(
                    cx.listener(move |this, _, window, cx| this.close_item(item_id, window, cx)),
                )
            })
            .context_menu(move |menu, _, _| {
                tab_menu(
                    menu,
                    weak.clone(),
                    item_id,
                    label.clone(),
                    renamable,
                    pinned,
                )
            });
        let colors = cx.theme().colors;
        let dragged = DraggedTab {
            ix,
            label: content.label.clone(),
            icon: content.icon,
        };
        let dragging = cx.has_active_drag();
        let marker = self
            .tab_drop
            .filter(|drop| dragging && drop.target == ix)
            .filter(|drop| {
                self.pane
                    .drop_index(drop.from, drop.target, drop.after)
                    .is_some()
            })
            .map(|drop| drop.after);
        let lifted = dragging && self.tab_drop.is_some_and(|drop| drop.from == ix);
        let strip = self.pane.tab_scroll.clone();

        div()
            .id(("pane-tab-slot", item_id.as_u64() as usize))
            .h_full()
            .flex_none()
            .when_some(
                content
                    .tooltip
                    .filter(|_| !dragging && self.tab_menu != Some(item_id)),
                |this, tooltip| this.tooltip(Tooltip::text(tooltip)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.tab_menu = Some(item_id);
                    cx.notify();
                }),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !*hovered && this.tab_menu == Some(item_id) {
                    this.tab_menu = None;
                    cx.notify();
                }
            }))
            .relative()
            .when(lifted, |this| this.opacity(0.45))
            .on_drag(dragged, |tab, offset, _, cx| {
                cx.new(|_| DraggedTabView(tab.clone(), offset))
            })
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    let position = event.event.position;
                    if !event.bounds.contains(&position) || !strip.bounds().contains(&position) {
                        return;
                    }
                    let drop = TabDrop {
                        from: event.drag(cx).ix,
                        target: ix,
                        after: event.event.position.x > event.bounds.center().x,
                    };
                    this.set_tab_drop(Some(drop), cx);
                }),
            )
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .when(!pinned, |this| {
                this.on_mouse_up(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.close_item(item_id, window, cx)),
                )
            })
            .child(tab)
            .when_some(marker, |this, after| {
                this.child(
                    div()
                        .absolute()
                        .top(px(5.))
                        .bottom(px(5.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(colors.accent)
                        .map(|bar| {
                            if after {
                                bar.right(px(-1.))
                            } else {
                                bar.left(px(-1.))
                            }
                        }),
                )
            })
            .into_any_element()
    }

    fn render_gate_back(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        h_flex()
            .flex_none()
            .h_full()
            .px_1p5()
            .border_r_1()
            .border_color(colors.border_variant)
            .child(
                Button::new("pane-back-to-connections", t("Connections"))
                    .icon(IconName::ArrowLeft)
                    .style(ButtonStyle::Ghost)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Back to the connect screen"))
                    .on_click(cx.listener(|this, _, window, cx| this.show_gate(window, cx))),
            )
    }

    fn set_tab_drop(&mut self, drop: Option<TabDrop>, cx: &mut Context<Self>) {
        if self.tab_drop != drop {
            self.tab_drop = drop;
            cx.notify();
        }
    }

    fn drop_tab(&mut self, dragged: &DraggedTab, cx: &mut Context<Self>) {
        let drop = self.tab_drop.take();
        match drop.and_then(|drop| self.pane.drop_index(dragged.ix, drop.target, drop.after)) {
            Some(to) => self.move_item(dragged.ix, to, cx),
            None => cx.notify(),
        }
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let gated = self.is_gated();
        let last_visible = self
            .pane
            .items
            .iter()
            .enumerate()
            .rev()
            .find(|(_, item)| self.is_item_visible(item.handle.item_id()))
            .map(|(ix, _)| ix);
        let scroll = self.pane.tab_scroll.clone();
        let hidden = self.pane.hidden_tabs.get();
        let tab_list = (hidden > 0 && !gated).then(|| self.render_tab_list(hidden, cx));
        let tabs: Vec<AnyElement> = self
            .pane
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| self.is_item_visible(item.handle.item_id()))
            .map(|(ix, item)| (ix, item.handle.item_id(), item.handle.tab_content(cx)))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(ix, item_id, content)| self.render_tab(ix, item_id, content, cx))
            .collect();
        if let Some(visible_ix) = self
            .pane
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| self.is_item_visible(item.handle.item_id()))
            .position(|(ix, _)| ix == self.pane.active)
        {
            self.pane.reveal_active_tab(visible_ix);
        }

        h_flex()
            .id("pane-tab-bar")
            .flex_none()
            .h(ui::toolbar_height(cx))
            .w_full()
            .bg(colors.tab_bar)
            .border_b_1()
            .border_color(colors.border_variant)
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    if !event.bounds.contains(&event.event.position) {
                        this.set_tab_drop(None, cx);
                    }
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _, cx| this.drop_tab(dragged, cx)))
            .when(gated, |this| this.child(self.render_gate_back(cx)))
            .child(
                h_flex()
                    .id("pane-tabs")
                    .h_full()
                    .min_w_0()
                    .flex_shrink()
                    .overflow_x_scroll()
                    .track_scroll(&self.pane.tab_scroll)
                    .on_drag_move(cx.listener(
                        move |_, event: &DragMoveEvent<DraggedTab>, _, cx| {
                            let bounds = event.bounds;
                            let position = event.event.position;
                            if !bounds.contains(&position) {
                                return;
                            }
                            let edge = px(TAB_EDGE_SCROLL);
                            let step = if position.x < bounds.left() + edge {
                                px(12.)
                            } else if position.x > bounds.right() - edge {
                                px(-12.)
                            } else {
                                return;
                            };
                            let offset = scroll.offset();
                            let x = (offset.x + step).clamp(-scroll.max_offset().width, px(0.));
                            if x != offset.x {
                                scroll.set_offset(point(x, offset.y));
                                cx.notify();
                            }
                        },
                    ))
                    .children(tabs),
            )
            .child({
                let scroll = self.pane.tab_scroll.clone();
                let hidden = self.pane.hidden_tabs.clone();
                let entity = cx.entity_id();
                canvas(
                    move |_, _, cx| {
                        let count = crate::pane::hidden_tabs(&scroll);
                        if hidden.get() != count {
                            hidden.set(count);
                            cx.notify(entity);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0()
            })
            .child(
                h_flex()
                    .id("pane-tab-tail")
                    .flex_1()
                    .h_full()
                    .on_drag_move(cx.listener(
                        move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                            if !event.bounds.contains(&event.event.position) {
                                return;
                            }
                            let drop = last_visible.map(|target| TabDrop {
                                from: event.drag(cx).ix,
                                target,
                                after: true,
                            });
                            this.set_tab_drop(drop, cx);
                        },
                    ))
                    .when_some(tab_list, |this, list| {
                        this.child(h_flex().flex_none().h_full().pl_1().child(list))
                    })
                    .when(!gated, |this| {
                        this.child(
                            h_flex().flex_none().h_full().px_1().child(
                                IconButton::new("pane-new-query", IconName::Plus)
                                    .size(ButtonSize::Compact)
                                    .tooltip_with_action(t("New query"), &NewQuery, cx)
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(NewQuery.boxed_clone(), cx)
                                    }),
                            ),
                        )
                    }),
            )
    }

    fn render_tab_list(&self, hidden: usize, cx: &mut Context<Self>) -> AnyElement {
        let weak = self.weak_handle();
        let active = self.pane.active;
        let options: Vec<SelectOption> = self
            .pane
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| self.is_item_visible(item.handle.item_id()))
            .map(|(ix, item)| {
                let content = item.handle.tab_content(cx);
                let weak = weak.clone();
                let option = SelectOption::new(content.label);
                let option = match content.icon {
                    Some((icon, _)) => option.icon(icon),
                    None => option,
                };
                option
                    .selected(ix == active)
                    .on_select(move |window, cx| {
                        weak.update(cx, |this, cx| this.activate_item(ix, window, cx))
                            .ok();
                    })
            })
            .collect();
        Select::new("pane-tab-list", format!("+{hidden}"))
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .tooltip(tf("{} more tabs", &[&hidden]))
            .options(options)
            .into_any_element()
    }

    fn render_empty_pane(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let ai_enabled = Settings::get(cx).assistant.enabled;
        let rows: Vec<_> = empty_shortcuts()
            .into_iter()
            .filter(|(_, icon, _)| ai_enabled || *icon != IconName::Sparkles)
            .enumerate()
            .map(|(ix, (label, icon, action))| {
                let key = ui::action_key(action.as_ref(), cx);
                h_flex()
                    .id(("empty-pane-shortcut", ix))
                    .w(rems_from_px(320.))
                    .h(rems_from_px(32.))
                    .px_2()
                    .gap_2p5()
                    .rounded_md()
                    .hover(|style| style.bg(colors.element_hover))
                    .child(
                        Icon::new(icon)
                            .size(IconSize::Small)
                            .color(Color::IconMuted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Label::new(label).size(LabelSize::Small)),
                    )
                    .children(key.map(Kbd::new))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
            })
            .collect();

        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_5()
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(img_logo())
                    .child(
                        Label::new(t("No open tabs"))
                            .size(LabelSize::Large)
                            .semibold(),
                    )
                    .child(
                        Label::new(t("Open a table from the explorer or start something new."))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            )
            .child(v_flex().gap_0p5().children(rows))
    }

    pub(crate) fn render_pane(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let content = match self.pane.active_handle() {
            Some(item) => item.to_any().into_any_element(),
            None => self.render_empty_pane(cx).into_any_element(),
        };

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(colors.editor)
            .when(!self.pane.items.is_empty(), |this| {
                this.child(self.render_tab_bar(cx))
            })
            .child(v_flex().flex_1().min_h_0().w_full().child(content))
    }
}

fn img_logo() -> impl IntoElement {
    gpui::img("images/logo.png")
        .size(rems_from_px(56.))
        .mb_2()
        .rounded_lg()
        .opacity(0.9)
}
