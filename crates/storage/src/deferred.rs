use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::document::write_atomic;
use crate::error::StorageError;

pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(400);

struct Job {
    bytes: Vec<u8>,
    due: Instant,
}

#[derive(Default)]
struct Pending {
    jobs: HashMap<PathBuf, Job>,
    shutdown: bool,
    error: Option<StorageError>,
}

#[derive(Default)]
pub(crate) struct WriteGate {
    write_lock: Mutex<()>,
    pending: Mutex<Pending>,
    wake: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl WriteGate {
    pub(crate) fn shared(&self) -> MutexGuard<'_, ()> {
        lock(&self.write_lock)
    }

    pub(crate) fn exclusive(&self, path: &Path) -> MutexGuard<'_, ()> {
        let guard = lock(&self.write_lock);
        lock(&self.pending).jobs.remove(path);
        guard
    }

    fn take_due(&self, all: bool) -> Vec<(PathBuf, Vec<u8>)> {
        let now = Instant::now();
        let mut pending = lock(&self.pending);
        let due: Vec<PathBuf> = pending
            .jobs
            .iter()
            .filter(|(_, job)| all || job.due <= now)
            .map(|(path, _)| path.clone())
            .collect();
        due.into_iter()
            .filter_map(|path| pending.jobs.remove(&path).map(|job| (path, job.bytes)))
            .collect()
    }

    fn write_jobs(&self, all: bool) -> Option<StorageError> {
        let _guard = lock(&self.write_lock);
        let mut first_error = None;
        for (path, bytes) in self.take_due(all) {
            if let Err(error) = write_atomic(&path, &bytes) {
                first_error.get_or_insert(StorageError::io(path, error));
            }
        }
        first_error
    }

    fn record(&self, error: Option<StorageError>) {
        if let Some(error) = error {
            lock(&self.pending).error.get_or_insert(error);
        }
    }

    fn run(&self) {
        let mut pending = lock(&self.pending);
        loop {
            if pending.shutdown {
                drop(pending);
                let error = self.write_jobs(true);
                self.record(error);
                return;
            }
            let earliest = pending.jobs.values().map(|job| job.due).min();
            match earliest {
                None => pending = self.wake.wait(pending).unwrap_or_else(|p| p.into_inner()),
                Some(due) if due > Instant::now() => {
                    let timeout = due.saturating_duration_since(Instant::now());
                    pending = self
                        .wake
                        .wait_timeout(pending, timeout)
                        .unwrap_or_else(|p| p.into_inner())
                        .0;
                }
                Some(_) => {
                    drop(pending);
                    let error = self.write_jobs(false);
                    self.record(error);
                    pending = lock(&self.pending);
                }
            }
        }
    }
}

pub(crate) struct DeferredWriter {
    gate: Arc<WriteGate>,
    delay: Duration,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl DeferredWriter {
    pub(crate) fn new(delay: Duration) -> Self {
        Self {
            gate: Arc::new(WriteGate::default()),
            delay,
            worker: Mutex::new(None),
        }
    }

    pub(crate) fn gate(&self) -> &WriteGate {
        &self.gate
    }

    pub(crate) fn schedule(&self, path: PathBuf, bytes: Vec<u8>) {
        lock(&self.gate.pending).jobs.insert(
            path,
            Job {
                bytes,
                due: Instant::now() + self.delay,
            },
        );
        self.ensure_worker();
        self.gate.wake.notify_all();
    }

    fn ensure_worker(&self) {
        let mut worker = lock(&self.worker);
        if worker.is_none() {
            let gate = self.gate.clone();
            *worker = std::thread::Builder::new()
                .name("cryo-storage-writer".into())
                .spawn(move || gate.run())
                .ok();
        }
    }

    pub(crate) fn flush(&self) -> Result<(), StorageError> {
        let error = self.gate.write_jobs(true);
        self.gate.record(error);
        match lock(&self.gate.pending).error.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub(crate) fn has_pending(&self) -> bool {
        !lock(&self.gate.pending).jobs.is_empty()
    }
}

impl Drop for DeferredWriter {
    fn drop(&mut self) {
        lock(&self.gate.pending).shutdown = true;
        self.gate.wake.notify_all();
        if let Some(worker) = lock(&self.worker).take() {
            let _ = worker.join();
        } else {
            let _ = self.gate.write_jobs(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn coalesces_writes_and_flushes() {
        let dir = TempDir::new();
        let path = dir.path().join("state.json");
        let writer = DeferredWriter::new(Duration::from_secs(60));
        writer.schedule(path.clone(), b"one".to_vec());
        writer.schedule(path.clone(), b"two".to_vec());
        assert!(!path.exists());
        assert!(writer.has_pending());
        writer.flush().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert!(!writer.has_pending());
    }

    #[test]
    fn writes_after_delay_and_on_drop() {
        let dir = TempDir::new();
        let quick = dir.path().join("quick.json");
        let writer = DeferredWriter::new(Duration::from_millis(10));
        writer.schedule(quick.clone(), b"q".to_vec());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !quick.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(std::fs::read(&quick).unwrap(), b"q");

        let slow = dir.path().join("slow.json");
        let writer = DeferredWriter::new(Duration::from_secs(60));
        writer.schedule(slow.clone(), b"s".to_vec());
        drop(writer);
        assert_eq!(std::fs::read(&slow).unwrap(), b"s");
    }

    #[test]
    fn exclusive_write_cancels_pending_job() {
        let dir = TempDir::new();
        let path = dir.path().join("state.json");
        let writer = DeferredWriter::new(Duration::from_secs(60));
        writer.schedule(path.clone(), b"stale".to_vec());
        drop(writer.gate().exclusive(&path));
        writer.flush().unwrap();
        assert!(!path.exists());
    }
}
