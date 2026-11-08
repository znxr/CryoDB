use actions::{
    assistant::{ToggleAssistant, ToggleAssistantFullscreen},
    workspace::{FocusExplorer, OpenSettings, OpenStructure},
};
use gpui::{Action, WeakEntity};
use session::Session;
use settings::{AiStore, ModelList};
use ui::{ContextMenu, deploy_context_menu, prelude::*};

use crate::{
    context::{ContextKind, queryable_objects},
    ops::copy,
    panel::AssistantPanel,
};

const CONTEXT_TABLE_LIMIT: usize = 12;

fn chat_menu(menu: ContextMenu, panel: WeakEntity<AssistantPanel>, cx: &App) -> ContextMenu {
    let active = panel
        .upgrade()
        .and_then(|entity| entity.read(cx).active_thread().map(|thread| thread.id));
    let new_panel = panel.clone();
    menu.entry(
        t("New chat"),
        Some(IconName::MessageSquarePlus),
        move |window, cx| {
            new_panel
                .update(cx, |this, cx| this.new_chat(window, cx))
                .ok();
        },
    )
    .separator()
    .item(
        ContextMenuItem::new(t("Delete chat"))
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
    cx: &App,
) -> Select {
    let store = AiStore::global(cx);
    let (current, options, loading) = store.as_ref().map_or_else(
        || (SharedString::default(), Vec::new(), false),
        |store| {
            let state = store.read(cx);
            (
                state.model(),
                state.model_options(),
                state.models() == ModelList::Loading,
            )
        },
    );
    let label = if current.is_empty() {
        SharedString::from(t("Choose model"))
    } else {
        current.clone()
    };
    let refresh = store.clone();
    Select::new(id, label)
        .icon(IconName::Cpu)
        .size(ButtonSize::Compact)
        .style(ButtonStyle::Ghost)
        .placeholder(current.is_empty())
        .tooltip(t("Model"))
        .options(options.into_iter().map(|model| {
            let panel = panel.clone();
            let selected = model == current;
            SelectOption::new(model.clone())
                .icon(IconName::Sparkles)
                .selected(selected)
                .on_select(move |_, cx| {
                    panel
                        .update(cx, |this, cx| this.set_model(model.clone(), cx))
                        .ok();
                })
        }))
        .option(
            SelectOption::new(if loading {
                t("Loading models…")
            } else {
                t("Refresh model list")
            })
            .icon(IconName::RefreshCcw)
            .on_select(move |_, cx| {
                if let Some(store) = refresh.as_ref() {
                    store.update(cx, |store, cx| store.refresh_models(cx));
                }
            }),
        )
        .option(
            SelectOption::new(t("AI settings…"))
                .icon(IconName::Settings)
                .on_select(|window, cx| window.dispatch_action(OpenSettings.boxed_clone(), cx)),
        )
}

impl AssistantPanel {
    pub(crate) fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let zoomed = self.snapshot.zoomed;
        let active = self.active_thread().map(|thread| thread.id);
        let title = self
            .active_thread()
            .map_or(SharedString::from(t("New chat")), |thread| {
                thread.title.clone()
            });

        let now = session::now_unix();
        let thread_select = Select::new("assistant-thread", title.clone())
            .icon(IconName::MessageSquare)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .tooltip(t("Switch chat"))
            .options(self.threads.iter().map(|thread| {
                let weak = weak.clone();
                let id = thread.id;
                SelectOption::new(thread.title.clone())
                    .detail(thread.updated_label(now))
                    .selected(Some(id) == active)
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| this.select_thread(id, cx)).ok();
                    })
            }));

        let history_weak = weak.clone();
        let new_weak = weak.clone();

        h_flex()
            .id("assistant-header")
            .h(rems_from_px(40.))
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
                    .tooltip(t("New chat"))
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
                .tooltip_with_action(
                    if zoomed {
                        t("Exit full screen")
                    } else {
                        t("Full screen")
                    },
                    &ToggleAssistantFullscreen,
                    cx,
                )
                .on_click(|_, window, cx| {
                    window.dispatch_action(ToggleAssistantFullscreen.boxed_clone(), cx)
                }),
            )
            .child(
                IconButton::new("assistant-close", IconName::Close)
                    .size(ButtonSize::Compact)
                    .tooltip_with_action(t("Close"), &ToggleAssistant, cx)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(ToggleAssistant.boxed_clone(), cx)
                    }),
            )
            .context_menu(move |menu, _, cx| chat_menu(menu, history_weak.clone(), cx))
    }

    fn set_active_hidden(&mut self, connection: bool, hidden: bool, cx: &mut Context<Self>) {
        if connection {
            self.context.hide_connection = hidden;
        } else {
            self.context.hide_tab = hidden;
        }
        cx.notify();
    }

    pub(crate) fn render_context_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let connection = self
            .connection_name(cx)
            .filter(|_| !self.context.hide_connection);
        let tab = self.snapshot.tab.clone().filter(|_| !self.context.hide_tab);
        let sql_connection = self.sql_connection();

        let _ = colors;
        let mut row = h_flex()
            .id("assistant-context-chips")
            .w_full()
            .flex_none()
            .flex_wrap()
            .gap_1()
            .px_2()
            .pt_2()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());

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
                                t("Reveal in explorer"),
                                Some(IconName::Database),
                                Box::new(FocusExplorer),
                            )
                            .entry(t("Copy name"), Some(IconName::Copy), move |_, cx| {
                                copy(name.to_string(), cx)
                            })
                            .separator()
                            .entry(
                                t("Remove from context"),
                                Some(IconName::Close),
                                move |_, cx| {
                                    weak.update(cx, |this, cx| {
                                        this.set_active_hidden(true, true, cx)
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
                                    .update(cx, |this, cx| this.set_active_hidden(true, true, cx))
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
                        menu.header(tab.clone())
                            .entry(t("Copy name"), Some(IconName::Copy), move |_, cx| {
                                copy(tab.to_string(), cx)
                            })
                            .separator()
                            .entry(
                                t("Remove from context"),
                                Some(IconName::Close),
                                move |_, cx| {
                                    weak.update(cx, |this, cx| {
                                        this.set_active_hidden(false, true, cx)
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
                                    .update(cx, |this, cx| this.set_active_hidden(false, true, cx))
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
                                t("Open structure"),
                                Some(IconName::Table2),
                                Box::new(OpenStructure {
                                    connection,
                                    name: label.clone(),
                                }),
                            ),
                            _ => menu,
                        };
                        menu.entry(t("Copy name"), Some(IconName::Copy), move |_, cx| {
                            copy(label.to_string(), cx)
                        })
                        .separator()
                        .entry(
                            t("Remove from context"),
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
                            .color(kind.color())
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
            Button::new("ctx-add", t("Add context"))
                .icon(IconName::AtSign)
                .style(ButtonStyle::Ghost)
                .size(ButtonSize::Compact)
                .tooltip(t("Add tables, the result grid, the whole schema or files"))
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
    let session = Session::global(cx).read(cx);
    let connection = this.sql_connection().and_then(|id| session.connection(id));
    let connection_name =
        connection.map(|connection| SharedString::from(connection.name.to_string()));
    let tables = connection.map_or_else(Vec::new, |connection| {
        queryable_objects(connection, CONTEXT_TABLE_LIMIT)
    });
    let rows = this.snapshot.rows;
    let hidden_connection = this.context.hide_connection && connection_name.is_some();
    let hidden_tab = this.context.hide_tab && this.snapshot.tab.is_some();
    let context = &this.context;

    let toggle =
        move |panel: WeakEntity<AssistantPanel>, kind: ContextKind, label: SharedString| {
            move |_: &mut Window, cx: &mut App| {
                let label = label.clone();
                panel
                    .update(cx, |this, cx| {
                        this.context.toggle(kind, label);
                        cx.notify();
                    })
                    .ok();
            }
        };

    let menu = menu.min_width(px(260.)).header(match &connection_name {
        Some(name) => SharedString::from(ui::tf("Tables in {}", &[name])),
        None => SharedString::from(t("Tables")),
    });
    let menu = if tables.is_empty() {
        menu.item(
            ContextMenuItem::new(if connection.is_some() {
                t("No tables")
            } else {
                t("Not connected")
            })
            .disabled(true),
        )
    } else {
        tables.into_iter().fold(menu, |menu, table| {
            menu.item(
                ContextMenuItem::new(table.clone())
                    .icon(IconName::Table2)
                    .checked(context.contains(ContextKind::Table, &table))
                    .on_click(toggle(panel.clone(), ContextKind::Table, table)),
            )
        })
    };
    let rows_label = rows.map_or(SharedString::from(t("Current results")), |rows| {
        SharedString::from(ui::tf("Current results ({} rows)", &[&rows]))
    });
    let schema_label = connection_name
        .as_ref()
        .map_or(SharedString::from(t("Schema")), |name| {
            SharedString::from(format!("{name} schema"))
        });
    let attach = panel.clone();
    let menu = menu
        .separator()
        .item(
            ContextMenuItem::new(rows_label.clone())
                .icon(IconName::Layers)
                .disabled(rows.is_none())
                .checked(context.contains(ContextKind::Results, &rows_label))
                .on_click(toggle(panel.clone(), ContextKind::Results, rows_label)),
        )
        .item(
            ContextMenuItem::new(schema_label.clone())
                .icon(IconName::ListTree)
                .disabled(connection_name.is_none())
                .checked(context.contains(ContextKind::Schema, &schema_label))
                .on_click(toggle(panel.clone(), ContextKind::Schema, schema_label)),
        )
        .entry(
            t("Attach files…"),
            Some(IconName::Paperclip),
            move |_, cx| {
                attach.update(cx, |this, cx| this.attach_files(cx)).ok();
            },
        );
    let restore_label = match (hidden_connection, hidden_tab) {
        (true, true) => t("Restore connection and tab"),
        (true, false) => t("Restore connection"),
        (false, true) => t("Restore tab"),
        (false, false) => return menu,
    };
    let restore = panel.clone();
    menu.separator()
        .entry(restore_label, Some(IconName::RotateCcw), move |_, cx| {
            restore
                .update(cx, |this, cx| {
                    this.context.hide_connection = false;
                    this.context.hide_tab = false;
                    cx.notify();
                })
                .ok();
        })
}
