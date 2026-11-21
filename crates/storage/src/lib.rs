mod ai_config;
mod clock;
mod connection;
mod connection_book;
mod conversations;
mod cryodb;
mod deferred;
mod document;
mod error;
mod external;
mod history;
mod import;
mod paths;
mod saved_queries;
mod secrets;
mod settings;
mod storage;
mod workspace_state;

#[cfg(test)]
mod test_support;

pub use ai_config::{AiConfig, AiProviderConfig, providers};
pub use clock::now_unix;
pub use connection::{
    ConnectionOptions, SshConfig, SslConfig, StoredConnection, drivers, environments,
};
pub use connection_book::ConnectionBook;
pub use conversations::{
    ConversationIndex, ConversationMeta, is_valid_conversation_id, new_conversation_id,
};
pub use cryodb::{
    CryoDbSnapshot, CryoDbSource, ImportedAi, ImportedAiProvider, ImportedConnection,
    ImportedHistory, candidate_dirs as cryodb_candidate_dirs,
    read_snapshot as read_cryodb_snapshot,
};
pub use deferred::DEFAULT_DEBOUNCE;
pub use error::{LoadIssue, LoadIssueKind, Loaded, StorageError};
pub use external::{
    ExternalApp, ExternalConnections, ExternalImportReport, external_locations, parse_external,
    read_external,
};
pub use history::{
    DEFAULT_HISTORY_CAP, HistoryEntry, HistoryFilter, HistoryStats, HistoryStatus, MAX_ERROR_CHARS,
    MAX_STATEMENT_CHARS, NewHistoryEntry,
};
pub use import::{CRYODB_FOLDER, CryoDbImportReport};
pub use paths::{CONFIG_DIR_ENV, Platform, config_dir, resolve_config_dir};
pub use saved_queries::{NewSavedQuery, SavedFolder, SavedQuery, SavedQueryLibrary};
pub use secrets::{
    KeyringBackend, MemoryBackend, SECRET_SERVICE, SecretBackend, SecretError, SecretKey,
    SecretLocation,
};
pub use settings::{
    AppearanceSection, AssistantSection, ConnectionsSection, EditorSection, ResultsSection,
    StoredSettings, UpdatesSection,
};
pub use storage::{Storage, StorageOptions};
pub use workspace_state::{TabState, WindowState, WorkspaceState};
