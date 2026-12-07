use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::clock::now_unix;
use crate::cryodb::{self, CryoDbSnapshot, CryoDbSource};
use crate::document::{create_private, decode_serde};
use crate::error::StorageError;
use crate::history::{DEFAULT_HISTORY_CAP, NewHistoryEntry};
use crate::saved_queries::NewSavedQuery;
use crate::secrets::{SecretKey, SecretLocation};
use crate::storage::Storage;

const IMPORTS_FILE: &str = "imports.json";
const IMPORTS_VERSION: u32 = 1;
pub const CRYODB_FOLDER: &str = "Imported from CryoDB";
const BACKUP_DIR: &str = "cryodb-backup";
const BACKUP_DEPTH: usize = 4;
const BACKUP_LIMIT: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct ImportMarkers {
    cryodb_imported_at: Option<i64>,
    cryodb_history_through: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CryoDbImportReport {
    pub connections_added: usize,
    pub connections_existing: usize,
    pub passwords_stored: usize,
    pub saved_queries_added: usize,
    pub ai_providers_added: usize,
    pub history_added: usize,
    pub history_beyond_cap: usize,
    pub history_unmatched: usize,
    pub unsupported_connections: usize,
    pub keyring_unavailable: bool,
    pub backup: Option<PathBuf>,
    pub issues: Vec<String>,
}

fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

fn secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key.contains("password")
        || key.contains("secret")
        || key.ends_with("api_key")
        || key.ends_with("token")
}

fn scrub(value: &mut toml::Value) {
    match value {
        toml::Value::Table(table) => {
            for (key, entry) in table.iter_mut() {
                if secret_key(key) && entry.is_str() {
                    *entry = toml::Value::String(String::new());
                } else {
                    scrub(entry);
                }
            }
        }
        toml::Value::Array(items) => items.iter_mut().for_each(scrub),
        _ => {}
    }
}

fn without_secrets(path: &Path, bytes: Vec<u8>) -> Option<Vec<u8>> {
    if path.extension().is_none_or(|ext| ext != "toml") {
        return Some(bytes);
    }
    let mut value: toml::Value = toml::from_str(std::str::from_utf8(&bytes).ok()?).ok()?;
    scrub(&mut value);
    toml::to_string(&value).ok().map(String::into_bytes)
}

fn copy_tree(from: &Path, to: &Path, depth: usize, budget: &mut u64) -> Result<(), StorageError> {
    private_dir(to).map_err(|error| StorageError::io(to, error))?;
    let entries = std::fs::read_dir(from).map_err(|error| StorageError::io(from, error))?;
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let target = to.join(entry.file_name());
        if kind.is_dir() && depth > 0 {
            copy_tree(&entry.path(), &target, depth - 1, budget)?;
        } else if kind.is_file() {
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(u64::MAX);
            *budget = budget.checked_sub(size).ok_or_else(|| {
                StorageError::io(
                    from,
                    std::io::Error::other("the folder is larger than a CryoDB folder can be"),
                )
            })?;
            let bytes = std::fs::read(entry.path())
                .map_err(|error| StorageError::io(entry.path(), error))?;
            let Some(bytes) = without_secrets(&entry.path(), bytes) else {
                continue;
            };
            let mut file =
                create_private(&target, false).map_err(|error| StorageError::io(&target, error))?;
            std::io::Write::write_all(&mut file, &bytes)
                .map_err(|error| StorageError::io(&target, error))?;
        }
    }
    Ok(())
}

impl Storage {
    pub fn backup_cryodb(&self, source: &CryoDbSource) -> Result<PathBuf, StorageError> {
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
        let mut target = self.dir().join(BACKUP_DIR).join(&stamp);
        let mut attempt = 1;
        while target.exists() {
            attempt += 1;
            target = self
                .dir()
                .join(BACKUP_DIR)
                .join(format!("{stamp}-{attempt}"));
        }
        let mut budget = BACKUP_LIMIT;
        if let Err(error) = copy_tree(source.path(), &target, BACKUP_DEPTH, &mut budget) {
            let _ = std::fs::remove_dir_all(&target);
            return Err(error);
        }
        Ok(target)
    }

    pub fn read_cryodb(&self, source: &CryoDbSource) -> CryoDbSnapshot {
        cryodb::read_snapshot(source, self.secret_backend(), DEFAULT_HISTORY_CAP)
    }

