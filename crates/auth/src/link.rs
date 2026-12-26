use domain::DriverKind;
use ui::prelude::*;

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    model::{AuthMethod, Field, Method},
    profile::{ssl_index, ssl_mode_of},
    url::{self, Parsed, UrlParts},
};

impl ConnectScreen {
    fn url_query(&self, cx: &App) -> Vec<(String, String)> {
        let form = &self.form;
        let driver = form.driver;
        let mut query: Vec<(String, String)> = Vec::new();
        let mut push = |key: &str, value: String| {
            if !value.is_empty() {
                query.push((key.to_string(), value));
            }
        };
        if drivers::is_file(driver) {
            if form.open_read_only {
                push("mode", "ro".into());
            } else if form.create_if_missing {
                push("mode", "rwc".into());
            }
        } else {
            let modes = drivers::ssl_modes(driver);
            let mode = modes.get(form.ssl_mode).copied().unwrap_or(modes[0]);
            match driver {
                DriverKind::Postgres
                | DriverKind::CockroachDb
                | DriverKind::MySql
                | DriverKind::MariaDb => {
                    let value = if form.ssl { mode } else { modes[0] };
                    push(drivers::ssl_param(driver), value.to_string());
                }
                DriverKind::SqlServer if form.ssl => {
                    push("encrypt", mode.trim_start_matches("Encrypt=").to_string());
                    if form.trust_server_cert {
                        push("trustServerCertificate", "true".into());
                    }
                }
                DriverKind::MongoDb if form.ssl => {
                    push("tls", "true".into());
                    if form.ssl_mode > 0 {
                        push(mode, "true".into());
                    }
                }
                DriverKind::Redis => {}
                _ if form.ssl => push(drivers::ssl_param(driver), "true".into()),
                _ => {}
            }
            if driver == DriverKind::Oracle && form.oracle_sid {
                push("sid", self.text(Field::Database, cx));
            }
            if driver == DriverKind::MongoDb {
                push("authSource", self.text(Field::AuthDatabase, cx));
                push("replicaSet", self.text(Field::ReplicaSet, cx));
            }
            if driver == DriverKind::Cassandra {
                push("dc", self.text(Field::Datacenter, cx));
            }
            if drivers::has_app_name(driver) {
                push("application_name", self.text(Field::AppName, cx));
            }
            if drivers::has_charset(driver) {
                push("charset", form.charset.to_string());
            }
        }
        query.extend(self.param_pairs(cx));
        query
    }

    pub(crate) fn current_url(&self, cx: &App) -> String {
        let form = &self.form;
        if form.method == Method::Url && !self.is_file() {
            let text = self.text(Field::Url, cx);
            if !text.is_empty() {
                return url::mask(&text);
            }
        }
        let user = if form.auth.uses_user() {
            self.text(Field::User, cx)
        } else {
            String::new()
        };
        let has_password = form.auth.uses_secret() && !self.text(Field::Password, cx).is_empty();
        let database = if form.driver == DriverKind::Oracle && form.oracle_sid {
            String::new()
        } else {
            self.text(Field::Database, cx)
        };
        let scheme = if form.driver == DriverKind::Redis && form.ssl {
            "rediss"
        } else {
            form.driver.info().scheme
        };
        let host = self.text(Field::Host, cx);
        let port = self.text(Field::Port, cx);
        let socket = self.text(Field::Socket, cx);
        let file = self.text(Field::File, cx);
        url::build(&UrlParts {
            driver: form.driver,
            scheme,
            method: form.method,
            host: &host,
            port: &port,
            socket: &socket,
            database: &database,
            user: &user,
            has_password,
            file: &file,
            query: self.url_query(cx),
        })
    }

