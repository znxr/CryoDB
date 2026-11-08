use domain::DriverKind;
use ui::{Checkbox, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    form::{control, note},
    model::{AuthMethod, Field},
};

impl ConnectScreen {
    pub(crate) fn auth_summary(&self, cx: &App) -> SharedString {
        let user = self.text(Field::User, cx);
        if self.form.auth.uses_user() && !user.is_empty() {
            format!("{} · {user}", self.form.auth.short()).into()
        } else {
            SharedString::new_static(self.form.auth.short())
        }
    }

    fn render_auth_select(&self, cx: &mut Context<Self>) -> Select {
        let driver = self.form.driver;
        let current = self.form.auth;
        let weak = cx.entity().downgrade();
        let options = drivers::auth_methods(driver).iter().map(|method| {
            let method = *method;
            let weak = weak.clone();
            SelectOption::new(method.label(driver))
                .selected(method == current)
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| {
                        this.form.auth = method;
                        this.errors.retain(|(field, _)| *field != Field::User);
                        cx.notify();
                    })
                    .ok();
                })
        });
        Select::new("connect-auth-method", current.label(driver))
            .icon(IconName::Key)
            .full_width()
            .options(options)
    }

    fn render_save_password(&self, cx: &mut Context<Self>) -> Checkbox {
        Checkbox::new("connect-save-password", self.form.save_password)
            .label(t("Save password in keychain"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.form.save_password = !this.form.save_password;
                cx.notify();
            }))
    }

    pub(crate) fn render_auth(&self, cx: &mut Context<Self>) -> AnyElement {
        let auth = self.form.auth;
        v_flex()
            .gap_4()
            .child(control(t("Method"), self.render_auth_select(cx), cx))
            .when(auth.uses_secret(), |this| {
                this.child(self.render_save_password(cx))
            })
            .when(auth == AuthMethod::CloudToken, |this| {
                this.child(self.field(t("Token command"), Field::TokenCommand, cx))
                    .child(note(
                        IconName::Terminal,
                        t("Runs without a shell on every connect; its output is used as the password. {host}, {port}, {user} and {database} are filled in. Leave it empty to type a token instead."),
                        cx,
                    ))
            })
            .children(
                if auth == AuthMethod::Certificate && self.form.driver == DriverKind::MongoDb {
                    Some(t(
                        "Signs in with MONGODB-X509: choose one PEM file with the client certificate and its key under SSL/TLS. The user comes from the certificate subject.",
                    ))
                } else {
                    auth.note()
                }
                .map(|text| note(IconName::Info, text, cx)),
            )
            .into_any_element()
    }
}
