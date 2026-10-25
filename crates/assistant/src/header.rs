use actions::{
    assistant::{ToggleAssistant, ToggleAssistantFullscreen},
    workspace::{FocusExplorer, OpenStructure},
};
use domain::{NotificationLevel, fixtures};
use gpui::{Action, WeakEntity};
use session::Session;
use ui::{ContextMenu, deploy_context_menu, prelude::*};

use crate::{
    context::{ContextKind, queryable_objects},
    ops::copy,
    panel::AssistantPanel,
};

pub(crate) fn history_menu(
    menu: ContextMenu,
    panel: WeakEntity<AssistantPanel>,
    cx: &App,
) -> ContextMenu {
    let Some(entity) = panel.upgrade() else {
        return menu;
    };
    let this = entity.read(cx);
    let active = this.active_thread().map(|thread| thread.id);
    let entries: Vec<_> = this
        .threads
        .iter()
        .map(|thread| (thread.id, thread.title.clone(), thread.updated.clone()))
        .collect();
    let menu = entries.into_iter().fold(
        menu.header("Recent chats").min_width(px(280.)),
        |menu, (id, title, updated)| {
            let panel = panel.clone();
            menu.item(
                ContextMenuItem::new(title)
                    .icon(IconName::MessageSquare)
                    .detail(updated)
                    .checked(Some(id) == active)
                    .on_click(move |_, cx| {
                        panel.update(cx, |this, cx| this.select_thread(id, cx)).ok();
                    }),
            )
        },
    );
    let new_panel = panel.clone();
    menu.separator()
        .entry(
            "New chat",
            Some(IconName::MessageSquarePlus),
            move |window, cx| {
                new_panel
                    .update(cx, |this, cx| this.new_chat(window, cx))
                    .ok();
            },
        )
        .item(
            ContextMenuItem::new("Delete current chat")
                .icon(IconName::Trash)
                .danger()
                .disabled(active.is_none())
                .on_click(move |_, cx| {
                    if let Some(id) = active {
                        panel.update(cx, |this, cx| this.delete_thread(id, cx)).ok();
                    }
                }),
        )
}

pub(crate) fn model_select(
    id: &'static str,
    panel: WeakEntity<AssistantPanel>,
    current: &SharedString,
) -> Select {
    let short = current
        .strip_prefix("Claude ")
        .unwrap_or(current)
        .to_string();
    Select::new(id, short)
        .icon(IconName::Cpu)
        .size(ButtonSize::Compact)
        .style(ButtonStyle::Ghost)
        .tooltip("Model")
        .options(fixtures::assistant_models().iter().map(|model| {
            let panel = panel.clone();
            let name = SharedString::from(*model);
            SelectOption::new(name.clone())
                .icon(IconName::Sparkles)
                .selected(name == *current)
                .on_select(move |_, cx| {
                    panel
                        .update(cx, |this, cx| this.set_model(name.clone(), cx))
                        .ok();
                })
        }))
}

impl AssistantPanel {
    pub(crate) fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let zoomed = self.snapshot.zoomed;
        let active = self.active_thread().map(|thread| thread.id);
        let title = self
            .active_thread()
            .map_or(SharedString::from("New chat"), |thread| {
                thread.title.clone()
            });

