use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

pub const SECRET_SERVICE: &str = "cryo";

pub fn service_for_dir(dir: &std::path::Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in dir.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{SECRET_SERVICE}-{hash:016x}")
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SecretKey {
    Connection(u32),
    Ssh(u32),
    Ai(String),
}

impl SecretKey {
    pub fn account(&self) -> String {
        match self {
            Self::Connection(id) => format!("connection:{id}"),
            Self::Ssh(id) => format!("ssh:{id}"),
            Self::Ai(provider) => format!("ai:{}", provider.trim().to_ascii_lowercase()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretError {
    Unavailable(String),
    Rejected(String),
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(reason) => write!(
                f,
                "the system keyring is unavailable ({reason}); secrets are kept in memory for this session only"
            ),
            Self::Rejected(reason) => write!(f, "the system keyring rejected the secret: {reason}"),
        }
    }
}

impl std::error::Error for SecretError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretLocation {
    Keyring,
    Session { reason: String },
}

pub trait SecretBackend: Send + Sync {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, SecretError>;
    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError>;
    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError>;
}

#[derive(Default, Debug, Clone, Copy)]
pub struct KeyringBackend;

impl KeyringBackend {
    fn entry(service: &str, account: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(service, account).map_err(map_keyring_error)
    }
}

fn map_keyring_error(error: keyring::Error) -> SecretError {
    match error {
        keyring::Error::PlatformFailure(_) | keyring::Error::NoStorageAccess(_) => {
            SecretError::Unavailable(error.to_string())
        }
        other => SecretError::Rejected(other.to_string()),
    }
}

impl SecretBackend for KeyringBackend {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, SecretError> {
        match Self::entry(service, account)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(map_keyring_error(error)),
        }
    }

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
        Self::entry(service, account)?
            .set_password(secret)
            .map_err(map_keyring_error)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
        match Self::entry(service, account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(map_keyring_error(error)),
        }
    }
}

#[derive(Default, Debug)]
pub struct MemoryBackend {
    entries: Mutex<HashMap<(String, String), String>>,
}

impl MemoryBackend {
    fn entries(&self) -> MutexGuard<'_, HashMap<(String, String), String>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn key(service: &str, account: &str) -> (String, String) {
        (service.to_string(), account.to_string())
    }
}

impl SecretBackend for MemoryBackend {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, SecretError> {
        Ok(self.entries().get(&Self::key(service, account)).cloned())
    }

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
        self.entries()
            .insert(Self::key(service, account), secret.to_string());
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
        self.entries().remove(&Self::key(service, account));
        Ok(())
    }
}

pub(crate) struct Secrets {
    service: String,
    backend: Arc<dyn SecretBackend>,
    session: MemoryBackend,
    degraded: Mutex<Option<String>>,
}

impl Secrets {
    pub(crate) fn new(backend: Arc<dyn SecretBackend>) -> Self {
        Self::with_service(SECRET_SERVICE, backend)
    }

    pub(crate) fn with_service(service: &str, backend: Arc<dyn SecretBackend>) -> Self {
        Self {
            service: service.to_string(),
            backend,
            session: MemoryBackend::default(),
            degraded: Mutex::new(None),
        }
    }

    pub(crate) fn backend(&self) -> &dyn SecretBackend {
        self.backend.as_ref()
    }

    pub(crate) fn degraded_reason(&self) -> Option<String> {
        self.degraded
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn note(&self, error: &SecretError) {
        if let SecretError::Unavailable(reason) = error {
            *self
                .degraded
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(reason.clone());
        }
    }

    pub(crate) fn get(&self, key: &SecretKey) -> Result<Option<String>, SecretError> {
        let account = key.account();
        if let Some(secret) = self.session.read(&self.service, &account)? {
            return Ok(Some(secret));
        }
        self.backend
            .read(&self.service, &account)
            .inspect_err(|error| self.note(error))
    }

    pub(crate) fn set(
        &self,
        key: &SecretKey,
        secret: Option<&str>,
    ) -> Result<Option<SecretLocation>, SecretError> {
        let account = key.account();
        let Some(secret) = secret.filter(|secret| !secret.is_empty()) else {
            self.session.delete(&self.service, &account)?;
            self.backend
                .delete(&self.service, &account)
                .inspect_err(|error| self.note(error))?;
            return Ok(None);
        };
        match self.backend.write(&self.service, &account, secret) {
            Ok(()) => {
                self.session.delete(&self.service, &account)?;
                Ok(Some(SecretLocation::Keyring))
            }
            Err(SecretError::Unavailable(reason)) => {
                self.note(&SecretError::Unavailable(reason.clone()));
                self.session.write(&self.service, &account, secret)?;
                Ok(Some(SecretLocation::Session { reason }))
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::UnavailableBackend;

    #[test]
    fn account_names_are_stable() {
        assert_eq!(SecretKey::Connection(7).account(), "connection:7");
        assert_eq!(SecretKey::Ssh(7).account(), "ssh:7");
        assert_eq!(
            SecretKey::Ai(" Anthropic ".into()).account(),
            "ai:anthropic"
        );
    }

    #[test]
    fn stores_in_backend_when_available() {
        let backend = Arc::new(MemoryBackend::default());
        let secrets = Secrets::new(backend.clone());
        let key = SecretKey::Connection(1);
        assert_eq!(
            secrets.set(&key, Some("pw")).unwrap(),
            Some(SecretLocation::Keyring)
        );
        assert_eq!(
            backend.read(SECRET_SERVICE, "connection:1").unwrap(),
            Some("pw".into())
        );
        assert_eq!(secrets.get(&key).unwrap(), Some("pw".into()));
        assert_eq!(secrets.set(&key, None).unwrap(), None);
        assert_eq!(secrets.get(&key).unwrap(), None);
    }

    #[test]
    fn falls_back_to_session_memory_when_keyring_unavailable() {
        let secrets = Secrets::new(Arc::new(UnavailableBackend));
        let key = SecretKey::Ssh(2);
        let location = secrets.set(&key, Some("phrase")).unwrap();
        assert!(matches!(location, Some(SecretLocation::Session { .. })));
        assert_eq!(secrets.get(&key).unwrap(), Some("phrase".into()));
        assert!(secrets.degraded_reason().is_some());
        assert!(matches!(
            secrets.get(&SecretKey::Ssh(3)),
            Err(SecretError::Unavailable(_))
        ));
    }
}
