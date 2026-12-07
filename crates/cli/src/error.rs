use std::fmt;

use db::DbError;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Kind {
    General,
    Connection,
    Query,
    Usage,
    Timeout,
    NotFound,
}

impl Kind {
    pub const fn code(self) -> i32 {
        match self {
            Self::General => 1,
            Self::Connection => 2,
            Self::Query => 3,
            Self::Usage => 4,
            Self::Timeout => 6,
            Self::NotFound => 7,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Connection => "connection",
            Self::Query => "query",
            Self::Usage => "usage",
            Self::Timeout => "timeout",
            Self::NotFound => "not_found",
        }
    }
}

#[derive(Debug)]
pub struct CliError {
    pub kind: Kind,
    pub message: String,
    pub hint: Option<String>,
}

impl CliError {
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            hint: None,
        }
    }

    pub fn shown(kind: Kind) -> Self {
        Self::new(kind, String::new())
    }

    pub fn is_shown(&self) -> bool {
        self.message.is_empty()
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::new(Kind::Usage, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(Kind::NotFound, message)
    }

    pub fn general(message: impl Into<String>) -> Self {
        Self::new(Kind::General, message)
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn connect(error: DbError) -> Self {
        let kind = match error {
            DbError::ConnectTimeout { .. } | DbError::Timeout { .. } => Kind::Timeout,
            _ => Kind::Connection,
        };
        let hint = match &error {
            DbError::AuthFailed { .. } => Some(
                "Check the user and password. Saved passwords come from the system keyring; \
                 CRYO_PASSWORD is used when none is saved.",
            ),
            DbError::ConnectionRefused { .. } | DbError::HostUnreachable { .. } => {
                Some("Is the server running and reachable from this machine?")
            }
            DbError::HostNotFound { .. } => Some("Check the host name."),
            _ => None,
        };
        let mut cli = Self::new(kind, error.to_string());
        cli.hint = hint.map(str::to_string);
        cli
    }

    pub fn query(error: &DbError) -> Self {
        let kind = match error {
            DbError::Timeout { .. } => Kind::Timeout,
            error if error.is_connection_problem() => Kind::Connection,
            _ => Kind::Query,
        };
        let hint = match error {
            DbError::Server { hint, .. } => hint.clone(),
            DbError::ReadOnlyBlocked { .. }
            | DbError::ReadOnlyStatement
            | DbError::ReadOnlyRejected(_) => Some(String::from(
                "The connection is read-only. Leave out --read-only or turn off read-only on the \
                 saved connection to change data.",
            )),
            _ => None,
        };
        Self {
            kind,
            message: error.to_string(),
            hint,
        }
    }

    pub fn timeout(seconds: u64) -> Self {
        Self::new(
            Kind::Timeout,
            format!("Gave up after {seconds} seconds. The statement was cancelled."),
        )
        .with_hint("Raise --timeout, or narrow the query.")
    }

    pub fn json(&self) -> serde_json::Value {
        let mut error = serde_json::json!({
            "kind": self.kind.name(),
            "message": self.message,
        });
        if let Some(hint) = &self.hint {
            error["hint"] = serde_json::Value::from(hint.as_str());
        }
        error
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::not_found(error.to_string()),
            _ => Self::general(error.to_string()),
        }
    }
}
