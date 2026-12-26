use domain::{AuthKind, ConnectionProfile, SshAuthKind, SshSettings, SslMode};
use ui::prelude::*;

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    model::{AuthMethod, ColorTag, DEFAULT_SSH_PORT, Field, FormState, Method, SshAuth, TIMEOUTS},
};

const fn auth_kind(method: AuthMethod) -> AuthKind {
    match method {
        AuthMethod::Password => AuthKind::Password,
        AuthMethod::NoAuth => AuthKind::NoAuth,
        AuthMethod::CloudToken => AuthKind::CloudToken,
        AuthMethod::Kerberos => AuthKind::Kerberos,
        AuthMethod::Windows => AuthKind::Windows,
        AuthMethod::Ldap => AuthKind::Ldap,
        AuthMethod::Certificate => AuthKind::Certificate,
    }
}

const fn auth_method(kind: AuthKind) -> AuthMethod {
    match kind {
        AuthKind::Password => AuthMethod::Password,
        AuthKind::NoAuth => AuthMethod::NoAuth,
        AuthKind::CloudToken => AuthMethod::CloudToken,
        AuthKind::Kerberos => AuthMethod::Kerberos,
        AuthKind::Windows => AuthMethod::Windows,
        AuthKind::Ldap => AuthMethod::Ldap,
        AuthKind::Certificate => AuthMethod::Certificate,
    }
}

const fn ssh_kind(auth: SshAuth) -> SshAuthKind {
    match auth {
        SshAuth::Password => SshAuthKind::Password,
        SshAuth::Key => SshAuthKind::Key,
        SshAuth::Agent => SshAuthKind::Agent,
    }
}

const fn ssh_auth(kind: SshAuthKind) -> SshAuth {
    match kind {
        SshAuthKind::Password => SshAuth::Password,
        SshAuthKind::Key => SshAuth::Key,
        SshAuthKind::Agent => SshAuth::Agent,
    }
}

pub(crate) fn ssl_mode_of(label: &str) -> SslMode {
    match label.to_ascii_lowercase().replace('_', "-").as_str() {
        "disable" | "disabled" => SslMode::Disable,
        "allow" | "prefer" | "preferred" | "encrypt=optional" => SslMode::Prefer,
        "verify-ca" | "tlsallowinvalidhostnames" => SslMode::VerifyCa,
        "verify-full" | "verify-identity" | "encrypt=mandatory" | "encrypt=strict"
        | "tcps + verify dn" | "tls=true" => SslMode::VerifyFull,
        _ => SslMode::Require,
    }
}

pub(crate) fn ssl_index(driver: domain::DriverKind, mode: SslMode) -> Option<usize> {
    drivers::ssl_modes(driver)
        .iter()
        .position(|label| ssl_mode_of(label) == mode)
}

fn color_slug(color: ColorTag) -> Option<String> {
    (color != ColorTag::None).then(|| color.label().to_ascii_lowercase())
}

fn color_tag(slug: Option<&str>) -> ColorTag {
    slug.and_then(|slug| {
        ColorTag::ALL
            .into_iter()
            .find(|tag| *tag != ColorTag::None && tag.label().eq_ignore_ascii_case(slug))
    })
    .unwrap_or(ColorTag::None)
}

