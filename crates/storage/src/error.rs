use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::secrets::SecretError;

#[derive(Debug)]
pub enum StorageError {
    NoConfigDir,
    Io { path: PathBuf, source: io::Error },
    Encode { path: PathBuf, message: String },
    Secret(SecretError),
}

impl StorageError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub(crate) fn encode(path: impl Into<PathBuf>, message: impl fmt::Display) -> Self {
        Self::Encode {
            path: path.into(),
            message: message.to_string(),
        }
    }
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoConfigDir => {
                f.write_str("could not determine the Cryo configuration directory")
            }
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Encode { path, message } => {
                write!(f, "could not encode {}: {message}", path.display())
            }
            Self::Secret(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for StorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Secret(error) => Some(error),
            _ => None,
        }
    }
}

impl From<SecretError> for StorageError {
    fn from(error: SecretError) -> Self {
        Self::Secret(error)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadIssueKind {
    Unreadable { message: String },
    Corrupt { message: String },
    UnsupportedVersion { found: u64, supported: u32 },
    PartiallyRecovered { skipped: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadIssue {
    pub path: PathBuf,
    pub kind: LoadIssueKind,
    pub backup: Option<PathBuf>,
}

impl fmt::Display for LoadIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display();
        match &self.kind {
            LoadIssueKind::Unreadable { message } => write!(f, "could not read {path}: {message}")?,
            LoadIssueKind::Corrupt { message } => {
                write!(f, "{path} is corrupt and was reset to defaults: {message}")?
            }
            LoadIssueKind::UnsupportedVersion { found, supported } => write!(
                f,
                "{path} was written by a newer Cryo (format {found}, supported {supported}) and was reset to defaults"
            )?,
            LoadIssueKind::PartiallyRecovered { skipped } => {
                write!(f, "{path}: skipped {skipped} unreadable entries")?
            }
        }
        if let Some(backup) = &self.backup {
            write!(f, " (original kept at {})", backup.display())?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loaded<T> {
    pub value: T,
    pub issue: Option<LoadIssue>,
}

impl<T> Loaded<T> {
    pub(crate) fn clean(value: T) -> Self {
        Self { value, issue: None }
    }

    pub fn into_value(self) -> T {
        self.value
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Loaded<U> {
        Loaded {
            value: f(self.value),
            issue: self.issue,
        }
    }
}
