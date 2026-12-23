use actions::query::{
    CancelQuery, CommitTransaction, ExplainQuery, FormatQuery, RollbackTransaction, RunAll,
    RunQuery, SaveQuery, ToggleResults,
};
use domain::ConnectionId;
use gpui::{Action, ClickEvent, MouseButton, WeakEntity};
use session::Session;
use ui::{
    ContextMenu, ContextMenuItem, DriverMarkSize, SelectOption, Switch, Tooltip,
    deploy_context_menu, prelude::*,
};
use workspace::ItemEvent;

use crate::{QueryItem, execution::duration_label};

fn dispatch(action: impl Action) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx)
}

fn target_menu(
    menu: ContextMenu,
    item: WeakEntity<QueryItem>,
    current: ConnectionId,
    cx: &App,
) -> ContextMenu {
    let session = Session::global(cx);
    session
        .read(cx)
        .connections()
        .iter()
        .fold(menu.header(t("Run against")), |menu, connection| {
            let id = connection.id;
            let item = item.clone();
            let session = session.clone();
            let info = connection.driver.info();
            menu.item(
                ContextMenuItem::new(SharedString::from(&connection.name))
                    .icon(IconName::Database)
                    .detail(SharedString::from(format!(
                        "{} · {}",
                        info.initials, connection.server_version
                    )))
                    .checked(id == current)
                    .on_click(move |_, cx| {
                        item.update(cx, |item, cx| item.set_connection(id, cx)).ok();
                        session.update(cx, |session, cx| session.activate(id, cx));
                    }),
            )
        })
}

fn more_menu(
    menu: ContextMenu,
    item: WeakEntity<QueryItem>,
    title: SharedString,
    cx: &App,
) -> ContextMenu {
    let duplicate = item.clone();
    let export = item.clone();
    let copy = item.clone();
    let close = item;
    menu.header(title)
        .entry(
            t("Duplicate tab"),
            Some(IconName::FilePlus),
            move |window, cx| {
                duplicate
                    .update(cx, |item, cx| item.duplicate(window, cx))
                    .ok();
            },
        )
        .entry(
            t("Export to file…"),
            Some(IconName::Download),
            move |_, cx| {
                export.update(cx, |item, cx| item.export(cx)).ok();
            },
        )
        .entry(t("Copy all"), Some(IconName::Copy), move |_, cx| {
            copy.update(cx, |item, cx| item.copy_all(cx)).ok();
        })
        .separator()
        .item(
            ContextMenuItem::new(t("Close tab"))
                .icon(IconName::Close)
                .key(ui::action_key(&actions::workspace::CloseActiveItem, cx).unwrap_or_default())
                .on_click(move |_, cx| {
                    close.update(cx, |_, cx| cx.emit(ItemEvent::Close)).ok();
                }),
        )
}

