use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

pub const EXAMPLES: &str = "\
Examples:
  cryo connections                         Saved connections
  cryo q -c shop \"SELECT * FROM orders\"    Run SQL on a saved connection
  cryo q --url postgres://me@localhost/app \"SELECT 1\"
  cryo q --file ./app.db -f report.sql     Run a script on a SQLite file
  cryo context -c shop --budget 4000       Schema summary sized for an AI model
  cryo describe -c shop orders             Columns, keys and indexes of a table
  echo \"SELECT 1\" | cryo q -c shop --json  Read SQL from stdin, print JSON
  cryo guide                               How to use Cryo from an AI agent

Output is a table in a terminal and JSON when piped. Exit codes: 0 ok,
1 general, 2 connection, 3 query, 4 usage, 6 timeout, 7 not found.";

#[derive(Parser, Debug)]
#[command(
    name = "cryo",
    version,
    about = "Cryo from the terminal: query, inspect and script your databases.",
    after_help = EXAMPLES,
    disable_help_subcommand = true
)]
pub struct Cli {
    #[command(flatten)]
    pub target: TargetArgs,
    #[command(flatten)]
    pub output: OutputArgs,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Args, Debug, Clone, Default)]
pub struct TargetArgs {
    #[arg(
        short = 'c',
        long = "connection",
        global = true,
        value_name = "NAME",
        help = "Saved connection, by name or id [env: CRYO_CONNECTION]",
        add = clap_complete::ArgValueCandidates::new(crate::complete::connection_names)
    )]
    pub connection: Option<String>,
    #[arg(
        long,
        global = true,
        value_name = "URL",
        help = "Connect with a URL instead"
    )]
    pub url: Option<String>,
    #[arg(
        long,
        global = true,
        visible_alias = "sqlite",
        value_name = "PATH",
        help = "Open a SQLite or DuckDB file"
    )]
    pub file: Option<PathBuf>,
    #[arg(
        short = 'd',
        long,
        global = true,
        value_name = "NAME",
        help = "Database to use"
    )]
    pub database: Option<String>,
    #[arg(long, global = true, help = "Open the connection read-only")]
    pub read_only: bool,
    #[arg(
        long,
        global = true,
        value_name = "SECONDS",
        value_parser = clap::value_parser!(u64).range(1..),
        help = "Give up after this many seconds"
    )]
    pub timeout: Option<u64>,
}

#[derive(Args, Debug, Clone, Default)]
pub struct OutputArgs {
    #[arg(long, global = true, value_enum, help = "Output format")]
    pub format: Option<Format>,
    #[arg(
        long,
        global = true,
        conflicts_with = "format",
        help = "Same as --format json"
    )]
    pub json: bool,
    #[arg(
        long,
        global = true,
        value_name = "N",
        help = "Most rows to read per result, 0 for all [default: 1000]"
    )]
    pub max_rows: Option<usize>,
    #[arg(long, global = true, help = "Leave out column headers")]
    pub no_header: bool,
    #[arg(long, global = true, help = "Print no colors")]
    pub no_color: bool,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug, ValueEnum)]