fn number(text: &str) -> Option<u32> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn optional(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

impl ConnectScreen {
    pub(crate) fn connection_profile(&self, cx: &App) -> ConnectionProfile {
        let driver = self.form.driver;
        let mut profile = self
            .selected
            .and_then(|id| self.session.read(cx).connection(id))
            .map(|connection| (*connection.profile).clone())
            .unwrap_or_else(|| ConnectionProfile::new("", driver));
        let text = |field| self.text(field, cx);
        profile.name = self.connection_name(cx);
        profile.driver = driver;
        profile.environment = self.form.environment;
        profile.auth = auth_kind(self.form.auth);
        profile.url.clear();
        if self.is_file() {
            profile.file = text(Field::File);
            profile.host.clear();
            profile.port = None;
            profile.user.clear();
            profile.database.clear();
            profile.socket.clear();
            profile.read_only = self.form.read_only || self.form.open_read_only;
            profile.ssh.enabled = false;
        } else {
            profile.file.clear();
            profile.host = text(Field::Host);
            profile.port = text(Field::Port).parse().ok();
            profile.user = if self.form.auth.uses_user() {
                text(Field::User)
            } else {
                String::new()
            };
            profile.database = text(Field::Database);
            profile.socket = if self.form.method == Method::Socket {
                text(Field::Socket)
            } else {
                String::new()
            };
            profile.read_only = self.form.read_only;
            profile.ssl.mode = if self.form.ssl {
                let mode = drivers::ssl_modes(driver)
                    .get(self.form.ssl_mode)
                    .map(|label| ssl_mode_of(label))
                    .unwrap_or(SslMode::Require);
                if driver == domain::DriverKind::SqlServer
                    && matches!(mode, SslMode::VerifyCa | SslMode::VerifyFull)
                    && self.form.trust_server_cert
                {
                    SslMode::Require
                } else {
                    mode
                }
            } else {
                SslMode::Disable
            };
            profile.ssl.ca = text(Field::CaCert);
            profile.ssl.cert = text(Field::ClientCert);
            profile.ssl.key = text(Field::ClientKey);
            profile.ssl.tls_min = self.form.tls13.then(|| String::from("1.3"));
            profile.ssh = SshSettings {
                enabled: self.form.ssh,
                host: text(Field::SshHost),
                port: text(Field::SshPort).parse().unwrap_or(22),
                user: text(Field::SshUser),
                auth: ssh_kind(self.form.ssh_auth),
                key_path: text(Field::SshKey),
                jump_host: self
                    .form
                    .jump_host
                    .then(|| text(Field::JumpHost))
                    .and_then(optional),
            };
        }
        profile.options.auto_commit = self.form.auto_commit;
        profile.options.confirm_destructive = self.form.confirm_destructive;
        profile.options.connect_timeout_secs = number(&text(Field::ConnectTimeout));
        profile.options.query_timeout_secs = number(&text(Field::QueryTimeout));
        profile.options.keepalive_secs = number(&text(Field::Keepalive));
        profile.options.row_limit = number(&self.form.row_limit);
        profile.options.application_name = optional(text(Field::AppName));
        profile.options.startup_sql = optional(text(Field::StartupSql));
        profile.options.token_command = (self.form.auth == AuthMethod::CloudToken)
            .then(|| optional(text(Field::TokenCommand)))
            .flatten();
        profile.options.timezone = (self.form.timezone.as_ref() != drivers::TIMEZONES[0])
            .then(|| self.form.timezone.to_string());
        profile.options.charset =
            drivers::has_charset(driver).then(|| self.form.charset.to_string());
        profile.params = self.param_pairs(cx);
        profile.group = optional(self.form.group.to_string())
            .filter(|group| group.as_str() != drivers::GROUPS[0]);
        profile.color = color_slug(self.form.color);
        profile
    }

    pub(crate) fn ssh_secret_value(&self, cx: &App) -> Option<String> {
        if self.is_file() || !self.form.ssh {
            return None;
        }
        let field = match self.form.ssh_auth {
            SshAuth::Password => Field::SshPassword,
            SshAuth::Key => Field::SshPassphrase,
            SshAuth::Agent => return None,
        };
        Some(self.text(field, cx)).filter(|secret| !secret.is_empty())
    }

    pub(crate) fn password_value(&self, cx: &App) -> Option<String> {
        (!self.is_file() && self.form.auth.uses_secret())
            .then(|| self.text(Field::Password, cx))
            .filter(|password| !password.is_empty())
    }

    pub(crate) fn fill_from_profile(
        &mut self,
        profile: &ConnectionProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let driver = profile.driver;
        let mut form = FormState::new(driver, profile.environment);
        form.auth = auth_method(profile.auth);
        if !drivers::auth_methods(driver).contains(&form.auth) {
            form.auth = drivers::auth_methods(driver)[0];
        }
        form.read_only = profile.read_only;
        form.open_read_only = profile.is_file_based() && profile.read_only;
        form.ssl = profile.ssl.mode != SslMode::Disable;
        if driver == domain::DriverKind::SqlServer && profile.ssl.mode == SslMode::Require {
            form.trust_server_cert = true;
            if let Some(index) = ssl_index(driver, SslMode::VerifyFull) {
                form.ssl_mode = index;
            }
        } else if let Some(index) = ssl_index(driver, profile.ssl.mode) {
            form.ssl_mode = index;
        }
        form.tls13 = profile.ssl.tls_min.as_deref() == Some("1.3");
        form.ssh = profile.ssh.enabled;
        form.ssh_auth = ssh_auth(profile.ssh.auth);
        form.jump_host = profile.ssh.jump_host.is_some();
        form.auto_commit = profile.options.auto_commit;
        form.confirm_destructive = profile.options.confirm_destructive;
        if let Some(zone) = profile.options.timezone.clone() {
            form.timezone = SharedString::from(zone);
        }
        if let Some(charset) = profile.options.charset.clone() {
            form.charset = SharedString::from(charset);
        }
        if let Some(limit) = profile.options.row_limit {
            form.row_limit = SharedString::from(limit.to_string());
        }
        if let Some(group) = profile.group.clone() {
            form.group = SharedString::from(group);
        }
        form.color = color_tag(profile.color.as_deref());
        if !profile.socket.trim().is_empty() {
            form.method = Method::Socket;
        }
        let ssh_port = profile.ssh.port.to_string();
        let mut values = vec![
            (Field::Name, profile.name.clone()),
            (Field::Host, profile.host.clone()),
            (
                Field::Port,
                profile
                    .effective_port()
                    .map(|port| port.to_string())
                    .unwrap_or_default(),
            ),
            (Field::User, profile.user.clone()),
            (Field::Database, profile.database.clone()),
            (Field::File, profile.file.clone()),
            (Field::Socket, profile.socket.clone()),
            (Field::CaCert, profile.ssl.ca.clone()),
            (Field::ClientCert, profile.ssl.cert.clone()),
            (Field::ClientKey, profile.ssl.key.clone()),
            (Field::SshHost, profile.ssh.host.clone()),
            (
                Field::SshPort,
                if ssh_port.is_empty() {
                    DEFAULT_SSH_PORT.to_string()
                } else {
                    ssh_port
                },
            ),
            (Field::SshUser, profile.ssh.user.clone()),
            (Field::SshKey, profile.ssh.key_path.clone()),
            (
                Field::JumpHost,
                profile.ssh.jump_host.clone().unwrap_or_default(),
            ),
            (
                Field::AppName,
                profile.options.application_name.clone().unwrap_or_default(),
            ),
            (
                Field::StartupSql,
                profile.options.startup_sql.clone().unwrap_or_default(),
            ),
            (
                Field::TokenCommand,
                profile.options.token_command.clone().unwrap_or_default(),
            ),
        ];
        for (field, default, _) in TIMEOUTS {
            let value = match field {
                Field::ConnectTimeout => profile.options.connect_timeout_secs,
                Field::QueryTimeout => profile.options.query_timeout_secs,
                _ => profile.options.keepalive_secs,
            };
            values.push((
                field,
                value.map_or_else(|| default.to_string(), |value| value.to_string()),
            ));
        }
        values.retain(|(_, value)| !value.is_empty());
        self.apply_profile(
            crate::state::Profile {
                form,
                values,
                params: profile.params.clone(),
            },
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use domain::DriverKind;

    #[test]
    fn every_ssl_label_maps_to_the_mode_it_promises() {
        let modes = |driver| {
            drivers::ssl_modes(driver)
                .iter()
                .map(|label| ssl_mode_of(label))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            modes(DriverKind::MongoDb),
            [SslMode::VerifyFull, SslMode::VerifyCa, SslMode::Require]
        );
        assert_eq!(
            modes(DriverKind::SqlServer),
            [SslMode::Prefer, SslMode::VerifyFull, SslMode::VerifyFull]
        );
        assert_eq!(
            modes(DriverKind::Postgres),
            [
                SslMode::Disable,
                SslMode::Prefer,
                SslMode::Prefer,
                SslMode::Require,
                SslMode::VerifyCa,
                SslMode::VerifyFull
            ]
        );
        assert_eq!(
            modes(DriverKind::Redis),
            [SslMode::VerifyFull, SslMode::VerifyCa, SslMode::Require]
        );
        for driver in [DriverKind::MongoDb, DriverKind::Postgres, DriverKind::MySql] {
            for (index, label) in drivers::ssl_modes(driver).iter().enumerate() {
                let found = ssl_index(driver, ssl_mode_of(label)).expect("round trip");
                assert_eq!(
                    ssl_mode_of(drivers::ssl_modes(driver)[found]),
                    ssl_mode_of(label),
                    "{driver:?} {index}"
                );
            }
        }
    }
}