impl QueryItem {
    fn render_target(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = cx.theme().colors;
        let current = self.document.doc.connection;
        let session = self.session.read(cx);
        let connection = session.connection(current)?;
        let weak = cx.entity().downgrade();

        Some(
            h_flex()
                .id("toolbar-target")
                .h(ButtonSize::Default.height())
                .pl_1p5()
                .pr_2()
                .gap_2()
                .rounded_md()
                .bg(colors.element)
                .border_1()
                .border_color(colors.border)
                .cursor_pointer()
                .hover(|style| style.bg(colors.element_active))
                .child(domain_ui::driver_mark(
                    connection.driver,
                    DriverMarkSize::Small,
                ))
                .child(
                    Label::new(SharedString::from(&connection.name))
                        .size(LabelSize::Small)
                        .medium(),
                )
                .child(Icon::new(IconName::ChevronDown).size(IconSize::XSmall))
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    cx.stop_propagation();
                    let weak = weak.clone();
                    deploy_context_menu(event.position, window, cx, move |menu, _, cx| {
                        target_menu(menu, weak, current, cx)
                    });
                })
                .into_any_element(),
        )
    }

    fn render_database(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.document.doc.connection;
        let session = self.session.read(cx);
        if !session.supports_database_switch(id) || session.client(id).is_none() {
            return None;
        }
        let current = session.connection(id)?.database.clone();
        let weak = cx.entity().downgrade();
        let options = self
            .databases
            .iter()
            .flatten()
            .map(|database| {
                let name = SharedString::from(database);
                let weak = weak.clone();
                SelectOption::new(name.clone())
                    .icon(IconName::Database)
                    .selected(current.as_ref() == Some(database))
                    .on_select(move |_, cx| {
                        let name = name.clone();
                        weak.update(cx, |item, cx| item.switch_database(name, cx))
                            .ok();
                    })
            })
            .collect::<Vec<_>>();
        let label = current.as_ref().map_or_else(
            || SharedString::new_static(t("Choose database")),
            SharedString::from,
        );
        Some(
            Select::new("toolbar-database", label)
                .icon(IconName::Database)
                .placeholder(current.is_none())
                .disabled(options.is_empty())
                .tooltip(t("Database used by this connection"))
                .options(options)
                .into_any_element(),
        )
    }

    fn render_run(&self, tiny: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        if let Some(running) = self.running.as_ref() {
            let label = if running.is_cancelling() {
                String::from(t("Cancelling…"))
            } else if running.elapsed().as_secs() < 1 {
                String::from(t("Running…"))
            } else {
                tf("Running… {}", &[&duration_label(running.elapsed())])
            };
            return h_flex()
                .id("toolbar-running")
                .h(ButtonSize::Default.height())
                .px_2p5()
                .gap_1p5()
                .rounded_md()
                .bg(colors.accent_muted)
                .border_1()
                .border_color(colors.accent)
                .font(gpui::Font {
                    features: gpui::FontFeatures(std::sync::Arc::new(vec![(
                        String::from("tnum"),
                        1,
                    )])),
                    ..gpui::font(cx.theme().fonts.ui.clone())
                })
                .child(
                    Spinner::new()
                        .id("toolbar-run-spinner")
                        .size(IconSize::Small)
                        .color(Color::Accent),
                )
                .child(
                    Label::new(label)
                        .size(LabelSize::Small)
                        .color(Color::Accent),
                )
                .into_any_element();
        }
        let label = self.run_label(cx);
        let tooltip = match label {
            "Run selection" => t("Run the selected text"),
            "Run statement" => t("Run the statement under the cursor"),
            _ => t("Run the query"),
        };
        if tiny {
            return IconButton::new("toolbar-run", IconName::Play)
                .disabled(!self.has_statement())
                .icon_color(Color::Accent)
                .tooltip_with_action(tooltip, &RunQuery, cx)
                .on_click(dispatch(RunQuery))
                .into_any_element();
        }
        Button::new("toolbar-run", label)
            .icon(IconName::Play)
            .style(ButtonStyle::Filled)
            .key_hint(ui::action_key(&RunQuery, cx).unwrap_or_default())
            .tooltip(tooltip)
            .disabled(!self.has_statement())
            .on_click(dispatch(RunQuery))
            .into_any_element()
    }

    fn render_auto_commit(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let blocker = self.auto_commit_blocker(cx);
        let on = self.effective_auto_commit(cx);
        let tooltip = blocker.clone().unwrap_or_else(|| {
            String::from(if on {
                t("Each statement commits on its own. Turn off to run this tab in a transaction.")
            } else {
                t("Statements run in a transaction until you commit or roll back.")
            })
        });
        let disabled = blocker.is_some();
        div()
            .id("toolbar-autocommit")
            .px_2()
            .when(disabled, |this| this.opacity(0.5).cursor_not_allowed())
            .tooltip(Tooltip::text(if compact {
                format!("{} · {tooltip}", t("Auto-commit"))
            } else {
                tooltip
            }))
            .child(
                Switch::new("toolbar-autocommit-switch", on)
                    .when(!compact, |switch| switch.label(t("Auto-commit")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !disabled {
                            this.toggle_auto_commit(cx);
                        }
                    })),
            )
            .into_any_element()
    }

    fn render_transaction(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.transaction_open {
            return None;
        }
        let colors = cx.theme().colors;
        let enabled = self.can_finish_transaction();
        let busy = self.transaction_busy.is_some();
        Some(
            h_flex()
                .gap_1()
                .child(
                    h_flex()
                        .id("toolbar-transaction")
                        .h(ButtonSize::Default.height())
                        .px_2()
                        .gap_1p5()
                        .rounded_md()
                        .border_1()
                        .border_color(colors.warning)
                        .bg(colors.warning.opacity(0.12))
                        .tooltip(Tooltip::text(
                            t("This tab holds uncommitted changes. Closing it or disconnecting rolls them back."),
                        ))
                        .child(
                            Icon::new(if busy { IconName::Loader } else { IconName::GitBranch })
                                .size(IconSize::XSmall)
                                .color(Color::Warning),
                        )
                        .child(
                            Label::new(t("Transaction open"))
                                .size(LabelSize::Small)
                                .color(Color::Warning),
                        ),
                )
                .child(
                    Button::new("toolbar-commit", t("Commit"))
                        .icon(IconName::Check)
                        .style(ButtonStyle::Ghost)
                        .disabled(!enabled)
                        .tooltip(t("Commit the open transaction"))
                        .on_click(dispatch(CommitTransaction)),
                )
                .child(
                    Button::new("toolbar-rollback", t("Rollback"))
                        .icon(IconName::RotateCcw)
                        .style(ButtonStyle::Ghost)
                        .disabled(!enabled)
                        .tooltip(t("Discard the changes made in this transaction"))
                        .on_click(dispatch(RollbackTransaction)),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let compact = self.toolbar_width.below(900.);
        let tight = self.toolbar_width.below(640.);
        let tiny = self.toolbar_width.below(460.);
        let probe = self.toolbar_width.probe(cx.entity_id());
        let run = self.render_run(tiny, cx);
        let auto_commit = self.render_auto_commit(compact, cx);
        let transaction = self.render_transaction(cx);
        let target = self.render_target(cx);
        let database = self.render_database(cx);
        let running = self.is_running();
        let has_statement = self.has_statement();
        let can_format = self.can_format(cx);
        let results_open = self.results_open;
        let weak = cx.entity().downgrade();
        let title = SharedString::from(&self.document.doc.title);

        let explain: AnyElement = if compact {
            IconButton::new("toolbar-explain", IconName::Zap)
                .disabled(!has_statement)
                .tooltip_with_action(t("Explain"), &ExplainQuery, cx)
                .on_click(dispatch(ExplainQuery))
                .into_any_element()
        } else {
            Button::new("toolbar-explain", t("Explain"))
                .icon(IconName::Zap)
                .style(ButtonStyle::Ghost)
                .disabled(!has_statement)
                .on_click(dispatch(ExplainQuery))
                .into_any_element()
        };
        let format_tooltip = if can_format {
            t("Format statement")
        } else {
            t("Formatting supports SQL and CQL")
        };
        let format: AnyElement = if compact {
            IconButton::new("toolbar-format", IconName::Wand)
                .disabled(!can_format)
                .tooltip(format_tooltip)
                .on_click(dispatch(FormatQuery))
                .into_any_element()
        } else {
            Button::new("toolbar-format", t("Format"))
                .icon(IconName::Wand)
                .style(ButtonStyle::Ghost)
                .disabled(!can_format)
                .tooltip(format_tooltip)
                .on_click(dispatch(FormatQuery))
                .into_any_element()
        };
        h_flex()
            .id("query-toolbar")
            .relative()
            .w_full()
            .flex_none()
            .h(px(42.))
            .px_2()
            .gap_1()
            .overflow_hidden()
            .bg(colors.editor)
            .border_b_1()
            .border_color(colors.border_variant)
            .child(probe)
            .child(div().flex_none().child(run))
            .child(
                IconButton::new("toolbar-run-all", IconName::PlayCircle)
                    .disabled(running || !has_statement)
                    .tooltip_with_action(t("Run all"), &RunAll, cx)
                    .on_click(dispatch(RunAll)),
            )
            .child(
                IconButton::new("toolbar-stop", IconName::Stop)
                    .disabled(!running)
                    .icon_color(if running { Color::Danger } else { Color::Muted })
                    .tooltip_with_action(t("Cancel query"), &CancelQuery, cx)
                    .on_click(dispatch(CancelQuery)),
            )
            .when(!tight, |this| {
                this.child(div().mx_1().h(px(18.)).child(Divider::vertical().strong()))
                    .child(explain)
                    .child(format)
            })
            .child(div().flex_1().min_w_0())
            .when(!tiny, |this| {
                this.children(transaction)
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_shrink()
                            .gap_1()
                            .overflow_hidden()
                            .children(target)
                            .children(database),
                    )
                    .child(div().flex_none().child(auto_commit))
            })
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .when(!tiny, |this| {
                        this.child(
                            IconButton::new("toolbar-results", IconName::PanelBottom)
                                .selected(results_open)
                                .tooltip_with_action(t("Toggle results"), &ToggleResults, cx)
                                .on_click(dispatch(ToggleResults)),
                        )
                        .child(
                            IconButton::new("toolbar-save", IconName::Save)
                                .tooltip_with_action(t("Save query"), &SaveQuery, cx)
                                .on_click(dispatch(SaveQuery)),
                        )
                    })
                    .child(
                        IconButton::new("toolbar-more", IconName::Ellipsis)
                            .tooltip(t("More actions"))
                            .on_click({
                                let weak = weak.clone();
                                let title = title.clone();
                                move |event, window, cx| {
                                    let weak = weak.clone();
                                    let title = title.clone();
                                    deploy_context_menu(
                                        event.position(),
                                        window,
                                        cx,
                                        move |menu, _, cx| more_menu(menu, weak, title, cx),
                                    );
                                }
                            }),
                    ),
            )
            .context_menu(move |menu, _, cx| more_menu(menu, weak.clone(), title.clone(), cx))
    }
}
