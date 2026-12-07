use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Storage;
use crate::secrets::{MemoryBackend, SecretBackend, SecretError};

pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let path = std::env::temp_dir().join(format!(
            "cryo-storage-test-{}-{}-{nanos}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn memory_storage(dir: &TempDir) -> Storage {
    Storage::with_backend(dir.path(), Arc::new(MemoryBackend::default()))
}

pub(crate) struct UnavailableBackend;

impl SecretBackend for UnavailableBackend {
    fn read(&self, _service: &str, _account: &str) -> Result<Option<String>, SecretError> {
        Err(SecretError::Unavailable("no secret service".into()))
    }

    fn write(&self, _service: &str, _account: &str, _secret: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("no secret service".into()))
    }

    fn delete(&self, _service: &str, _account: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("no secret service".into()))
    }
}
