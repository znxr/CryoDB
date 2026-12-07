use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::ai_config::{AI_FILE, AI_VERSION, AiConfig};

const AI_FEEDBACK_FILE: &str = "ai_feedback.json";
const DIAGRAMS_FILE: &str = "diagrams.json";
const KEYMAP_FILE: &str = "keymap.json";
const NOTEBOOKS_FILE: &str = "notebooks.json";
const NOTEBOOKS_VERSION: u32 = 1;
const DIAGRAM_NOTES_FILE: &str = "diagram-notes.json";
const DIAGRAM_NOTES_VERSION: u32 = 1;
const KEYMAP_VERSION: u32 = 1;
const DIAGRAMS_VERSION: u32 = 1;
const AI_FEEDBACK_VERSION: u32 = 1;
use crate::clock::now_unix;
use crate::connection::StoredConnection;
use crate::connection_book::{CONNECTIONS_FILE, CONNECTIONS_VERSION, ConnectionBook};
use crate::conversations::{
    CONVERSATION_INDEX_FILE, CONVERSATION_INDEX_VERSION, CONVERSATION_VERSION, ConversationIndex,
    ConversationMeta, conversation_file, is_valid_conversation_id,
};
use crate::deferred::{DEFAULT_DEBOUNCE, DeferredWriter};
use crate::document::{self, Decoded, decode_map, decode_serde};
use crate::error::{Loaded, StorageError};
use crate::history::{
    DEFAULT_HISTORY_CAP, HISTORY_FILE, HistoryEntry, HistoryFilter, HistoryLog, HistoryStats,
    NewHistoryEntry,
};
use crate::paths::config_dir;
use crate::saved_queries::{SAVED_QUERIES_FILE, SAVED_QUERIES_VERSION, SavedQueryLibrary};
use crate::secrets::{
    KeyringBackend, SecretBackend, SecretError, SecretKey, SecretLocation, Secrets,
};
use crate::settings::{SETTINGS_FILE, SETTINGS_VERSION};
use crate::workspace_state::{WORKSPACE_FILE, WORKSPACE_VERSION, WorkspaceState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageOptions {
    pub history_cap: usize,
    pub debounce: Duration,
}

impl Default for StorageOptions {
    fn default() -> Self {
        Self {
            history_cap: DEFAULT_HISTORY_CAP,
            debounce: DEFAULT_DEBOUNCE,
        }
    }
}

struct Inner {
    dir: PathBuf,
    secrets: Secrets,
    history: Mutex<HistoryLog>,
    writer: DeferredWriter,
}

#[derive(Clone)]
pub struct Storage {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Storage")
            .field("dir", &self.inner.dir)
            .finish()
    }
}

pub(crate) type Decoder<T> = fn(Value) -> Result<Decoded<T>, String>;

