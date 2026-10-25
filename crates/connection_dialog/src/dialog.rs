use std::time::Duration;

use actions::menu::{Cancel, Confirm, SelectNext, SelectPrevious};
use domain::{
    Connection, ConnectionField, ConnectionId, ConnectionStatus, DriverKind, Environment,
    NotificationLevel, ObjectKind,
};
use gpui::{DismissEvent, EventEmitter, FocusHandle, Focusable, Subscription, Timer};
use session::Session;
use ui::{Modal, prelude::*};

use crate::{
    catalog,
    fields::{self, FieldInputs},
};

const TEST_DELAY: Duration = Duration::from_millis(1000);

pub(crate) struct Banner {
    pub ok: bool,
    pub title: SharedString,
    pub body: SharedString,
}

pub(crate) struct Editing {
    pub id: ConnectionId,
    pub name: SharedString,
    pub status: ConnectionStatus,
}

pub struct ConnectionDialog {
    focus_handle: FocusHandle,
    pub(crate) editing: Option<Editing>,
    pub(crate) driver: DriverKind,
    pub(crate) environment: Environment,
    pub(crate) ssl: bool,
    pub(crate) ssh: bool,
    pub(crate) keychain: bool,
    pub(crate) search: Entity<TextInput>,
    pub(crate) query: String,
    pub(crate) fields: FieldInputs,
    pub(crate) testing: bool,
    pub(crate) banner: Option<Banner>,
    pub(crate) name_error: Option<SharedString>,
    pub(crate) endpoint_error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for ConnectionDialog {}

impl Focusable for ConnectionDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.fields.name.focus_handle(cx)
    }
}

pub(crate) fn driver_matches(driver: DriverKind, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let info = driver.info();
    info.name.to_lowercase().contains(query)
        || info.family.label().to_lowercase().contains(query)
        || info.initials.to_lowercase().contains(query)
        || info.scheme.contains(query)
}

