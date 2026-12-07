use crate::{AssistantTool, ToolCategory};

const TOOLS: &[AssistantTool] = &[
    AssistantTool {
        name: "list_connections",
        title: "List connections",
        description: "Lists configured connections with driver, environment and status.",
        category: ToolCategory::Schema,
        enabled_by_default: true,
        requires_approval: false,
    },
    AssistantTool {
        name: "list_tables",
        title: "List tables",
        description: "Lists tables, views and collections in a schema with row estimates and sizes.",
        category: ToolCategory::Schema,
        enabled_by_default: true,
        requires_approval: false,
    },
    AssistantTool {
        name: "describe_table",
        title: "Describe table",
        description: "Returns columns, types, keys, indexes and constraints for one table.",
        category: ToolCategory::Schema,
        enabled_by_default: true,
        requires_approval: false,
    },
    AssistantTool {
        name: "sample_rows",
        title: "Sample rows",
        description: "Reads up to 20 rows from a table to understand what the data looks like.",
        category: ToolCategory::Read,
        enabled_by_default: true,
        requires_approval: false,
    },
    AssistantTool {
        name: "run_query",
        title: "Run read-only query",
        description: "Executes a SELECT inside a read-only transaction with a row limit and timeout.",
        category: ToolCategory::Read,
        enabled_by_default: true,
        requires_approval: false,
    },
    AssistantTool {
        name: "explain_query",
        title: "Explain query",
        description: "Runs EXPLAIN, optionally with ANALYZE and BUFFERS, and returns the plan.",
        category: ToolCategory::Read,
        enabled_by_default: true,
        requires_approval: false,
    },
    AssistantTool {
        name: "write_query",
        title: "Run write statement",
        description: "Executes INSERT, UPDATE, DELETE or DDL. Every call waits for your approval.",
        category: ToolCategory::Write,
        enabled_by_default: false,
        requires_approval: true,
    },
    AssistantTool {
        name: "create_index",
        title: "Create index",
        description: "Proposes an index and builds it CONCURRENTLY once you approve it.",
        category: ToolCategory::Write,
        enabled_by_default: true,
        requires_approval: true,
    },
    AssistantTool {
        name: "export_results",
        title: "Export results",
        description: "Saves a result set as CSV, JSON or Parquet to your downloads folder.",
        category: ToolCategory::Export,
        enabled_by_default: true,
        requires_approval: false,
    },
    AssistantTool {
        name: "search_docs",
        title: "Search docs",
        description: "Searches Cryo and driver documentation for errors, settings and syntax.",
        category: ToolCategory::Docs,
        enabled_by_default: true,
        requires_approval: false,
    },
];

const MODELS: &[&str] = &["Claude Opus 5.5", "Claude Sonnet 5.5", "Claude Haiku 4.5"];

const SUGGESTIONS: &[&str] = &[
    "Which tables grew the most this week?",
    "Explain the slowest query I ran today",
    "Find orders without a matching user",
    "Write a query for monthly revenue by plan",
    "Suggest indexes for public.orders",
];

pub fn assistant_tools() -> &'static [AssistantTool] {
    TOOLS
}

pub fn assistant_models() -> &'static [&'static str] {
    MODELS
}

pub fn assistant_suggestions() -> &'static [&'static str] {
    SUGGESTIONS
}
