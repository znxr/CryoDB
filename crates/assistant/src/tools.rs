use std::collections::HashSet;
use ui::t;

use ai::{DatabaseTool, ToolSpec};
use domain::{AssistantTool, ToolCategory};
use serde_json::{Value, json};
use ui::IconName;

pub(crate) const OPEN_IN_EDITOR: &str = "open_in_editor";
pub(crate) const OPEN_TABLE: &str = "open_table";
pub(crate) const DISCONNECT: &str = "disconnect";
const TITLE_SQL_CHARS: usize = 72;

const fn tool(
    name: &'static str,
    title: &'static str,
    description: &'static str,
    category: ToolCategory,
    requires_approval: bool,
) -> AssistantTool {
    AssistantTool {
        name,
        title,
        description,
        category,
        enabled_by_default: true,
        requires_approval,
    }
}

static TOOLS: [AssistantTool; 13] = [
    tool(
        "list_connections",
        "List connections",
        "Connections configured in Cryo",
        ToolCategory::Schema,
        false,
    ),
    tool(
        "list_databases",
        "List databases",
        "Databases on the active connection",
        ToolCategory::Schema,
        false,
    ),
    tool(
        "use_database",
        "Open database",
        "Connect and switch the active database",
        ToolCategory::Schema,
        false,
    ),
    tool(
        "list_tables",
        "List tables",
        "Tables and views with row estimates",
        ToolCategory::Schema,
        false,
    ),
    tool(
        "describe_table",
        "Describe table",
        "Columns, keys, indexes and constraints",
        ToolCategory::Schema,
        false,
    ),
    tool(
        "sample_rows",
        "Sample rows",
        "A few rows to learn value formats",
        ToolCategory::Read,
        false,
    ),
    tool(
        "run_query",
        "Run read-only query",
        "SELECT and other reads in a read-only transaction",
        ToolCategory::Read,
        false,
    ),
    tool(
        "explain_query",
        "Explain query",
        "Execution plan without running the query",
        ToolCategory::Read,
        false,
    ),
    tool(
        "write_query",
        "Run write statement",
        "INSERT, UPDATE, DELETE and DDL after your approval",
        ToolCategory::Write,
        true,
    ),
    tool(
        "create_index",
        "Create index",
        "CREATE INDEX after your approval",
        ToolCategory::Write,
        true,
    ),
    tool(
        OPEN_IN_EDITOR,
        "Open in editor",
        "Put proposed SQL in a new editor tab",
        ToolCategory::Export,
        false,
    ),
    tool(
        OPEN_TABLE,
        "Open table",
        "Show a table's rows or structure in a tab",
        ToolCategory::Export,
        false,
    ),
    tool(
        DISCONNECT,
        "Disconnect",
        "Close a connection",
        ToolCategory::Schema,
        false,
    ),
];

pub(crate) fn catalog() -> &'static [AssistantTool] {
    &TOOLS
}

pub(crate) fn tool_info(name: &str) -> Option<&'static AssistantTool> {
    TOOLS.iter().find(|tool| tool.name == name)
}

pub(crate) fn default_tools() -> HashSet<&'static str> {
    TOOLS
        .iter()
        .filter(|tool| tool.enabled_by_default)
        .map(|tool| tool.name)
        .collect()
}

pub(crate) fn tool_icon(name: &str, category: ToolCategory) -> IconName {
    if name == OPEN_IN_EDITOR {
        return IconName::FilePlus;
    }
    if name == OPEN_TABLE {
        return IconName::Table;
    }
    if name == DISCONNECT {
        return IconName::Unplug;
    }
    match category {
        ToolCategory::Schema => IconName::ListTree,
        ToolCategory::Read => IconName::Table2,
        ToolCategory::Write => IconName::Pencil,
        ToolCategory::Export => IconName::Download,
        ToolCategory::Docs => IconName::FileText,
    }
}

fn open_table_spec() -> ToolSpec {
    ToolSpec::new(
        OPEN_TABLE,
        "Open a table or view in a Cryo tab so the user sees it: its rows (view = data) or its columns, indexes and keys (view = structure). Connects first if needed.",
        json!({
            "type": "object",
            "properties": {
                "connection": {"type": "string", "description": "Connection id from list_connections. Omit to use the active connection."},
                "schema": {"type": "string", "description": "Schema or database that holds the table. Omit for the default."},
                "table": {"type": "string", "description": "Table or view name."},
                "view": {"type": "string", "enum": ["data", "structure"], "default": "data"}
            },
            "required": ["table"],
            "additionalProperties": false,
        }),
    )
}

fn disconnect_spec() -> ToolSpec {
    ToolSpec::new(
        DISCONNECT,
        "Close a connection, as the user would from the explorer. Open editor tabs stay but cannot run until it reconnects.",
        json!({
            "type": "object",
            "properties": {
                "connection": {"type": "string", "description": "Connection id from list_connections. Omit for the active connection."}
            },
            "additionalProperties": false,
        }),
    )
}

fn open_in_editor_spec() -> ToolSpec {
    ToolSpec::new(
        OPEN_IN_EDITOR,
        "Open SQL in a new editor tab for the user to review and run. Use it when the user asks for a query to keep, edit or run themselves, or when a change is better run by hand.",
        json!({
            "type": "object",
            "properties": {
                "sql": {"type": "string", "description": "The full SQL to place in the editor."},
                "title": {"type": "string", "description": "A short tab title, at most five words."}
            },
            "required": ["sql"],
            "additionalProperties": false,
        }),
    )
}

