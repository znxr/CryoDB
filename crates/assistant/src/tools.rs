use std::collections::HashSet;
use ui::t;

use ai::{DatabaseTool, ToolSpec};
use domain::{AssistantTool, ToolCategory};
use serde_json::{Value, json};
use ui::IconName;

pub(crate) const OPEN_IN_EDITOR: &str = "open_in_editor";
pub(crate) const OPEN_TABLE: &str = "open_table";
pub(crate) const DISCONNECT: &str = "disconnect";
pub(crate) const DIAGRAM_OPEN: &str = "diagram_open";
pub(crate) const DIAGRAM_FOCUS: &str = "diagram_focus";
pub(crate) const DIAGRAM_ARRANGE: &str = "diagram_arrange";
pub(crate) const DIAGRAM_AREA: &str = "diagram_area";
pub(crate) const DIAGRAM_NOTE: &str = "diagram_note";
pub(crate) const DIAGRAM_CHANGE: &str = "diagram_change";
pub(crate) const SHOW_CHART: &str = "show_chart";
pub(crate) const IMPORT_FILE: &str = "import_file";
pub(crate) const EXPORT_RESULTS: &str = "export_results";
pub(crate) const OPEN_TOOL: &str = "open_tool";
pub(crate) const SAVE_QUERY: &str = "save_query";
pub(crate) const SEARCH_HISTORY: &str = "search_history";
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

