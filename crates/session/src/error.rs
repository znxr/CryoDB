use i18n::t;
use std::{error::Error, fmt};

use db::DbError;
use domain::ConnectionId;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SessionError {
    UnknownConnection(ConnectionId),
    NotConnected(ConnectionId),
    Unsupported(String),
    Db(DbError),
    Storage(String),
    Cancelled,
    Closed,
}

impl SessionError {
    pub fn db(&self) -> Option<&DbError> {
        match self {
            Self::Db(error) => Some(error),
            _ => None,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        match self {
            Self::Cancelled => true,
            Self::Db(error) => error.is_cancelled(),
            _ => false,
        }
    }

    pub fn position(&self) -> Option<usize> {
        self.db().and_then(DbError::position)
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownConnection(_) => f.write_str(t("The connection no longer exists.")),
            Self::NotConnected(_) => f.write_str(t("The connection is not open. Connect first.")),
            Self::Unsupported(message) | Self::Storage(message) => f.write_str(message),
            Self::Db(error) => fmt::Display::fmt(error, f),
            Self::Cancelled => f.write_str(t("Cancelled.")),
            Self::Closed => f.write_str(t("Cryo is shutting down.")),
        }
    }
}

impl Error for SessionError {}

impl From<DbError> for SessionError {
    fn from(error: DbError) -> Self {
        if error.is_cancelled() {
            Self::Cancelled
        } else {
            Self::Db(error)
        }
    }
}

impl From<storage::StorageError> for SessionError {
    fn from(error: storage::StorageError) -> Self {
        Self::Storage(error.to_string())
    }
}

impl From<storage::SecretError> for SessionError {
    fn from(error: storage::SecretError) -> Self {
        Self::Storage(error.to_string())
    }
}
