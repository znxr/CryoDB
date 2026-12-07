use domain::Connection;
use ui::{DriverMarkSize, prelude::*};

use crate::{connect_screen::ConnectScreen, state::ConnectStore};

impl ConnectScreen {
    fn render_new_header(&self) -> AnyElement {
        Label::new(t("New connection"))
            .size(LabelSize::Title)
            .semibold()
            .into_any_element()
    }

    fn render_saved_header(&self, connection: &Connection, cx: &mut Context<Self>) -> AnyElement {
        let id = connection.id;
        let name = SharedString::from(&connection.name);
        let last = ConnectStore::global(cx)
            .last_used(id)
            .map(|label| ui::tf(" · last used {}", &[&label.to_lowercase()]))
            .unwrap_or_default();
        let subtitle = format!(
            "{} · {}{last}",
            self.form.driver.name(),
            connection.status.label()
        );
        let picker_open = self.picker_open;
        let mark = div()
            .id("connect-header-driver")
            .rounded_lg()
            .cursor_pointer()
            .hover(|style| style.opacity(0.85))
            .child(domain_ui::driver_mark(
                self.form.driver,
                DriverMarkSize::XLarge,
            ))
            .tooltip(ui::Tooltip::text(if picker_open {
                t("Hide drivers")
            } else {
                t("Change driver")
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.picker_open = !this.picker_open;
                cx.notify();
            }));
        h_flex()
            .w_full()
            .gap_3()
            .child(mark)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(Label::new(name).size(LabelSize::Title).semibold())
                            .child(domain_ui::environment_tag(self.form.environment)),
                    )
                    .child(
                        Label::new(subtitle)
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .truncate(),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let existing = self
            .selected
            .and_then(|id| self.session.read(cx).connection(id).cloned());
        let content = match existing {
            Some(connection) => self.render_saved_header(&connection, cx),
            None => self.render_new_header(),
        };
        v_flex()
            .flex_none()
            .w(self.card_width)
            .px_1()
            .gap_4()
            .when(self.can_return, |this| {
                this.child(
                    h_flex().child(
                        Button::new("connect-back", t("Back to workspace"))
                            .icon(IconName::ArrowLeft)
                            .style(ButtonStyle::Ghost)
                            .size(ButtonSize::Compact)
                            .key_hint("Esc")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.enter_workspace(window, cx)),
                            ),
                    ),
                )
            })
            .child(content)
            .into_any_element()
    }
}
