use std::sync::Arc;

use crate::{ConnectionProfile, DriverKind, SchemaObject};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ConnectionId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Environment {
    Production,
    Staging,
    Development,
    Local,
}

impl Environment {
    pub const ALL: [Self; 4] = [
        Self::Production,
        Self::Staging,
        Self::Development,
        Self::Local,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Production => i18n::t("Production"),
            Self::Staging => i18n::t("Staging"),
            Self::Development => i18n::t("Development"),
            Self::Local => i18n::t("Local"),
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Staging => "staging",
            Self::Development => "development",
            Self::Local => "local",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let slug = slug.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|environment| environment.slug() == slug)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Production => "PROD",
            Self::Staging => "STAGING",
            Self::Development => "DEV",
            Self::Local => "LOCAL",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ConnectionStatus {
    Connected,
    Connecting,
    Disconnected,
    Failed,
}

impl ConnectionStatus {
    pub const fn is_connected(self) -> bool {
        matches!(self, Self::Connected)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Connected => i18n::t("Connected"),
            Self::Connecting => i18n::t("Connecting"),
            Self::Disconnected => i18n::t("Disconnected"),
            Self::Failed => i18n::t("Connection failed"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Connection {
    pub id: ConnectionId,
    pub name: Arc<str>,
    pub driver: DriverKind,
    pub endpoint: Arc<str>,
    pub user: Option<Arc<str>>,
    pub server_version: Arc<str>,
    pub environment: Environment,
    pub status: ConnectionStatus,
    pub objects: Vec<SchemaObject>,
    pub profile: Arc<ConnectionProfile>,
    pub read_only: bool,
    pub database: Option<Arc<str>>,
    pub error: Option<Arc<str>>,
    pub demo: bool,
}

impl Connection {
    pub fn from_profile(id: ConnectionId, profile: ConnectionProfile) -> Self {
        let mut connection = Self {
            id,
            name: Arc::from(""),
            driver: profile.driver,
            endpoint: Arc::from(""),
            user: None,
            server_version: Arc::from(""),
            environment: profile.environment,
            status: ConnectionStatus::Disconnected,
            objects: Vec::new(),
            read_only: profile.read_only,
            database: None,
            error: None,
            demo: false,
            profile: Arc::new(ConnectionProfile::default()),
        };
        connection.set_profile(profile);
        connection
    }

    pub fn set_profile(&mut self, profile: ConnectionProfile) {
        self.name = profile.display_name().into();
        self.driver = profile.driver;
        self.endpoint = profile.endpoint().into();
        self.user = profile.user_name().map(Arc::from);
        self.environment = profile.environment;
        if !self.status.is_connected() {
            self.read_only = profile.read_only;
            self.database = profile.database_name().map(Arc::from);
        }
        self.profile = Arc::new(profile);
    }

    pub fn is_connected(&self) -> bool {
        self.status.is_connected()
    }

    pub fn is_favorite(&self) -> bool {
        self.profile.favorite
    }

    pub fn last_used(&self) -> Option<i64> {
        self.profile.last_used
    }
}
