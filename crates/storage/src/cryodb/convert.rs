use crate::ai_config::providers;
use crate::connection::{StoredConnection, drivers, environments};
use crate::history::HistoryStatus;

use super::legacy::LegacyConnection;

pub(crate) fn driver_slug(driver: &str) -> Option<&'static str> {
    match driver.trim().to_ascii_lowercase().as_str() {
        "mysql" => Some(drivers::MYSQL),
        "mariadb" => Some(drivers::MARIADB),
        "sqlite" => Some(drivers::SQLITE),
        "postgresql" | "postgres" => Some(drivers::POSTGRES),
        _ => None,
    }
}

pub(crate) fn ssl_mode(tls_mode: &str) -> &'static str {
    match tls_mode {
        "Disabled" => "disable",
        "Require" => "require",
        "VerifyCa" => "verify-ca",
        "VerifyFull" => "verify-full",
        _ => "prefer",
    }
}

pub(crate) fn environment(tags: &[String], host: &str, file_based: bool) -> &'static str {
    let tagged = |names: &[&str]| {
        tags.iter().any(|tag| {
            names
                .iter()
                .any(|name| tag.trim().eq_ignore_ascii_case(name))
        })
    };
    if tagged(&["prod", "production", "live"]) {
        environments::PRODUCTION
    } else if tagged(&["staging", "stage", "qa"]) {
        environments::STAGING
    } else if tagged(&["local"]) || file_based || is_loopback(host) {
        environments::LOCAL
    } else {
        environments::DEVELOPMENT
    }
}

fn is_loopback(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    host == "localhost" || host == "::1" || host.starts_with("127.")
}

pub(crate) fn connection(legacy: &LegacyConnection) -> Option<StoredConnection> {
    let driver = driver_slug(&legacy.driver)?;
    let mut connection = StoredConnection::new(legacy.profile_label(), driver);
    connection.tags = legacy.tags.clone();
    if legacy.is_sqlite() {
        connection.file = legacy.sqlite_path.clone();
    } else {
        connection.host = legacy.host.clone();
        connection.port = legacy.port.parse().ok();
        connection.user = legacy.username.clone();
        connection.database = legacy.database.clone();
        connection.ssl.mode = ssl_mode(&legacy.tls_mode).into();
        connection.ssl.ca = legacy.tls_ca_cert_path.clone();
        connection.ssl.cert = legacy.tls_client_cert_path.clone();
        connection.ssl.key = legacy.tls_client_key_path.clone();
    }
    connection.environment = environment(&legacy.tags, &legacy.host, legacy.is_sqlite()).into();
    Some(connection)
}

pub(crate) fn ai_provider_slug(provider: &str) -> &'static str {
    match provider.trim() {
        "Anthropic" => providers::ANTHROPIC,
        "Ollama" => providers::OLLAMA,
        "LocalCli" => providers::LOCAL_CLI,
        "Custom" => providers::CUSTOM,
        _ => providers::OPENAI,
    }
}

pub(crate) fn history_status(status: &str) -> HistoryStatus {
    match status.trim().to_ascii_lowercase().as_str() {
        "ok" | "success" => HistoryStatus::Success,
        "cancelled" | "canceled" => HistoryStatus::Cancelled,
        _ => HistoryStatus::Failed,
    }
}

pub(crate) fn query_name(statement: &str, index: usize) -> String {
    let line = statement
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches("--")
                .trim_start_matches("/*")
                .trim_end_matches("*/")
                .trim()
        })
        .find(|line| !line.is_empty());
    match line {
        Some(line) if line.chars().count() > 60 => {
            let mut name: String = line.chars().take(57).collect();
            name.push_str("...");
            name
        }
        Some(line) => line.to_string(),
        None => format!("CryoDB query {}", index + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_drivers_and_tls_modes() {
        assert_eq!(driver_slug("postgresql"), Some("postgres"));
        assert_eq!(driver_slug("MariaDB"), Some("mariadb"));
        assert_eq!(driver_slug("oracle"), None);
        assert_eq!(ssl_mode("VerifyFull"), "verify-full");
        assert_eq!(ssl_mode("unknown"), "prefer");
    }

    #[test]
    fn infers_environment_from_tags_and_host() {
        assert_eq!(
            environment(&["Prod".into()], "10.0.0.1", false),
            "production"
        );
        assert_eq!(environment(&[], "127.0.0.1", false), "local");
        assert_eq!(environment(&[], "db.internal", false), "development");
        assert_eq!(environment(&[], "", true), "local");
    }

    #[test]
    fn names_queries_from_first_meaningful_line() {
        assert_eq!(
            query_name("\n-- monthly revenue\nselect 1", 0),
            "monthly revenue"
        );
        assert_eq!(query_name("   ", 2), "CryoDB query 3");
        assert_eq!(query_name(&"x".repeat(80), 0).chars().count(), 60);
    }
}
