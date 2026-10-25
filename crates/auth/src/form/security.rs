use domain::DriverKind;
use ui::{Checkbox, Switch, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    form::{control, fixed, row, toggle_row},
    model::Field,
};

impl ConnectScreen {
    pub(crate) fn security_summary(&self) -> SharedString {
        if !self.form.ssl {
            return SharedString::new_static("SSL · off");
        }
        let modes = drivers::ssl_modes(self.form.driver);
        let mode = modes.get(self.form.ssl_mode).copied().unwrap_or(modes[0]);
        format!("SSL · {mode}").into()
    }

    fn render_ssl_mode(&self, cx: &mut Context<Self>) -> Select {
        let modes = drivers::ssl_modes(self.form.driver);
        let current = self.form.ssl_mode.min(modes.len() - 1);
        let weak = cx.entity().downgrade();
        let options = modes.iter().enumerate().map(|(ix, mode)| {
            let weak = weak.clone();
            SelectOption::new(*mode)
                .selected(ix == current)
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| {
                        this.form.ssl_mode = ix;
                        cx.notify();
                    })
                    .ok();
                })
        });
        Select::new("connect-ssl-mode", modes[current])
            .icon(IconName::Shield)
            .full_width()
            .options(options)
    }

    fn render_tls_version(&self, cx: &mut Context<Self>) -> Select {
        let weak = cx.entity().downgrade();
        let current = usize::from(self.form.tls13);
        let options = drivers::TLS_VERSIONS.iter().enumerate().map(|(ix, label)| {
            let weak = weak.clone();
            SelectOption::new(*label)
                .selected(ix == current)
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| {
                        this.form.tls13 = ix == 1;
                        cx.notify();
                    })
                    .ok();
                })
        });
        Select::new("connect-tls-version", drivers::TLS_VERSIONS[current])
            .full_width()
            .options(options)
    }

    pub(crate) fn render_security(&self, cx: &mut Context<Self>) -> AnyElement {
        let ssl = self.form.ssl;
        let toggle = toggle_row(
            Switch::new("connect-ssl", ssl).on_click(cx.listener(|this, _, _, cx| {
                this.form.ssl = !this.form.ssl;
                this.errors.retain(|(field, _)| *field != Field::ClientCert);
                cx.notify();
            })),
            "Use SSL/TLS",
            "Encrypt traffic between Cryo and the server.",
            cx,
        );
        if !ssl {
            return v_flex().gap_4().child(toggle).into_any_element();
        }
        let sql_server = self.form.driver == DriverKind::SqlServer;
        v_flex()
            .gap_4()
            .child(toggle)
            .child(
                row()
                    .child(control("SSL mode", self.render_ssl_mode(cx), cx))
                    .child(fixed(
                        px(200.),
                        control("Minimum TLS version", self.render_tls_version(cx), cx),
                    )),
            )
            .when(sql_server, |this| {
                this.child(
                    Checkbox::new("connect-trust-cert", self.form.trust_server_cert)
                        .label("Trust server certificate (skip chain validation)")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.form.trust_server_cert = !this.form.trust_server_cert;
                            cx.notify();
                        })),
                )
            })
            .child(self.field_with(
                "CA certificate",
                Field::CaCert,
                self.browse("connect-browse-ca", Field::CaCert, "~/certs/ca.pem"),
                cx,
            ))
            .child(self.field_with(
                "Client certificate",
                Field::ClientCert,
                self.browse(
                    "connect-browse-cert",
                    Field::ClientCert,
                    "~/certs/client.pem",
                ),
                cx,
            ))
            .child(self.field_with(
                "Client key",
                Field::ClientKey,
                self.browse(
                    "connect-browse-key",
                    Field::ClientKey,
                    "~/certs/client-key.pem",
                ),
                cx,
            ))
            .into_any_element()
    }
}
