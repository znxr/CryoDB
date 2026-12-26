mod classify;
pub(crate) mod position;
pub(crate) mod quote;
mod split;

pub use classify::{SchemaChange, read_only_blocked_term, returns_rows, schema_change};
pub use split::{
    Statement, backslash_escapes, has_nested_comment, split_statements, split_statements_for,
    statement_at_offset, statement_ranges, strip_leading_comments,
};