pub enum Format {
    Table,
    Json,
    Ndjson,
    Csv,
    Tsv,
    Markdown,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    #[command(alias = "q", about = "Run SQL or a script and print the results")]
    Query(QueryArgs),
    #[command(hide = true, about = "Run a SQL file")]
    Run(RunArgs),
    #[command(
        visible_aliases = ["conn", "cx"],
        about = "List saved connections, or show and test one"
    )]
    Connections(Box<ConnectionsArgs>),
    #[command(about = "List the databases on the server")]
    Databases,
    #[command(hide = true)]
    Db {
        #[command(subcommand)]
        action: DbAction,
    },
    #[command(about = "Check this installation: command, app, settings folder, keyring, tools")]
    Doctor,
    #[command(about = "List the schemas")]
    Schemas,
    #[command(about = "List tables and views")]
    Tables(TablesArgs),
    #[command(alias = "desc", about = "Columns, keys, indexes and size of a table")]
    Describe(DescribeArgs),
    #[command(about = "A compact schema summary to give an AI model")]
    Context(ContextArgs),
    #[command(about = "Ask Cryo AI to write SQL for a question; --run runs it")]
    Ask(AskArgs),
    #[command(about = "Serve Cryo's connections to AI agents over MCP (stdio)")]
    Mcp,
    #[command(about = "Show the query plan")]
    Explain(ExplainArgs),
    #[command(about = "List views")]
    Views(SchemaFilterArgs),
    #[command(about = "Indexes of one table or of every table")]
    Indexes(OptionalTableArgs),
    #[command(alias = "foreign-keys", about = "Foreign keys between tables")]
    Relations,
    #[command(about = "Constraints of one table or of every table")]
    Constraints(OptionalTableArgs),
    #[command(about = "Size and row estimate of the database and each table")]
    Size,
    #[command(about = "Find tables, columns, indexes and routines by name")]
    Search(SearchArgs),
    #[command(about = "Print the first value of a query, nothing else")]
    Value(ValueArgs),
    #[command(about = "Server version, user, database and encoding")]
    ServerInfo,
    #[command(about = "Connect, query and read metadata, with timings")]
    Health,
    #[command(about = "Schema as SQL, Markdown, HTML or JSON")]
    Schema(SchemaArgs),
    #[command(about = "Write schema documentation to a file")]
    Docs(DocsArgs),
    #[command(about = "Write the schema and data as a SQL script")]
    Dump(DumpArgs),
    #[command(about = "Run a SQL dump on the connection")]
    Restore(RestoreArgs),
    #[command(about = "Check SQL files against the server without running them")]
    Validate(FilesArgs),
    #[command(about = "Point out risky or sloppy SQL")]
    Lint(FilesArgs),
    #[command(about = "Format SQL files")]
    Format(FormatArgs),
    #[command(
        alias = "sh",
        about = "Interactive SQL prompt with completion and history"
    )]
    Shell,
    #[command(about = "Full-screen terminal interface")]
    Tui,
    #[command(about = "Check that the connection answers")]
    Ping,
    #[command(about = "Queries run from Cryo, newest first")]
    History(HistoryArgs),
    #[command(about = "How an AI agent should use this command")]
    Guide,
    #[command(about = "Open the Cryo app, optionally on a connection")]
    Open(OpenArgs),
    #[command(about = "Print a shell completion script")]
    Completion(CompletionArgs),
    #[command(about = "Print the version")]
    Version,
}

#[derive(Args, Debug)]
pub struct QueryArgs {
    #[arg(
        value_name = "SQL",
        help = "Statements to run; reads stdin when left out"
    )]
    pub sql: Vec<String>,
    #[arg(
        short = 'f',
        long = "input",
        value_name = "FILE",
        help = "Read the statements from a file"
    )]
    pub input: Option<PathBuf>,
    #[arg(
        long,
        help = "Run everything in one transaction and roll back on error"
    )]
    pub transaction: bool,
    #[arg(long, help = "Keep going after a statement fails")]
    pub continue_on_error: bool,
}

#[derive(Args, Debug)]
pub struct RunArgs {
    #[arg(value_name = "FILE")]
    pub script: PathBuf,
    #[arg(long)]
    pub transaction: bool,
    #[arg(long)]
    pub continue_on_error: bool,
}

#[derive(Args, Debug)]
pub struct ConnectionsArgs {
    #[command(subcommand)]
    pub action: Option<ConnectionAction>,
}

