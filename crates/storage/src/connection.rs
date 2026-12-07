use serde::{Deserialize, Serialize};

pub mod drivers {
    pub const POSTGRES: &str = "postgres";
    pub const MYSQL: &str = "mysql";
    pub const MARIADB: &str = "mariadb";
    pub const SQLITE: &str = "sqlite";
    pub const SQL_SERVER: &str = "sqlserver";
    pub const ORACLE: &str = "oracle";
    pub const COCKROACH: &str = "cockroach";
    pub const CLICKHOUSE: &str = "clickhouse";
    pub const DUCKDB: &str = "duckdb";
    pub const MONGODB: &str = "mongodb";
    pub const REDIS: &str = "redis";
    pub const CASSANDRA: &str = "cassandra";
    pub const ELASTICSEARCH: &str = "elasticsearch";

    pub const ALL: [&str; 13] = [
        POSTGRES,
        MYSQL,
        MARIADB,
        SQLITE,
        SQL_SERVER,
        ORACLE,
        COCKROACH,
        CLICKHOUSE,
        DUCKDB,
        MONGODB,
        REDIS,
        CASSANDRA,
        ELASTICSEARCH,
    ];

    pub fn default_port(driver: &str) -> Option<u16> {
        match driver {
            POSTGRES => Some(5432),
            MYSQL | MARIADB => Some(3306),
            SQL_SERVER => Some(1433),
            ORACLE => Some(1521),
            COCKROACH => Some(26257),
            CLICKHOUSE => Some(8123),
            MONGODB => Some(27017),
            REDIS => Some(6379),
            CASSANDRA => Some(9042),
            ELASTICSEARCH => Some(9200),
            _ => None,
        }
    }

    pub fn is_file_based(driver: &str) -> bool {
        matches!(driver, SQLITE | DUCKDB)
    }
}

pub mod environments {
    pub const PRODUCTION: &str = "production";
    pub const STAGING: &str = "staging";
    pub const DEVELOPMENT: &str = "development";
    pub const LOCAL: &str = "local";

    pub const ALL: [&str; 4] = [PRODUCTION, STAGING, DEVELOPMENT, LOCAL];
}

fn yes() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_auth_method() -> String {
    "password".into()
}

fn default_environment() -> String {
    environments::DEVELOPMENT.into()
}

fn default_ssl_mode() -> String {
    "prefer".into()
}

fn default_ssh_port() -> u16 {
    22
}

fn default_ssh_auth() -> String {
    "key".into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SslConfig {
    #[serde(default = "default_ssl_mode")]
    pub mode: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ca: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cert: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_min: Option<String>,
}

impl Default for SslConfig {
    fn default() -> Self {
        Self {
            mode: default_ssl_mode(),
            ca: String::new(),
            cert: String::new(),
            key: String::new(),
            tls_min: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
    #[serde(default = "default_ssh_auth")]
    pub auth: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump_host: Option<String>,
}

impl Default for SshConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: default_ssh_port(),
            user: String::new(),
            auth: default_ssh_auth(),
            key_path: String::new(),
            jump_host: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionOptions {
    #[serde(default = "yes")]
    pub auto_commit: bool,
    #[serde(default = "yes")]
    pub confirm_destructive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keepalive_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_sql: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_command: Option<String>,
}

impl Default for ConnectionOptions {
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredConnection {
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub name: String,
    pub driver: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub database: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub socket: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default = "default_auth_method")]
    pub auth_method: String,
    #[serde(default = "default_environment")]
    pub environment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<i64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only: bool,
    #[serde(default)]
    pub ssl: SslConfig,
    #[serde(default)]
    pub ssh: SshConfig,
    #[serde(default)]
    pub options: ConnectionOptions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<(String, String)>,
}

impl StoredConnection {
    pub fn new(name: impl Into<String>, driver: impl Into<String>) -> Self {
        Self {
            id: 0,
            name: name.into(),
            driver: driver.into(),
            host: String::new(),
            port: None,
            user: String::new(),
            database: String::new(),
            file: String::new(),
            socket: String::new(),
            url: String::new(),
            auth_method: default_auth_method(),
            environment: default_environment(),
            color: None,
            group: None,
            tags: Vec::new(),
            favorite: false,
            last_used: None,
            read_only: false,
            ssl: SslConfig::default(),
            ssh: SshConfig::default(),
            options: ConnectionOptions::default(),
            params: Vec::new(),
        }
    }

    pub fn effective_port(&self) -> Option<u16> {
        self.port.or_else(|| drivers::default_port(&self.driver))
    }

    pub fn is_file_based(&self) -> bool {
        drivers::is_file_based(&self.driver)
    }

    pub fn display_label(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_string();
        }
        if self.is_file_based() {
            return std::path::Path::new(self.file.trim())
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
                .unwrap_or_else(|| self.file.trim().to_string());
        }
        match (self.database.trim(), self.host.trim()) {
            ("", host) => host.to_string(),
            (database, host) => format!("{database}@{host}"),
        }
    }

    pub fn identity(&self) -> String {
        let driver = self.driver.trim().to_ascii_lowercase();
        if self.is_file_based() {
            return format!("{driver}|{}", self.file.trim());
        }
        if !self.url.trim().is_empty() {
            return format!("{driver}|{}", self.url.trim());
        }
        format!(
            "{driver}|{}|{}|{}|{}|{}",
            self.host.trim().to_ascii_lowercase(),
            self.effective_port()
                .map(|port| port.to_string())
                .unwrap_or_default(),
            self.user.trim().to_ascii_lowercase(),
            self.database.trim().to_ascii_lowercase(),
            self.socket.trim(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_json_fills_defaults() {
        let connection: StoredConnection =
            serde_json::from_str(r#"{"id": 3, "driver": "postgres", "host": "db"}"#).unwrap();
        assert_eq!(connection.auth_method, "password");
        assert_eq!(connection.environment, "development");
        assert_eq!(connection.ssl.mode, "prefer");
        assert_eq!(connection.ssh.port, 22);
        assert!(connection.options.auto_commit);
        assert_eq!(connection.effective_port(), Some(5432));
    }

    #[test]
    fn serialization_omits_empty_fields_and_roundtrips() {
        let mut connection = StoredConnection::new("Local", drivers::SQLITE);
        connection.file = "/data/app.db".into();
        connection.params = vec![("mode".into(), "ro".into())];
        let json = serde_json::to_value(&connection).unwrap();
        assert!(json.get("host").is_none());
        assert!(json.get("favorite").is_none());
        assert_eq!(json["params"][0][1], "ro");
        let back: StoredConnection = serde_json::from_value(json).unwrap();
        assert_eq!(back, connection);
    }

    #[test]
    fn identity_uses_default_port_and_is_case_insensitive() {
        let mut left = StoredConnection::new("a", drivers::MYSQL);
        left.host = "DB.local".into();
        left.user = "root".into();
        let mut right = left.clone();
        right.host = "db.local".into();
        right.port = Some(3306);
        right.name = "b".into();
        assert_eq!(left.identity(), right.identity());
        right.driver = drivers::MARIADB.into();
        assert_ne!(left.identity(), right.identity());
    }

    #[test]
    fn display_label_prefers_name_then_endpoint() {
        let mut connection = StoredConnection::new("", drivers::POSTGRES);
        connection.host = "h".into();
        connection.database = "app".into();
        assert_eq!(connection.display_label(), "app@h");
        let mut file = StoredConnection::new("", drivers::DUCKDB);
        file.file = "/x/warehouse.duckdb".into();
        assert_eq!(file.display_label(), "warehouse.duckdb");
    }
}
