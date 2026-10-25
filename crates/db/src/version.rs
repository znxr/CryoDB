use std::{fmt, sync::Arc};

use domain::DriverKind;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServerVersion {
    pub product: DriverKind,
    pub version: Arc<str>,
    pub raw: Arc<str>,
}

impl fmt::Display for ServerVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.product.name(), self.version)
    }
}

fn leading_version(text: &str) -> &str {
    let text = text.trim().trim_start_matches(['v', 'V']);
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let version = text[..end].trim_end_matches('.');
    if version.is_empty() { text } else { version }
}

pub(crate) fn parse(driver: DriverKind, raw: &str) -> ServerVersion {
    let trimmed = raw.trim();
    let (product, version) =
        if let Some(rest) = trimmed.find("CockroachDB").map(|start| &trimmed[start..]) {
            let token = rest
                .split_whitespace()
                .find(|word| {
                    word.starts_with('v') && word[1..].starts_with(|c: char| c.is_ascii_digit())
                })
                .unwrap_or("");
            (DriverKind::CockroachDb, leading_version(token))
        } else if let Some(rest) = trimmed.strip_prefix("PostgreSQL ") {
            (DriverKind::Postgres, leading_version(rest))
        } else if trimmed.to_ascii_lowercase().contains("mariadb") {
            let version = trimmed.strip_prefix("5.5.5-").unwrap_or(trimmed);
            (DriverKind::MariaDb, leading_version(version))
        } else {
            let product = match driver {
                DriverKind::MariaDb => DriverKind::MySql,
                other => other,
            };
            (product, leading_version(trimmed))
        };
    ServerVersion {
        product,
        version: version.into(),
        raw: trimmed.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_versions_drop_the_build_details() {
        let parsed = parse(
            DriverKind::Postgres,
            "PostgreSQL 16.4 (Debian 16.4-1.pgdg120+1) on x86_64-pc-linux-gnu",
        );
        assert_eq!(parsed.to_string(), "PostgreSQL 16.4");
    }

    #[test]
    fn cockroach_is_detected_through_the_postgres_driver() {
        let parsed = parse(
            DriverKind::Postgres,
            "CockroachDB CCL v23.2.4 (x86_64-pc-linux-gnu, built 2024/04/05)",
        );
        assert_eq!(parsed.product, DriverKind::CockroachDb);
        assert_eq!(&*parsed.version, "23.2.4");
    }

    #[test]
    fn mysql_flavours_are_told_apart() {
        assert_eq!(parse(DriverKind::MySql, "8.4.2").to_string(), "MySQL 8.4.2");
        assert_eq!(
            parse(DriverKind::MySql, "10.11.6-MariaDB-0+deb12u1").to_string(),
            "MariaDB 10.11.6"
        );
        assert_eq!(
            parse(DriverKind::MariaDb, "8.0.36-0ubuntu0.22.04.1").product,
            DriverKind::MySql
        );
    }

    #[test]
    fn sqlite_versions_pass_through() {
        assert_eq!(
            parse(DriverKind::Sqlite, "3.46.0").to_string(),
            "SQLite 3.46.0"
        );
    }
}
