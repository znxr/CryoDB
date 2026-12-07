mod assistant;
mod connection;
mod console;
mod document;
mod driver;
mod history;
mod notification;
mod profile;
mod result;
mod saved_query;
mod schema;
mod search;
mod structure;

pub mod fixtures;

pub use assistant::{
    AssistantTool, Chart, ChartKind, ChartSeries, ChatMessage, ChatRole, Conversation, MessagePart,
    ToolCall, ToolCategory, ToolOutput, ToolStatus,
};
pub use connection::{Connection, ConnectionId, ConnectionStatus, Environment};
pub use console::{ConsoleLevel, ConsoleLine};
pub use document::{DocumentId, DocumentKind, QueryDocument};
pub use driver::{ConnectionField, DriverFamily, DriverInfo, DriverKind, QueryLanguage};
pub use history::{ExecutionStatus, HistoryDay, HistoryEntry};
pub use notification::{NotificationLevel, NotificationSeed};
pub use profile::{
    AuthKind, ConnectionProfile, SessionOptions, SshAuthKind, SshSettings, SslMode, SslSettings,
};
pub use result::{Column, ColumnType, ResultSet, Value};
pub use saved_query::SavedQuery;
pub use schema::{ObjectId, ObjectKind, SchemaObject};
pub use search::{SearchHit, search_catalog};
pub use structure::{
    ColumnDefinition, ConstraintDefinition, ConstraintKind, ForeignKeyDefinition, ForeignKeyRef,
    IndexDefinition, ReferentialAction, TableKind, TableStats, TableStructure, TriggerDefinition,
    TriggerTiming,
};
