<p align="center">
  <img src="assets/images/logo.png" width="96" alt="Cryo logo">
</p>

<h1 align="center">Cryo</h1>

<p align="center">
  A fast database client for the desktop and the terminal, with an AI assistant that asks before it changes anything.
</p>

<p align="center">
  <a href="https://github.com/znxr/cryodb/releases/latest">Download</a> ·
  <a href="#the-cryo-command">Command line</a> ·
  <a href="#ai-agents-over-mcp">MCP</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

![Cryo with a query and its results](docs/images/workspace.png)

Cryo connects to PostgreSQL, MySQL, MariaDB, SQLite, CockroachDB, SQL Server,
ClickHouse, DuckDB, MongoDB, Redis, Cassandra and Elasticsearch. It is written in
Rust on [GPUI](https://gpui.rs), the GPU-drawn UI framework behind the Zed editor,
so it opens fast and stays smooth with big results.

The same connections work in three places: the desktop app, the `cryo` command for
scripts and AI agents, and a full-screen terminal interface.

## Download

| System | File |
|---|---|
| Linux (x86_64) | `Cryo-<version>-x86_64.AppImage` |
| macOS 12 or later (Apple silicon) | `Cryo-<version>-macos-arm64.dmg` |
| Windows 10 or later (x64) | `Cryo-<version>-windows-x64-setup.exe` |

Get them from the [latest release](https://github.com/znxr/cryodb/releases/latest).
Cryo checks for new versions when it starts, verifies each download's signature
and checksum, and puts the previous version back if the new one fails to open.
You can turn the check off in Settings › About.

**Linux.** Make the file executable and open it. The first time, Cryo adds itself to
your applications menu.

```bash
chmod +x Cryo-*-x86_64.AppImage
./Cryo-*-x86_64.AppImage
```

**macOS.** Open the disk image and drag Cryo into Applications. Cryo is not
notarized by Apple, so the first time macOS refuses to open it: go to System
Settings › Privacy & Security, click **Open Anyway** next to Cryo, and confirm.

**Windows.** Run the setup. By default it installs for your user only, without administrator
rights, and can add the `cryo` command to your PATH. Cryo is not signed, so
SmartScreen may warn you: click **More info**, then **Run anyway**.

## What it does

**Query.** A SQL editor with highlighting, completion of tables and columns,
several cursors, find and replace, formatting, and an optional Vim mode. Run one
statement or a whole script, explain it and read the plan as a tree with the
costliest step marked. MongoDB, Redis and Cassandra get their own query languages.

**Results.** A spreadsheet-like grid that loads big results page by page from the
server. Sort and filter on the server, edit cells, insert and delete rows, and save
everything in one transaction, with undo. Open any cell in full: long text, indented
JSON, a hex dump or an image. Chart a result as bars, a line, a pie or a pivot table
without writing SQL. Export to CSV, TSV, JSON, SQL inserts, Markdown or Excel.

![Results charted as bars](docs/images/chart.png)

**Explore.** A tree of databases, schemas, tables, views and routines that keeps
open connections on top. Table structure with columns, indexes, keys, constraints,
triggers, DDL and statistics. A schema diagram with automatic layout and SVG
export. A command palette (`Ctrl+K`) for every command, table, saved query and past
query.

![Schema diagram of the demo database](docs/images/diagram.png)

**Manage.** Compare a table, or a whole schema, between two connections and get
the script that makes them match. Copy tables between connections, even between
different engines. Import CSV, TSV, JSON and Excel files. Back up and restore
PostgreSQL, MySQL, MariaDB and SQLite. See every session on the server, who blocks
whom, and cancel a query. Manage PostgreSQL roles and privileges. Generate realistic
test rows from a table's columns and foreign keys.

**Connect safely.** SSL with certificate checks, SSH tunnels, and a read-only
switch on every connection that the database itself enforces. On connections
marked Production, Cryo asks you to check risky statements before they run. Passwords live in your
system keychain, never in Cryo's files.

**Write notes.** SQL notebooks keep notes and queries in one tab, each query with
its result, and export as Markdown.

## Cryo AI

![Cryo AI answering a question about the sample shop database with Claude Code](docs/images/assistant.png)

Ask about your data in plain words. Cryo AI reads the schema, writes the SQL, runs
read-only queries on its own and stops to ask before anything that would change
data. It can also open tables, diagrams and other tools for you, save queries and
search your history. Long chats are summarized so the model keeps the thread.

It works with Anthropic, OpenAI, OpenRouter, Groq, Ollama, LM Studio, vLLM, any
OpenAI-compatible server, and command-line agents you already use, such as Claude
Code and Codex. With Ollama or LM Studio, nothing leaves your computer.

The SQL editor can also complete as you type (Settings › Editor), and semantic
search finds rows by meaning with an embeddings model.

## The `cryo` command

Install it from Settings › About (on Windows, the setup offers it). It uses the
connections and passwords you saved in the app.

```bash
cryo connections
cryo q -c shop "SELECT status, count(*) FROM orders GROUP BY status"
cryo describe -c shop orders
cryo dump -c shop -o shop.sql
cryo schema -c shop --as markdown > schema.md
cryo lint migrations/*.sql
```

In a terminal it prints tables; when another program reads it, it prints compact
JSON, with stable exit codes. `--read-only` makes the database refuse writes.
`cryo shell` opens an interactive SQL prompt with completion and history, and
`cryo tui` opens a full-screen terminal interface with the explorer, an editor,
result tabs and Cryo AI.

![cryo tui](docs/images/tui.png)

Run `cryo --help` for every command. Shell completion also offers the names of
your saved connections: add `source <(cryo completion bash)` to `~/.bashrc`, or
use `zsh`, `fish`, `elvish` or `powershell` in its place.

## AI agents over MCP

`cryo mcp` lets AI agents such as Claude Code, Codex or Cursor list your
connections, read schemas, describe tables, explain and run queries, and search
your history. The agent never sees a password.

```bash
claude mcp add cryo -- cryo mcp
```

For other agents, add Cryo to their MCP settings:

```json
{
  "mcpServers": {
    "cryo": { "command": "cryo", "args": ["mcp"] }
  }
}
```

Add `--read-only` to the arguments to keep an agent from writing, or `-c <name>`
to give it one connection only. `cryo guide` explains the command to an agent, and
`cryo context -c <name>` prints a schema summary sized for a model.

## Your data

Cryo keeps its settings, history and saved queries in:

| System | Folder |
|---|---|
| Linux | `~/.config/cryo` (or `$XDG_CONFIG_HOME/cryo`) |
| macOS | `~/Library/Application Support/Cryo` |
| Windows | `%APPDATA%\Cryo` |

Set `CRYO_CONFIG_DIR` to use another folder. Passwords and API keys are stored in
the system keychain. Query history stays on your computer, and Settings › Privacy
can clear it.

## Build from source

You need the stable Rust toolchain. On Linux, also the libraries GPUI links
against; on Debian or Ubuntu:

```bash
sudo apt install build-essential clang libclang-dev pkg-config libssl-dev libdbus-1-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev libwayland-dev \
  libvulkan-dev libfontconfig-dev libfreetype-dev libzstd-dev libbrotli-dev
```

Then:

```bash
cargo run --release
cargo run --release -p cli --bin cryo-cli -- --help
```

The Oracle driver needs Oracle Instant Client and is behind the `oracle` feature.
The installers are built by `packaging/linux/build-appimage.sh`,
`packaging/macos/build-dmg.sh` and `packaging/windows/cryo.iss`, and released by
`.github/workflows/release.yml`.

## License

[MIT](LICENSE)
