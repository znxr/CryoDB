use ui::{Checkbox, Switch, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    form::{PORT_WIDTH, control, note, row, toggle_row},
    model::{Field, SshAuth},
};

impl ConnectScreen {
    pub(crate) fn ssh_summary(&self, cx: &App) -> SharedString {
        if !self.form.ssh {
            return SharedString::new_static("SSH · off");
        }
        let host = self.text(Field::SshHost, cx);
        let user = self.text(Field::SshUser, cx);
        match (user.is_empty(), host.is_empty()) {
            (_, true) => SharedString::new_static("SSH · on"),
            (true, false) => format!("SSH · {host}").into(),
            (false, false) => format!("SSH · {user}@{host}").into(),
        }
    }

    fn render_ssh_auth(&self, cx: &mut Context<Self>) -> Div {
        let weak = cx.entity().downgrade();
        let selected = SshAuth::ALL
            .iter()
            .position(|auth| *auth == self.form.ssh_auth)
            .unwrap_or(0);
        let segments = SshAuth::ALL
            .iter()
            .fold(
                SegmentedControl::new("connect-ssh-auth"),
                |control, auth| control.option(auth.label(), None),
            )
            .selected(selected)
            .on_select(move |ix, _, cx| {
                weak.update(cx, |this, cx| {
                    this.form.ssh_auth = SshAuth::ALL[ix.min(2)];
                    this.errors.retain(|(field, _)| *field != Field::SshKey);
                    cx.notify();
                })
                .ok();
            });
        control("Authentication", h_flex().child(segments), cx)
    }

    pub(crate) fn render_ssh(&self, cx: &mut Context<Self>) -> AnyElement {
        let ssh = self.form.ssh;
        let toggle = toggle_row(
            Switch::new("connect-ssh", ssh).on_click(cx.listener(|this, _, _, cx| {
                this.form.ssh = !this.form.ssh;
                this.errors
                    .retain(|(field, _)| field.section() != crate::model::Section::Ssh);
                cx.notify();
            })),
            "Connect via SSH",
            "Open a tunnel to the database through a bastion host.",
            cx,
        );
        if !ssh {
            return v_flex().gap_4().child(toggle).into_any_element();
        }
        let credentials = match self.form.ssh_auth {
            SshAuth::Password => self
                .field("SSH password", Field::SshPassword, cx)
                .into_any_element(),
            SshAuth::Key => v_flex()
                .gap_4()
                .child(self.field_with(
                    "Private key",
                    Field::SshKey,
                    self.browse("connect-browse-ssh-key", Field::SshKey, "~/.ssh/id_ed25519"),
                    cx,
                ))
                .child(self.field("Passphrase", Field::SshPassphrase, cx))
                .into_any_element(),
            SshAuth::Agent => note(
                IconName::Key,
                "Uses the identities loaded in ssh-agent ($SSH_AUTH_SOCK).",
                cx,
            )
            .into_any_element(),
        };
        v_flex()
            .gap_4()
            .child(toggle)
            .child(
                row()
                    .child(self.field("SSH host", Field::SshHost, cx))
                    .child(div().w(PORT_WIDTH).flex_none().child(self.field(
                        "Port",
                        Field::SshPort,
                        cx,
                    ))),
            )
            .child(
                row()
                    .child(self.field("SSH user", Field::SshUser, cx))
                    .child(self.render_ssh_auth(cx)),
            )
            .child(credentials)
            .child(
                Checkbox::new("connect-jump-host", self.form.jump_host)
                    .label("Use jump host")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.form.jump_host = !this.form.jump_host;
                        cx.notify();
                    })),
            )
            .when(self.form.jump_host, |this| {
                this.child(self.field("Jump host", Field::JumpHost, cx))
            })
            .into_any_element()
    }
}
