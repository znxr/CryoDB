use domain::DriverKind;
use ui::prelude::*;

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    fill::user_less,
    model::{AuthMethod, Field, Method, Section, SshAuth},
};

const NUMERIC: [Field; 3] = [Field::ConnectTimeout, Field::QueryTimeout, Field::Keepalive];

impl ConnectScreen {
    pub(crate) fn card_fields(&self) -> Vec<Field> {
        let form = &self.form;
        let mut fields = vec![Field::Name];
        if self.is_file() {
            fields.push(Field::File);
            return fields;
        }
        match form.method {
            Method::HostPort => fields.extend([Field::Host, Field::Port]),
            Method::Socket => fields.push(Field::Socket),
            Method::Url => fields.push(Field::Url),
        }
        if form.auth.uses_user() {
            fields.push(Field::User);
            if form.auth.uses_secret() {
                fields.push(Field::Password);
            }
        }
        if form.method != Method::Url && drivers::database_field(form.driver).is_some() {
            fields.push(Field::Database);
        }
        fields
    }

    pub(crate) fn extra_database_fields(&self) -> Vec<Field> {
        let driver = self.form.driver;
        if self.is_file() || self.form.method == Method::Url {
            return Vec::new();
        }
        let mut fields = Vec::new();
        if drivers::has_schema(driver) {
            fields.push(Field::Schema);
        }
        match driver {
            DriverKind::MongoDb => fields.extend([Field::AuthDatabase, Field::ReplicaSet]),
            DriverKind::Cassandra => fields.push(Field::Datacenter),
            _ => {}
        }
        fields
    }

    pub(crate) fn panel_fields(&self) -> Vec<Field> {
        let form = &self.form;
        let file = self.is_file();
        let mut fields = Vec::new();
        for section in self.visible_sections() {
            if self.collapsed.contains(&section) {
                continue;
            }
            match section {
                Section::Connection => fields.extend(self.extra_database_fields()),
                Section::Security if !file && form.ssl => {
                    fields.extend([Field::CaCert, Field::ClientCert, Field::ClientKey])
                }
                Section::Ssh if !file && form.ssh => {
                    fields.extend([Field::SshHost, Field::SshPort, Field::SshUser]);
                    match form.ssh_auth {
                        SshAuth::Password => fields.push(Field::SshPassword),
                        SshAuth::Key => fields.extend([Field::SshKey, Field::SshPassphrase]),
                        SshAuth::Agent => {}
                    }
                    if form.jump_host {
                        fields.push(Field::JumpHost);
                    }
                }
                Section::Options => {
                    fields.extend(NUMERIC);
                    if drivers::has_app_name(form.driver) {
                        fields.push(Field::AppName);
                    }
                    fields.push(Field::StartupSql);
                }
                _ => {}
            }
        }
        fields
    }

    pub(crate) fn validate(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut errors: Vec<(Field, SharedString)> = Vec::new();
        let empty = |field: Field| self.text(field, cx).is_empty();
        let require =
            |errors: &mut Vec<(Field, SharedString)>, field: Field, message: &'static str| {
                if empty(field) {
                    errors.push((field, message.into()));
                }
            };
        let form = self.form.clone();
        if self.is_file() {
            require(&mut errors, Field::File, "Choose a database file.");
        } else {
            match form.method {
                Method::HostPort => {
                    require(&mut errors, Field::Host, "Enter a host name or IP address.");
                    if !valid_port(&self.text(Field::Port, cx)) {
                        errors.push((Field::Port, "Use a port between 1 and 65535.".into()));
                    }
                }
                Method::Socket => require(
                    &mut errors,
                    Field::Socket,
                    "Enter the path to the server socket.",
                ),
                Method::Url => require(&mut errors, Field::Url, "Paste a connection URL."),
            }
            if form.auth.uses_user() && !user_less(form.driver) {
                require(&mut errors, Field::User, "Enter a user name.");
            }
            if form.ssl && form.auth == AuthMethod::Certificate {
                require(
                    &mut errors,
                    Field::ClientCert,
                    "Certificate authentication needs a client certificate.",
                );
            }
            if form.ssh {
                require(&mut errors, Field::SshHost, "Enter the SSH host.");
                if !valid_port(&self.text(Field::SshPort, cx)) {
                    errors.push((Field::SshPort, "Use a port between 1 and 65535.".into()));
                }
                require(&mut errors, Field::SshUser, "Enter the SSH user.");
                if form.ssh_auth == SshAuth::Key {
                    require(&mut errors, Field::SshKey, "Choose a private key file.");
                }
                if form.jump_host {
                    require(
                        &mut errors,
                        Field::JumpHost,
                        "Enter the jump host, like user@host:22.",
                    );
                }
            }
        }
        for field in NUMERIC {
            let text = self.text(field, cx);
            if !text.is_empty() && text.parse::<u32>().is_err() {
                errors.push((field, "Use whole seconds.".into()));
            }
        }
        errors.sort_by_key(|(field, _)| Field::ALL.iter().position(|candidate| candidate == field));
        self.errors = errors;
        if let Some((field, _)) = self.errors.first().cloned() {
            self.reveal_field(field);
            self.focus_field(field, window, cx);
            cx.notify();
            return false;
        }
        true
    }

    pub(crate) fn connection_name(&self, cx: &App) -> String {
        let name = self.text(Field::Name, cx);
        if !name.is_empty() {
            return name;
        }
        let target = if self.is_file() {
            self.text(Field::File, cx)
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string()
        } else {
            self.text(Field::Host, cx)
        };
        if target.is_empty() {
            format!("My {}", self.form.driver.name())
        } else {
            format!("{} · {target}", self.form.driver.name())
        }
    }

    pub(crate) fn endpoint(&self, cx: &App) -> String {
        if self.is_file() {
            let file = self.text(Field::File, cx);
            return if file.is_empty() {
                drivers::file_placeholder(self.form.driver).to_string()
            } else {
                file
            };
        }
        match self.form.method {
            Method::Socket => self.text(Field::Socket, cx),
            Method::HostPort | Method::Url => {
                let host = self.text(Field::Host, cx);
                let port = self.text(Field::Port, cx);
                if port.is_empty() {
                    host
                } else {
                    format!("{host}:{port}")
                }
            }
        }
    }
}

fn valid_port(text: &str) -> bool {
    text.parse::<u16>().is_ok_and(|port| port > 0)
}
