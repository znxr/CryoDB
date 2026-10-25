use domain::{ConnectionField, ConnectionId, DriverKind, Environment, ObjectKind};
use ui::prelude::*;

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    model::{AuthMethod, Field, FormState, Method},
    state::{ConnectStore, Profile},
    url,
};

impl ConnectScreen {
    pub(crate) fn is_file(&self) -> bool {
        drivers::is_file(self.form.driver)
    }

    fn clear_inputs(&self, cx: &mut App) {
        for field in Field::ALL {
            self.set_text(field, "", cx);
        }
    }

    fn update_placeholders(&self, driver: DriverKind, cx: &mut App) {
        let info = driver.info();
        let port = info
            .default_port
            .map(|port| port.to_string())
            .unwrap_or_default();
        let user = match drivers::default_user(driver) {
            "" => "username",
            user => user,
        };
        let database = match drivers::database_field(driver) {
            Some(ConnectionField::DatabaseIndex) => "0",
            _ => info.default_database,
        };
        self.set_placeholder(Field::Name, format!("My {}", info.name), cx);
        self.set_placeholder(Field::Port, port, cx);
        self.set_placeholder(Field::Database, database, cx);
        self.set_placeholder(Field::User, user, cx);
        self.set_placeholder(Field::Socket, drivers::socket_placeholder(driver), cx);
        self.set_placeholder(Field::File, drivers::file_placeholder(driver), cx);
        self.set_placeholder(Field::Url, url::example(driver), cx);
        self.set_placeholder(Field::StartupSql, drivers::startup_placeholder(driver), cx);
    }

    fn fill_extras(&self, driver: DriverKind, cx: &mut App) {
        let extras = [
            (drivers::has_schema(driver), Field::Schema, "public"),
            (driver == DriverKind::MongoDb, Field::AuthDatabase, "admin"),
            (
                driver == DriverKind::Cassandra,
                Field::Datacenter,
                "datacenter1",
            ),
            (drivers::has_app_name(driver), Field::AppName, "Cryo"),
        ];
        for (applies, field, value) in extras {
            if applies && self.text(field, cx).is_empty() {
                self.set_text(field, value, cx);
            }
        }
    }