        let thread_select = Select::new("assistant-thread", title.clone())
            .icon(IconName::MessageSquare)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .tooltip("Switch conversation")
            .options(self.threads.iter().map(|thread| {
                let weak = weak.clone();
                let id = thread.id;
                SelectOption::new(thread.title.clone())
                    .detail(thread.updated.clone())
                    .selected(Some(id) == active)
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| this.select_thread(id, cx)).ok();
                    })
            }));

        let history_weak = weak.clone();
        let new_weak = weak.clone();

        h_flex()
            .id("assistant-header")
            .h(px(40.))
            .flex_none()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(colors.border_variant)
            .when(!zoomed, |this| {
                this.child(
                    Icon::new(IconName::Sparkles)
                        .size(IconSize::Small)
                        .color(Color::Accent),
                )
            })
            .child(if zoomed {
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .overflow_hidden()
                    .child(Label::new(title).size(LabelSize::Small).medium().truncate())
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(thread_select.full_width())
                    .into_any_element()
            })
            .child(
                IconButton::new("assistant-new", IconName::MessageSquarePlus)
                    .size(ButtonSize::Compact)
                    .tooltip("New chat")
                    .on_click(move |_, window, cx| {
                        new_weak
                            .update(cx, |this, cx| this.new_chat(window, cx))
                            .ok();
                    }),
            )
            .child(
                IconButton::new(
                    "assistant-zoom",
                    if zoomed {
                        IconName::Minimize2
                    } else {
                        IconName::Maximize2
                    },
                )
                .size(ButtonSize::Compact)
                .selected(zoomed)
                .tooltip_with_key(
                    if zoomed {
                        "Exit full screen"
                    } else {
                        "Full screen"
                    },
                    "Ctrl Shift L",
                )
                .on_click(|_, window, cx| {
                    window.dispatch_action(ToggleAssistantFullscreen.boxed_clone(), cx)
                }),
            )
            .child(
                IconButton::new("assistant-close", IconName::Close)
                    .size(ButtonSize::Compact)
                    .tooltip_with_key("Close", "Ctrl L")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(ToggleAssistant.boxed_clone(), cx)
                    }),
            )
            .context_menu(move |menu, _, cx| history_menu(menu, history_weak.clone(), cx))
    }

    pub(crate) fn render_context_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let connection = self
            .connection_name(cx)
            .filter(|_| !self.context.hide_connection);
        let tab = self.snapshot.tab.clone().filter(|_| !self.context.hide_tab);
        let sql_connection = self.sql_connection();

        let mut row = h_flex()
            .flex_none()
            .flex_wrap()
            .gap_1()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                Label::new("Context")
                    .size(LabelSize::XSmall)
                    .color(Color::Placeholder),
            );

        if let Some(name) = connection {
            let remove = weak.clone();
            let menu_name = name.clone();
            let menu_weak = weak.clone();
            row = row.child(
                div()
                    .id("ctx-connection")
                    .max_w_full()
                    .overflow_hidden()
                    .context_menu(move |menu, _, _| {
                        let name = menu_name.clone();
                        let weak = menu_weak.clone();
                        menu.header(name.clone())
                            .action(
                                "Reveal in explorer",
                                Some(IconName::Database),
                                Box::new(FocusExplorer),
                            )
                            .entry("Copy name", Some(IconName::Copy), move |_, cx| {
                                copy(name.to_string(), "Connection name", cx)
                            })
                            .separator()
                            .entry(
                                "Remove from context",
                                Some(IconName::Close),
                                move |_, cx| {
                                    weak.update(cx, |this, cx| {
                                        this.context.hide_connection = true;
                                        cx.notify();
                                    })
                                    .ok();
                                },
                            )
                    })
                    .child(
                        Chip::new("ctx-connection-chip", name)
                            .icon(IconName::Database)
                            .color(Color::Accent)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(FocusExplorer.boxed_clone(), cx)
                            })
                            .on_remove(move |_, _, cx| {
                                remove
                                    .update(cx, |this, cx| {
                                        this.context.hide_connection = true;
                                        cx.notify();
                                    })
                                    .ok();
                            }),
                    ),
            );
        }

        if let Some(tab) = tab {
            let remove = weak.clone();
            let menu_weak = weak.clone();
            let menu_tab = tab.clone();
            row = row.child(
                div()
                    .id("ctx-tab")
                    .max_w_full()
                    .overflow_hidden()
                    .context_menu(move |menu, _, _| {
                        let weak = menu_weak.clone();
                        let tab = menu_tab.clone();
                        menu.header("Active tab")
                            .entry("Copy tab name", Some(IconName::Copy), move |_, cx| {
                                copy(tab.to_string(), "Tab name", cx)
                            })
                            .entry(
                                "Remove from context",
                                Some(IconName::Close),
                                move |_, cx| {
                                    weak.update(cx, |this, cx| {
                                        this.context.hide_tab = true;
                                        cx.notify();
                                    })
                                    .ok();
                                },
                            )
                    })
                    .child(
                        Chip::new("ctx-tab-chip", tab)
                            .icon(IconName::FileCode)
                            .color(Color::Info)
                            .on_remove(move |_, _, cx| {
                                remove
                                    .update(cx, |this, cx| {
                                        this.context.hide_tab = true;
                                        cx.notify();
                                    })
                                    .ok();
                            }),
                    ),
            );
        }

        for chip in &self.context.chips {
            let id = chip.id;
            let remove = weak.clone();
            let menu_weak = weak.clone();
            let label = chip.label.clone();
            let kind = chip.kind;
            let color = match kind {
                ContextKind::Table => Color::Success,
                ContextKind::Results => Color::Warning,
                ContextKind::Schema => Color::Muted,
            };
            row = row.child(
                div()
                    .id(("ctx-chip", id as usize))
                    .max_w_full()
                    .overflow_hidden()
                    .context_menu(move |menu, _, _| {
                        let weak = menu_weak.clone();
                        let label = label.clone();
                        let menu = menu.header(label.clone());
                        let menu = match (kind, sql_connection) {
                            (ContextKind::Table, Some(connection)) => menu.action(
                                "Open structure",
                                Some(IconName::Table2),
                                Box::new(OpenStructure {
                                    connection,
                                    name: label.clone(),
                                }),
                            ),
                            _ => menu,
                        };
                        menu.entry("Copy", Some(IconName::Copy), move |_, cx| {
                            copy(label.to_string(), "Context item", cx)
                        })
                        .separator()
                        .entry(
                            "Remove",
                            Some(IconName::Close),
                            move |_, cx| {
                                weak.update(cx, |this, cx| {
                                    this.context.remove(id);
                                    cx.notify();
                                })
                                .ok();
                            },
                        )
                    })
                    .child(
                        Chip::new(("ctx-chip-inner", id as usize), chip.label.clone())
                            .icon(kind.icon())
                            .color(color)
                            .when_some(
                                sql_connection.filter(|_| kind == ContextKind::Table),
                                |this, connection| {
                                    let name = chip.label.clone();
                                    this.on_click(move |_, window, cx| {
                                        window.dispatch_action(
                                            Box::new(OpenStructure {
                                                connection,
                                                name: name.clone(),
                                            }),
                                            cx,
                                        )
                                    })
                                },
                            )
                            .on_remove(move |_, _, cx| {
                                remove
                                    .update(cx, |this, cx| {
                                        this.context.remove(id);
                                        cx.notify();
                                    })
                                    .ok();
                            }),
                    ),
            );
        }

        let add_weak = weak.clone();
        row.child(
            Button::new("ctx-add", "Add context")
                .icon(IconName::AtSign)
                .style(ButtonStyle::Ghost)
                .size(ButtonSize::Compact)
                .on_click(move |event, window, cx| {
                    let panel = add_weak.clone();
                    deploy_context_menu(
                        event.position() + gpui::point(px(0.), px(10.)),
                        window,
                        cx,
                        move |menu, _, cx| add_context_menu(menu, panel, cx),
                    );
                }),
        )
    }
}

