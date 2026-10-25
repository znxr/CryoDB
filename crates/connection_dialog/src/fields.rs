use domain::{ConnectionField, DriverInfo, DriverKind, QueryLanguage};
use gpui::{App, AppContext, Context, Entity, SharedString};
use ui::{IconName, TextInput};

pub(crate) struct FieldInputs {
    pub name: Entity<TextInput>,
    pub host: Entity<TextInput>,
    pub port: Entity<TextInput>,
    pub user: Entity<TextInput>,
    pub password: Entity<TextInput>,
    pub database: Entity<TextInput>,
    pub file: Entity<TextInput>,
    pub keyspace: Entity<TextInput>,
    pub index: Entity<TextInput>,
}

pub(crate) struct SampleUrl {
    pub url: String,
    pub host: &'static str,
    pub user: &'static str,
    pub target: String,
}

fn input<T: 'static>(cx: &mut Context<T>, build: fn(TextInput) -> TextInput) -> Entity<TextInput> {
    cx.new(|cx| build(TextInput::new(cx)))
}

pub(crate) fn placeholder(field: ConnectionField, info: &DriverInfo) -> SharedString {
    match field {
        ConnectionField::Host => "localhost".into(),
        ConnectionField::Port => info
            .default_port
            .map(|port| port.to_string())
            .unwrap_or_default()
            .into(),
        ConnectionField::User => "username".into(),
        ConnectionField::Password => "Enter password".into(),
        ConnectionField::Database | ConnectionField::Keyspace => info.default_database.into(),
        ConnectionField::File => "~/data/app.db".into(),
        ConnectionField::DatabaseIndex => "0".into(),
    }
}

pub(crate) fn sample_url(driver: DriverKind) -> SampleUrl {
    let info = driver.info();
    let host = "warehouse.staging.internal";
    let user = "analyst";
    match info.default_port {
        Some(port) => {
            let target = match info.language {
                QueryLanguage::RedisCommands => "2",
                QueryLanguage::Cql => "telemetry",
                QueryLanguage::MongoQuery => "catalog",
                QueryLanguage::Sql => "analytics",
            }
            .to_string();
            SampleUrl {
                url: format!("{}://{user}@{host}:{port}/{target}", info.scheme),
                host,
                user,
                target,
            }
        }
        None => {
            let extension = if driver == DriverKind::DuckDb {
                "duckdb"
            } else {
                "db"
            };
            let target = format!("~/data/analytics.{extension}");
            SampleUrl {
                url: format!("{}://{target}", info.scheme),
                host: "",
                user: "",
                target,
            }
        }
    }
}

impl FieldInputs {
    pub fn new<T: 'static>(cx: &mut Context<T>) -> Self {
        Self {
            name: input(cx, |input| input),
            host: input(cx, |input| input.placeholder("localhost")),
            port: input(cx, TextInput::mono),
            user: input(cx, |input| input.placeholder("username")),
            password: input(cx, |input| {
                input
                    .placeholder("Enter password")
                    .masked()
                    .icon(IconName::Lock)
            }),
            database: input(cx, |input| input),
            file: input(cx, |input| input.placeholder("~/data/app.db").mono()),
            keyspace: input(cx, |input| input),
            index: input(cx, |input| input.placeholder("0").mono()),
        }
    }

    pub fn get(&self, field: ConnectionField) -> &Entity<TextInput> {
        match field {
            ConnectionField::Host => &self.host,
            ConnectionField::Port => &self.port,
            ConnectionField::User => &self.user,
            ConnectionField::Password => &self.password,
            ConnectionField::Database => &self.database,
            ConnectionField::File => &self.file,
            ConnectionField::Keyspace => &self.keyspace,
            ConnectionField::DatabaseIndex => &self.index,
        }
    }

    pub fn all(&self) -> [&Entity<TextInput>; 9] {
        [
            &self.name,
            &self.host,
            &self.port,
            &self.user,
            &self.password,
            &self.database,
            &self.file,
            &self.keyspace,
            &self.index,
        ]
    }

    pub fn text(&self, field: ConnectionField, cx: &App) -> String {
        self.get(field).read(cx).text().trim().to_string()
    }

    pub fn value_or_default(&self, field: ConnectionField, info: &DriverInfo, cx: &App) -> String {
        let text = self.text(field, cx);
        if text.is_empty() {
            placeholder(field, info).to_string()
        } else {
            text
        }
    }

    pub fn name_text(&self, cx: &App) -> String {
        self.name.read(cx).text().trim().to_string()
    }

    pub fn apply_driver(&self, info: &DriverInfo, cx: &mut App) {
        let name = format!("My {}", info.name);
        self.name
            .update(cx, |input, cx| input.set_placeholder(name, cx));
        for field in [
            ConnectionField::Port,
            ConnectionField::Database,
            ConnectionField::Keyspace,
        ] {
            let text = placeholder(field, info);
            self.get(field)
                .update(cx, |input, cx| input.set_placeholder(text, cx));
        }
    }

    pub fn import(&self, driver: DriverKind, sample: &SampleUrl, cx: &mut App) {
        let info = driver.info();
        let name = format!("Analytics · {}", info.name);
        self.name.update(cx, |input, cx| input.set_text(name, cx));
        let port = info
            .default_port
            .map(|port| port.to_string())
            .unwrap_or_default();
        let values = [
            (ConnectionField::Host, sample.host.to_string()),
            (ConnectionField::Port, port),
            (ConnectionField::User, sample.user.to_string()),
            (ConnectionField::Database, sample.target.clone()),
            (ConnectionField::Keyspace, sample.target.clone()),
            (ConnectionField::DatabaseIndex, sample.target.clone()),
            (ConnectionField::File, sample.target.clone()),
        ];
        for (field, value) in values {
            if info.fields.contains(&field) {
                self.get(field)
                    .update(cx, |input, cx| input.set_text(value, cx));
            }
        }
    }
}
