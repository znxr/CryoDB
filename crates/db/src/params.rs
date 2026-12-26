use std::{fmt, path::PathBuf, time::Duration};

use domain::DriverKind;

use crate::error::DbError;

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

    pub const fn verifies_certificate(self) -> bool {
        matches!(self, Self::VerifyCa | Self::VerifyFull)
    }
}

#[derive(Clone)]
pub struct ConnectParams {
    pub driver: DriverKind,
    pub host: String,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub password: Option<String>,
    pub database: Option<String>,
    pub file: Option<PathBuf>,
    pub ssl_mode: SslMode,
    pub ssl_ca: Option<PathBuf>,
    pub ssl_cert: Option<PathBuf>,
    pub ssl_key: Option<PathBuf>,
    pub tls13_required: bool,
    pub read_only: bool,
    pub connect_timeout: Duration,
    pub application_name: Option<String>,
    pub options: Vec<(String, String)>,
    pub startup_sql: Option<String>,
    pub timezone: Option<String>,
    pub ssh: Option<crate::tunnel::SshParams>,
    pub auth: crate::auth::AuthMode,
    pub token_command: Option<String>,
    pub tunnel_socket: Option<PathBuf>,
    pub tunnel_port: Option<u16>,
    pub tunneled: bool,
}

pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_APPLICATION_NAME: &str = "Cryo";

impl ConnectParams {
    pub fn new(driver: DriverKind) -> Self {
        Self {
            driver,
            host: String::from("localhost"),
            port: None,
            user: None,
            password: None,
            database: None,
            file: None,
            ssl_mode: SslMode::default(),
            ssl_ca: None,
            ssl_cert: None,
            ssl_key: None,
            tls13_required: false,
            read_only: false,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            application_name: Some(String::from(DEFAULT_APPLICATION_NAME)),
            options: Vec::new(),
            startup_sql: None,
            timezone: None,
            ssh: None,
            auth: crate::auth::AuthMode::default(),
            token_command: None,
            tunnel_socket: None,
            tunnel_port: None,
            tunneled: false,
        }
    }

    pub fn sqlite(file: impl Into<PathBuf>) -> Self {
        Self {
            file: Some(file.into()),
            ..Self::new(DriverKind::Sqlite)
        }
    }

    pub fn duckdb(file: impl Into<PathBuf>) -> Self {
        Self {
            file: Some(file.into()),
            ..Self::new(DriverKind::DuckDb)
        }
    }

    pub fn effective_port(&self) -> Option<u16> {
        self.port.or(self.driver.info().default_port)
    }

    pub fn endpoint(&self) -> String {
        match (&self.file, self.effective_port()) {
            (Some(file), _) if matches!(self.driver, DriverKind::Sqlite | DriverKind::DuckDb) => {
                file.display().to_string()
            }
            (None, _) if self.driver == DriverKind::DuckDb => String::from(":memory:"),
            (_, Some(port)) => format!("{}:{port}", self.host),
            _ => self.host.clone(),
        }
    }

    pub(crate) fn backend(&self) -> Result<Backend, DbError> {
        Backend::for_driver(self.driver)
    }

    pub(crate) fn host_name(&self) -> &str {
        non_empty(Some(&self.host)).unwrap_or("localhost")
    }

    pub(crate) fn database_name(&self) -> Option<&str> {
        non_empty(self.database.as_deref())
    }

    pub(crate) fn user_name(&self) -> Option<&str> {
        non_empty(self.user.as_deref())
    }

    pub(crate) fn startup_statements(&self) -> Vec<String> {
        self.startup_sql
            .as_deref()
            .map(|sql| {
                crate::sql::split_statements_for(self.driver, sql)
                    .iter()
                    .map(|statement| statement.executable().trim().to_string())
                    .filter(|statement| !statement.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn timezone_name(&self) -> Option<&str> {
        non_empty(self.timezone.as_deref())
    }

    pub(crate) fn secret(&self) -> Option<&str> {
        self.password.as_deref().filter(|value| !value.is_empty())
    }
}

impl fmt::Debug for ConnectParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectParams")
            .field("driver", &self.driver)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("database", &self.database)
            .field("file", &self.file)
            .field("ssl_mode", &self.ssl_mode)
            .field("ssl_ca", &self.ssl_ca)
            .field("ssl_cert", &self.ssl_cert)
            .field("ssl_key", &self.ssl_key)
            .field("tls13_required", &self.tls13_required)
            .field("read_only", &self.read_only)
            .field("connect_timeout", &self.connect_timeout)
            .field("application_name", &self.application_name)
            .field("options", &self.options)
            .field("startup_sql", &self.startup_sql)
            .field("timezone", &self.timezone)
            .field("ssh", &self.ssh)
            .field("auth", &self.auth)
            .field("token_command", &self.token_command)
            .finish()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Backend {
    MySql,
    Postgres,
    Sqlite,
}

impl Backend {
    pub(crate) fn for_driver(driver: DriverKind) -> Result<Self, DbError> {
        match driver {
            DriverKind::Postgres | DriverKind::CockroachDb => Ok(Self::Postgres),
            DriverKind::MySql | DriverKind::MariaDb => Ok(Self::MySql),
            DriverKind::Sqlite => Ok(Self::Sqlite),
            other => Err(DbError::UnsupportedDriver(other)),
        }
    }
}

pub(crate) fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

pub fn is_supported(driver: DriverKind) -> bool {
    Backend::for_driver(driver).is_ok() || crate::native::supports(driver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_never_contains_the_password() {
        let mut params = ConnectParams::new(DriverKind::Postgres);
        params.password = Some(String::from("hunter2"));
        let printed = format!("{params:?}");
        assert!(!printed.contains("hunter2"));
        assert!(printed.contains("<redacted>"));
    }

    #[test]
    fn endpoint_uses_the_driver_default_port() {
        let params = ConnectParams::new(DriverKind::CockroachDb);
        assert_eq!(params.endpoint(), "localhost:26257");
        assert_eq!(ConnectParams::sqlite("/tmp/a.db").endpoint(), "/tmp/a.db");
    }

    #[test]
    fn every_compiled_driver_is_supported() {
        assert!(is_supported(DriverKind::MariaDb));
        assert!(is_supported(DriverKind::CockroachDb));
        assert_eq!(is_supported(DriverKind::MongoDb), cfg!(feature = "mongodb"));
        assert_eq!(is_supported(DriverKind::Oracle), cfg!(feature = "oracle"));
        assert_eq!(
            Backend::for_driver(DriverKind::CockroachDb).ok(),
            Some(Backend::Postgres)
        );
    }
}
