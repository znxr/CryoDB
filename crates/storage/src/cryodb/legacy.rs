use std::path::PathBuf;

use serde::Deserialize;

pub(crate) const CONNECTIONS_FILE: &str = "favorites.toml";
pub(crate) const SETTINGS_FILE: &str = "settings.toml";
pub(crate) const HISTORY_FILE: &str = "cli-history.jsonl";
pub(crate) const CONNECTION_SERVICE: &str = "dev.znxr.cryodb.connection";
pub(crate) const LEGACY_CONNECTION_SERVICE: &str = "dev.znxr.cryosql.connection";
pub(crate) const SETTINGS_SERVICE: &str = "dev.znxr.cryodb.settings";
pub(crate) const LEGACY_SETTINGS_SERVICE: &str = "dev.znxr.cryosql.settings";
pub(crate) const AI_KEY_ACCOUNT: &str = "ai_api_key";

fn default_driver() -> String {
    "mysql".into()
}

fn default_tls_mode() -> String {
    "Prefer".into()
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct LegacyStore {
    #[serde(default)]
    pub(crate) profiles: Vec<toml::Value>,
    #[serde(default)]
    pub(crate) favorites: Vec<toml::Value>,
    #[serde(default)]
    pub(crate) recents: Vec<toml::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct LegacyConnection {
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default = "default_driver")]
    pub(crate) driver: String,
    #[serde(default)]
    pub(crate) sqlite_path: String,
    #[serde(default)]
    pub(crate) host: String,
    #[serde(default)]
    pub(crate) port: String,
    #[serde(default)]
    pub(crate) database: String,
    #[serde(default)]
    pub(crate) username: String,
    #[serde(default)]
    pub(crate) password: String,
    #[serde(default = "default_tls_mode")]
    pub(crate) tls_mode: String,
    #[serde(default)]
    pub(crate) tls_ca_cert_path: String,
    #[serde(default)]
    pub(crate) tls_client_cert_path: String,
    #[serde(default)]
    pub(crate) tls_client_key_path: String,
    #[serde(default)]
    pub(crate) tags: Vec<String>,
}

fn default_port(driver: &str) -> &'static str {
    if driver == "postgresql" {
        "5432"
    } else {
        "3306"
    }
}

fn canonical_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    std::fs::canonicalize(trimmed)
        .unwrap_or_else(|_| PathBuf::from(trimmed))
        .display()
        .to_string()
}

impl LegacyConnection {
    pub(crate) fn is_sqlite(&self) -> bool {
        self.driver == "sqlite"
    }

    pub(crate) fn normalized(mut self) -> Self {
        self.name = self.name.trim().to_string();
        if self.is_sqlite() {
            self.sqlite_path = canonical_path(&self.sqlite_path);
            self.host.clear();
            self.port.clear();
            self.database.clear();
            self.username.clear();
            self.password.clear();
            return self;
        }
        self.sqlite_path.clear();
        self.host = self.host.trim().to_string();
        self.port = match self.port.trim() {
            "" => default_port(&self.driver).to_string(),
            port => port.to_string(),
        };
        self.database = self.database.trim().to_string();
        self.username = self.username.trim().to_string();
        self.password = self.password.trim().to_string();
        self.tls_ca_cert_path = self.tls_ca_cert_path.trim().to_string();
        self.tls_client_cert_path = self.tls_client_cert_path.trim().to_string();
        self.tls_client_key_path = self.tls_client_key_path.trim().to_string();
        self
    }

    pub(crate) fn is_valid(&self) -> bool {
        if self.is_sqlite() {
            !self.sqlite_path.is_empty()
        } else {
            !self.host.is_empty() && !self.username.is_empty()
        }
    }

    pub(crate) fn tls_storage_key(&self) -> &'static str {
        match self.tls_mode.as_str() {
            "Disabled" => "disabled",
            "Require" => "require",
            "VerifyCa" => "verify_ca",
            "VerifyFull" => "verify_full",
            _ => "prefer",
        }
    }

    pub(crate) fn secret_accounts(&self) -> Vec<String> {
        if self.is_sqlite() {
            let canonical = format!("sqlite|{}", self.sqlite_path);
            let lowered = format!("sqlite|{}", self.sqlite_path.to_ascii_lowercase());
            return if lowered == canonical {
                vec![canonical]
            } else {
                vec![canonical, lowered]
            };
        }
        vec![format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.driver,
            self.host.to_ascii_lowercase(),
            self.port,
            self.database.to_ascii_lowercase(),
            self.username.to_ascii_lowercase(),
            self.tls_storage_key(),
            self.tls_ca_cert_path.to_ascii_lowercase(),
            self.tls_client_cert_path.to_ascii_lowercase(),
            self.tls_client_key_path.to_ascii_lowercase(),
        )]
    }

    pub(crate) fn display_label(&self) -> String {
        if self.is_sqlite() {
            return std::path::Path::new(&self.sqlite_path)
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| self.sqlite_path.clone());
        }
        if self.database.is_empty() {
            self.host.clone()
        } else {
            format!("{}@{}", self.database, self.host)
        }
    }

    pub(crate) fn profile_label(&self) -> String {
        if self.name.is_empty() {
            self.display_label()
        } else {
            self.name.clone()
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct LegacyHistoryRecord {
    #[serde(default)]
    pub(crate) timestamp: String,
    #[serde(default)]
    pub(crate) connection: String,
    #[serde(default)]
    pub(crate) status: String,
    #[serde(default)]
    pub(crate) sql: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mysql() -> LegacyConnection {
        toml::from_str(
            r#"
driver = "mysql"
host = " DB.example.com "
port = ""
database = "App"
username = "Root"
password = " secret "
"#,
        )
        .unwrap()
    }

    #[test]
    fn normalization_matches_cryodb_rules() {
        let connection = mysql().normalized();
        assert_eq!(connection.port, "3306");
        assert_eq!(connection.host, "DB.example.com");
        assert_eq!(connection.password, "secret");
        assert!(connection.is_valid());
        assert_eq!(connection.display_label(), "App@DB.example.com");
    }

    #[test]
    fn secret_account_matches_cryodb_lookup_key() {
        let connection = mysql().normalized();
        assert_eq!(
            connection.secret_accounts(),
            vec!["mysql|db.example.com|3306|app|root|prefer|||".to_string()]
        );
    }
}