    pub(crate) fn reset_params(
        &mut self,
        pairs: &[(String, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.params = pairs
            .iter()
            .map(|(key, value)| Self::param_row(key, value, window, cx))
            .collect();
    }

    fn default_params(driver: DriverKind) -> Vec<(String, String)> {
        drivers::default_params(driver)
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn fill_defaults(
        &mut self,
        driver: DriverKind,
        environment: Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let info = driver.info();
        self.form = FormState::new(driver, environment);
        self.advanced_open = false;
        self.errors.clear();
        self.result = None;
        self.show_password = false;
        self.reset_sections();
        self.clear_inputs(cx);
        self.update_placeholders(driver, cx);
        if !drivers::is_file(driver) {
            self.set_text(Field::Host, "localhost", cx);
            if let Some(port) = info.default_port {
                self.set_text(Field::Port, port.to_string(), cx);
            }
            let database = match drivers::database_field(driver) {
                Some(ConnectionField::DatabaseIndex) => "0",
                _ => info.default_database,
            };
            self.set_text(Field::Database, database, cx);
            self.set_text(Field::User, drivers::default_user(driver), cx);
        }
        self.fill_extras(driver, cx);
        self.set_text(Field::SshPort, "22", cx);
        self.set_text(Field::ConnectTimeout, "10", cx);
        self.set_text(Field::QueryTimeout, "60", cx);
        self.set_text(Field::Keepalive, "30", cx);
        self.reset_params(&Self::default_params(driver), window, cx);
    }

    pub(crate) fn reset(
        &mut self,
        driver: DriverKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = None;
        self.fill_defaults(driver, Environment::Development, window, cx);
        cx.notify();
    }

    pub(crate) fn new_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.reset(self.form.driver, window, cx);
        self.picker_open = true;
        self.card_scroll.scroll_to_item(0);
        self.focus_field(Field::Name, window, cx);
    }

    pub(crate) fn sync_external_edit(
        &mut self,
        id: ConnectionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(connection) = self.session.read(cx).connection(id) else {
            return;
        };
        let driver = connection.driver;
        let environment = connection.environment;
        let mut values = vec![(Field::Name, connection.name.to_string())];
        if drivers::is_file(driver) {
            values.push((Field::File, connection.endpoint.to_string()));
        } else {
            let (host, port) = url::split_endpoint(&connection.endpoint);
            values.push((Field::Host, host));
            values.push((Field::Port, port));
            values.push((
                Field::User,
                connection.user.as_deref().unwrap_or_default().to_string(),
            ));
        }
        ConnectStore::sync_profile(id, values, driver, environment, cx);
        if self.selected == Some(id) && self.pending.is_none() {
            self.load(id, window, cx);
        }
    }

    pub(crate) fn load(&mut self, id: ConnectionId, window: &mut Window, cx: &mut Context<Self>) {
        let summary = self.session.read(cx).connection(id).map(|connection| {
            let database = connection
                .objects
                .iter()
                .find(|object| object.kind == ObjectKind::Database)
                .map(|object| object.name.to_string());
            (
                connection.name.to_string(),
                connection.driver,
                connection.endpoint.to_string(),
                connection.user.as_deref().map(str::to_string),
                connection.environment,
                database,
            )
        });
        let Some((name, driver, endpoint, user, environment, database)) = summary else {
            return;
        };
        self.selected = Some(id);
        self.picker_open = false;
        if let Some(profile) = ConnectStore::global(cx).profile(id).cloned() {
            self.apply_profile(profile, window, cx);
            cx.notify();
            return;
        }
        self.fill_defaults(driver, environment, window, cx);
        self.set_text(Field::Name, name, cx);
        if drivers::is_file(driver) {
            self.set_text(Field::File, endpoint, cx);
        } else {
            let (host, port) = url::split_endpoint(&endpoint);
            self.set_text(Field::Host, host, cx);
            if !port.is_empty() {
                self.set_text(Field::Port, port, cx);
            }
            if user.is_none() && user_less(driver) {
                self.form.auth = AuthMethod::NoAuth;
            }
            self.set_text(Field::User, user.unwrap_or_default(), cx);
            if let Some(database) = database {
                self.set_text(Field::Database, database, cx);
            }
        }
        cx.notify();
    }

    fn apply_profile(&mut self, profile: Profile, window: &mut Window, cx: &mut Context<Self>) {
        self.advanced_open = false;
        self.errors.clear();
        self.result = None;
        self.show_password = false;
        self.reset_sections();
        self.clear_inputs(cx);
        self.update_placeholders(profile.form.driver, cx);
        self.form = profile.form;
        for (field, value) in profile.values {
            self.set_text(field, value, cx);
        }
        self.reset_params(&profile.params, window, cx);
    }

    pub(crate) fn profile(&self, cx: &App) -> Profile {
        let keep_secrets = self.form.save_password && !self.form.ask_every_time;
        Profile {
            form: self.form.clone(),
            values: Field::ALL
                .into_iter()
                .filter(|field| keep_secrets || !field.is_secret())
                .map(|field| (field, self.text(field, cx)))
                .filter(|(_, value)| !value.is_empty())
                .collect(),
            params: self.param_pairs(cx),
        }
    }

    pub(crate) fn param_pairs(&self, cx: &App) -> Vec<(String, String)> {
        self.params
            .iter()
            .map(|row| {
                (
                    row.key.read(cx).text().trim().to_string(),
                    row.value.read(cx).text().trim().to_string(),
                )
            })
            .filter(|(key, _)| !key.is_empty())
            .collect()
    }

    pub(crate) fn set_driver(
        &mut self,
        driver: DriverKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.form.driver;
        if previous == driver || self.pending.is_some() {
            return;
        }
        let (old, new) = (previous.info(), driver.info());
        let port = self.text(Field::Port, cx);
        let old_port = old
            .default_port
            .map(|port| port.to_string())
            .unwrap_or_default();
        if port.is_empty() || port == old_port {
            let port = new
                .default_port
                .map(|port| port.to_string())
                .unwrap_or_default();
            self.set_text(Field::Port, port, cx);
        }
        let database = self.text(Field::Database, cx);
        if database.is_empty() || database == old.default_database || database == "0" {
            let value = match drivers::database_field(driver) {
                Some(ConnectionField::DatabaseIndex) => "0",
                _ => new.default_database,
            };
            self.set_text(Field::Database, value, cx);
        }
        let user = self.text(Field::User, cx);
        if user.is_empty() || user == drivers::default_user(previous) {
            self.set_text(Field::User, drivers::default_user(driver), cx);
        }
        if self.text(Field::Host, cx).is_empty() && !drivers::is_file(driver) {
            self.set_text(Field::Host, "localhost", cx);
        }
        self.fill_extras(driver, cx);
        self.form.driver = driver;
        if !drivers::methods(driver).contains(&self.form.method) {
            self.form.method = Method::HostPort;
        }
        if !drivers::auth_methods(driver).contains(&self.form.auth) {
            self.form.auth = drivers::auth_methods(driver)[0];
        }
        self.form.ssl_mode = drivers::default_ssl_mode(driver);
        self.form.trust_server_cert = false;
        self.form.oracle_sid = false;
        self.update_placeholders(driver, cx);
        self.reset_params(&Self::default_params(driver), window, cx);
        self.errors.clear();
        self.result = None;
        cx.notify();
    }

    pub(crate) fn cycle_driver(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = DriverKind::ALL;
        let ix = all
            .iter()
            .position(|driver| *driver == self.form.driver)
            .unwrap_or(0) as isize;
        let next = all[(ix + delta).rem_euclid(all.len() as isize) as usize];
        self.set_driver(next, window, cx);
    }
}

pub(crate) fn user_less(driver: DriverKind) -> bool {
    matches!(driver, DriverKind::Redis)
}
