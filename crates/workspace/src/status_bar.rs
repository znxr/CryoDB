use actions::workspace::ToggleNotifications;
use domain::{Connection, ConnectionStatus};
use gpui::Action;
use ui::{CountBadge, StatusDot, Tooltip, prelude::*};

use crate::{ItemState, ItemStatus, StateIndicator, Workspace};

fn item(id: impl Into<ElementId>) -> Stateful<Div> {
    h_flex().id(id).h_full().px_2().gap_1p5()
}

fn muted(text: impl Into<SharedString>) -> Label {
    Label::new(text).size(LabelSize::XSmall).color(Color::Muted)
}

fn render_state(state: ItemState, cx: &App) -> Stateful<Div> {
    let ItemState {
        label,
        indicator,
        color,
        detail,
    } = state;
    item("status-state")
        .when_some(indicator, |this, indicator| {
            this.child(match indicator {
                StateIndicator::Spinner => Spinner::new()
                    .id("status-state-spinner")
                    .size(IconSize::XSmall)
                    .into_any_element(),
                StateIndicator::Dot(color) => div()
                    .flex_none()
                    .size(rems_from_px(6.))
                    .rounded_full()
                    .bg(color.hsla(cx))
                    .into_any_element(),
            })
        })
        .child(Label::new(label).size(LabelSize::XSmall).color(color))
        .when_some(detail, |this, detail| this.tooltip(Tooltip::text(detail)))
}

impl Workspace {
    fn render_connection_items(&self, connection: &Connection) -> impl IntoElement + use<> {
        let status = connection.status;
        let status_color = domain_ui::status_color(status);
        let name = SharedString::from(&connection.name);
        let version = SharedString::from(&connection.server_version);

        h_flex()
            .h_full()
            .child(
                item("status-connection")
                    .child(StatusDot::new(status_color))
                    .child(
                        Label::new(name)
                            .size(LabelSize::XSmall)
                            .color(Color::Default),
                    )
                    .when(status != ConnectionStatus::Connected, |this| {
                        this.child(
                            Label::new(status.label())
                                .size(LabelSize::XSmall)
                                .color(status_color),
                        )
                    }),
            )
            .when(!version.is_empty(), |this| {
                this.child(
                    item("status-server")
                        .child(Icon::new(IconName::Server).size(IconSize::XSmall))
                        .child(muted(version))
                        .tooltip(Tooltip::text(t("Server version"))),
                )
            })
    }

    fn render_item_status(&self, status: ItemStatus, cx: &App) -> impl IntoElement + use<> {
        h_flex()
            .h_full()
            .when_some(status.state, |this, state| {
                this.child(render_state(state, cx))
            })
            .when_some(status.selection, |this, selection| {
                this.child(item("status-selection").child(muted(selection)))
            })
            .when_some(status.cursor, |this, (line, column)| {
                this.child(
                    item("status-cursor").child(muted(tf("Ln {}, Col {}", &[&line, &column]))),
                )
            })
            .when_some(status.language, |this, language| {
                this.child(item("status-language").child(muted(language)))
            })
    }

    fn render_notification_bell(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let unread = self.notifications.read(cx).unread_count();
        let hover = cx.theme().colors.element_hover;
        item("status-notifications")
            .relative()
            .rounded_sm()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(
                Icon::new(IconName::Bell)
                    .size(IconSize::XSmall)
                    .color(if unread > 0 {
                        Color::Default
                    } else {
                        Color::Muted
                    }),
            )
            .child(CountBadge::new(unread))
            .tooltip(Tooltip::with_key(
                t("Notifications"),
                ui::action_key(&ToggleNotifications, cx),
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
        let connection_items = self
            .active_connection_id(cx)
            .and_then(|id| self.session.read(cx).connection(id))
            .map(|connection| self.render_connection_items(connection));
        let item_status = self.render_item_status(status, cx);

        h_flex()
            .flex_none()
            .h(ui::status_bar_height(cx))
            .w_full()
            .px_1()
            .justify_between()
            .bg(ui::chrome_background(cx))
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
                    .children(self.right_status_items.iter().cloned())
                    .child(self.render_notification_bell(cx)),
            )
    }
}
