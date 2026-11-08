use std::{error::Error as StdError, fmt, time::Duration};

use domain::DriverKind;
use sqlx::{error::DatabaseError, mysql::MySqlDatabaseError, postgres::PgDatabaseError};

use crate::sql::position::{byte_offset_of_char, mysql_error_offset};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DbError {
    UnsupportedDriver(DriverKind),
    InvalidConfig(String),
    AuthFailed {
        driver: &'static str,
    },
    HostNotFound {
        driver: &'static str,
    },
    ConnectionRefused {
        driver: &'static str,
    },
    HostUnreachable {
        driver: &'static str,
    },
    HandshakeClosed {
        driver: &'static str,
    },
    ConnectTimeout {
        driver: &'static str,
        seconds: u64,
    },
    Tls {
        driver: &'static str,
        detail: String,
    },
    InsecureAuth,
    PermissionDenied {
        driver: &'static str,
    },
    DatabaseLocked,
    Timeout {
        operation: &'static str,
        seconds: u64,
    },
    Syntax {
        message: String,
        position: Option<usize>,
    },
    Server {
        code: Option<String>,
        message: String,
        detail: Option<String>,
        hint: Option<String>,
        position: Option<usize>,
    },
    ReadOnlyBlocked {
        term: &'static str,
    },
    ReadOnlyStatement,
    ReadOnlyRejected(String),
    WrongDatabase {
        connected: String,
        requested: String,
    },
    EmptyQuery,
    NotFound(String),
    Cancelled,
    Closed,
    Other(String),
}