impl Storage {
    pub fn open() -> Result<Self, StorageError> {
        let dir = config_dir().ok_or(StorageError::NoConfigDir)?;
        let custom =
            std::env::var_os(crate::paths::CONFIG_DIR_ENV).is_some_and(|value| !value.is_empty());
        let mut storage = Self::at(dir.clone());
        if custom && let Some(inner) = Arc::get_mut(&mut storage.inner) {
            inner.secrets = Secrets::with_service(
                &crate::secrets::service_for_dir(&dir),
                Arc::new(KeyringBackend),
            );
        }
        storage.ensure_dir()?;
        Ok(storage)
    }

    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self::with_backend(dir, Arc::new(KeyringBackend))
    }

    pub fn with_backend(dir: impl Into<PathBuf>, backend: Arc<dyn SecretBackend>) -> Self {
        Self::with_options(dir, backend, StorageOptions::default())
    }

    pub fn with_options(
        dir: impl Into<PathBuf>,
        backend: Arc<dyn SecretBackend>,
        options: StorageOptions,
    ) -> Self {
        let dir = dir.into();
        let history = HistoryLog::new(dir.join(HISTORY_FILE), options.history_cap);
        Self {
            inner: Arc::new(Inner {
                secrets: Secrets::new(backend),
                history: Mutex::new(history),
                writer: DeferredWriter::new(options.debounce),
                dir,
            }),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    pub fn ensure_dir(&self) -> Result<(), StorageError> {
        std::fs::create_dir_all(&self.inner.dir)
            .map_err(|error| StorageError::io(&self.inner.dir, error))
    }

    pub(crate) fn path(&self, file: &str) -> PathBuf {
        self.inner.dir.join(file)
    }

    pub(crate) fn load_doc<T: Serialize + Default>(
        &self,
        file: &str,
        version: u32,
        decode: Decoder<T>,
    ) -> Loaded<T> {
        let path = self.path(file);
        let _guard = self.inner.writer.gate().shared();
        document::load_with(&path, version, decode)
    }

    pub(crate) fn save_doc<T: Serialize>(
        &self,
        file: &str,
        version: u32,
        value: &T,
    ) -> Result<(), StorageError> {
        let path = self.path(file);
        let _guard = self.inner.writer.gate().exclusive(&path);
        document::save(&path, version, value)
    }

    pub(crate) fn update_doc<T: Serialize + Default, R>(
        &self,
        file: &str,
        version: u32,
        decode: Decoder<T>,
        edit: impl FnOnce(&mut T) -> R,
    ) -> Result<R, StorageError> {
        let path = self.path(file);
        let _guard = self.inner.writer.gate().exclusive(&path);
        let mut value = document::load_with(&path, version, decode).value;
        let result = edit(&mut value);
        document::save(&path, version, &value)?;
        Ok(result)
    }

    fn defer_doc<T: Serialize>(
        &self,
        file: &str,
        version: u32,
        value: &T,
    ) -> Result<(), StorageError> {
        let path = self.path(file);
        let bytes = document::encode(&path, version, value)?;
        self.inner.writer.schedule(path, bytes);
        Ok(())
    }

    pub fn flush(&self) -> Result<(), StorageError> {
        self.inner.writer.flush()
    }

    pub fn has_pending_writes(&self) -> bool {
        self.inner.writer.has_pending()
    }

    pub fn load_connections(&self) -> Loaded<ConnectionBook> {
        self.load_doc(
            CONNECTIONS_FILE,
            CONNECTIONS_VERSION,
            ConnectionBook::decode,
        )
    }

    pub fn save_connections(&self, book: &ConnectionBook) -> Result<(), StorageError> {
        self.save_doc(CONNECTIONS_FILE, CONNECTIONS_VERSION, book)
    }

    pub fn update_connections<R>(
        &self,
        edit: impl FnOnce(&mut ConnectionBook) -> R,
    ) -> Result<R, StorageError> {
        self.update_doc(
            CONNECTIONS_FILE,
            CONNECTIONS_VERSION,
            ConnectionBook::decode,
            edit,
        )
    }

    pub fn touch_connection(&self, id: u32) -> Result<bool, StorageError> {
        let now = now_unix();
        self.update_connections(|book| book.touch(id, now))
    }

    pub fn delete_connection(&self, id: u32) -> Result<Option<StoredConnection>, StorageError> {
        let removed = self.update_connections(|book| book.remove(id))?;
        if removed.is_some() {
            self.set_secret(&SecretKey::Connection(id), None)?;
            self.set_secret(&SecretKey::Ssh(id), None)?;
        }
        Ok(removed)
    }

    pub fn secret(&self, key: &SecretKey) -> Result<Option<String>, SecretError> {
        self.inner.secrets.get(key)
    }

    pub fn set_secret(
        &self,
        key: &SecretKey,
        secret: Option<&str>,
    ) -> Result<Option<SecretLocation>, SecretError> {
        self.inner.secrets.set(key, secret)
    }

    pub fn keyring_unavailable_reason(&self) -> Option<String> {
        self.inner.secrets.degraded_reason()
    }

    pub(crate) fn secret_backend(&self) -> &dyn SecretBackend {
        self.inner.secrets.backend()
    }

    fn history_log(&self) -> MutexGuard<'_, HistoryLog> {
        self.inner
            .history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn prepare_history(&self) -> Result<Loaded<HistoryStats>, StorageError> {
        self.history_log().prepare()
    }

    pub fn record_history(&self, entry: NewHistoryEntry) -> Result<HistoryEntry, StorageError> {
        self.history_log().append(entry)
    }

    pub fn record_history_batch(
        &self,
        entries: Vec<NewHistoryEntry>,
    ) -> Result<Vec<HistoryEntry>, StorageError> {
        self.history_log().append_batch(entries)
    }

    pub fn history(&self, filter: &HistoryFilter) -> Result<Vec<HistoryEntry>, StorageError> {
        self.history_log().query(filter)
    }

    pub fn read_history(&self, filter: &HistoryFilter) -> Result<Vec<HistoryEntry>, StorageError> {
        self.history_log().matching(filter)
    }

    pub fn remove_history(&self, ids: &[u32]) -> Result<usize, StorageError> {
        self.history_log().retain(|entry| !ids.contains(&entry.id))
    }

    pub fn clear_history(&self, connection_id: Option<u32>) -> Result<usize, StorageError> {
        self.history_log()
            .retain(|entry| connection_id.is_some_and(|id| entry.connection_id != id))
    }

    pub fn load_saved_queries(&self) -> Loaded<SavedQueryLibrary> {
        self.load_doc(
            SAVED_QUERIES_FILE,
            SAVED_QUERIES_VERSION,
            SavedQueryLibrary::decode,
        )
    }

    pub fn save_saved_queries(&self, library: &SavedQueryLibrary) -> Result<(), StorageError> {
        self.save_doc(SAVED_QUERIES_FILE, SAVED_QUERIES_VERSION, library)
    }

    pub fn update_saved_queries<R>(
        &self,
        edit: impl FnOnce(&mut SavedQueryLibrary) -> R,
    ) -> Result<R, StorageError> {
        self.update_doc(
            SAVED_QUERIES_FILE,
            SAVED_QUERIES_VERSION,
            SavedQueryLibrary::decode,
            edit,
        )
    }

    pub fn load_settings<T: DeserializeOwned + Serialize + Default>(&self) -> Loaded<T> {
        self.load_doc(SETTINGS_FILE, SETTINGS_VERSION, decode_serde)
    }

    pub fn save_settings<T: Serialize>(&self, settings: &T) -> Result<(), StorageError> {
        self.save_doc(SETTINGS_FILE, SETTINGS_VERSION, settings)
    }

    pub fn save_settings_later<T: Serialize>(&self, settings: &T) -> Result<(), StorageError> {
        self.defer_doc(SETTINGS_FILE, SETTINGS_VERSION, settings)
    }

    pub fn load_ai_feedback<T: DeserializeOwned + Serialize + Default>(&self) -> Loaded<T> {
        self.load_doc(AI_FEEDBACK_FILE, AI_FEEDBACK_VERSION, decode_serde)
    }

    pub fn save_ai_feedback<T: Serialize>(&self, feedback: &T) -> Result<(), StorageError> {
        self.save_doc(AI_FEEDBACK_FILE, AI_FEEDBACK_VERSION, feedback)
    }

    pub fn load_diagrams<T: DeserializeOwned + Serialize + Default>(&self) -> Loaded<T> {
        self.load_doc(DIAGRAMS_FILE, DIAGRAMS_VERSION, decode_map)
    }

    pub fn save_diagrams<T: Serialize>(&self, diagrams: &T) -> Result<(), StorageError> {
        self.save_doc(DIAGRAMS_FILE, DIAGRAMS_VERSION, diagrams)
    }

    pub fn load_diagram_notes<T: DeserializeOwned + Serialize + Default>(&self) -> Loaded<T> {
        self.load_doc(DIAGRAM_NOTES_FILE, DIAGRAM_NOTES_VERSION, decode_map)
    }

    pub fn save_diagram_notes<T: Serialize>(&self, notes: &T) -> Result<(), StorageError> {
        self.save_doc(DIAGRAM_NOTES_FILE, DIAGRAM_NOTES_VERSION, notes)
    }

    pub fn load_notebooks<T: DeserializeOwned + Serialize + Default>(&self) -> Loaded<T> {
        self.load_doc(NOTEBOOKS_FILE, NOTEBOOKS_VERSION, decode_serde)
    }

    pub fn save_notebooks<T: Serialize>(&self, notebooks: &T) -> Result<(), StorageError> {
        self.save_doc(NOTEBOOKS_FILE, NOTEBOOKS_VERSION, notebooks)
    }

    pub fn load_keymap<T: DeserializeOwned + Serialize + Default>(&self) -> Loaded<T> {
        self.load_doc(KEYMAP_FILE, KEYMAP_VERSION, decode_serde)
    }

    pub fn save_keymap<T: Serialize>(&self, keymap: &T) -> Result<(), StorageError> {
        self.save_doc(KEYMAP_FILE, KEYMAP_VERSION, keymap)
    }

    pub fn load_ai_config(&self) -> Loaded<AiConfig> {
        self.load_doc(AI_FILE, AI_VERSION, decode_serde)
    }

    pub fn save_ai_config(&self, config: &AiConfig) -> Result<(), StorageError> {
        self.save_doc(AI_FILE, AI_VERSION, config)
    }

    pub fn update_ai_config<R>(
        &self,
        edit: impl FnOnce(&mut AiConfig) -> R,
    ) -> Result<R, StorageError> {
        self.update_doc(AI_FILE, AI_VERSION, decode_serde, edit)
    }

    pub fn ai_api_key(&self, provider: &str) -> Result<Option<String>, SecretError> {
        self.secret(&SecretKey::Ai(provider.to_string()))
    }

    pub fn set_ai_api_key(
        &self,
        provider: &str,
        api_key: Option<&str>,
    ) -> Result<Option<SecretLocation>, SecretError> {
        self.set_secret(&SecretKey::Ai(provider.to_string()), api_key)
    }

    pub fn load_conversation_index(&self) -> Loaded<ConversationIndex> {
        self.load_doc(
            CONVERSATION_INDEX_FILE,
            CONVERSATION_INDEX_VERSION,
            ConversationIndex::decode,
        )
    }

    pub fn save_conversation<T: Serialize>(
        &self,
        meta: &ConversationMeta,
        body: &T,
    ) -> Result<(), StorageError> {
        let file = checked_conversation_file(&meta.id, &self.path(CONVERSATION_INDEX_FILE))?;
        self.save_doc(&file, CONVERSATION_VERSION, body)?;
        let meta = meta.clone();
        self.update_doc(
            CONVERSATION_INDEX_FILE,
            CONVERSATION_INDEX_VERSION,
            ConversationIndex::decode,
            move |index| index.upsert(meta),
        )
    }

    pub fn load_conversation<T: DeserializeOwned + Serialize + Default>(
        &self,
        id: &str,
    ) -> Loaded<T> {
        if !is_valid_conversation_id(id) {
            return Loaded::clean(T::default());
        }
        self.load_doc(&conversation_file(id), CONVERSATION_VERSION, decode_serde)
    }

    pub fn update_conversation_meta(
        &self,
        id: &str,
        edit: impl FnOnce(&mut ConversationMeta),
    ) -> Result<bool, StorageError> {
        self.update_doc(
            CONVERSATION_INDEX_FILE,
            CONVERSATION_INDEX_VERSION,
            ConversationIndex::decode,
            |index| index.edit(id, edit),
        )
    }

    pub fn delete_conversation(&self, id: &str) -> Result<bool, StorageError> {
        let file = checked_conversation_file(id, &self.path(CONVERSATION_INDEX_FILE))?;
        let removed = self.update_doc(
            CONVERSATION_INDEX_FILE,
            CONVERSATION_INDEX_VERSION,
            ConversationIndex::decode,
            |index| index.remove(id).is_some(),
        )?;
        let path = self.path(&file);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(removed),
            Err(error) => Err(StorageError::io(path, error)),
        }
    }

    pub fn load_workspace(&self) -> Loaded<WorkspaceState> {
        self.load_doc(WORKSPACE_FILE, WORKSPACE_VERSION, decode_serde)
            .map(WorkspaceState::sanitized)
    }

    pub fn save_workspace(&self, state: &WorkspaceState) -> Result<(), StorageError> {
        self.save_doc(
            WORKSPACE_FILE,
            WORKSPACE_VERSION,
            &state.clone().sanitized(),
        )
    }

    pub fn save_workspace_later(&self, state: &WorkspaceState) -> Result<(), StorageError> {
        self.defer_doc(
            WORKSPACE_FILE,
            WORKSPACE_VERSION,
            &state.clone().sanitized(),
        )
    }
}

