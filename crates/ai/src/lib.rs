mod agent;
mod assist;
mod cancel;
mod cli;
mod compact;
mod complete;
mod config;
mod db_tools;
mod decode;
mod embeddings;
mod endpoint;
mod engine;
mod error;
mod event;
mod folders;
mod message;
mod models;
mod prompt;
mod providers;
mod reasoning;
mod schema;
mod sql;
mod sql_fix;
mod text;
mod text_calls;
mod title;
mod tokens;
mod tool;
mod transport;
mod turn;

pub use agent::{
    AgentConfig, AgentEventStream, AgentHandle, AgentRun, ApprovalDecision, DEFAULT_MAX_STEPS,
    DEFAULT_TOOL_TIMEOUT_SECS, run_agent, run_agent_with,
};
pub use assist::{
    INLINE_TIMEOUT, InlineRequest, clean_completion, clean_inline, generate_sql, generate_sql_with,
    inline_completion, inline_completion_with, inline_messages,
};
pub use cancel::CancelToken;
pub use cli::{CliAgent, CliConfig, CliProbe, detect_clis, find_binary, probe_cli};
pub use compact::{SUMMARY_PROMPT, digest, shrink_tool_results, transcript};
pub use complete::{complete_text, complete_text_with, stream_chat, stream_chat_with};
pub use config::{
    AiConfig, DEFAULT_IDLE_TIMEOUT_SECS, DEFAULT_MAX_OUTPUT_TOKENS, DEFAULT_MAX_RETRIES, Provider,
    ReasoningEffort, WireFormat,
};
pub use db_tools::{
    ChartKind, ConnectionArgs, CreateIndexArgs, DatabaseTool, DatabaseToolCall, ExplainQueryArgs,
    ExportFormat, ExportResultsArgs, ImportFileArgs, ListTablesArgs, QUERY_ROWS_DEFAULT,
    QUERY_ROWS_MAX, RunQueryArgs, SAMPLE_ROWS_DEFAULT, SAMPLE_ROWS_MAX, SampleRowsArgs,
    SearchDocsArgs, ShowChartArgs, TableArgs, ToolSetOptions, UseDatabaseArgs, WriteQueryArgs,
    database_tool_requires_approval, database_tools,
};
pub use embeddings::{
    EmbeddingConfig, EmbeddingRequest, default_embedding_model, embed, embedding_request,
    parse_embedding, supports_embeddings,
};
pub use endpoint::{Endpoint, resolve_endpoint};
pub use error::{AiError, is_retryable_message, parse_error_body, retry_backoff};
pub use event::{AgentEvent, StopReason};
pub use folders::{
    FOLDER_GROUPING_SYSTEM_PROMPT, GeneratedFolder, fallback_folder, fast_folder_groups,
    folder_grouping_max_tokens, folder_grouping_messages, generate_folder_groups,
    generate_folder_groups_with, parse_folder_groups,
};
pub use message::{ChatMessage, ContentBlock, Role};
pub use models::{ModelsFormat, ModelsRequest, list_models, models_request, parse_models};
pub use prompt::{
    ConnectionContext, DEFAULT_SCHEMA_CHARS, FailedQuery, FeedbackNote, PromptContext,
    build_system_prompt, dialect_notes,
};
pub use providers::{OLLAMA_MAX_CONTEXT, build_request};
pub use reasoning::{Piece, ReasoningSplitter, split_reasoning};
pub use schema::{ForeignKey, SchemaColumn, SchemaSummary, SchemaTable};
pub use sql::{SqlClassification, StatementKind, classify_sql, is_read_only_sql};
pub use sql_fix::{
    FixType, SQL_FIX_MAX_COLUMNS, SQL_FIX_MAX_TABLES, SQL_FIX_SYSTEM_PROMPT, SqlFix, SqlFixRequest,
    generate_sql_fix, generate_sql_fix_with, parse_sql_fix, referenced_tables,
    should_offer_sql_fix, sql_fix_prompt, table_candidates,
};
pub use text::{CodeBlock, extract_code_blocks, extract_sql_blocks, strip_code_fence};
pub use title::{
    TITLE_MAX_CHARS, clean_title, fallback_title, generate_title, generate_title_with,
    title_messages,
};
pub use tokens::{
    estimate_message_tokens, estimate_request_tokens, estimate_tokens, estimate_tools_tokens,
    fit_history,
};
pub use tool::{
    DEFAULT_TOOL_OUTPUT_CHARS, NoTools, ToolContent, ToolExecutor, ToolInvocation, ToolResult,
    ToolSpec,
};
pub use transport::{
    ByteStream, HttpRequest, ReqwestTransport, ScriptedReply, ScriptedTransport, Transport,
    shared_transport,
};