#[derive(Subcommand, Debug)]
pub enum ConnectionAction {
    #[command(alias = "ls", about = "List saved connections")]
    List,
    #[command(about = "Show one connection, without its password")]
    Show {
        #[arg(add = clap_complete::ArgValueCandidates::new(crate::complete::connection_names))]
        name: String,
    },
    #[command(about = "Connect and report the server version and latency")]
    Test {
        #[arg(add = clap_complete::ArgValueCandidates::new(crate::complete::connection_names))]
        name: String,
    },
    #[command(about = "Save a new connection")]
    Add {
        name: String,
        #[command(flatten)]
        fields: ConnectionFields,
        #[command(flatten)]
        password: PasswordArgs,
    },
    #[command(about = "Change a saved connection")]
    Edit {
        #[arg(add = clap_complete::ArgValueCandidates::new(crate::complete::connection_names))]
        name: String,
        #[arg(long, value_name = "NAME", help = "New name")]
        rename: Option<String>,
        #[command(flatten)]
        fields: ConnectionFields,
        #[command(flatten)]
        password: PasswordArgs,
    },
    #[command(
        alias = "rm",
        about = "Delete a saved connection and its saved passwords"
    )]
    Remove {
        #[arg(add = clap_complete::ArgValueCandidates::new(crate::complete::connection_names))]
        name: String,
    },
    #[command(
        name = "default",
        alias = "set-default",
        about = "Use this connection when none is given; leave the name out to clear it"
    )]
    Default {
        #[arg(add = clap_complete::ArgValueCandidates::new(crate::complete::connection_names))]
        name: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum DbAction {
    List,
}

#[derive(Args, Debug, Clone, Default)]
pub struct ConnectionFields {
    #[arg(
        long,
        value_name = "DRIVER",
        help = "postgres, mysql, mariadb, sqlite, sqlserver, mongodb, redis…"
    )]
    pub driver: Option<String>,
    #[arg(long)]
    pub host: Option<String>,
    #[arg(long)]
    pub port: Option<u16>,
    #[arg(long, visible_alias = "username")]
    pub user: Option<String>,
    #[arg(
        long,
        value_name = "MODE",
        help = "disable, prefer, require, verify-ca or verify-full"
    )]
    pub tls_mode: Option<String>,
    #[arg(long, visible_alias = "tls-ca-cert-path", value_name = "PATH")]
    pub tls_ca: Option<PathBuf>,
    #[arg(long, visible_alias = "tls-client-cert-path", value_name = "PATH")]
    pub tls_cert: Option<PathBuf>,
    #[arg(long, visible_alias = "tls-client-key-path", value_name = "PATH")]
    pub tls_key: Option<PathBuf>,
    #[arg(long, value_name = "NAME", help = "development, staging, production…")]
    pub environment: Option<String>,
    #[arg(
        long,
        conflicts_with = "read_only",
        help = "Stop opening this connection read-only"
    )]
    pub writable: bool,
    #[arg(long, help = "No user or password")]
    pub no_auth: bool,
}

#[derive(Args, Debug, Clone, Default)]
pub struct PasswordArgs {
    #[arg(long, hide = true, value_name = "PASSWORD")]
    pub password: Option<String>,
    #[arg(
        long,
        value_name = "VAR",
        help = "Read the password from this environment variable"
    )]
    pub password_env: Option<String>,
    #[arg(long, help = "Read the password from the first line of stdin")]
    pub password_stdin: bool,
    #[arg(
        long,
        visible_alias = "password-prompt",
        help = "Ask for the password without echoing it"
    )]
    pub ask_password: bool,
}

#[derive(Args, Debug)]
pub struct TablesArgs {
    #[arg(short = 's', long, value_name = "NAME", help = "Only this schema")]
    pub schema: Option<String>,
    #[arg(long, help = "Leave out views")]
    pub no_views: bool,
}

#[derive(Args, Debug)]
pub struct DescribeArgs {
    #[arg(value_name = "TABLE", help = "Table name, optionally schema.table")]
    pub table: String,
    #[arg(long, help = "Print the CREATE statement only")]
    pub ddl: bool,
}

#[derive(Args, Debug)]
pub struct ContextArgs {
    #[arg(
        long,
        value_name = "CHARS",
        default_value_t = 12_000,
        help = "Longest summary to print"
    )]
    pub budget: usize,
    #[arg(
        short = 't',
        long = "table",
        value_name = "TABLE",
        help = "Describe these tables in full (repeatable)"
    )]
    pub tables: Vec<String>,
}

#[derive(Args, Debug)]
pub struct AskArgs {
    #[arg(value_name = "QUESTION", required = true)]
    pub question: Vec<String>,
    #[arg(long, help = "Run the SQL and print the results")]
    pub run: bool,
    #[arg(
        long,
        requires = "run",
        help = "With --run, also run SQL that changes data or schema"
    )]
    pub yes: bool,
}

