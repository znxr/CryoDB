use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::sql::{is_read_only_sql, is_single_statement};
use crate::tool::ToolSpec;

pub const SAMPLE_ROWS_DEFAULT: u32 = 10;
pub const SAMPLE_ROWS_MAX: u32 = 50;
pub const QUERY_ROWS_DEFAULT: u32 = 100;
pub const QUERY_ROWS_MAX: u32 = 1_000;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseTool {
    ListConnections,
    ListDatabases,
    UseDatabase,
    ListTables,
    DescribeTable,
    SampleRows,
    RunQuery,
    ExplainQuery,
    WriteQuery,
    CreateIndex,
    ExportResults,
    ImportFile,
    ShowChart,
    SearchDocs,
}

impl DatabaseTool {
    pub const ALL: [Self; 14] = [
        Self::ListConnections,
        Self::ListDatabases,
        Self::UseDatabase,
        Self::ListTables,
        Self::DescribeTable,
        Self::SampleRows,
        Self::RunQuery,
        Self::ExplainQuery,
        Self::WriteQuery,
        Self::CreateIndex,
        Self::ExportResults,
        Self::ImportFile,
        Self::ShowChart,
        Self::SearchDocs,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::ListConnections => "list_connections",
            Self::ListDatabases => "list_databases",
            Self::UseDatabase => "use_database",
            Self::ListTables => "list_tables",
            Self::DescribeTable => "describe_table",
            Self::SampleRows => "sample_rows",
            Self::RunQuery => "run_query",
            Self::ExplainQuery => "explain_query",
            Self::WriteQuery => "write_query",
            Self::CreateIndex => "create_index",
            Self::ExportResults => "export_results",
            Self::ImportFile => "import_file",
            Self::ShowChart => "show_chart",
            Self::SearchDocs => "search_docs",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::ListConnections => "List connections",
            Self::ListDatabases => "List databases",
            Self::UseDatabase => "Open database",
            Self::ListTables => "List tables",
            Self::DescribeTable => "Describe table",
            Self::SampleRows => "Sample rows",
            Self::RunQuery => "Run read-only query",
            Self::ExplainQuery => "Explain query",
            Self::WriteQuery => "Run write statement",
            Self::CreateIndex => "Create index",
            Self::ExportResults => "Export results",
            Self::ImportFile => "Import file",
            Self::ShowChart => "Show chart",
            Self::SearchDocs => "Search docs",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }

    pub const fn is_write(self) -> bool {
        matches!(
            self,
            Self::WriteQuery | Self::CreateIndex | Self::ImportFile
        )
    }

