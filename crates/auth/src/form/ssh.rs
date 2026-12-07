use ui::{Checkbox, Switch, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    form::{PORT_WIDTH, control, fixed, note, row, toggle_row},
    model::{Field, Section, SshAuth},
};

impl ConnectScreen {
    pub(crate) fn ssh_summary(&self, cx: &App) -> SharedString {
        if !self.form.ssh {
            return SharedString::new_static(t("Off"));
        }
        let host = self.text(Field::SshHost, cx);
        let user = self.text(Field::SshUser, cx);
        match (user.is_empty(), host.is_empty()) {
            (_, true) => SharedString::new_static(t("On")),
            (true, false) => host.into(),
            (false, false) => format!("{user}@{host}").into(),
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
                SegmentedControl::new("connect-ssh-auth").full_width(),
                |control, auth| control.option(auth.label(), None),
            )
            .selected(selected)
            .on_select(move |ix, _, cx| {
                weak.update(cx, |this, cx| {
                    this.form.ssh_auth = SshAuth::ALL[ix.min(SshAuth::ALL.len() - 1)];
                    this.errors.retain(|(field, _)| *field != Field::SshKey);
                    cx.notify();
                })
                .ok();
            });
        control(t("Authentication"), h_flex().w_full().child(segments), cx)
    }

    pub(crate) fn render_ssh(&self, cx: &mut Context<Self>) -> AnyElement {
        let ssh = self.form.ssh;
        let toggle = toggle_row(
            Switch::new("connect-ssh", ssh).on_click(cx.listener(|this, _, _, cx| {
                this.form.ssh = !this.form.ssh;
                this.errors
                    .retain(|(field, _)| field.section() != Section::Ssh);
                cx.notify();
            })),
            t("Connect via SSH"),
            t("Open a tunnel to the database through a bastion host."),
            cx,
        );
        if !ssh {
            return v_flex().gap_4().child(toggle).into_any_element();
        }
        let credentials = match self.form.ssh_auth {
            SshAuth::Password => self
                .field(t("SSH password"), Field::SshPassword, cx)
                .into_any_element(),
            SshAuth::Key => v_flex()
                .gap_4()
                .child(self.field_with(
                    t("Private key"),
                    Field::SshKey,
                    self.browse("connect-browse-ssh-key", Field::SshKey),
                    cx,
                ))
                .child(self.field(t("Passphrase"), Field::SshPassphrase, cx))
                .into_any_element(),
            SshAuth::Agent => note(
                IconName::Key,
                t("Uses the identities loaded in ssh-agent ($SSH_AUTH_SOCK)."),
                cx,
            )
            .into_any_element(),
        };
        v_flex()
            .gap_4()
            .child(toggle)
            .child(note(
                IconName::Shield,
                t("Uses the OpenSSH client installed on this computer. The first connection saves the server's fingerprint in ~/.ssh/known_hosts; Cryo refuses to connect if it changes later."),
                cx,
            ))
            .child(
                row()
                    .child(self.field(t("SSH host"), Field::SshHost, cx))
                    .child(fixed(PORT_WIDTH, self.field(t("Port"), Field::SshPort, cx))),
            )
            .child(
                row()
                    .child(self.field(t("SSH user"), Field::SshUser, cx))
                    .child(self.render_ssh_auth(cx)),
            )
            .child(credentials)
            .child(
                Checkbox::new("connect-jump-host", self.form.jump_host)
                    .label(t("Use jump host"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.form.jump_host = !this.form.jump_host;
                        cx.notify();
                    })),
            )
            .when(self.form.jump_host, |this| {
                this.child(self.field(t("Jump host"), Field::JumpHost, cx))
            })
            .into_any_element()
    }
}
