use actions::query::{CancelQuery, ExplainQuery, FormatQuery, RunQuery, SaveQuery, ToggleResults};
use domain::ConnectionId;
use gpui::{Action, ClickEvent, MouseButton, WeakEntity};
use session::Session;
use ui::{
    ContextMenu, ContextMenuItem, DriverMarkSize, SelectOption, Switch, deploy_context_menu,
    prelude::*,
};
use workspace::ItemEvent;

use crate::{QueryItem, execution::duration_label};

const CONTROL_HEIGHT: Pixels = px(28.);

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
        .fold(menu.header("Run against"), |menu, connection| {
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

fn more_menu(menu: ContextMenu, item: WeakEntity<QueryItem>, title: SharedString) -> ContextMenu {
    let duplicate = item.clone();
    let export = item.clone();
    let copy = item.clone();
    let close = item;
    menu.header(title)
        .entry(
            "Duplicate tab",
            Some(IconName::FilePlus),
            move |window, cx| {
                duplicate
                    .update(cx, |item, cx| item.duplicate(window, cx))
                    .ok();
            },
        )
        .entry(
            "Export to file…",
            Some(IconName::Download),
            move |_, cx| {
                export.update(cx, |item, cx| item.export(cx)).ok();
            },
        )
        .entry("Copy all", Some(IconName::Copy), move |_, cx| {
            copy.update(cx, |item, cx| item.copy_all(cx)).ok();
        })
        .separator()
        .item(
            ContextMenuItem::new("Close tab")
                .icon(IconName::Close)
                .key("Ctrl W")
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
                .h(CONTROL_HEIGHT)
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
            || SharedString::new_static("Choose database"),
            SharedString::from,
        );
        Some(
            Select::new("toolbar-database", label)
                .icon(IconName::Database)
                .placeholder(current.is_none())
                .disabled(options.is_empty())
                .tooltip("Database used by this connection")
                .options(options)
                .into_any_element(),
        )
    }

    fn render_run(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        if let Some(running) = self.running.as_ref() {
            let label = if running.is_cancelling() {
                String::from("Cancelling…")
            } else {
                format!("Running… {}", duration_label(running.elapsed()))
            };
            return h_flex()
                .id("toolbar-running")
                .h(CONTROL_HEIGHT)
                .px_2p5()
                .gap_1p5()
                .rounded_md()
                .bg(colors.accent_muted)
                .border_1()
                .border_color(colors.accent)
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
        Button::new("toolbar-run", "Run")
            .icon(IconName::Play)
            .style(ButtonStyle::Filled)
            .key_hint("Ctrl Enter")
            .disabled(!self.has_statement())
            .on_click(dispatch(RunQuery))
            .into_any_element()
    }

    pub(crate) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let run = self.render_run(cx);
        let target = self.render_target(cx);
        let database = self.render_database(cx);
        let running = self.is_running();
        let has_statement = self.has_statement();
        let can_format = self.can_format(cx);
        let results_open = self.results_open;
        let weak = cx.entity().downgrade();
        let title = SharedString::from(&self.document.doc.title);

        h_flex()
            .id("query-toolbar")
            .w_full()
            .flex_none()
            .h(px(42.))
            .px_2()
            .gap_1()
            .bg(colors.editor)
            .border_b_1()
            .border_color(colors.border_variant)
            .child(run)
            .child(
                IconButton::new("toolbar-stop", IconName::Stop)
                    .disabled(!running)
                    .icon_color(if running { Color::Danger } else { Color::Muted })
                    .tooltip_with_action("Cancel query", &CancelQuery, cx)
                    .on_click(dispatch(CancelQuery)),
            )
            .child(div().mx_1().h(px(18.)).child(Divider::vertical().strong()))
            .child(
                Button::new("toolbar-explain", "Explain")
                    .icon(IconName::Zap)
                    .style(ButtonStyle::Ghost)
                    .disabled(!has_statement)
                    .on_click(dispatch(ExplainQuery)),
            )
            .child(
                Button::new("toolbar-format", "Format")
                    .icon(IconName::Wand)
                    .style(ButtonStyle::Ghost)
                    .disabled(!can_format)
                    .tooltip(if can_format {
                        "Format statement"
                    } else {
                        "Formatting supports SQL and CQL"
                    })
                    .on_click(dispatch(FormatQuery)),
            )
            .child(div().flex_1())
            .children(target)
            .children(database)
            .child(
                div().px_2().child(
                    Switch::new("toolbar-autocommit", self.auto_commit)
                        .label("Auto-commit")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_auto_commit(cx))),
                ),
            )
            .child(
                IconButton::new("toolbar-results", IconName::PanelBottom)
                    .selected(results_open)
                    .tooltip_with_action("Toggle results", &ToggleResults, cx)
                    .on_click(dispatch(ToggleResults)),
            )
            .child(
                IconButton::new("toolbar-save", IconName::Save)
                    .tooltip_with_action("Save query", &SaveQuery, cx)
                    .on_click(dispatch(SaveQuery)),
            )
            .child(
                IconButton::new("toolbar-more", IconName::Ellipsis)
                    .tooltip("More actions")
                    .on_click({
                        let weak = weak.clone();
                        let title = title.clone();
                        move |event, window, cx| {
                            let weak = weak.clone();
                            let title = title.clone();
                            deploy_context_menu(event.position(), window, cx, move |menu, _, _| {
                                more_menu(menu, weak, title)
                            });
                        }
                    }),
            )
            .context_menu(move |menu, _, _| more_menu(menu, weak.clone(), title.clone()))
    }
}