    pub fn import_cryodb(
        &self,
        snapshot: &CryoDbSnapshot,
    ) -> Result<CryoDbImportReport, StorageError> {
        let now = now_unix();
        let mut report = CryoDbImportReport {
            issues: snapshot.issues.clone(),
            unsupported_connections: snapshot.unsupported_connections,
            ..CryoDbImportReport::default()
        };

        let mut label_ids: HashMap<String, u32> = HashMap::new();
        let mut fresh: Vec<(u32, &str)> = Vec::new();
        self.update_connections(|book| {
            for imported in &snapshot.connections {
                let identity = imported.connection.identity();
                let id = match book.find_by_identity(&identity) {
                    Some(existing) => {
                        report.connections_existing += 1;
                        existing.id
                    }
                    None => {
                        let mut connection = imported.connection.clone();
                        connection.last_used = imported
                            .recent_rank
                            .map(|rank| now - i64::try_from(rank).unwrap_or(0));
                        let id = book.insert(connection);
                        report.connections_added += 1;
                        if let Some(password) = imported.password.as_deref() {
                            fresh.push((id, password));
                        }
                        id
                    }
                };
                for label in &imported.labels {
                    label_ids.entry(label.to_lowercase()).or_insert(id);
                }
            }
        })?;

        for (id, password) in fresh {
            match self.set_secret(&SecretKey::Connection(id), Some(password)) {
                Ok(Some(SecretLocation::Session { reason })) => {
                    report.keyring_unavailable = true;
                    report.issues.push(format!(
                        "password for connection {id} is only kept for this session: {reason}"
                    ));
                }
                Ok(_) => report.passwords_stored += 1,
                Err(error) => {
                    report.keyring_unavailable = true;
                    report.issues.push(format!(
                        "password for connection {id} was not stored: {error}"
                    ));
                }
            }
        }

        if !snapshot.saved_queries.is_empty() {
            report.saved_queries_added = self.update_saved_queries(|library| {
                let folder = library.ensure_folder(CRYODB_FOLDER, None, now);
                let mut added = 0;
                for (index, statement) in snapshot.saved_queries.iter().enumerate() {
                    let exists = library
                        .in_folder(Some(folder))
                        .any(|query| query.statement.trim() == statement.trim());
                    if exists {
                        continue;
                    }
                    library.add_query(
                        NewSavedQuery {
                            name: cryodb::query_name(statement, index),
                            statement: statement.clone(),
                            folder_id: Some(folder),
                            tags: vec!["cryodb".into()],
                            ..NewSavedQuery::default()
                        },
                        now,
                    );
                    added += 1;
                }
                added
            })?;
        }

        let mut keys: Vec<(&str, &str)> = Vec::new();
        report.ai_providers_added = self.update_ai_config(|config| {
            let mut added = 0;
            for provider in &snapshot.ai.providers {
                if config.provider(&provider.provider).is_none() {
                    *config.provider_mut(&provider.provider) = provider.config.clone();
                    added += 1;
                    if let Some(key) = provider.api_key.as_deref() {
                        keys.push((&provider.provider, key));
                    }
                }
            }
            if config.active_provider.is_none()
                && let Some(active) = snapshot.ai.active_provider.as_deref()
            {
                config.set_active(active);
            }
            if config.autocomplete_provider.is_none() {
                config.autocomplete_provider = snapshot.ai.autocomplete_provider.clone();
            }
            added
        })?;
        for (provider, key) in keys {
            if let Err(error) = self.set_ai_api_key(provider, Some(key)) {
                report.keyring_unavailable = true;
                report
                    .issues
                    .push(format!("API key for {provider} was not stored: {error}"));
            }
        }

        let (added, unmatched) = self.import_cryodb_history(snapshot, &label_ids, now)?;
        report.history_added = added;
        report.history_beyond_cap = snapshot.history_beyond_cap;
        report.history_unmatched = unmatched;
        Ok(report)
    }