#[derive(Args, Debug)]
pub struct ExplainArgs {
    #[arg(value_name = "SQL")]
    pub sql: Vec<String>,
}

#[derive(Args, Debug)]
pub struct SchemaFilterArgs {
    #[arg(short = 's', long, value_name = "NAME", help = "Only this schema")]
    pub schema: Option<String>,
}

#[derive(Args, Debug)]
pub struct OptionalTableArgs {
    #[arg(value_name = "TABLE")]
    pub table: Option<String>,
}

#[derive(Args, Debug)]
pub struct SearchArgs {
    #[arg(value_name = "TEXT")]
    pub needle: String,
}

#[derive(Args, Debug)]
pub struct ValueArgs {
    #[arg(value_name = "SQL")]
    pub sql: Vec<String>,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug, ValueEnum)]
pub enum DocFormat {
    Sql,
    Markdown,
    Html,
    Json,
}

#[derive(Args, Debug)]
pub struct SchemaArgs {
    #[arg(long = "as", value_enum, default_value = "sql", help = "What to print")]
    pub kind: DocFormat,
    #[arg(value_name = "TABLE")]
    pub table: Option<String>,
}

#[derive(Args, Debug)]
pub struct DocsArgs {
    #[arg(
        long = "as",
        value_enum,
        default_value = "markdown",
        help = "Document format"
    )]
    pub kind: DocFormat,
    #[arg(
        short = 'o',
        long,
        value_name = "FILE",
        help = "Write here instead of stdout"
    )]
    pub out: Option<PathBuf>,
    #[arg(value_name = "TABLE")]
    pub table: Option<String>,
}

#[derive(Args, Debug)]
pub struct DumpArgs {
    #[arg(long, conflicts_with = "data_only", help = "Only CREATE statements")]
    pub schema_only: bool,
    #[arg(long, help = "Only INSERT statements")]
    pub data_only: bool,
    #[arg(long, value_name = "TABLE", help = "Only this table")]
    pub table: Option<String>,
    #[arg(
        short = 'o',
        long,
        value_name = "FILE",
        help = "Write here instead of stdout"
    )]
    pub out: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct RestoreArgs {
    #[arg(value_name = "FILE", help = "Dump to run; reads stdin when left out")]
    pub script: Option<PathBuf>,
    #[arg(long, help = "All or nothing: roll back everything on the first error")]
    pub transaction: bool,
    #[arg(long, help = "Keep going after a statement fails")]
    pub continue_on_error: bool,
    #[arg(long, help = "Count the statements without running them")]
    pub dry_run: bool,
}

#[derive(Args, Debug)]
pub struct FilesArgs {
    #[arg(value_name = "FILES", help = "SQL files; reads stdin when left out")]
    pub files: Vec<String>,
}

#[derive(Args, Debug)]
pub struct FormatArgs {
    #[arg(value_name = "FILES", help = "SQL files; reads stdin when left out")]
    pub files: Vec<String>,
    #[arg(short = 'w', long, help = "Rewrite the files in place")]
    pub write: bool,
    #[arg(long, help = "Keep keywords in lowercase")]
    pub lowercase: bool,
}

#[derive(Args, Debug)]
pub struct HistoryArgs {
    #[arg(short = 'n', long, default_value_t = 20, help = "How many entries")]
    pub limit: usize,
    #[arg(
        short = 's',
        long,
        value_name = "TEXT",
        help = "Only statements containing this"
    )]
    pub search: Option<String>,
    #[arg(long, help = "Only failed statements")]
    pub failed: bool,
    #[arg(
        long,
        value_name = "N",
        conflicts_with = "clear",
        help = "Run entry N again (1 is the newest)"
    )]
    pub run: Option<usize>,
    #[arg(long, help = "Delete the history (of one connection with -c)")]
    pub clear: bool,
}

#[derive(Args, Debug)]
pub struct OpenArgs {
    #[arg(
        value_name = "NAME",
        help = "Connection to open",
        add = clap_complete::ArgValueCandidates::new(crate::complete::connection_names)
    )]
    pub name: Option<String>,
}

#[derive(Args, Debug)]
pub struct CompletionArgs {
    #[arg(value_enum)]
    pub shell: clap_complete::Shell,
}