impl ConnectionDialog {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(format!("Search {} drivers…", DriverKind::ALL.len()))
                .icon(IconName::Search)
                .compact()
        });
        let fields = FieldInputs::new(cx);
        let driver = DriverKind::Postgres;
        fields.apply_driver(driver.info(), cx);

        let mut subscriptions = vec![cx.subscribe(&search, |this, input, event, cx| {
            if *event == TextInputEvent::Changed {
                this.query = input.read(cx).text().trim().to_lowercase();
                this.ensure_visible_driver(cx);
                cx.notify();
            }
        })];
        for input in fields.all() {
            subscriptions.push(cx.subscribe(input, |this, _, event, cx| {
                if *event == TextInputEvent::Changed {
                    this.name_error = None;
                    this.endpoint_error = None;
                    cx.notify();
                }
            }));
        }

        Self {
            focus_handle: cx.focus_handle(),
            driver,
            environment: Environment::Development,
            ssl: true,
            ssh: false,
            keychain: true,
            search,
            query: String::new(),
            fields,
            testing: false,
            banner: None,
            name_error: None,
            endpoint_error: None,
            editing: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn edit(id: ConnectionId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(window, cx);
        let Some(connection) = Session::global(cx).read(cx).connection(id).cloned() else {
            return this;
        };
        this.load(&connection, cx);
        this
    }

    fn load(&mut self, connection: &Connection, cx: &mut Context<Self>) {
        let driver = connection.driver;
        let info = driver.info();
        self.driver = driver;
        self.environment = connection.environment;
        self.fields.apply_driver(info, cx);
        let mut values = vec![(
            ConnectionField::User,
            connection.user.as_deref().unwrap_or_default().to_string(),
        )];
        if info.fields.contains(&ConnectionField::Host) {
            let (host, port) = split_endpoint(&connection.endpoint);
            values.push((ConnectionField::Host, host));
            values.push((ConnectionField::Port, port));
        } else {
            values.push((ConnectionField::File, connection.endpoint.to_string()));
        }
        if let Some(database) = connection
            .objects
            .iter()
            .find(|object| object.kind == ObjectKind::Database)
        {
            values.push((ConnectionField::Database, database.name.to_string()));
            values.push((ConnectionField::Keyspace, database.name.to_string()));
        }
        let name = connection.name.to_string();
        self.fields
            .name
            .update(cx, |input, cx| input.set_text(name, cx));
        for (field, value) in values {
            if value.is_empty() || !info.fields.contains(&field) {
                continue;
            }
            self.fields
                .get(field)
                .update(cx, |input, cx| input.set_text(value, cx));
        }
        self.editing = Some(Editing {
            id: connection.id,
            name: SharedString::from(connection.name.to_string()),
            status: connection.status,
        });
    }

    pub(crate) fn visible_drivers(&self) -> Vec<DriverKind> {
        DriverKind::ALL
            .into_iter()
            .filter(|driver| driver_matches(*driver, &self.query))
            .collect()
    }

    fn ensure_visible_driver(&mut self, cx: &mut Context<Self>) {
        if driver_matches(self.driver, &self.query) {
            return;
        }
        if let Some(first) = self.visible_drivers().first().copied() {
            self.select_driver(first, cx);
        }
    }

    pub(crate) fn select_driver(&mut self, driver: DriverKind, cx: &mut Context<Self>) {
        if self.driver == driver {
            return;
        }
        self.driver = driver;
        self.banner = None;
        self.endpoint_error = None;
        self.fields.apply_driver(driver.info(), cx);
        cx.notify();
    }

    pub(crate) fn select_environment(&mut self, environment: Environment, cx: &mut Context<Self>) {
        self.environment = environment;
        cx.notify();
    }

    fn step_driver(&mut self, delta: isize, cx: &mut Context<Self>) {
        let visible = self.visible_drivers();
        if visible.is_empty() {
            return;
        }
        let current = visible
            .iter()
            .position(|driver| *driver == self.driver)
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(visible.len() as isize) as usize;
        if let Some(driver) = visible.get(next).copied() {
            self.select_driver(driver, cx);
        }
    }

    fn select_next(&mut self, _: &SelectNext, _window: &mut Window, cx: &mut Context<Self>) {
        self.step_driver(1, cx);
    }

    fn select_previous(
        &mut self,
        _: &SelectPrevious,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_driver(-1, cx);
    }

    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn cancel(&mut self, _: &Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(cx);
    }

    fn confirm(&mut self, _: &Confirm, _window: &mut Window, cx: &mut Context<Self>) {
        self.connect(cx);
    }

    pub(crate) fn endpoint_field(&self) -> ConnectionField {
        if self.driver.info().fields.contains(&ConnectionField::Host) {
            ConnectionField::Host
        } else {
            ConnectionField::File
        }
    }

    pub(crate) fn target_field(&self) -> Option<ConnectionField> {
        self.driver.info().fields.iter().copied().find(|field| {
            matches!(
                field,
                ConnectionField::Database
                    | ConnectionField::Keyspace
                    | ConnectionField::DatabaseIndex
            )
        })
    }

    pub(crate) fn endpoint(&self, cx: &App) -> String {
        let info = self.driver.info();
        match self.endpoint_field() {
            ConnectionField::Host => {
                let host = self
                    .fields
                    .value_or_default(ConnectionField::Host, info, cx);
                let port = self
                    .fields
                    .value_or_default(ConnectionField::Port, info, cx);
                if port.is_empty() {
                    host
                } else {
                    format!("{host}:{port}")
                }
            }
            field => self.fields.value_or_default(field, info, cx),
        }
    }

    pub(crate) fn url(&self, cx: &App) -> String {
        let info = self.driver.info();
        if self.endpoint_field() == ConnectionField::File {
            return format!("{}://{}", info.scheme, self.endpoint(cx));
        }
        let user = self.fields.text(ConnectionField::User, cx);
        let user = if user.is_empty() {
            "username".to_string()
        } else {
            user
        };
        let target = self
            .target_field()
            .map(|field| self.fields.value_or_default(field, info, cx))
            .unwrap_or_default();
        format!(
            "{}://{user}@{}/{target}{}",
            info.scheme,
            self.endpoint(cx),
            if self.ssl { "?sslmode=require" } else { "" }
        )
    }

    fn validate(&mut self, cx: &App) -> bool {
        self.name_error = self
            .fields
            .name_text(cx)
            .is_empty()
            .then(|| SharedString::from("Give this connection a name."));
        let field = self.endpoint_field();
        self.endpoint_error = self.fields.text(field, cx).is_empty().then(|| {
            SharedString::from(match field {
                ConnectionField::Host => "Host is required.",
                _ => "Choose a database file.",
            })
        });
        self.name_error.is_none() && self.endpoint_error.is_none()
    }

    pub(crate) fn connect(&mut self, cx: &mut Context<Self>) {
        if !self.validate(cx) {
            cx.notify();
            return;
        }
        if let Some(id) = self.editing.as_ref().map(|editing| editing.id) {
            self.save_changes(id, cx);
            return;
        }
        let info = self.driver.info();
        let name = self.fields.name_text(cx);
        let user = self.fields.text(ConnectionField::User, cx);
        let database = self.database(cx);
        let session = Session::global(cx);
        let id = session.read(cx).next_connection_id();
        let connection = Connection {
            id,
            name: name.as_str().into(),
            driver: self.driver,
            endpoint: self.endpoint(cx).into(),
            user: (!user.is_empty()).then(|| user.into()),
            server_version: format!("{} (simulated)", info.name).into(),
            environment: self.environment,
            status: ConnectionStatus::Connected,
            objects: catalog::generated_objects(self.driver, &database),
        };
        session.update(cx, |session, cx| {
            session.add_connection(connection, cx);
            session.activate(id, cx);
        });
        session::notify(
            cx,
            NotificationLevel::Success,
            "Connection added",
            format!(
                "{name} is connected as {} and ready in the explorer.",
                self.environment.label()
            ),
        );
        self.dismiss(cx);
    }

    fn database(&self, cx: &App) -> String {
        let info = self.driver.info();
        self.target_field()
            .filter(|field| *field != ConnectionField::DatabaseIndex)
            .map(|field| self.fields.value_or_default(field, info, cx))
            .unwrap_or_else(|| info.default_database.to_string())
    }

    fn save_changes(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        let info = self.driver.info();
        let driver = self.driver;
        let environment = self.environment;
        let name = self.fields.name_text(cx);
        let user = self.fields.text(ConnectionField::User, cx);
        let endpoint = self.endpoint(cx);
        let database = self.database(cx);
        let session = Session::global(cx);
        let updated = session.update(cx, |session, cx| {
            session.update_connection(id, cx, |connection| {
                if connection.driver != driver {
                    connection.server_version = format!("{} (simulated)", info.name).into();
                    connection.objects = catalog::generated_objects(driver, &database);
                }
                connection.name = name.as_str().into();
                connection.driver = driver;
                connection.endpoint = endpoint.as_str().into();
                connection.user = (!user.is_empty()).then(|| user.as_str().into());
                connection.environment = environment;
            })
        });
        if updated {
            session::notify(
                cx,
                NotificationLevel::Success,
                "Connection updated",
                format!("{name} now points at {endpoint}."),
            );
        } else {
            session::notify(
                cx,
                NotificationLevel::Error,
                "Connection not found",
                format!("{name} was removed before the changes could be saved."),
            );
        }
        self.dismiss(cx);
    }

    pub(crate) fn test_connection(&mut self, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        self.testing = true;
        self.banner = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            Timer::after(TEST_DELAY).await;
            this.update(cx, |this, cx| this.finish_test(cx)).ok();
        })
        .detach();
    }

    fn finish_test(&mut self, cx: &mut Context<Self>) {
        self.testing = false;
        let info = self.driver.info();
        let endpoint = self.endpoint(cx);
        let failed = endpoint.to_lowercase().contains("fail");
        let banner = if failed {
            Banner {
                ok: false,
                title: "Connection failed".into(),
                body: format!("Could not reach {endpoint}: connection refused after 3 attempts.")
                    .into(),
            }
        } else {
            Banner {
                ok: true,
                title: "Connection successful".into(),
                body: format!(
                    "{} answered in 38 ms over {}{}.",
                    info.name,
                    if self.ssl { "TLS" } else { "plain TCP" },
                    if self.ssh { " via SSH tunnel" } else { "" }
                )
                .into(),
            }
        };
        session::notify(
            cx,
            if banner.ok {
                NotificationLevel::Success
            } else {
                NotificationLevel::Error
            },
            banner.title.clone(),
            banner.body.clone(),
        );
        self.banner = Some(banner);
        cx.notify();
    }

    pub(crate) fn import_url(&mut self, cx: &mut Context<Self>) {
        let sample = fields::sample_url(self.driver);
        self.fields.import(self.driver, &sample, cx);
        self.environment = Environment::Staging;
        self.ssl = true;
        self.name_error = None;
        self.endpoint_error = None;
        self.banner = None;
        session::notify(cx, NotificationLevel::Info, "Imported from URL", sample.url);
        cx.notify();
    }

    fn render_test_button(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.testing {
            let colors = cx.theme().colors;
            return h_flex()
                .id("dialog-testing")
                .h(ButtonSize::Default.height())
                .px_2p5()
                .gap_1p5()
                .rounded_md()
                .border_1()
                .border_color(colors.border)
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text_muted)
                .child(
                    Spinner::new()
                        .id("dialog-test-spinner")
                        .size(IconSize::Small),
                )
                .child("Testing…")
                .into_any_element();
        }
        Button::new("dialog-test", "Test connection")
            .icon(IconName::Plug)
            .style(ButtonStyle::Outlined)
            .on_click(cx.listener(|this, _, _, cx| this.test_connection(cx)))
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        h_flex()
            .w_full()
            .gap_2()
            .child(self.render_test_button(cx))
            .child(
                div().flex_1().min_w_0().child(
                    Label::new(if self.keychain {
                        "Password stored in the system keychain"
                    } else {
                        "Credentials never leave this device"
                    })
                    .size(LabelSize::XSmall)
                    .color(Color::Placeholder)
                    .truncate(),
                ),
            )
            .child(
                Button::new(
                    "dialog-connect",
                    if self.editing.is_some() {
                        "Save changes"
                    } else {
                        "Connect"
                    },
                )
                .style(ButtonStyle::Filled)
                .key_hint("↵")
                .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
            )
    }
}

impl Render for ConnectionDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, subtitle) = match &self.editing {
            Some(editing) => (
                "Edit connection",
                SharedString::from(format!("Update how Cryo reaches {}.", editing.name)),
            ),
            None => (
                "New connection",
                SharedString::new_static("Pick a driver and tell Cryo how to reach it."),
            ),
        };
        div()
            .key_context("ConnectionDialog")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .child(
                Modal::new("connection-dialog", title)
                    .subtitle(subtitle)
                    .width(px(900.))
                    .height(px(640.))
                    .on_close(cx.listener(|this, _, _, cx| this.dismiss(cx)))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .items_start()
                            .child(self.render_driver_list(cx))
                            .child(self.render_form(cx)),
                    )
                    .footer(self.render_footer(cx)),
            )
    }
}

fn split_endpoint(endpoint: &str) -> (String, String) {
    match endpoint.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.chars().all(|ch| ch.is_ascii_digit()) => {
            (host.to_string(), port.to_string())
        }
        _ => (endpoint.to_string(), String::new()),
    }
}
