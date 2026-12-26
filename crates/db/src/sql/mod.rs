mod classify;
pub(crate) mod position;
pub(crate) mod quote;
mod split;

pub use classify::{SchemaChange, read_only_blocked_term, returns_rows, schema_change};
pub use split::{
    Statement, backslash_escapes, has_lone_return, has_nested_comment, keywords_only,
    split_statements, split_statements_for, statement_at_offset, statement_ranges,
    strip_leading_comments,
};
