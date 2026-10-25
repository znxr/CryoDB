use ui::{Checkbox, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    form::{checks, control, note},
    model::Field,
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

    fn render_secret_options(&self, cx: &mut Context<Self>) -> Div {
        checks()
            .child(
                Checkbox::new("connect-save-password", self.form.save_password)
                    .label("Save password in keychain")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.form.save_password = !this.form.save_password;
                        if this.form.save_password {
                            this.form.ask_every_time = false;
                        }
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("connect-ask-password", self.form.ask_every_time)
                    .label("Ask every time")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.form.ask_every_time = !this.form.ask_every_time;
                        if this.form.ask_every_time {
                            this.form.save_password = false;
                        }
                        cx.notify();
                    })),
            )
    }

    pub(crate) fn render_auth(&self, cx: &mut Context<Self>) -> AnyElement {
        let auth = self.form.auth;
        v_flex()
            .gap_4()
            .child(control("Method", self.render_auth_select(cx), cx))
            .when(auth.uses_secret(), |this| {
                this.child(self.render_secret_options(cx))
            })
            .children(auth.note().map(|text| note(IconName::Info, text, cx)))
            .into_any_element()
    }
}
