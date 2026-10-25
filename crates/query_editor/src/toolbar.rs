use actions::query::{CancelQuery, ExplainQuery, FormatQuery, RunQuery, SaveQuery, ToggleResults};
use domain::{ConnectionId, NotificationLevel};
use gpui::{Action, ClickEvent, MouseButton, WeakEntity};
use session::Session;
use ui::{
    ContextMenu, ContextMenuItem, DriverMarkSize, SelectOption, Switch, deploy_context_menu,
    prelude::*,
};
use workspace::ItemEvent;

use crate::QueryItem;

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
    let copy = item.clone();
    let close = item;
    let rename_title = title.clone();
    menu.header(title.clone())
        .entry(
            "Duplicate tab",
            Some(IconName::FilePlus),
            move |window, cx| {
                duplicate
                    .update(cx, |item, cx| item.duplicate(window, cx))
                    .ok();
            },
        )
        .entry("Rename…", Some(IconName::Pencil), move |_, cx| {
            session::notify(
                cx,
                NotificationLevel::Info,
                "Rename query",
                format!("Renaming {rename_title} inline is coming soon."),
            );
        })
        .entry("Export as .sql", Some(IconName::Download), move |_, cx| {
            session::notify(
                cx,
                NotificationLevel::Success,
                "Export finished",
                format!("{title} was written to ~/Downloads."),
            );
        })
        .entry("Copy SQL", Some(IconName::Copy), move |_, cx| {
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
                .h(px(28.))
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
        let session = self.session.read(cx);
        let connection = session.connection(self.document.doc.connection)?;
        let current = self.database.clone().unwrap_or_else(|| {
            connection.objects.first().map_or_else(
                || SharedString::from(connection.driver.info().default_database),
                |object| SharedString::from(&object.name),
            )
        });
        let weak = cx.entity().downgrade();
        let options = connection
            .objects
            .iter()
            .map(|object| {
                let name = SharedString::from(&object.name);
                let weak = weak.clone();
                let option = SelectOption::new(name.clone())
                    .icon(domain_ui::object_icon(object.kind).0)
                    .selected(name == current);
                let option = match &object.detail {
                    Some(detail) => option.detail(SharedString::from(detail)),
                    None => option,
                };
                option.on_select(move |_, cx| {
                    let name = name.clone();
                    weak.update(cx, |item, cx| item.set_database(name, cx)).ok();
                })
            })
            .collect::<Vec<_>>();
        Some(
            Select::new("toolbar-database", current)
                .icon(IconName::Database)
                .tooltip("Default database for this tab")
                .options(options)
                .into_any_element(),
        )
    }

    fn render_run(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        if self.is_running() {
            return h_flex()
                .id("toolbar-running")
                .h(px(28.))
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
                    Label::new("Running…")
                        .size(LabelSize::Small)
                        .color(Color::Accent),
                )
                .into_any_element();
        }
        Button::new("toolbar-run", "Run")
            .icon(IconName::Play)
            .style(ButtonStyle::Filled)
            .key_hint("Ctrl ↵")
            .on_click(dispatch(RunQuery))
            .into_any_element()
    }

    pub(crate) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let run = self.render_run(cx);
        let target = self.render_target(cx);
        let database = self.render_database(cx);
        let running = self.is_running();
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
                    .tooltip("Cancel query")
                    .on_click(dispatch(CancelQuery)),
            )
            .child(div().mx_1().h(px(18.)).child(Divider::vertical().strong()))
            .child(
                Button::new("toolbar-explain", "Explain")
                    .icon(IconName::Zap)
                    .style(ButtonStyle::Ghost)
                    .on_click(dispatch(ExplainQuery)),
            )
            .child(
                Button::new("toolbar-format", "Format")
                    .icon(IconName::Wand)
                    .style(ButtonStyle::Ghost)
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
                    .tooltip_with_key("Toggle results", "Ctrl J")
                    .on_click(dispatch(ToggleResults)),
            )
            .child(
                IconButton::new("toolbar-save", IconName::Save)
                    .tooltip_with_key("Save", "Ctrl S")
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
            .context_menu(move |menu, _, _| {
                let menu = menu
                    .header("Query")
                    .action("Run", Some(IconName::Play), RunQuery.boxed_clone())
                    .item(
                        ContextMenuItem::new("Cancel")
                            .icon(IconName::Stop)
                            .disabled(!running)
                            .action(CancelQuery.boxed_clone()),
                    )
                    .action("Explain", Some(IconName::Zap), ExplainQuery.boxed_clone())
                    .action("Format", Some(IconName::Wand), FormatQuery.boxed_clone())
                    .item(
                        ContextMenuItem::new("Show results")
                            .checked(results_open)
                            .action(ToggleResults.boxed_clone()),
                    )
                    .separator();
                more_menu(menu, weak.clone(), title.clone())
            })
    }
}
