pub mod auth;
mod cancel;
mod catalog;
mod client;
mod connect;
mod decode;
mod error;
mod execute;
mod explain;
mod format;
mod meta;
mod native;
mod outcome;
mod params;
mod pool;
mod result;
mod script;
mod session;
pub mod sql;
mod structure;
pub mod tools;
mod transaction;
pub mod tunnel;
mod types;
mod url;
mod version;

pub use cancel::CancelToken;
pub use catalog::{GROUP_FUNCTIONS, GROUP_SEQUENCES, GROUP_TABLES, GROUP_VIEWS};
pub use client::{Client, verifies_tls_version};
pub use connect::create_sqlite_file;
pub use error::DbError;
pub use explain::Plan;
pub use format::{compact_count, pretty_size};
#[cfg(feature = "redis")]
pub use native::kv::edit::{KeyRead, KeyShape, key_read};
pub use outcome::{
    DEFAULT_ROW_LIMIT, ExecuteOptions, Notice, NoticeLevel, Output, StatementOutcome,
};
pub use params::{
    ConnectParams, DEFAULT_APPLICATION_NAME, DEFAULT_CONNECT_TIMEOUT, SslMode, is_supported,
};
pub use result::{ColumnInfo, QueryResult};
pub use script::script_ranges;
pub use session::Session;
pub use transaction::{begin_statement, supports_transactions};
pub use version::ServerVersion;