fn checked_conversation_file(id: &str, index: &Path) -> Result<String, StorageError> {
    if is_valid_conversation_id(id) {
        Ok(conversation_file(id))
    } else {
        Err(StorageError::encode(
            index,
            format!("`{id}` is not a valid conversation id"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::drivers;
    use crate::error::LoadIssueKind;
    use crate::history::HistoryStatus;
    use crate::saved_queries::NewSavedQuery;
    use crate::settings::StoredSettings;
    use crate::test_support::{TempDir, UnavailableBackend, memory_storage};
    use crate::workspace_state::TabState;

    #[test]
    fn connections_roundtrip_without_secrets_on_disk() {
        let dir = TempDir::new();
        let storage = memory_storage(&dir);
        let id = storage
            .update_connections(|book| {
                let mut connection = StoredConnection::new("Prod", drivers::POSTGRES);
                connection.host = "db".into();
                connection.ssh.enabled = true;
                book.insert(connection)
            })
            .unwrap();
        storage
            .set_secret(&SecretKey::Connection(id), Some("hunter2"))
            .unwrap();
        storage
            .set_secret(&SecretKey::Ssh(id), Some("phrase"))
            .unwrap();

        let reopened = memory_storage(&dir);
        let book = reopened.load_connections();
        assert!(book.issue.is_none());
        assert_eq!(book.value.get(id).unwrap().name, "Prod");
        let raw = std::fs::read_to_string(dir.path().join(CONNECTIONS_FILE)).unwrap();
        assert!(!raw.contains("hunter2"));
        assert!(raw.contains("\"version\": 1"));
        assert_eq!(
            storage
                .secret(&SecretKey::Connection(id))
                .unwrap()
                .as_deref(),
            Some("hunter2")
        );

        assert!(storage.delete_connection(id).unwrap().is_some());
        assert_eq!(storage.secret(&SecretKey::Connection(id)).unwrap(), None);
        assert_eq!(storage.secret(&SecretKey::Ssh(id)).unwrap(), None);
    }

    #[test]
    fn corrupt_connections_file_is_reported_and_backed_up() {
        let dir = TempDir::new();
        std::fs::write(dir.path().join(CONNECTIONS_FILE), "[[[").unwrap();
        let storage = memory_storage(&dir);
        let loaded = storage.load_connections();
        assert!(loaded.value.is_empty());
        let issue = loaded.issue.unwrap();
        assert!(matches!(issue.kind, LoadIssueKind::Corrupt { .. }));
        assert!(dir.path().join("connections.json.bak").exists());
        assert!(storage.load_connections().issue.is_none());
    }

    #[test]
    fn partially_invalid_connections_keep_good_entries() {
        let dir = TempDir::new();
        std::fs::write(
            dir.path().join(CONNECTIONS_FILE),
            r#"{"version":1,"connections":[{"id":1,"driver":"mysql","name":"ok"},{"id":2,"driver":7}]}"#,
        )
        .unwrap();
        let storage = memory_storage(&dir);
        let loaded = storage.load_connections();
        assert_eq!(loaded.value.len(), 1);
        assert_eq!(
            loaded.issue.unwrap().kind,
            LoadIssueKind::PartiallyRecovered { skipped: 1 }
        );
        assert!(storage.load_connections().issue.is_none());
    }

    #[test]
    fn settings_are_generic_and_roundtrip() {
        let dir = TempDir::new();
        let storage = memory_storage(&dir);
        let mut settings = StoredSettings::default();
        settings.editor.tab_size = 2;
        settings.appearance.theme = "Dawn".into();
        storage.save_settings(&settings).unwrap();
        let loaded: Loaded<StoredSettings> = storage.load_settings();
        assert_eq!(loaded.value, settings);
        let raw: Loaded<serde_json::Map<String, Value>> = storage.load_settings();
        assert_eq!(raw.value["editor"]["tab_size"], 2);
    }

    #[test]
    fn deferred_settings_are_written_on_flush() {
        let dir = TempDir::new();
        let storage = Storage::with_options(
            dir.path(),
            Arc::new(crate::secrets::MemoryBackend::default()),
            StorageOptions {
                debounce: Duration::from_secs(60),
                ..StorageOptions::default()
            },
        );
        let mut settings = StoredSettings::default();
        settings.connections.confirm_destructive = false;
        storage.save_settings_later(&settings).unwrap();
        assert!(storage.has_pending_writes());
        storage.flush().unwrap();
        let loaded: Loaded<StoredSettings> = storage.load_settings();
        assert!(!loaded.value.connections.confirm_destructive);
    }

    #[test]
    fn saved_queries_and_workspace_roundtrip() {
        let dir = TempDir::new();
        let storage = memory_storage(&dir);
        let id = storage
            .update_saved_queries(|library| {
                let folder = library.add_folder("Ops", None, 1);
                library.add_query(
                    NewSavedQuery {
                        name: "locks".into(),
                        statement: "select * from pg_locks".into(),
                        folder_id: Some(folder),
                        connection_id: Some(3),
                        tags: vec!["pg".into()],
                        starred: true,
                        ..NewSavedQuery::default()
                    },
                    1,
                )
            })
            .unwrap();
        let library = storage.load_saved_queries().value;
        let query = library.query(id).unwrap();
        assert!(query.starred);
        assert_eq!(library.folder_path(query.folder_id.unwrap()), "Ops");

        let mut workspace = WorkspaceState::default();
        workspace.tabs.push(TabState {
            title: "Query 1".into(),
            query: "select 1".into(),
            connection_id: Some(3),
            ..TabState::default()
        });
        workspace.active_tab = Some(0);
        workspace.panel_sizes.insert("sidebar".into(), 280.0);
        storage.save_workspace(&workspace).unwrap();
        assert_eq!(storage.load_workspace().value, workspace);
    }

    #[test]
    fn ai_config_keeps_keys_in_keyring() {
        let dir = TempDir::new();
        let storage = memory_storage(&dir);
        storage
            .update_ai_config(|config| {
                config.provider_mut("anthropic").base_url = Some("https://api".into());
                config.set_active("anthropic");
            })
            .unwrap();
        storage
            .set_ai_api_key("anthropic", Some("sk-test"))
            .unwrap();
        let raw = std::fs::read_to_string(dir.path().join(AI_FILE)).unwrap();
        assert!(!raw.contains("sk-test"));
        assert_eq!(
            storage.load_ai_config().value.active().unwrap().0,
            "anthropic"
        );
        assert_eq!(
            storage.ai_api_key("Anthropic").unwrap().as_deref(),
            Some("sk-test")
        );
    }

    #[test]
    fn conversations_roundtrip_and_delete() {
        let dir = TempDir::new();
        let storage = memory_storage(&dir);
        let mut meta = ConversationMeta::new("Slow orders query", 10);
        meta.connection_id = Some(4);
        let body = serde_json::json!({"messages": [{"role": "user", "text": "why"}]});
        storage.save_conversation(&meta, &body).unwrap();
        let mut newer = ConversationMeta::new("Second", 20);
        newer.pinned = true;
        storage
            .save_conversation(&newer, &serde_json::json!({}))
            .unwrap();

        let index = storage.load_conversation_index();
        assert!(index.issue.is_none());
        let ids: Vec<&str> = index
            .value
            .conversations()
            .iter()
            .map(|meta| meta.id.as_str())
            .collect();
        assert_eq!(ids, [newer.id.as_str(), meta.id.as_str()]);
        let loaded: Loaded<Value> = storage.load_conversation(&meta.id);
        assert_eq!(loaded.value["messages"][0]["text"], "why");
        let raw = std::fs::read_to_string(
            dir.path()
                .join("conversations")
                .join(format!("{}.json", meta.id)),
        )
        .unwrap();
        assert!(raw.contains("\"version\": 1"));

        assert!(
            storage
                .update_conversation_meta(&meta.id, |meta| meta.title = "Renamed".into())
                .unwrap()
        );
        assert_eq!(
            storage
                .load_conversation_index()
                .value
                .get(&meta.id)
                .unwrap()
                .title,
            "Renamed"
        );
        assert!(storage.delete_conversation(&meta.id).unwrap());
        assert!(
            storage
                .load_conversation_index()
                .value
                .get(&meta.id)
                .is_none()
        );
        let gone: Loaded<Value> = storage.load_conversation(&meta.id);
        assert_eq!(gone.value, Value::Null);
        assert!(storage.delete_conversation("../escape").is_err());
        let invalid: Loaded<Value> = storage.load_conversation("../escape");
        assert_eq!(invalid.value, Value::Null);
    }

    #[test]
    fn history_is_capped_through_storage() {
        let dir = TempDir::new();
        let storage = Storage::with_options(
            dir.path(),
            Arc::new(crate::secrets::MemoryBackend::default()),
            StorageOptions {
                history_cap: 20,
                ..StorageOptions::default()
            },
        );
        let batch = (0..50)
            .map(|index| NewHistoryEntry {
                connection_id: index % 2,
                database: None,
                statement: format!("select {index}"),
                started_at: index.into(),
                duration_ms: 1,
                rows: None,
                status: HistoryStatus::Success,
                error: None,
            })
            .collect();
        storage.record_history_batch(batch).unwrap();
        let reopened = Storage::with_options(
            dir.path(),
            Arc::new(crate::secrets::MemoryBackend::default()),
            StorageOptions {
                history_cap: 20,
                ..StorageOptions::default()
            },
        );
        assert_eq!(reopened.prepare_history().unwrap().value.entries, 20);
        assert_eq!(reopened.clear_history(Some(0)).unwrap(), 10);
        assert_eq!(
            reopened.history(&HistoryFilter::recent(100)).unwrap().len(),
            10
        );
        assert_eq!(reopened.clear_history(None).unwrap(), 10);
    }

    #[test]
    fn map_documents_survive_a_reload() {
        use std::collections::BTreeMap;
        let dir = TempDir::new();
        let storage = memory_storage(&dir);
        let mut layouts: BTreeMap<String, BTreeMap<String, (f32, f32)>> = BTreeMap::new();
        layouts
            .entry(String::from("1:public"))
            .or_default()
            .insert(String::from("public.users"), (10., 20.));
        storage.save_diagrams(&layouts).unwrap();
        let loaded = storage.load_diagrams::<BTreeMap<String, BTreeMap<String, (f32, f32)>>>();
        assert!(loaded.issue.is_none(), "{:?}", loaded.issue);
        assert_eq!(loaded.value, layouts);
        storage.save_diagram_notes(&layouts).unwrap();
        let notes = storage.load_diagram_notes::<BTreeMap<String, BTreeMap<String, (f32, f32)>>>();
        assert!(notes.issue.is_none());
        assert_eq!(notes.value, layouts);
    }

    #[test]
    fn unavailable_keyring_keeps_secrets_for_the_session() {
        let dir = TempDir::new();
        let storage = Storage::with_backend(dir.path(), Arc::new(UnavailableBackend));
        let location = storage
            .set_secret(&SecretKey::Connection(1), Some("pw"))
            .unwrap();
        assert!(matches!(location, Some(SecretLocation::Session { .. })));
        assert_eq!(
            storage
                .secret(&SecretKey::Connection(1))
                .unwrap()
                .as_deref(),
            Some("pw")
        );
        assert!(storage.keyring_unavailable_reason().is_some());
    }
}