    fn import_cryodb_history(
        &self,
        snapshot: &CryoDbSnapshot,
        label_ids: &HashMap<String, u32>,
        now: i64,
    ) -> Result<(usize, usize), StorageError> {
        let markers = self
            .load_doc::<ImportMarkers>(IMPORTS_FILE, IMPORTS_VERSION, decode_serde)
            .value;
        let through = markers.cryodb_history_through;
        let pending: Vec<_> = snapshot
            .history
            .iter()
            .filter(|entry| through.is_none_or(|through| entry.started_at > through))
            .collect();
        let pending_count = pending.len();
        let batch: Vec<NewHistoryEntry> = pending
            .into_iter()
            .filter_map(|entry| {
                let connection_id = *label_ids.get(&entry.connection_label.to_lowercase())?;
                Some(NewHistoryEntry {
                    connection_id,
                    database: None,
                    statement: entry.statement.clone(),
                    started_at: entry.started_at,
                    duration_ms: 0,
                    rows: None,
                    status: entry.status,
                    error: None,
                })
            })
            .collect();
        let unmatched = pending_count - batch.len();
        let latest = snapshot
            .history
            .iter()
            .map(|entry| entry.started_at)
            .max()
            .max(through);
        let added = self.record_history_batch(batch)?.len();
        self.save_doc(
            IMPORTS_FILE,
            IMPORTS_VERSION,
            &ImportMarkers {
                cryodb_imported_at: Some(now),
                cryodb_history_through: latest,
            },
        )?;
        Ok((added, unmatched))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{HistoryFilter, HistoryStatus};
    use crate::secrets::{MemoryBackend, SecretBackend};
    use crate::test_support::TempDir;
    use std::path::Path;
    use std::sync::Arc;

    const FAVORITES: &str = include_str!("../tests/fixtures/cryodb/favorites.toml");
    const SETTINGS: &str = include_str!("../tests/fixtures/cryodb/settings.toml");
    const HISTORY: &str = include_str!("../tests/fixtures/cryodb/cli-history.jsonl");

    fn fixture_source(dir: &Path) -> CryoDbSource {
        let source = dir.join("cryodb");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("favorites.toml"), FAVORITES).unwrap();
        std::fs::write(source.join("settings.toml"), SETTINGS).unwrap();
        std::fs::write(source.join("cli-history.jsonl"), HISTORY).unwrap();
        CryoDbSource::at(source)
    }

    fn storage_with_cryodb_keyring(dir: &Path) -> (Storage, Arc<MemoryBackend>) {
        let backend = Arc::new(MemoryBackend::default());
        backend
            .write(
                "dev.znxr.cryodb.connection",
                "postgresql|warehouse.internal|5432|analytics|etl|require|||",
                "from-keyring",
            )
            .unwrap();
        backend
            .write("dev.znxr.cryodb.settings", "ai_api_key", "sk-legacy")
            .unwrap();
        let storage = Storage::with_backend(dir.join("cryo"), backend.clone());
        (storage, backend)
    }

    #[test]
    fn reads_snapshot_from_cryodb_format() {
        let dir = TempDir::new();
        let source = fixture_source(dir.path());
        let (storage, _) = storage_with_cryodb_keyring(dir.path());
        let snapshot = storage.read_cryodb(&source);

        assert_eq!(snapshot.connections.len(), 3, "{:?}", snapshot.issues);
        let local = &snapshot.connections[0];
        assert_eq!(local.connection.name, "Local app");
        assert_eq!(local.connection.driver, "mysql");
        assert_eq!(local.connection.port, Some(3306));
        assert_eq!(local.connection.environment, "local");
        assert!(local.connection.favorite);
        assert_eq!(local.recent_rank, Some(0));
        assert_eq!(local.password.as_deref(), Some("plain-pw"));

        let warehouse = &snapshot.connections[1];
        assert_eq!(warehouse.connection.driver, "postgres");
        assert_eq!(warehouse.connection.ssl.mode, "require");
        assert_eq!(warehouse.connection.environment, "production");
        assert_eq!(warehouse.password.as_deref(), Some("from-keyring"));

        let sqlite = &snapshot.connections[2];
        assert_eq!(sqlite.connection.driver, "sqlite");
        assert_eq!(sqlite.connection.file, "/tmp/cryo-fixture/app.sqlite");
        assert_eq!(sqlite.connection.name, "app.sqlite");

        assert_eq!(snapshot.saved_queries.len(), 2);
        assert_eq!(snapshot.ai.active_provider.as_deref(), Some("anthropic"));
        assert_eq!(
            snapshot.ai.providers[0].api_key.as_deref(),
            Some("sk-legacy")
        );
        assert_eq!(snapshot.history.len(), 3);
        assert_eq!(snapshot.history_beyond_cap, 0);
        let capped = crate::cryodb::read_snapshot(&source, storage.secret_backend(), 2);
        assert_eq!(capped.history.len(), 2);
        assert_eq!(capped.history_beyond_cap, 1);
        assert!(
            snapshot
                .issues
                .iter()
                .any(|issue| issue.contains("unsupported driver"))
        );
    }