    pub(crate) fn parse_url(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Method> {
        let text = self.text(Field::Url, cx);
        match url::parse(&text, self.form.driver) {
            Ok(parsed) => Some(self.apply_parsed(parsed, window, cx)),
            Err(message) => {
                self.errors = vec![(Field::Url, message.into())];
                self.reveal_field(Field::Url);
                self.focus_field(Field::Url, window, cx);
                cx.notify();
                None
            }
        }
    }

    fn apply_parsed(
        &mut self,
        parsed: Parsed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Method {
        if let Some(driver) = parsed.driver {
            self.set_driver(driver, window, cx);
        }
        let driver = self.form.driver;
        let mut method = Method::HostPort;
        if drivers::is_file(driver) {
            self.set_text(Field::File, parsed.file, cx);
        } else {
            if !parsed.host.is_empty() {
                self.set_text(Field::Host, parsed.host, cx);
            }
            let port = if parsed.port.is_empty() {
                driver
                    .info()
                    .default_port
                    .map(|port| port.to_string())
                    .unwrap_or_default()
            } else {
                parsed.port
            };
            self.set_text(Field::Port, port, cx);
            if !parsed.user.is_empty() {
                self.set_text(Field::User, parsed.user, cx);
                if !self.form.auth.uses_user() {
                    self.form.auth = AuthMethod::Password;
                }
            }
            if !parsed.password.is_empty() {
                self.set_text(Field::Password, parsed.password, cx);
            }
            if !parsed.database.is_empty() {
                self.set_text(Field::Database, parsed.database, cx);
            }
        }
        let modes = drivers::ssl_modes(driver);
        if parsed.tls {
            self.form.ssl = true;
        }
        let mut extra = Vec::new();
        for (key, value) in parsed.params {
            match key.as_str() {
                key if is_ssl_key(key) => {
                    let lower = value.to_lowercase();
                    self.form.ssl = !matches!(
                        lower.as_str(),
                        "disable" | "disabled" | "false" | "off" | "0" | "no"
                    );
                    if let Some(ix) = modes.iter().position(|mode| {
                        mode.eq_ignore_ascii_case(&value)
                            || mode
                                .trim_start_matches("Encrypt=")
                                .eq_ignore_ascii_case(&value)
                    }) {
                        self.form.ssl_mode = ix;
                    } else if lower.starts_with("verify")
                        && let Some(ix) = ssl_index(driver, ssl_mode_of(&lower))
                    {
                        self.form.ssl_mode = ix;
                    }
                }
                key if is_password_key(key) => {
                    if !value.is_empty() {
                        self.set_text(Field::Password, value, cx);
                    }
                }
                "authSource" => self.set_text(Field::AuthDatabase, value, cx),
                "replicaSet" => self.set_text(Field::ReplicaSet, value, cx),
                "application_name" => self.set_text(Field::AppName, value, cx),
                "dc" | "localDatacenter" => self.set_text(Field::Datacenter, value, cx),
                "charset" => self.form.charset = value.into(),
                "trustServerCertificate" => self.form.trust_server_cert = value == "true",
                "sid" => {
                    self.form.oracle_sid = true;
                    self.set_text(Field::Database, value, cx);
                }
                "host" | "socket" if value.starts_with('/') => {
                    method = Method::Socket;
                    self.set_text(Field::Socket, value, cx);
                }
                _ => extra.push((key, value)),
            }
        }
        if !extra.is_empty() {
            let mut pairs = self.param_pairs(cx);
            for (key, value) in extra {
                match pairs.iter_mut().find(|(existing, _)| *existing == key) {
                    Some(pair) => pair.1 = value,
                    None => pairs.push((key, value)),
                }
            }
            self.reset_params(&pairs, window, cx);
        }
        self.errors.retain(|(field, _)| *field != Field::Url);
        if !drivers::methods(driver).contains(&method) {
            method = Method::HostPort;
        }
        method
    }
}

fn is_ssl_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().replace(['-', '_'], "").as_str(),
        "sslmode" | "ssl" | "tls" | "usessl" | "secure" | "encrypt"
    )
}

fn is_password_key(key: &str) -> bool {
    ["password", "pwd", "pass"]
        .iter()
        .any(|name| key.trim().eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod secret_tests {
    use super::{is_password_key, is_ssl_key};

    #[test]
    fn every_spelling_of_the_tls_parameter_is_read() {
        for key in [
            "sslmode", "ssl-mode", "ssl_mode", "sslMode", "tls", "encrypt",
        ] {
            assert!(is_ssl_key(key), "{key}");
        }
        assert!(!is_ssl_key("sslrootcert"));
    }

    #[test]
    fn password_query_keys_go_to_the_keyring_field() {
        assert!(is_password_key("password"));
        assert!(is_password_key("Pwd"));
        assert!(!is_password_key("passfile"));
        assert!(!is_password_key("sslmode"));
    }
}
