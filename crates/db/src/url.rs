use std::path::PathBuf;

use domain::DriverKind;

use crate::{
    error::DbError,
    params::{ConnectParams, SslMode},
};

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let decoded = (bytes[index] == b'%')
            .then(|| raw.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match decoded {
            Some(byte) => {
                output.push(byte);
                index += 3;
            }
            None => {
                output.push(if bytes[index] == b'+' {
                    b' '
                } else {
                    bytes[index]
                });
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn driver_for(scheme: &str) -> Option<DriverKind> {
    match scheme.to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" | "pg" => Some(DriverKind::Postgres),
        "cockroach" | "cockroachdb" | "crdb" => Some(DriverKind::CockroachDb),
        "mysql" => Some(DriverKind::MySql),
        "mariadb" => Some(DriverKind::MariaDb),
        "sqlite" | "sqlite3" | "file" => Some(DriverKind::Sqlite),
        _ => None,
    }
}

fn ssl_mode(value: &str) -> Option<SslMode> {
    match value.to_ascii_lowercase().replace('_', "-").as_str() {
        "disable" | "disabled" | "false" => Some(SslMode::Disable),
        "prefer" | "preferred" | "allow" => Some(SslMode::Prefer),
        "require" | "required" | "true" => Some(SslMode::Require),
        "verify-ca" => Some(SslMode::VerifyCa),
        "verify-full" | "verify-identity" => Some(SslMode::VerifyFull),
        _ => None,
    }
}

impl ConnectParams {
    pub fn from_url(url: &str) -> Result<Self, DbError> {
        let invalid = || DbError::InvalidConfig(format!("Unrecognised connection URL: {url}"));
        let (scheme, rest) = url.trim().split_once(':').ok_or_else(invalid)?;
        let driver = driver_for(scheme).ok_or_else(invalid)?;
        if driver == DriverKind::Sqlite {
            let path = rest.strip_prefix("//").unwrap_or(rest);
            let path = path.split('?').next().unwrap_or(path);
            return Ok(Self::sqlite(PathBuf::from(percent_decode(path))));
        }
        let rest = rest.strip_prefix("//").ok_or_else(invalid)?;
        let (location, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, database) = location.split_once('/').unwrap_or((location, ""));
        let (credentials, host) = authority.rsplit_once('@').unwrap_or(("", authority));
        let mut params = Self::new(driver);
        if !credentials.is_empty() {
            let (user, password) = credentials.split_once(':').unwrap_or((credentials, ""));
            params.user = Some(percent_decode(user)).filter(|user| !user.is_empty());
            params.password =
                Some(percent_decode(password)).filter(|password| !password.is_empty());
        }
        let (hostname, port) = match host.strip_prefix('[') {
            Some(bracketed) => {
                let (name, tail) = bracketed.split_once(']').ok_or_else(invalid)?;
                (name, tail.strip_prefix(':'))
            }
            None => match host.rsplit_once(':') {
                Some((name, port)) => (name, Some(port)),
                None => (host, None),
            },
        };
        let port = port
            .map(|port| {
                port.parse::<u16>().map_err(|_| {
                    DbError::InvalidConfig(String::from(
                        "Port must be a number between 1 and 65535.",
                    ))
                })
            })
            .transpose()?;
        if !hostname.is_empty() {
            params.host = percent_decode(hostname);
        }
        params.port = port;
        params.database = Some(percent_decode(database)).filter(|name| !name.is_empty());
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let value = percent_decode(value);
            match key.to_ascii_lowercase().as_str() {
                "sslmode" | "ssl-mode" | "ssl_mode" => {
                    params.ssl_mode = ssl_mode(&value).ok_or_else(invalid)?;
                }
                "sslrootcert" | "ssl-ca" => params.ssl_ca = Some(PathBuf::from(value)),
                "sslcert" | "ssl-cert" => params.ssl_cert = Some(PathBuf::from(value)),
                "sslkey" | "ssl-key" => params.ssl_key = Some(PathBuf::from(value)),
                "application_name" => params.application_name = Some(value),
                "connect_timeout" => {
                    if let Ok(seconds) = value.parse::<u64>() {
                        params.connect_timeout = std::time::Duration::from_secs(seconds);
                    }
                }
                "read_only" | "readonly" => {
                    params.read_only = matches!(value.as_str(), "1" | "true" | "on" | "yes");
                }
                _ => params.options.push((percent_decode(key), value)),
            }
        }
        Ok(params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_urls_fill_every_field() {
        let params = ConnectParams::from_url(
            "postgresql://app%40corp:s%3Acret@db.internal:6432/core?sslmode=verify-full&sslrootcert=/ca.pem&search_path=app",
        )
        .unwrap_or_else(|_| ConnectParams::new(DriverKind::Postgres));
        assert_eq!(params.driver, DriverKind::Postgres);
        assert_eq!(params.user.as_deref(), Some("app@corp"));
        assert_eq!(params.password.as_deref(), Some("s:cret"));
        assert_eq!(params.host, "db.internal");
        assert_eq!(params.port, Some(6432));
        assert_eq!(params.database.as_deref(), Some("core"));
        assert_eq!(params.ssl_mode, SslMode::VerifyFull);
        assert_eq!(params.ssl_ca, Some(PathBuf::from("/ca.pem")));
        assert_eq!(
            params.options,
            [(String::from("search_path"), String::from("app"))]
        );
    }

    #[test]
    fn mysql_and_sqlite_urls_are_understood() {
        let mysql = ConnectParams::from_url("mariadb://root@127.0.0.1/shop").ok();
        assert_eq!(mysql.as_ref().map(|p| p.driver), Some(DriverKind::MariaDb));
        assert_eq!(mysql.as_ref().and_then(|p| p.port), None);
        assert_eq!(mysql.as_ref().map(|p| p.password.is_none()), Some(true));
        let sqlite = ConnectParams::from_url("sqlite:///tmp/x.db").ok();
        assert_eq!(
            sqlite.and_then(|p| p.file),
            Some(PathBuf::from("/tmp/x.db"))
        );
        let ipv6 = ConnectParams::from_url("postgres://[::1]:5433/db").ok();
        assert_eq!(ipv6.as_ref().map(|p| p.host.as_str()), Some("::1"));
        assert_eq!(ipv6.and_then(|p| p.port), Some(5433));
    }

    #[test]
    fn unknown_schemes_and_bad_ports_are_rejected() {
        assert!(ConnectParams::from_url("mongodb://x").is_err());
        assert!(ConnectParams::from_url("postgres://h:99999/db").is_err());
    }
}