    pub fn spec(self) -> ToolSpec {
        let connection = json!({
            "type": "string",
            "description": "Connection id from list_connections. Omit to use the active connection."
        });
        let schema = json!({
            "type": "string",
            "description": "Schema or namespace, for example public. Omit for the default schema."
        });
        let table =
            json!({"type": "string", "description": "Table or view name without the schema."});
        let (description, parameters) = match self {
            Self::ListConnections => (
                "List the database connections configured in Cryo with their id, driver, environment and whether they are read-only.",
                object(json!({}), &[]),
            ),
            Self::ListDatabases => (
                "List the databases (catalogs) available on a connection.",
                object(json!({"connection": connection}), &[]),
            ),
            Self::UseDatabase => (
                "Connect to a connection (opening it if it is closed) and make `database` its active database, as if the user picked it in Cryo. Later tools and queries on that connection use this database. Call it when the user asks to work in a specific database.",
                object(
                    json!({
                        "connection": connection,
                        "database": {"type": "string", "description": "Database name from list_databases."}
                    }),
                    &["database"],
                ),
            ),
            Self::ListTables => (
                "List tables and views in a schema with their kind and estimated row count. Use this before guessing table names.",
                object(json!({"connection": connection, "schema": schema}), &[]),
            ),
            Self::DescribeTable => (
                "Describe one table: columns with types and nullability, primary key, indexes, foreign keys and constraints. Call it before writing SQL against a table you have not described yet.",
                object(
                    json!({"connection": connection, "schema": schema, "table": table}),
                    &["table"],
                ),
            ),
            Self::SampleRows => (
                "Read a few rows from a table to learn value formats (dates, enums, JSON shapes). Never use it to answer counting or aggregate questions.",
                object(
                    json!({
                        "connection": connection,
                        "schema": schema,
                        "table": table,
                        "limit": {"type": "integer", "minimum": 1, "maximum": SAMPLE_ROWS_MAX, "default": SAMPLE_ROWS_DEFAULT}
                    }),
                    &["table"],
                ),
            ),
            Self::RunQuery => (
                "Run one SQL query inside a read-only transaction and return at most `limit` rows. The user sees the results too. Use it for SELECT, WITH ... SELECT, SHOW and similar reads; use write_query for changes.",
                object(
                    json!({
                        "connection": connection,
                        "sql": {"type": "string", "description": "A single SQL statement in the connection's dialect."},
                        "read_only": {"type": "boolean", "default": true, "description": "Keep true. False requires the user's approval."},
                        "limit": {"type": "integer", "minimum": 1, "maximum": QUERY_ROWS_MAX, "default": QUERY_ROWS_DEFAULT}
                    }),
                    &["sql"],
                ),
            ),
            Self::ExplainQuery => (
                "Return the execution plan of a query without running it. Use it before queries that may scan large tables. analyze=true executes the query to collect real timings.",
                object(
                    json!({
                        "connection": connection,
                        "sql": {"type": "string"},
                        "analyze": {"type": "boolean", "default": false}
                    }),
                    &["sql"],
                ),
            ),
            Self::WriteQuery => (
                "Run a statement that changes data or schema (INSERT, UPDATE, DELETE, DDL). The user must approve every call and sees the exact SQL first. Prefer one statement per call and include a WHERE clause on UPDATE and DELETE.",
                object(
                    json!({
                        "connection": connection,
                        "sql": {"type": "string"},
                        "summary": {"type": "string", "description": "One sentence telling the user what the statement does."}
                    }),
                    &["sql"],
                ),
            ),
            Self::CreateIndex => (
                "Create an index on a table. The user must approve it. Explain the expected benefit before calling.",
                object(
                    json!({
                        "connection": connection,
                        "schema": schema,
                        "table": table,
                        "columns": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                        "name": {"type": "string", "description": "Index name. Omit to derive one from the table and columns."},
                        "unique": {"type": "boolean", "default": false}
                    }),
                    &["table", "columns"],
                ),
            ),
            Self::ExportResults => (
                "Save the rows of a read-only query to a file. Cryo asks the user where to save it, so call it when the user wants the data as a file (Excel, CSV, JSON...). At most 100000 rows.",
                object(
                    json!({
                        "connection": connection,
                        "format": {"type": "string", "enum": ["csv", "tsv", "json", "xlsx", "markdown"], "description": "xlsx for Excel."},
                        "sql": {"type": "string", "description": "A read-only query whose rows are saved."},
                        "file_name": {"type": "string", "description": "Suggested file name without the folder."}
                    }),
                    &["format", "sql"],
                ),
            ),
            Self::ImportFile => (
                "Load a CSV, TSV, JSON or Excel file into a table. Cryo asks the user to pick the file after they approve, so you never see its path. The first row (or the JSON keys) names the columns. A missing table is created with column types guessed from the data; an existing table gets the rows appended, matching columns by name.",
                object(
                    json!({
                        "connection": connection,
                        "schema": schema,
                        "table": {"type": "string", "description": "Table that receives the rows; created when it does not exist."},
                        "create": {"type": "boolean", "default": true, "description": "Create the table when it does not exist."}
                    }),
                    &["table"],
                ),
            ),
            Self::ShowChart => (
                "Draw a chart in the chat from a read-only query: bar to compare categories, line for values over time, pie for the share of a whole. The query returns one label column (x) and one or more numeric columns (y), already aggregated and sorted; at most 200 rows are drawn.",
                object(
                    json!({
                        "connection": connection,
                        "sql": {"type": "string", "description": "A read-only query returning the label column and the value columns."},
                        "kind": {"type": "string", "enum": ["bar", "line", "pie"]},
                        "x": {"type": "string", "description": "Column with the labels (categories or dates)."},
                        "y": {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 4, "description": "Numeric columns to draw; pie uses the first one."},
                        "title": {"type": "string", "description": "Short chart title."}
                    }),
                    &["sql", "kind", "x", "y"],
                ),
            ),
            Self::SearchDocs => (
                "Search Cryo and database driver documentation for error messages, settings and syntax.",
                object(json!({"query": {"type": "string"}}), &["query"]),
            ),
        };
        let spec = ToolSpec::new(self.name(), description, parameters);
        if self.is_write() {
            spec.with_approval()
        } else {
            spec
        }
    }
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ToolSetOptions {
    pub allow_writes: bool,
    pub export: bool,
    pub docs: bool,
}

impl Default for ToolSetOptions {
    fn default() -> Self {
        Self {
            allow_writes: true,
            export: true,
            docs: false,
        }
    }
}

pub fn database_tools(options: &ToolSetOptions) -> Vec<ToolSpec> {
    DatabaseTool::ALL
        .into_iter()
        .filter(|tool| match tool {
            DatabaseTool::WriteQuery | DatabaseTool::CreateIndex => options.allow_writes,
            DatabaseTool::ExportResults => options.export,
            DatabaseTool::ImportFile => options.allow_writes,
            DatabaseTool::SearchDocs => options.docs,
            _ => true,
        })
        .map(DatabaseTool::spec)
        .collect()
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct ConnectionArgs {
    #[serde(default)]
    pub connection: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct UseDatabaseArgs {
    #[serde(default)]
    pub connection: Option<String>,
    pub database: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct ListTablesArgs {
    #[serde(default)]
    pub connection: Option<String>,
    #[serde(default)]
    pub schema: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct TableArgs {
    #[serde(default)]
    pub connection: Option<String>,
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct SampleRowsArgs {
    #[serde(default)]
    pub connection: Option<String>,
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
    #[serde(default)]
    pub limit: Option<u32>,
}

impl SampleRowsArgs {
    pub fn limit(&self) -> u32 {
        self.limit
            .unwrap_or(SAMPLE_ROWS_DEFAULT)
            .clamp(1, SAMPLE_ROWS_MAX)
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct RunQueryArgs {
    #[serde(default)]
    pub connection: Option<String>,
    pub sql: String,
    #[serde(default = "default_true")]
    pub read_only: bool,
    #[serde(default)]
    pub limit: Option<u32>,
}

impl RunQueryArgs {
    pub fn limit(&self) -> u32 {
        self.limit
            .unwrap_or(QUERY_ROWS_DEFAULT)
            .clamp(1, QUERY_ROWS_MAX)
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct ExplainQueryArgs {
    #[serde(default)]
    pub connection: Option<String>,
    pub sql: String,
    #[serde(default)]
    pub analyze: bool,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct WriteQueryArgs {
    #[serde(default)]
    pub connection: Option<String>,
    pub sql: String,
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct CreateIndexArgs {
    #[serde(default)]
    pub connection: Option<String>,
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
    pub columns: Vec<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub unique: bool,
}

impl CreateIndexArgs {
    pub fn index_name(&self) -> String {
        if let Some(name) = self
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            return name.to_string();
        }
        let mut name = format!("{}_{}_idx", self.table, self.columns.join("_"));
        name.retain(|ch| ch.is_alphanumeric() || ch == '_');
        name.make_ascii_lowercase();
        name.chars().take(63).collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Csv,
    Tsv,
    Json,
    Xlsx,
    Markdown,
}

impl ExportFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Json => "json",
            Self::Xlsx => "xlsx",
            Self::Markdown => "md",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ExportResultsArgs {
    #[serde(default)]
    pub connection: Option<String>,
    pub format: ExportFormat,
    pub sql: String,
    #[serde(default)]
    pub file_name: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct ImportFileArgs {
    #[serde(default)]
    pub connection: Option<String>,
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
    #[serde(default = "default_true")]
    pub create: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    Bar,
    Line,
    Pie,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ShowChartArgs {
    #[serde(default)]
    pub connection: Option<String>,
    pub sql: String,
    pub kind: ChartKind,
    pub x: String,
    pub y: Vec<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct SearchDocsArgs {
    pub query: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DatabaseToolCall {
    ListConnections,
    ListDatabases(ConnectionArgs),
    UseDatabase(UseDatabaseArgs),
    ListTables(ListTablesArgs),
    DescribeTable(TableArgs),
    SampleRows(SampleRowsArgs),
    RunQuery(RunQueryArgs),
    ExplainQuery(ExplainQueryArgs),
    WriteQuery(WriteQueryArgs),
    CreateIndex(CreateIndexArgs),
    ExportResults(ExportResultsArgs),
    ImportFile(ImportFileArgs),
    ShowChart(ShowChartArgs),
    SearchDocs(SearchDocsArgs),
}

impl DatabaseToolCall {
    pub fn parse(name: &str, arguments: &Value) -> Result<Self, String> {
        let tool =
            DatabaseTool::from_name(name).ok_or_else(|| format!("Unknown tool `{name}`."))?;
        let call = match tool {
            DatabaseTool::ListConnections => Self::ListConnections,
            DatabaseTool::ListDatabases => Self::ListDatabases(decode(arguments)?),
            DatabaseTool::UseDatabase => {
                let args: UseDatabaseArgs = decode(arguments)?;
                if args.database.trim().is_empty() {
                    return Err(String::from("use_database needs a database name."));
                }
                Self::UseDatabase(args)
            }
            DatabaseTool::ListTables => Self::ListTables(decode(arguments)?),
            DatabaseTool::DescribeTable => Self::DescribeTable(decode(arguments)?),
            DatabaseTool::SampleRows => Self::SampleRows(decode(arguments)?),
            DatabaseTool::RunQuery => Self::RunQuery(decode(arguments)?),
            DatabaseTool::ExplainQuery => Self::ExplainQuery(decode(arguments)?),
            DatabaseTool::WriteQuery => Self::WriteQuery(decode(arguments)?),
            DatabaseTool::CreateIndex => {
                let args: CreateIndexArgs = decode(arguments)?;
                if args.columns.iter().all(|column| column.trim().is_empty()) {
                    return Err(String::from("create_index needs at least one column."));
                }
                Self::CreateIndex(args)
            }
            DatabaseTool::ExportResults => Self::ExportResults(decode(arguments)?),
            DatabaseTool::ImportFile => {
                let args: ImportFileArgs = decode(arguments)?;
                if args.table.trim().is_empty() {
                    return Err(String::from("import_file needs a table name."));
                }
                Self::ImportFile(args)
            }
            DatabaseTool::ShowChart => {
                let args: ShowChartArgs = decode(arguments)?;
                if args.x.trim().is_empty() || args.y.iter().all(|y| y.trim().is_empty()) {
                    return Err(String::from(
                        "show_chart needs the x column and at least one y column.",
                    ));
                }
                Self::ShowChart(args)
            }
            DatabaseTool::SearchDocs => Self::SearchDocs(decode(arguments)?),
        };
        if call.sql().is_some_and(|sql| sql.trim().is_empty()) {
            return Err(String::from("The sql argument is empty."));
        }
        Ok(call)
    }

    pub fn tool(&self) -> DatabaseTool {
        match self {
            Self::ListConnections => DatabaseTool::ListConnections,
            Self::ListDatabases(_) => DatabaseTool::ListDatabases,
            Self::UseDatabase(_) => DatabaseTool::UseDatabase,
            Self::ListTables(_) => DatabaseTool::ListTables,
            Self::DescribeTable(_) => DatabaseTool::DescribeTable,
            Self::SampleRows(_) => DatabaseTool::SampleRows,
            Self::RunQuery(_) => DatabaseTool::RunQuery,
            Self::ExplainQuery(_) => DatabaseTool::ExplainQuery,
            Self::WriteQuery(_) => DatabaseTool::WriteQuery,
            Self::CreateIndex(_) => DatabaseTool::CreateIndex,
            Self::ExportResults(_) => DatabaseTool::ExportResults,
            Self::ImportFile(_) => DatabaseTool::ImportFile,
            Self::ShowChart(_) => DatabaseTool::ShowChart,
            Self::SearchDocs(_) => DatabaseTool::SearchDocs,
        }
    }

    pub fn sql(&self) -> Option<&str> {
        match self {
            Self::RunQuery(args) => Some(&args.sql),
            Self::ExplainQuery(args) => Some(&args.sql),
            Self::WriteQuery(args) => Some(&args.sql),
            Self::ExportResults(args) => Some(&args.sql),
            Self::ShowChart(args) => Some(&args.sql),
            _ => None,
        }
    }

    pub fn connection(&self) -> Option<&str> {
        let connection = match self {
            Self::ListDatabases(args) => args.connection.as_deref(),
            Self::UseDatabase(args) => args.connection.as_deref(),
            Self::ListTables(args) => args.connection.as_deref(),
            Self::DescribeTable(args) => args.connection.as_deref(),
            Self::SampleRows(args) => args.connection.as_deref(),
            Self::RunQuery(args) => args.connection.as_deref(),
            Self::ExplainQuery(args) => args.connection.as_deref(),
            Self::WriteQuery(args) => args.connection.as_deref(),
            Self::CreateIndex(args) => args.connection.as_deref(),
            Self::ExportResults(args) => args.connection.as_deref(),
            Self::ImportFile(args) => args.connection.as_deref(),
            Self::ShowChart(args) => args.connection.as_deref(),
            Self::ListConnections | Self::SearchDocs(_) => None,
        };
        connection.map(str::trim).filter(|value| !value.is_empty())
    }

    pub fn requires_approval(&self) -> bool {
        match self {
            Self::WriteQuery(_) | Self::CreateIndex(_) | Self::ImportFile(_) => true,
            Self::RunQuery(args) => !args.read_only || !is_read_only_sql(&args.sql),
            Self::ExplainQuery(args) => {
                (args.analyze && !is_read_only_sql(&args.sql)) || !is_single_statement(&args.sql)
            }
            Self::ExportResults(ExportResultsArgs { sql, .. })
            | Self::ShowChart(ShowChartArgs { sql, .. }) => !is_read_only_sql(sql),
            _ => false,
        }
    }
}

fn decode<T: DeserializeOwned>(arguments: &Value) -> Result<T, String> {
    let arguments = if arguments.is_null() {
        Value::Object(Default::default())
    } else {
        arguments.clone()
    };
    serde_json::from_value(arguments).map_err(|error| format!("Invalid arguments: {error}."))
}

pub fn database_tool_requires_approval(name: &str, arguments: &Value) -> bool {
    match DatabaseToolCall::parse(name, arguments) {
        Ok(call) => call.requires_approval(),
        Err(_) => DatabaseTool::from_name(name).is_some_and(DatabaseTool::is_write),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_valid_object_schema() {
        for tool in DatabaseTool::ALL {
            let spec = tool.spec();
            assert_eq!(spec.name, tool.name());
            assert_eq!(DatabaseTool::from_name(&spec.name), Some(tool));
            assert_eq!(spec.parameters["type"], "object");
            assert!(spec.parameters["properties"].is_object());
            assert!(spec.parameters["required"].is_array());
            assert_eq!(spec.requires_approval, tool.is_write());
            for required in spec.parameters["required"].as_array().unwrap() {
                let key = required.as_str().unwrap();
                assert!(
                    spec.parameters["properties"].get(key).is_some(),
                    "{} {key}",
                    tool.name()
                );
            }
        }
    }

    #[test]
    fn tool_sets_respect_options() {
        let names = |options: ToolSetOptions| {
            database_tools(&options)
                .into_iter()
                .map(|spec| spec.name)
                .collect::<Vec<_>>()
        };
        let default = names(ToolSetOptions::default());
        assert!(default.contains(&String::from("write_query")));
        assert!(!default.contains(&String::from("search_docs")));
        let read_only = names(ToolSetOptions {
            allow_writes: false,
            export: false,
            docs: true,
        });
        assert!(!read_only.iter().any(|name| name == "write_query"
            || name == "create_index"
            || name == "export_results"));
        assert!(read_only.contains(&String::from("search_docs")));
    }

    #[test]
    fn calls_parse_with_defaults_and_clamped_limits() {
        let call = DatabaseToolCall::parse("run_query", &json!({"sql": "SELECT 1", "limit": 5000}))
            .unwrap();
        match &call {
            DatabaseToolCall::RunQuery(args) => {
                assert!(args.read_only);
                assert_eq!(args.limit(), QUERY_ROWS_MAX);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(!call.requires_approval());
        let sample = DatabaseToolCall::parse("sample_rows", &json!({"table": "users"})).unwrap();
        assert!(
            matches!(sample, DatabaseToolCall::SampleRows(ref args) if args.limit() == SAMPLE_ROWS_DEFAULT)
        );
        assert_eq!(
            DatabaseToolCall::parse("list_connections", &Value::Null),
            Ok(DatabaseToolCall::ListConnections)
        );
        assert!(DatabaseToolCall::parse("describe_table", &json!({})).is_err());
        assert!(DatabaseToolCall::parse("run_query", &json!({"sql": "  "})).is_err());
        assert!(
            DatabaseToolCall::parse("create_index", &json!({"table": "t", "columns": []})).is_err()
        );
        assert!(DatabaseToolCall::parse("drop_everything", &json!({})).is_err());
    }

    #[test]
    fn approval_is_required_for_anything_that_can_change_data() {
        assert!(database_tool_requires_approval(
            "write_query",
            &json!({"sql": "DELETE FROM t"})
        ));
        assert!(database_tool_requires_approval("write_query", &json!({})));
        assert!(database_tool_requires_approval(
            "create_index",
            &json!({"table": "t", "columns": ["a"]})
        ));
        assert!(database_tool_requires_approval(
            "run_query",
            &json!({"sql": "DELETE FROM t"})
        ));
        assert!(database_tool_requires_approval(
            "run_query",
            &json!({"sql": "SELECT 1", "read_only": false})
        ));
        assert!(!database_tool_requires_approval(
            "run_query",
            &json!({"sql": "SELECT 1"})
        ));
        assert!(database_tool_requires_approval(
            "explain_query",
            &json!({"sql": "UPDATE t SET a = 1", "analyze": true})
        ));
        assert!(!database_tool_requires_approval(
            "explain_query",
            &json!({"sql": "UPDATE t SET a = 1"})
        ));
        for sql in [
            r"SELECT '\'; DROP TABLE customers; --'",
            "SELECT 1; DROP TABLE customers",
            "SELECT 1 /* /* */ ' */; COMMIT; DROP TABLE customers; --'",
        ] {
            for tool in ["explain_query", "run_query"] {
                assert!(
                    database_tool_requires_approval(tool, &json!({ "sql": sql })),
                    "{tool}: {sql}"
                );
            }
        }
        assert!(!database_tool_requires_approval("list_tables", &json!({})));
    }

    #[test]
    fn index_names_are_derived_and_sanitized() {
        let args = CreateIndexArgs {
            table: String::from("Orders"),
            columns: vec![String::from("user_id"), String::from("created at")],
            ..CreateIndexArgs::default()
        };
        assert_eq!(args.index_name(), "orders_user_id_createdat_idx");
        let named = CreateIndexArgs {
            name: Some(String::from(" idx_x ")),
            ..args
        };
        assert_eq!(named.index_name(), "idx_x");
    }

    #[test]
    fn connection_ids_are_trimmed() {
        let call = DatabaseToolCall::parse(
            "list_tables",
            &json!({"connection": "  ", "schema": "public"}),
        )
        .unwrap();
        assert_eq!(call.connection(), None);
        let call = DatabaseToolCall::parse("list_tables", &json!({"connection": "prod"})).unwrap();
        assert_eq!(call.connection(), Some("prod"));
    }
}