static TOOLS: [AssistantTool; 25] = [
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
        SHOW_CHART,
        "Show chart",
        "Bar, line or pie charts drawn in the chat",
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
        IMPORT_FILE,
        "Import file",
        "Load a CSV, JSON or Excel file into a table after your approval",
        ToolCategory::Write,
        true,
    ),
    tool(
        EXPORT_RESULTS,
        "Save to file",
        "Save query rows as Excel, CSV or JSON where you choose",
        ToolCategory::Export,
        false,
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
        OPEN_TOOL,
        "Open a Cryo tool",
        "Transfer, import, compare schemas, backup, activity, roles or a connection form",
        ToolCategory::Export,
        false,
    ),
    tool(
        SAVE_QUERY,
        "Save query",
        "Keep a query in Saved queries",
        ToolCategory::Export,
        false,
    ),
    tool(
        SEARCH_HISTORY,
        "Search history",
        "Find statements you ran before",
        ToolCategory::Read,
        false,
    ),
    tool(
        DISCONNECT,
        "Disconnect",
        "Close a connection",
        ToolCategory::Schema,
        false,
    ),
    tool(
        DIAGRAM_OPEN,
        "Open diagram",
        "Open the schema diagram and read its tables",
        ToolCategory::Diagram,
        false,
    ),
    tool(
        DIAGRAM_FOCUS,
        "Focus on diagram",
        "Center the diagram on tables or a column",
        ToolCategory::Diagram,
        false,
    ),
    tool(
        DIAGRAM_ARRANGE,
        "Arrange diagram",
        "Lay out the diagram automatically",
        ToolCategory::Diagram,
        false,
    ),
    tool(
        DIAGRAM_AREA,
        "Draw area",
        "Group tables inside a named, coloured area",
        ToolCategory::Diagram,
        false,
    ),
    tool(
        DIAGRAM_NOTE,
        "Add note",
        "Pin a note on the diagram",
        ToolCategory::Diagram,
        false,
    ),
    tool(
        DIAGRAM_CHANGE,
        "Queue schema changes",
        "Draw schema changes on the diagram for you to review and apply",
        ToolCategory::Diagram,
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
    if name == DIAGRAM_CHANGE {
        return IconName::Pencil;
    }
    if name == SHOW_CHART {
        return IconName::BarChart;
    }
    if name == IMPORT_FILE {
        return IconName::Upload;
    }
    if name == OPEN_TOOL {
        return IconName::ExternalLink;
    }
    if name == SAVE_QUERY {
        return IconName::Bookmark;
    }
    if name == SEARCH_HISTORY {
        return IconName::History;
    }
    match category {
        ToolCategory::Diagram => IconName::Workflow,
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

pub(crate) fn is_diagram_tool(name: &str) -> bool {
    matches!(
        name,
        DIAGRAM_OPEN
            | DIAGRAM_FOCUS
            | DIAGRAM_ARRANGE
            | DIAGRAM_AREA
            | DIAGRAM_NOTE
            | DIAGRAM_CHANGE
    )
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn diagram_spec(name: &str) -> Option<ToolSpec> {
    let colors = json!(["violet", "blue", "green", "amber", "rose", "gray"]);
    let tables = json!({"type": "array", "items": {"type": "string"}, "description": "Table names as listed by diagram_open (schema.table when names repeat)."});
    Some(match name {
        DIAGRAM_OPEN => ToolSpec::new(
            DIAGRAM_OPEN,
            "Open the schema (ER) diagram in a Cryo tab, or switch to it, and return its tables, columns, relations, areas, notes and pending changes. Call it before the other diagram tools when you don't know the tables yet.",
            object(
                json!({
                    "connection": {"type": "string", "description": "Connection id from list_connections. Omit for the active connection."},
                    "schema": {"type": "string", "description": "Only draw this schema. Omit to draw every schema."}
                }),
                &[],
            ),
        ),
        DIAGRAM_FOCUS => ToolSpec::new(
            DIAGRAM_FOCUS,
            "Move the diagram's view to one or more tables so the user sees them, highlighting the first one (and a column when given). Hidden tables are shown again.",
            object(
                json!({
                    "tables": tables,
                    "column": {"type": "string", "description": "A column of the first table to highlight."}
                }),
                &["tables"],
            ),
        ),
        DIAGRAM_ARRANGE => ToolSpec::new(
            DIAGRAM_ARRANGE,
            "Rearrange every table on the diagram automatically (related tables grouped in layers) and fit the view.",
            object(json!({}), &[]),
        ),
        DIAGRAM_AREA => ToolSpec::new(
            DIAGRAM_AREA,
            "Draw a named, coloured area around tables to group them (for example by domain). Tables are moved next to each other when other tables are in the way. An existing area with the same name is redrawn.",
            object(
                json!({
                    "name": {"type": "string", "description": "Short area title."},
                    "tables": tables,
                    "color": {"type": "string", "enum": colors}
                }),
                &["name", "tables"],
            ),
        ),
        DIAGRAM_NOTE => ToolSpec::new(
            DIAGRAM_NOTE,
            "Pin a sticky note on the diagram, next to a table when one is given. Use it to explain a table, a relation or a design concern.",
            object(
                json!({
                    "text": {"type": "string", "description": "The note text (plain text)."},
                    "table": {"type": "string", "description": "Table to pin the note next to."}
                }),
                &["text"],
            ),
        ),
        DIAGRAM_CHANGE => ToolSpec::new(
            DIAGRAM_CHANGE,
            "Draw schema changes on the diagram as pending changes. Nothing runs: the user reviews the generated SQL and applies it from the diagram. Changes are checked in order, each one sees the previous ones, and none is queued if any is invalid.",
            object(
                json!({
                    "changes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "action": {"type": "string", "enum": ["create_table", "rename_table", "drop_table", "add_column", "rename_column", "drop_column", "alter_column", "add_foreign_key", "drop_foreign_key"]},
                                "table": {"type": "string", "description": "Table the change applies to (the new table for create_table)."},
                                "column": {"type": "string", "description": "Column for add/rename/drop/alter_column; the referencing column for a one-column foreign key."},
                                "type": {"type": "string", "description": "Column type for add_column and alter_column, in the engine's SQL."},
                                "nullable": {"type": "boolean", "description": "add_column/alter_column: whether NULL is allowed (default true for new columns, unchanged for alter_column)."},
                                "to": {"type": "string", "description": "New name for rename_table and rename_column."},
                                "columns": {
                                    "description": "create_table: column objects {name, type, nullable, primary_key}. add_foreign_key: referencing column names for a composite key.",
                                    "type": "array",
                                    "items": {}
                                },
                                "references_table": {"type": "string"},
                                "references_column": {"type": "string"},
                                "references_columns": {"type": "array", "items": {"type": "string"}},
                                "constraint": {"type": "string", "description": "Foreign key name for drop_foreign_key (or give column)."}
                            },
                            "required": ["action", "table"]
                        }
                    }
                }),
                &["changes"],
            ),
        ),
        _ => return None,
    })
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
            if tool.name == OPEN_TOOL {
                return Some(crate::apptools::open_tool_spec());
            }
            if tool.name == SAVE_QUERY {
                return Some(crate::apptools::save_query_spec());
            }
            if tool.name == SEARCH_HISTORY {
                return Some(crate::apptools::search_history_spec());
            }
            if is_diagram_tool(tool.name) {
                if tool.name == DIAGRAM_CHANGE && !policy.writes {
                    return None;
                }
                return diagram_spec(tool.name);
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

fn list_arg(arguments: &Value, key: &str) -> String {
    arguments
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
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
            Some(schema) => ui::tf("List tables in {}", &[&schema]),
            None => String::from(t("List tables")),
        },
        "describe_table" => ui::tf("Describe {}", &[&qualified(arguments)]),
        "sample_rows" => {
            let limit = arguments
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(ai::SAMPLE_ROWS_DEFAULT));
            ui::tf("Sample {} rows from {}", &[&limit, &qualified(arguments)])
        }
        "run_query" => ui::tf("Query · {}", &[&sql()]),
        "explain_query" => ui::tf("Explain · {}", &[&sql()]),
        "write_query" => match text_arg(arguments, "summary") {
            Some(summary) => one_line(summary, TITLE_SQL_CHARS),
            None => ui::tf("Write · {}", &[&sql()]),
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
            ui::tf(
                "Create index on {} ({})",
                &[&qualified(arguments), &columns],
            )
        }
        "use_database" => match text_arg(arguments, "database") {
            Some(database) => ui::tf("Open database {}", &[&database]),
            None => String::from(t("Open database")),
        },
        OPEN_TABLE => match text_arg(arguments, "view") {
            Some("structure") => ui::tf("Open structure of {}", &[&qualified(arguments)]),
            _ => ui::tf("Open {}", &[&qualified(arguments)]),
        },
        DISCONNECT => String::from(t("Disconnect")),
        OPEN_TOOL => match text_arg(arguments, "tool") {
            Some("transfer") => String::from(t("Open Transfer")),
            Some("import_data") => String::from(t("Open the file import")),
            Some("compare_schemas") => String::from(t("Open Compare schemas")),
            Some("backup") => String::from(t("Open Backup")),
            Some("server_activity") => String::from(t("Open Server activity")),
            Some("roles") => String::from(t("Open Roles")),
            Some("new_connection") => String::from(t("Open the new connection form")),
            Some("edit_connection") => String::from(t("Open the connection settings")),
            _ => String::from(t("Open a Cryo tool")),
        },
        SAVE_QUERY => ui::tf(
            "Save query · {}",
            &[&one_line(
                text_arg(arguments, "name").unwrap_or_default(),
                TITLE_SQL_CHARS,
            )],
        ),
        SEARCH_HISTORY => match text_arg(arguments, "text") {
            Some(text) => ui::tf("Search history · {}", &[&one_line(text, TITLE_SQL_CHARS)]),
            None => String::from(t("Read recent history")),
        },
        SHOW_CHART => match text_arg(arguments, "title") {
            Some(title) => ui::tf("Chart · {}", &[&one_line(title, TITLE_SQL_CHARS)]),
            None => ui::tf("Chart · {}", &[&sql()]),
        },
        IMPORT_FILE => ui::tf("Import a file into {}", &[&qualified(arguments)]),
        EXPORT_RESULTS => {
            let format = match text_arg(arguments, "format") {
                Some("xlsx") => "Excel",
                Some("csv") => "CSV",
                Some("tsv") => "TSV",
                Some("json") => "JSON",
                Some("markdown") => "Markdown",
                _ => "file",
            };
            ui::tf("Save as {} · {}", &[&format, &sql()])
        }
        DIAGRAM_OPEN => match text_arg(arguments, "schema") {
            Some(schema) => ui::tf("Open the diagram of {}", &[&schema]),
            None => String::from(t("Open the schema diagram")),
        },
        DIAGRAM_FOCUS => {
            let tables = list_arg(arguments, "tables");
            match text_arg(arguments, "column") {
                Some(column) => ui::tf("Focus {} on the diagram", &[&format!("{tables}.{column}")]),
                None => ui::tf("Focus {} on the diagram", &[&tables]),
            }
        }
        DIAGRAM_ARRANGE => String::from(t("Arrange the diagram")),
        DIAGRAM_AREA => ui::tf(
            "Draw the area {}",
            &[&text_arg(arguments, "name").unwrap_or_default()],
        ),
        DIAGRAM_NOTE => match text_arg(arguments, "table") {
            Some(table) => ui::tf("Pin a note to {}", &[&table]),
            None => String::from(t("Add a note to the diagram")),
        },
        DIAGRAM_CHANGE => {
            let count = arguments
                .get("changes")
                .and_then(Value::as_array)
                .map_or(1, Vec::len);
            if count == 1 {
                String::from(t("Queue a schema change"))
            } else {
                ui::tf("Queue {} schema changes", &[&count])
            }
        }
        OPEN_IN_EDITOR => match text_arg(arguments, "title") {
            Some(title) => ui::tf("Open “{}” in the editor", &[&title]),
            None => String::from(t("Open SQL in the editor")),
        },
        other => tool_info(other).map_or_else(|| other.to_string(), |tool| t(tool.title).into()),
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
        assert!(specs.iter().all(|spec| spec.name != "write_query"
            && spec.name != "create_index"
            && spec.name != DIAGRAM_CHANGE));
        assert!(specs.iter().any(|spec| spec.name == DIAGRAM_AREA));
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