impl DbError {
    pub fn position(&self) -> Option<usize> {
        match self {
            Self::Syntax { position, .. } | Self::Server { position, .. } => *position,
            _ => None,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    pub fn is_connection_problem(&self) -> bool {
        matches!(
            self,
            Self::AuthFailed { .. }
                | Self::HostNotFound { .. }
                | Self::ConnectionRefused { .. }
                | Self::HostUnreachable { .. }
                | Self::HandshakeClosed { .. }
                | Self::ConnectTimeout { .. }
                | Self::Tls { .. }
                | Self::InsecureAuth
                | Self::Closed
        )
    }

    pub(crate) fn timeout(operation: &'static str, limit: Duration) -> Self {
        Self::Timeout {
            operation,
            seconds: limit.as_secs().max(1),
        }
    }

    pub(crate) fn connect(driver: DriverKind, error: &sqlx::Error) -> Self {
        let label = driver.name();
        if let sqlx::Error::Tls(detail) = error {
            return Self::Tls {
                driver: label,
                detail: detail.to_string(),
            };
        }
        classify_connect_message(driver, &error.to_string())
    }

    pub(crate) fn query(error: sqlx::Error, statement: &str, base: usize) -> Self {
        match error {
            sqlx::Error::Database(database) => from_database(database.as_ref(), statement, base),
            sqlx::Error::PoolTimedOut => Self::Timeout {
                operation: "Waiting for a free connection",
                seconds: 0,
            },
            sqlx::Error::PoolClosed | sqlx::Error::WorkerCrashed => Self::Closed,
            sqlx::Error::Io(io) => classify_io(&io.to_string()),
            other => Self::Other(other.to_string()),
        }
    }

    pub(crate) fn metadata(error: sqlx::Error) -> Self {
        Self::query(error, "", 0)
    }
}

fn classify_io(message: &str) -> DbError {
    let lower = message.to_ascii_lowercase();
    if contains_any(
        &lower,
        &[
            "connection reset",
            "broken pipe",
            "unexpected end of file",
            "os error 104",
            "os error 32",
        ],
    ) {
        DbError::Closed
    } else {
        DbError::Other(message.to_owned())
    }
}

fn from_database(error: &dyn DatabaseError, statement: &str, base: usize) -> DbError {
    if let Some(pg) = error.try_downcast_ref::<PgDatabaseError>() {
        return from_postgres(pg, statement, base);
    }
    if let Some(mysql) = error.try_downcast_ref::<MySqlDatabaseError>() {
        return from_mysql(mysql, statement, base);
    }
    from_sqlite(error)
}

fn from_postgres(error: &PgDatabaseError, statement: &str, base: usize) -> DbError {
    let position = match error.position() {
        Some(sqlx::postgres::PgErrorPosition::Original(chars)) => {
            Some(base + byte_offset_of_char(statement, chars))
        }
        _ => None,
    };
    let message = error.message().to_owned();
    match error.code() {
        "42601" => DbError::Syntax { message, position },
        "25006" => DbError::ReadOnlyRejected(message),
        "57014" => DbError::Cancelled,
        "28P01" | "28000" => DbError::AuthFailed {
            driver: DriverKind::Postgres.name(),
        },
        code => DbError::Server {
            code: Some(code.to_owned()),
            message,
            detail: error.detail().map(str::to_owned),
            hint: error.hint().map(str::to_owned),
            position,
        },
    }
}

fn from_mysql(error: &MySqlDatabaseError, statement: &str, base: usize) -> DbError {
    let message = error.message().to_owned();
    match error.number() {
        1064 | 1149 => DbError::Syntax {
            position: mysql_error_offset(statement, &message).map(|offset| base + offset),
            message,
        },
        1792 | 1290 | 1836 => DbError::ReadOnlyRejected(message),
        1317 => DbError::Cancelled,
        1045 => DbError::AuthFailed {
            driver: DriverKind::MySql.name(),
        },
        number => DbError::Server {
            code: Some(
                error
                    .code()
                    .map_or_else(|| number.to_string(), str::to_owned),
            ),
            message,
            detail: None,
            hint: None,
            position: None,
        },
    }
}

fn from_sqlite(error: &dyn DatabaseError) -> DbError {
    let message = error.message().to_owned();
    let code = error.code().map(|code| code.into_owned());
    let lower = message.to_ascii_lowercase();
    if lower.contains("readonly database") || lower.contains("query_only") {
        return DbError::ReadOnlyRejected(message);
    }
    if lower.contains("database is locked") || lower.contains("database table is locked") {
        return DbError::DatabaseLocked;
    }
    if lower.contains("interrupted") {
        return DbError::Cancelled;
    }
    if lower.contains("syntax error") || lower.starts_with("incomplete input") {
        return DbError::Syntax {
            message,
            position: None,
        };
    }
    DbError::Server {
        code,
        message,
        detail: None,
        hint: None,
        position: None,
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

pub(crate) fn classify_connect_message(driver: DriverKind, raw: &str) -> DbError {
    let raw = raw.trim();
    let lower = raw.to_ascii_lowercase();
    let label = driver.name();
    let mysql_like = matches!(driver, DriverKind::MySql | DriverKind::MariaDb);

    if mysql_like && (raw.contains("RSA auth backend disabled") || lower.contains("mysql-rsa")) {
        DbError::InsecureAuth
    } else if contains_any(
        &lower,
        &[
            "access denied for user",
            "password authentication failed",
            "authentication failed",
            "invalid password",
        ],
    ) {
        DbError::AuthFailed { driver: label }
    } else if contains_any(
        &lower,
        &[
            "failed to lookup address information",
            "name or service not known",
            "temporary failure in name resolution",
            "nodename nor servname provided",
            "could not translate host name",
            "no such host",
        ],
    ) {
        DbError::HostNotFound { driver: label }
    } else if contains_any(
        &lower,
        &["connection refused", "os error 111", "os error 61"],
    ) {
        DbError::ConnectionRefused { driver: label }
    } else if contains_any(&lower, &["timed out", "timeout", "deadline has elapsed"]) {
        DbError::ConnectTimeout {
            driver: label,
            seconds: 0,
        }
    } else if driver == DriverKind::Sqlite
        && contains_any(&lower, &["database is locked", "database table is locked"])
    {
        DbError::DatabaseLocked
    } else if contains_any(&lower, &["permission denied", "access is denied"]) {
        DbError::PermissionDenied { driver: label }
    } else if contains_any(&lower, &["certificate", "x509", "cert"])
        && contains_any(
            &lower,
            &["tls", "ssl", "verify", "invalid", "unknown issuer"],
        )
    {
        DbError::Tls {
            driver: label,
            detail: raw.to_owned(),
        }
    } else if contains_any(
        &lower,
        &[
            "bytes at eof",
            "unexpected end of file",
            "connection reset by peer",
            "os error 104",
            "broken pipe",
        ],
    ) {
        DbError::HandshakeClosed { driver: label }
    } else if contains_any(
        &lower,
        &[
            "no route to host",
            "os error 113",
            "network is unreachable",
            "os error 101",
        ],
    ) {
        DbError::HostUnreachable { driver: label }
    } else {
        DbError::Other(raw.to_owned())
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use i18n::{t, tf};
        match self {
            Self::UnsupportedDriver(DriverKind::Oracle) => f.write_str(t(
                "Oracle needs the Oracle Instant Client; build with --features oracle.",
            )),
            Self::UnsupportedDriver(driver) => f.write_str(&tf(
                "{} connections are not supported yet.",
                &[&driver.name()],
            )),
            Self::InvalidConfig(message) | Self::ReadOnlyRejected(message) | Self::Other(message) => {
                f.write_str(message)
            }
            Self::AuthFailed { driver } => f.write_str(&tf(
                "{} authentication failed. Check the username and password.",
                &[driver],
            )),
            Self::HostNotFound { driver } => f.write_str(&tf(
                "Could not resolve the {} host. Check the host name and network/DNS settings.",
                &[driver],
            )),
            Self::ConnectionRefused { driver } => f.write_str(&tf(
                "{} refused the connection. Check that the server is running and accepting this host/port.",
                &[driver],
            )),
            Self::HostUnreachable { driver } => f.write_str(&tf(
                "{} host is unreachable at the network level. Check routes, Docker bridge networks, VPN, and firewall.",
                &[driver],
            )),
            Self::HandshakeClosed { driver } => f.write_str(&tf(
                "{} closed the connection before the handshake. Check that the port reaches the real server (Docker port forwarding, SSH tunnel, proxy) and that the server is not rejecting this host.",
                &[driver],
            )),
            Self::ConnectTimeout { driver, seconds: 0 } => f.write_str(&tf(
                "{} connection timed out. Check the host, port, firewall, and VPN/network path.",
                &[driver],
            )),
            Self::ConnectTimeout { driver, seconds } => f.write_str(&tf(
                "{} connection timed out after {} seconds. Check the host, port, firewall, and VPN/network path.",
                &[driver, seconds],
            )),
            Self::Tls { driver, detail } => f.write_str(&tf(
                "{} TLS negotiation failed. Check the TLS mode and certificate paths. ({})",
                &[driver, detail],
            )),
            Self::InsecureAuth => f.write_str(t(
                "This MySQL/MariaDB server requires RSA password authentication over a non-TLS connection, which Cryo does not support. Enable TLS for this connection and try again.",
            )),
            Self::PermissionDenied { driver } => f.write_str(&tf(
                "{} connection failed because the target is not accessible with current permissions.",
                &[driver],
            )),
            Self::DatabaseLocked => f.write_str(t(
                "SQLite database is locked. Close other writers or retry after the active transaction finishes.",
            )),
            Self::Timeout { operation, seconds: 0 } => {
                f.write_str(&tf("{} timed out.", &[operation]))
            }
            Self::Timeout { operation, seconds } => f.write_str(&tf(
                "{} timed out after {} seconds.",
                &[operation, seconds],
            )),
            Self::Syntax { message, .. } => f.write_str(&tf("Syntax error: {}", &[message])),
            Self::Server {
                message,
                detail,
                hint,
                ..
            } => {
                f.write_str(message)?;
                if let Some(detail) = detail {
                    write!(f, "\n{}", tf("Detail: {}", &[detail]))?;
                }
                if let Some(hint) = hint {
                    write!(f, "\n{}", tf("Hint: {}", &[hint]))?;
                }
                Ok(())
            }
            Self::ReadOnlyBlocked { term } => f.write_str(&tf(
                "Blocked in read-only mode: `{}` is not allowed.",
                &[term],
            )),
            Self::ReadOnlyStatement => f.write_str(t(
                "Blocked: only statements that return rows can run in read-only mode.",
            )),
            Self::WrongDatabase {
                connected,
                requested,
            } => f.write_str(&tf(
                "Connected to database `{}`, not `{}`. Reconnect to switch databases.",
                &[connected, requested],
            )),
            Self::EmptyQuery => f.write_str(t("Query is empty.")),
            Self::NotFound(what) => f.write_str(&tf("{} was not found.", &[what])),
            Self::Cancelled => f.write_str(t("Query cancelled.")),
            Self::Closed => f.write_str(t("The connection was closed.")),
        }
    }
}

impl StdError for DbError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(driver: DriverKind, raw: &str) -> String {
        classify_connect_message(driver, raw).to_string()
    }

    #[test]
    fn connect_failures_become_actionable_messages() {
        assert_eq!(
            message(
                DriverKind::Postgres,
                "password authentication failed for user app"
            ),
            "PostgreSQL authentication failed. Check the username and password."
        );
        assert_eq!(
            message(
                DriverKind::MySql,
                "failed to lookup address information: Name or service not known"
            ),
            "Could not resolve the MySQL host. Check the host name and network/DNS settings."
        );
        assert_eq!(
            message(DriverKind::MariaDb, "Connection refused (os error 111)"),
            "MariaDB refused the connection. Check that the server is running and accepting this host/port."
        );
        assert_eq!(
            classify_connect_message(DriverKind::Sqlite, "database is locked"),
            DbError::DatabaseLocked
        );
        assert!(matches!(
            classify_connect_message(
                DriverKind::Postgres,
                "TLS error: invalid certificate: unknown issuer"
            ),
            DbError::Tls { .. }
        ));
        assert_eq!(
            classify_connect_message(DriverKind::CockroachDb, "No route to host (os error 113)"),
            DbError::HostUnreachable {
                driver: "CockroachDB"
            }
        );
    }

    #[test]
    fn mysql_rsa_failures_ask_for_tls() {
        assert_eq!(
            classify_connect_message(
                DriverKind::MySql,
                "configuration error: RSA auth backend disabled; enable feature `mysql-rsa` or use TLS."
            ),
            DbError::InsecureAuth
        );
        assert_eq!(
            classify_connect_message(DriverKind::Postgres, "RSA auth backend disabled"),
            DbError::Other(String::from("RSA auth backend disabled"))
        );
    }

    #[test]
    fn unknown_failures_keep_the_raw_message() {
        assert_eq!(
            message(DriverKind::Postgres, "  something odd  "),
            "something odd"
        );
    }

    #[test]
    fn read_only_errors_name_the_blocked_term() {
        assert_eq!(
            DbError::ReadOnlyBlocked { term: "dblink" }.to_string(),
            "Blocked in read-only mode: `dblink` is not allowed."
        );
        assert_eq!(
            DbError::Syntax {
                message: String::from("near \"FORM\""),
                position: Some(9)
            }
            .position(),
            Some(9)
        );
    }
}