pub(crate) struct ToolPolicy {
    pub writes: bool,
    pub approve_writes: bool,
}

pub(crate) fn specs(enabled: &HashSet<&'static str>, policy: &ToolPolicy) -> Vec<ToolSpec> {
    TOOLS
        .iter()
        .filter(|tool| enabled.contains(tool.name))
        .filter(|tool| policy.writes || tool.category != ToolCategory::Write)
        .filter_map(|tool| {
            if tool.name == OPEN_IN_EDITOR {
                return Some(open_in_editor_spec());
            }
            if tool.name == OPEN_TABLE {
                return Some(open_table_spec());
            }
            if tool.name == DISCONNECT {
                return Some(disconnect_spec());
            }
            let mut spec = DatabaseTool::from_name(tool.name)?.spec();
            if !policy.approve_writes {
                spec.requires_approval = false;
            }
            Some(spec)
        })
        .collect()
}

fn text_arg<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(crate) fn one_line(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(limit) {
        Some((index, _)) => format!("{}…", &flat[..index]),
        None => flat,
    }
}

fn qualified(arguments: &Value) -> String {
    let table = text_arg(arguments, "table").unwrap_or("table");
    match text_arg(arguments, "schema") {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_string(),
    }
}

pub(crate) fn tool_title(name: &str, arguments: &Value) -> String {
    let sql = || {
        text_arg(arguments, "sql")
            .map(|sql| one_line(sql, TITLE_SQL_CHARS))
            .unwrap_or_default()
    };
    match name {
        "list_tables" => match text_arg(arguments, "schema") {
            Some(schema) => format!("List tables in {schema}"),
            None => String::from(t("List tables")),
        },
        "describe_table" => format!("Describe {}", qualified(arguments)),
        "sample_rows" => {
            let limit = arguments
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(ai::SAMPLE_ROWS_DEFAULT));
            format!("Sample {limit} rows from {}", qualified(arguments))
        }
        "run_query" => format!("Query · {}", sql()),
        "explain_query" => format!("Explain · {}", sql()),
        "write_query" => match text_arg(arguments, "summary") {
            Some(summary) => one_line(summary, TITLE_SQL_CHARS),
            None => format!("Write · {}", sql()),
        },
        "create_index" => {
            let columns = arguments
                .get("columns")
                .and_then(Value::as_array)
                .map(|columns| {
                    columns
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            format!("Create index on {} ({columns})", qualified(arguments))
        }
        "use_database" => match text_arg(arguments, "database") {
            Some(database) => format!("Open database {database}"),
            None => String::from(t("Open database")),
        },
        OPEN_TABLE => match text_arg(arguments, "view") {
            Some("structure") => format!("Open structure of {}", qualified(arguments)),
            _ => format!("Open {}", qualified(arguments)),
        },
        DISCONNECT => String::from(t("Disconnect")),
        OPEN_IN_EDITOR => match text_arg(arguments, "title") {
            Some(title) => format!("Open “{title}” in the editor"),
            None => String::from(t("Open SQL in the editor")),
        },
        other => tool_info(other).map_or_else(|| other.to_string(), |tool| tool.title.into()),
    }
}

pub(crate) fn display_arguments(arguments: &Value) -> String {
    let Some(object) = arguments.as_object() else {
        return arguments.to_string();
    };
    let Some(sql) = object.get("sql").and_then(Value::as_str) else {
        return serde_json::to_string_pretty(arguments).unwrap_or_else(|_| arguments.to_string());
    };
    let mut lines = object
        .iter()
        .filter(|(key, value)| key.as_str() != "sql" && !value.is_null())
        .map(|(key, value)| match value {
            Value::String(text) => format!("-- {key}: {text}"),
            other => format!("-- {key}: {other}"),
        })
        .collect::<Vec<_>>();
    lines.push(sql.trim().to_string());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_tool_has_a_spec() {
        let policy = ToolPolicy {
            writes: true,
            approve_writes: true,
        };
        let specs = specs(&default_tools(), &policy);
        assert_eq!(specs.len(), TOOLS.len());
        for tool in catalog() {
            let spec = specs.iter().find(|spec| spec.name == tool.name).unwrap();
            assert_eq!(spec.requires_approval, tool.requires_approval);
        }
    }

    #[test]
    fn read_only_policies_drop_write_tools() {
        let specs = specs(
            &default_tools(),
            &ToolPolicy {
                writes: false,
                approve_writes: true,
            },
        );
        assert!(
            specs
                .iter()
                .all(|spec| spec.name != "write_query" && spec.name != "create_index")
        );
    }

    #[test]
    fn titles_and_arguments_read_well() {
        let args = json!({"sql": "SELECT *\n  FROM users", "limit": 10});
        assert_eq!(
            tool_title("run_query", &args),
            "Query · SELECT * FROM users"
        );
        assert_eq!(
            display_arguments(&args),
            "-- limit: 10\nSELECT *\n  FROM users"
        );
        assert_eq!(
            tool_title(
                "describe_table",
                &json!({"schema": "public", "table": "orders"})
            ),
            "Describe public.orders"
        );
        assert_eq!(display_arguments(&json!({})), "{}");
    }
}
