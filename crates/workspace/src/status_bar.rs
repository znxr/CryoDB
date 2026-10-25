use actions::workspace::ToggleNotifications;
use domain::{Connection, ConnectionStatus, NotificationLevel};
use gpui::Action;
use ui::{CountBadge, SelectOption, StatusDot, prelude::*};

use crate::{ItemState, ItemStatus, StateIndicator, Workspace, layout::STATUS_BAR_HEIGHT};

const ENCODINGS: [&str; 3] = ["UTF-8", "UTF-16", "Latin-1"];

struct ConnectionSummary {
    name: SharedString,
    status: ConnectionStatus,
    version: SharedString,
}

impl ConnectionSummary {
    fn new(connection: &Connection) -> Self {
        Self {
            name: SharedString::from(&connection.name),
            status: connection.status,
            version: SharedString::from(&connection.server_version),
        }
    }
}

fn item(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let hover = cx.theme().colors.element_hover;
    h_flex()
        .id(id)
        .h_full()
        .px_2()
        .gap_1p5()
        .rounded_sm()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
}

fn muted(text: impl Into<SharedString>) -> Label {
    Label::new(text).size(LabelSize::XSmall).color(Color::Muted)
}

fn info(
    title: &'static str,
    body: impl Into<SharedString>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
    let body = body.into();
    move |_, _, cx| session::notify(cx, NotificationLevel::Info, title, body.clone())
}

fn render_state(state: ItemState, cx: &App) -> Stateful<Div> {
    let ItemState {
        label,
        indicator,
        color,
        detail,
    } = state;
    let body = detail.unwrap_or_else(|| label.clone());
    item("status-state", cx)
        .when_some(indicator, |this, indicator| {
            this.child(match indicator {
                StateIndicator::Spinner => Spinner::new()
                    .id("status-state-spinner")
                    .size(IconSize::XSmall)
                    .into_any_element(),
                StateIndicator::Dot(color) => div()
                    .flex_none()
                    .size(px(6.))
                    .rounded_full()
                    .bg(color.hsla(cx))
                    .into_any_element(),
                StateIndicator::Icon(icon, color) => Icon::new(icon)
                    .size(IconSize::XSmall)
                    .color(color)
                    .into_any_element(),
            })
        })
        .child(
            Label::new(label.clone())
                .size(LabelSize::XSmall)
                .color(color),
        )
        .on_click(move |_, _, cx| {
            session::notify(cx, NotificationLevel::Info, label.clone(), body.clone())
        })
}

impl Workspace {
    fn render_connection_items(
        &self,
        connection: ConnectionSummary,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let status_color = domain_ui::status_color(connection.status);
        let ConnectionSummary {
            name,
            status,
            version,
        } = connection;
        let detail = format!("{name} is {}.", status.label().to_lowercase());

        h_flex()
            .h_full()
            .child(
                item("status-connection", cx)
                    .child(StatusDot::new(status_color))
                    .child(
                        Label::new(name.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Default),
                    )
                    .child(
                        Label::new(status.label())
                            .size(LabelSize::XSmall)
                            .color(status_color),
                    )
                    .on_click(info("Connection", detail)),
            )
            .child(
                item("status-server", cx)
                    .child(Icon::new(IconName::Server).size(IconSize::XSmall))
                    .child(muted(version.clone()))
                    .on_click(info(
                        "Server version",
                        format!("{name} is running {version}."),
                    )),
            )
            .when(status == ConnectionStatus::Connected, |this| {
                this.child(
                    item("status-tls", cx)
                        .child(
                            Icon::new(IconName::Lock)
                                .size(IconSize::XSmall)
                                .color(Color::Success),
                        )
                        .child(muted("TLS 1.3"))
                        .on_click(info(
                            "Secure connection",
                            "TLS 1.3 · TLS_AES_256_GCM_SHA384 · certificate verified.",
                        )),
                )
            })
    }

    fn render_item_status(
        &self,
        status: ItemStatus,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        h_flex()
            .h_full()
            .when_some(status.state, |this, state| {
                this.child(render_state(state, cx))
            })
            .when_some(status.selection, |this, selection| {
                this.child(
                    item("status-selection", cx)
                        .child(muted(selection.clone()))
                        .on_click(info("Selection", selection)),
                )
            })
            .when_some(status.cursor, |this, (line, column)| {
                this.child(
                    item("status-cursor", cx)
                        .child(muted(format!("Ln {line}, Col {column}")))
                        .on_click(info("Go to line", "Jumping to a line is coming soon.")),
                )
            })
            .when_some(status.language, |this, language| {
                this.child(
                    item("status-language", cx)
                        .child(muted(language.clone()))
                        .on_click(info(
                            "Language mode",
                            format!("Highlighting as {language}."),
                        )),
                )
            })
    }

    fn render_encoding(&self) -> impl IntoElement + use<> {
        let current = self.encoding.clone();
        let weak = self.weak_handle();
        Select::new("status-encoding", current.clone())
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .tooltip("File encoding")
            .options(ENCODINGS.into_iter().map(|encoding| {
                let weak = weak.clone();
                SelectOption::new(encoding)
                    .selected(current.as_ref() == encoding)
                    .on_select(move |_, cx| {
                        weak.update(cx, |workspace, cx| {
                            workspace.encoding = SharedString::from(encoding);
                            cx.notify();
                        })
                        .ok();
                    })
            }))
    }

    fn render_notification_bell(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let unread = self.notifications.read(cx).unread_count();
        item("status-notifications", cx)
            .relative()
            .child(
                Icon::new(if unread > 0 {
                    IconName::Bell
                } else {
                    IconName::BellOff
                })
                .size(IconSize::XSmall)
                .color(if unread > 0 {
                    Color::Default
                } else {
                    Color::Muted
                }),
            )
            .child(CountBadge::new(unread))
            .tooltip(ui::Tooltip::with_key(
                "Notifications",
                Some(SharedString::from("Ctrl Shift N")),
            ))
            .on_click(|_, window, cx| window.dispatch_action(ToggleNotifications.boxed_clone(), cx))
    }

    pub(crate) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let status = self
            .pane
            .active_handle()
            .map(|item| item.status(cx))
            .unwrap_or_default();
        let connection_id = self.active_connection_id(cx);
        let connection = connection_id
            .and_then(|id| self.session.read(cx).connection(id))
            .map(ConnectionSummary::new);
        let connection_items =
            connection.map(|connection| self.render_connection_items(connection, cx));
        let item_status = self.render_item_status(status, cx);

        h_flex()
            .flex_none()
            .h(STATUS_BAR_HEIGHT)
            .w_full()
            .px_1()
            .justify_between()
            .bg(colors.background)
            .border_t_1()
            .border_color(colors.border_variant)
            .child(
                h_flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .overflow_hidden()
                    .children(connection_items)
                    .children(self.left_status_items.iter().cloned()),
            )
            .child(
                h_flex()
                    .h_full()
                    .flex_none()
                    .child(item_status)
                    .child(self.render_encoding())
                    .children(self.right_status_items.iter().cloned())
                    .child(self.render_notification_bell(cx)),
            )
    }
}
