use domain::ConnectionField;
use ui::{Switch, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    form::{PORT_WIDTH, control, fixed, row},
    model::{Field, Method},
};

impl ConnectScreen {
    fn method_link(
        &self,
        id: &'static str,
        text: &'static str,
        method: Method,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !drivers::methods(self.form.driver).contains(&method) {
            return None;
        }
        let colors = cx.theme().colors;
        Some(
            div()
                .id(id)
                .text_size(rems_from_px(12.))
                .text_color(colors.text_placeholder)
                .cursor_pointer()
                .hover(|style| style.text_color(colors.text_accent))
                .child(text)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.set_method(method, window, cx)),
                )
                .into_any_element(),
        )
    }

    fn render_file_field(&self, cx: &mut Context<Self>) -> AnyElement {
        self.field_with(
            t("Database file"),
            Field::File,
            self.browse("connect-browse-file", Field::File),
            cx,
        )
        .into_any_element()
    }

    fn render_endpoint(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.is_file() {
            return self.render_file_field(cx);
        }
        match self.form.method {
            Method::HostPort => {
                let link = self.method_link("connect-use-url", t("Paste a URL"), Method::Url, cx);
                row()
                    .child(self.field_full(t("Host"), Field::Host, None, link, cx))
                    .child(fixed(PORT_WIDTH, self.field(t("Port"), Field::Port, cx)))
                    .into_any_element()
            }
            Method::Socket => {
                let link = self.method_link(
                    "connect-use-host",
                    t("Use host & port"),
                    Method::HostPort,
                    cx,
                );
                let browse = self.browse("connect-browse-socket", Field::Socket);
                self.field_full(
                    t("Socket path"),
                    Field::Socket,
                    Some(browse.into_any_element()),
                    link,
                    cx,
                )
                .into_any_element()
            }
            Method::Url => {
                let link = self.method_link(
                    "connect-use-host",
                    t("Use host & port"),
                    Method::HostPort,
                    cx,
                );
                let parse = Button::new("connect-parse-url", t("Parse"))
                    .icon(IconName::Wand)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.parse_url_into_form(window, cx)),
                    );
                self.field_full(
                    t("Connection URL"),
                    Field::Url,
                    Some(parse.into_any_element()),
                    link,
                    cx,
                )
                .into_any_element()
            }
        }
    }

    fn render_credentials(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let auth = self.form.auth;
        if self.is_file() || !auth.uses_user() {
            return None;
        }
        let user = self.field(auth.user_label(), Field::User, cx);
        if !auth.uses_secret() {
            return Some(row().child(user).into_any_element());
        }
        let eye = IconButton::new(
            "connect-toggle-password",
            if self.show_password {
                IconName::EyeOff
            } else {
                IconName::Eye
            },
        )
        .tooltip(if self.show_password {
            t("Hide password")
        } else {
            t("Show password")
        })
        .on_click(cx.listener(|this, _, window, cx| this.toggle_password(window, cx)));
        Some(
            row()
                .child(user)
                .child(self.field_with(auth.secret_label(), Field::Password, eye, cx))
                .into_any_element(),
        )
    }

    fn render_database(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let field = drivers::database_field(self.form.driver)?;
        if self.is_file() || self.form.method == Method::Url {
            return None;
        }
        let input = self.field(self.database_label(), Field::Database, cx);
        Some(if field == ConnectionField::DatabaseIndex {
            row()
                .child(fixed(PORT_WIDTH + px(40.), input))
                .into_any_element()
        } else {
            input.into_any_element()
        })
    }

    fn render_environment_row(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .flex_wrap()
            .gap_x_4()
            .gap_y_2()
            .items_end()
            .justify_between()
            .child(div().flex_1().min_w(rems_from_px(200.)).child(control(
                t("Environment"),
                self.render_environments(cx),
                cx,
            )))
            .child(
                h_flex().flex_none().ml_auto().h(rems_from_px(28.)).child(
                    Switch::new("connect-read-only", self.form.read_only)
                        .label(t("Read-only"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.form.read_only = !this.form.read_only;
                            cx.notify();
                        })),
                ),
            )
            .into_any_element()
    }

    pub(crate) fn render_essentials(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_4()
            .child(self.field(t("Name"), Field::Name, cx))
            .child(self.render_endpoint(cx))
            .children(self.render_credentials(cx))
            .children(self.render_database(cx))
            .child(self.render_environment_row(cx))
            .into_any_element()
    }
}