    #[test]
    fn import_merges_into_cryo_storage_idempotently() {
        let dir = TempDir::new();
        let source = fixture_source(dir.path());
        let (storage, backend) = storage_with_cryodb_keyring(dir.path());
        let snapshot = storage.read_cryodb(&source);
        let report = storage.import_cryodb(&snapshot).unwrap();

        assert_eq!(report.connections_added, 3);
        assert_eq!(report.passwords_stored, 2);
        assert_eq!(report.saved_queries_added, 2);
        assert_eq!(report.ai_providers_added, 1);
        assert_eq!(report.history_added, 2);
        assert_eq!(report.history_beyond_cap, 0);
        assert_eq!(report.history_unmatched, 1);
        assert_eq!(report.unsupported_connections, 1);
        assert!(!report.keyring_unavailable);

        let book = storage.load_connections().value;
        let local = book
            .connections()
            .iter()
            .find(|c| c.name == "Local app")
            .unwrap();
        assert!(local.last_used.is_some());
        assert_eq!(
            backend
                .read("cryo", &format!("connection:{}", local.id))
                .unwrap()
                .as_deref(),
            Some("plain-pw")
        );
        assert_eq!(
            storage.ai_api_key("anthropic").unwrap().as_deref(),
            Some("sk-legacy")
        );

        let history = storage.history(&HistoryFilter::recent(10)).unwrap();
        assert!(history.iter().all(|entry| entry.connection_id == local.id));
        assert!(
            history
                .iter()
                .any(|entry| entry.status == HistoryStatus::Failed)
        );

        let library = storage.load_saved_queries().value;
        let folder = library.find_folder(CRYODB_FOLDER, None).unwrap().id;
        assert_eq!(library.in_folder(Some(folder)).count(), 2);

        let again = storage
            .import_cryodb(&storage.read_cryodb(&source))
            .unwrap();
        assert_eq!(again.connections_added, 0);
        assert_eq!(again.connections_existing, 3);
        assert_eq!(again.saved_queries_added, 0);
        assert_eq!(again.ai_providers_added, 0);
        assert_eq!(again.history_added, 0);
        assert_eq!(storage.load_connections().value.len(), 3);
    }

    #[test]
    fn import_never_writes_into_the_cryodb_directory() {
        let dir = TempDir::new();
        let source = fixture_source(dir.path());
        let (storage, _) = storage_with_cryodb_keyring(dir.path());
        storage
            .import_cryodb(&storage.read_cryodb(&source))
            .unwrap();
        let mut names: Vec<String> = std::fs::read_dir(source.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec!["cli-history.jsonl", "favorites.toml", "settings.toml"]
        );
        assert_eq!(
            std::fs::read_to_string(source.file("favorites.toml")).unwrap(),
            FAVORITES
        );
    }

    #[test]
    fn backup_stops_at_its_size_budget() {
        let dir = TempDir::new();
        let source = fixture_source(dir.path());
        let target = dir.path().join("copy");
        let mut budget = 16;
        assert!(copy_tree(source.path(), &target, BACKUP_DEPTH, &mut budget).is_err());
        let mut budget = BACKUP_LIMIT;
        copy_tree(
            source.path(),
            &dir.path().join("full"),
            BACKUP_DEPTH,
            &mut budget,
        )
        .unwrap();
        assert!(budget < BACKUP_LIMIT);
    }

    #[test]
    fn backup_keeps_a_private_copy_of_the_cryodb_folder() {
        let dir = TempDir::new();
        let source = fixture_source(dir.path());
        std::fs::create_dir_all(source.path().join("diagrams")).unwrap();
        std::fs::write(source.path().join("diagrams/shop.toml"), "tables = []\n").unwrap();
        std::fs::write(
            source.path().join("settings.toml"),
            format!("ai_api_key = \"sk-kept-out\"\n{SETTINGS}"),
        )
        .unwrap();
        let (storage, _) = storage_with_cryodb_keyring(dir.path());
        let first = storage.backup_cryodb(&source).unwrap();
        let second = storage.backup_cryodb(&source).unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with(storage.dir()));
        for name in ["cli-history.jsonl", "diagrams/shop.toml"] {
            assert_eq!(
                std::fs::read(first.join(name)).unwrap(),
                std::fs::read(source.path().join(name)).unwrap(),
                "{name}"
            );
        }
        let favorites = std::fs::read_to_string(first.join("favorites.toml")).unwrap();
        assert!(favorites.contains("Local app"));
        assert!(!favorites.contains("plain-pw"));
        let settings = std::fs::read_to_string(first.join("settings.toml")).unwrap();
        assert!(settings.contains("claude-sonnet"));
        assert!(!settings.contains("sk-kept-out"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&first.join("favorites.toml")), 0o600);
            assert_eq!(mode(&first), 0o700);
        }
    }
}