fn add_context_menu(menu: ContextMenu, panel: WeakEntity<AssistantPanel>, cx: &App) -> ContextMenu {
    let Some(entity) = panel.upgrade() else {
        return menu;
    };
    let this = entity.read(cx);
    let connection_id = this.sql_connection();
    let session = Session::global(cx).read(cx);
    let connection = connection_id.and_then(|id| session.connection(id));
    let connection_label = connection.map_or(SharedString::from("No connection"), |connection| {
        SharedString::from(connection.name.to_string())
    });
    let tables = connection.map_or_else(Vec::new, |connection| queryable_objects(connection, 12));
    let rows = this.snapshot.rows;
    let hidden_connection = this.context.hide_connection;
    let hidden_tab = this.context.hide_tab && this.snapshot.tab.is_some();

    let add = move |panel: WeakEntity<AssistantPanel>, kind: ContextKind, label: SharedString| {
        move |_: &mut Window, cx: &mut App| {
            let label = label.clone();
            panel
                .update(cx, |this, cx| {
                    if !this.context.add(kind, label.clone()) {
                        session::notify(
                            cx,
                            NotificationLevel::Info,
                            "Already in context",
                            format!("{label} is already attached."),
                        );
                    }
                    cx.notify();
                })
                .ok();
        }
    };

    let menu = menu
        .min_width(px(260.))
        .header(format!("Tables · {connection_label}"));
    let menu = if tables.is_empty() {
        menu.item(ContextMenuItem::new("No tables available").disabled(true))
    } else {
        tables.into_iter().fold(menu, |menu, table| {
            menu.item(
                ContextMenuItem::new(table.clone())
                    .icon(IconName::Table2)
                    .on_click(add(panel.clone(), ContextKind::Table, table)),
            )
        })
    };
    let rows_label = rows.map_or(SharedString::from("Current results"), |rows| {
        SharedString::from(format!("Current results ({rows} rows)"))
    });
    let menu = menu
        .separator()
        .item(
            ContextMenuItem::new(rows_label.clone())
                .icon(IconName::Layers)
                .disabled(rows.is_none())
                .on_click(add(panel.clone(), ContextKind::Results, rows_label)),
        )
        .item(
            ContextMenuItem::new(format!("Schema of {connection_label}"))
                .icon(IconName::ListTree)
                .disabled(connection_id.is_none())
                .on_click(add(
                    panel.clone(),
                    ContextKind::Schema,
                    SharedString::from(format!("{connection_label} schema")),
                )),
        );
    if !hidden_connection && !hidden_tab {
        return menu;
    }
    let restore = panel.clone();
    menu.separator().entry(
        "Restore active connection and tab",
        Some(IconName::RotateCcw),
        move |_, cx| {
            restore
                .update(cx, |this, cx| {
                    this.context.hide_connection = false;
                    this.context.hide_tab = false;
                    cx.notify();
                })
                .ok();
        },
    )
}
