use std::path::Path;

use crate::{DriverKind, Environment};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum SslMode {
    Disable,
    #[default]
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

impl SslMode {
    pub const ALL: [Self; 5] = [
        Self::Disable,
        Self::Prefer,
        Self::Require,
        Self::VerifyCa,
        Self::VerifyFull,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Disable => "Disable",
            Self::Prefer => "Prefer",
            Self::Require => "Require",
            Self::VerifyCa => "Verify CA",
            Self::VerifyFull => "Verify full",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::VerifyCa => "verify-ca",
            Self::VerifyFull => "verify-full",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let slug = slug.trim().to_ascii_lowercase().replace('_', "-");
        Self::ALL.into_iter().find(|mode| mode.slug() == slug)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum AuthKind {
    #[default]
    Password,
    NoAuth,
    CloudToken,
    Kerberos,
    Windows,
    Ldap,
    Certificate,
}

impl AuthKind {
    pub const ALL: [Self; 7] = [
        Self::Password,
        Self::NoAuth,
        Self::CloudToken,
        Self::Kerberos,
        Self::Windows,
        Self::Ldap,
        Self::Certificate,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::NoAuth => "none",
            Self::CloudToken => "token",
            Self::Kerberos => "kerberos",
            Self::Windows => "windows",
            Self::Ldap => "ldap",
            Self::Certificate => "certificate",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let slug = slug.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|kind| kind.slug() == slug)
    }

    pub const fn uses_password(self) -> bool {
        matches!(self, Self::Password | Self::CloudToken | Self::Ldap)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum SshAuthKind {
    Password,
    #[default]
    Key,
    Agent,
}

impl SshAuthKind {
    pub const ALL: [Self; 3] = [Self::Password, Self::Key, Self::Agent];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Key => "key",
            Self::Agent => "agent",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let slug = slug.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|kind| kind.slug() == slug)
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SslSettings {
    pub mode: SslMode,
    pub ca: String,
    pub cert: String,
    pub key: String,
    pub tls_min: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SshSettings {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuthKind,
    pub key_path: String,
    pub jump_host: Option<String>,
}

impl Default for SshSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: 22,
            user: String::new(),
            auth: SshAuthKind::default(),
            key_path: String::new(),
            jump_host: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SessionOptions {
    pub auto_commit: bool,
    pub confirm_destructive: bool,
    pub connect_timeout_secs: Option<u32>,
    pub query_timeout_secs: Option<u32>,
    pub keepalive_secs: Option<u32>,
    pub row_limit: Option<u32>,
    pub timezone: Option<String>,
    pub charset: Option<String>,
    pub application_name: Option<String>,
    pub startup_sql: Option<String>,
    pub token_command: Option<String>,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            auto_commit: true,
            confirm_destructive: true,
            connect_timeout_secs: None,
            query_timeout_secs: None,
            keepalive_secs: None,
            row_limit: None,
            timezone: None,
            charset: None,
            application_name: None,
            startup_sql: None,
            token_command: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConnectionProfile {
    pub name: String,
    pub driver: DriverKind,
    pub environment: Environment,
    pub host: String,
    pub port: Option<u16>,
    pub user: String,
    pub database: String,
    pub file: String,
    pub socket: String,
    pub url: String,
    pub auth: AuthKind,
    pub ssl: SslSettings,
    pub ssh: SshSettings,
    pub options: SessionOptions,
    pub params: Vec<(String, String)>,
    pub color: Option<String>,
    pub group: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub last_used: Option<i64>,
    pub read_only: bool,
}

impl Default for ConnectionProfile {
    fn default() -> Self {
        Self::new("", DriverKind::Postgres)
    }
}

impl ConnectionProfile {
    pub fn new(name: impl Into<String>, driver: DriverKind) -> Self {
        Self {
            name: name.into(),
            driver,
            environment: Environment::Development,
            host: String::new(),
            port: None,
            user: String::new(),
            database: String::new(),
            file: String::new(),
            socket: String::new(),
            url: String::new(),
            auth: AuthKind::default(),
            ssl: SslSettings::default(),
            ssh: SshSettings::default(),
            options: SessionOptions::default(),
            params: Vec::new(),
            color: None,
            group: None,
            tags: Vec::new(),
            favorite: false,
            last_used: None,
            read_only: false,
        }
    }

    pub fn is_file_based(&self) -> bool {
        matches!(self.driver, DriverKind::Sqlite | DriverKind::DuckDb)
    }

    pub fn effective_port(&self) -> Option<u16> {
        self.port.or(self.driver.info().default_port)
    }

    pub fn host_or_default(&self) -> &str {
        match self.host.trim() {
            "" => "localhost",
            host => host,
        }
    }

    pub fn endpoint(&self) -> String {
        if self.is_file_based() {
            return self.file.trim().to_string();
        }
        if !self.socket.trim().is_empty() {
            return self.socket.trim().to_string();
        }
        match self.effective_port() {
            Some(port) => format!("{}:{port}", self.host_or_default()),
            None => self.host_or_default().to_string(),
        }
    }

    pub fn display_name(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_string();
        }
        if self.is_file_based() {
            return Path::new(self.file.trim())
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
                .unwrap_or_else(|| self.file.trim().to_string());
        }
        match self.database.trim() {
            "" => self.host_or_default().to_string(),
            database => format!("{database}@{}", self.host_or_default()),
        }
    }

    pub fn user_name(&self) -> Option<&str> {
        Some(self.user.trim()).filter(|user| !user.is_empty() && !self.is_file_based())
    }

    pub fn database_name(&self) -> Option<&str> {
        Some(self.database.trim()).filter(|database| !database.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_and_name_follow_driver_shape() {
        let mut profile = ConnectionProfile::new("", DriverKind::Postgres);
        profile.host = "db".into();
        profile.database = "app".into();
        assert_eq!(profile.endpoint(), "db:5432");
        assert_eq!(profile.display_name(), "app@db");
        let mut file = ConnectionProfile::new("", DriverKind::Sqlite);
        file.file = "/data/shop.sqlite".into();
        assert_eq!(file.endpoint(), "/data/shop.sqlite");
        assert_eq!(file.display_name(), "shop.sqlite");
        assert_eq!(file.user_name(), None);
    }

    #[test]
    fn slugs_roundtrip() {
        for mode in SslMode::ALL {
            assert_eq!(SslMode::from_slug(mode.slug()), Some(mode));
        }
        assert_eq!(SslMode::from_slug("VERIFY_FULL"), Some(SslMode::VerifyFull));
        for kind in AuthKind::ALL {
            assert_eq!(AuthKind::from_slug(kind.slug()), Some(kind));
        }
        for kind in SshAuthKind::ALL {
            assert_eq!(SshAuthKind::from_slug(kind.slug()), Some(kind));
        }
    }
}
