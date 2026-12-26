# Changelog

All notable changes to Cryo are documented here.

This file is compiled into the app and shown in the "What's new" window after an
update, so every release needs a section. Write for people using Cryo, not for
the commit log.

## [1.1.0] - 2026-12-26

### Added

- Query parameters: write a name like :id in a query and Cryo asks for its value when you run it. You can turn this off in Settings › Editor.
- A system notification when a query that took more than 10 seconds ends and Cryo is in the background. You can turn this off in Settings › Editor.
- When a query fails, the part with the error is underlined in the editor.

### Fixed

- The window can be dragged from anywhere on the title bar.
- Pasting a rediss:// address now turns TLS on.
- Connections imported from DBeaver, DataGrip and TablePlus keep their TLS settings.
- Security improvements.

## [1.0.5] - 2026-12-23

### Added

- Glass mode on macOS: the desktop shows through Cryo's window, blurred. Turn it on in Settings › Appearance.
- Check for Updates… in the Cryo menu on macOS.

### Changed

- The title bar shows just the Cryo icon.
- The timer on the Run button keeps a steady width and only shows up when a query takes more than a second.

### Fixed

- On macOS, Option and Command with the arrow keys and Delete now move, select and delete by word or by line in the SQL editor, like in other Mac apps.
- Tables and other items in the Connections panel can be collapsed while a filter is on.
- Security improvements.

## [1.0.4] - 2026-12-22

### Added

- New System theme that follows your computer's light or dark mode, with a theme of your choice for each. Pick it in Settings › Appearance › Theme.

## [1.0.3] - 2026-12-19

### Fixed

- Cryo now opens on Macs where it closed right after launch.

## [1.0.2] - 2026-12-17

### Added

- Cryo in Simplified Chinese. Pick it in Settings › Appearance › Language.

### Fixed

- On Windows, the space bar now types a space in the SQL editor.
- Chinese, Japanese and Korean keyboards work in the SQL editor.
- Search filters, sorting, counters and several messages that were still in English are now translated.

## [1.0.1] - 2026-12-13

### Added

- Remove CryoDB from Settings › About once you no longer need it. Your data stays.

### Changed

- cryo ask --run now needs --yes to run SQL that changes your data.

### Fixed

- Importing a damaged spreadsheet no longer crashes.
- Security improvements.

## [1.0.0] - 2026-12-07

### Added

- PostgreSQL, MySQL, MariaDB, SQLite, CockroachDB, SQL Server, ClickHouse, DuckDB, MongoDB, Redis, Cassandra and Elasticsearch connections, with read-only sessions and a "Connect read-only" option on every connection.
- Edit cells, insert, duplicate and delete rows, then save everything in one transaction. Undo and redo your pending changes.
- Large results load page by page from the server. Sorting and filters run on the server too, with any/all matching and raw SQL conditions.
- Compare a table with the same table on another connection and open the SQL that makes them match.
- Copy tables between connections, even between different engines, export tables to a .sql file and run a .sql file.
- Schema diagram for a whole schema with automatic layout, saved positions, a minimap and SVG export.
- Alter column type, nullability and default from the table structure, and turn triggers on and off.
- Manage PostgreSQL roles: privileges, memberships, session defaults and passwords.
- Vector columns show their values, open in an inspector and can find similar rows. Semantic search finds rows by meaning with an embeddings model.
- Cryo AI works with Anthropic, OpenAI, OpenRouter, Groq, Ollama, LM Studio, vLLM, any OpenAI-compatible server and local CLIs like Claude Code and Codex. It can draft or run read-only SQL, open tables and learn from your feedback.
- Inline AI completions in the SQL editor (turn them on in Settings › Editor).
- Undo and redo, find and replace, and several cursors in the SQL editor (Alt+click, Ctrl+D for the next match of the selection).
- View any cell in full with Shift+Enter: long text, indented JSON, and binary values as a hex dump or an image.
- Server activity: see every session, what it runs, how long and who blocks whom, then cancel the query or close the session (PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse).
- Back up PostgreSQL, MySQL, MariaDB and SQLite databases to a file with the engine's own tools, and restore PostgreSQL archives in one transaction.
- Restore plain SQL dumps from pg_dump, mysqldump and mariadb-dump with "Run SQL file", including COPY data, routines and triggers.
- Cryo AI summarizes long chats so the model keeps the thread; run "Compact this Cryo AI chat" to do it now. Local models get a lighter prompt and stay within their context.
- The command palette (Ctrl+K) works on the connection screen too, and only offers what can run from where you are. Picking a closed connection connects to it.
- Local models through Ollama keep the whole conversation: Cryo now sizes the context window to the chat.
- The explorer keeps open connections on top and folds the rest under "Other connections". Double-click or Enter connects, and Connect comes first in the menu.
- Redis: open a key and edit it in the grid (hash fields, list items, set and sorted-set members, string values). Transactions work on Redis Cluster. Checked on Redis 6 to 8 and Valkey 8.
- Query plans show as a tree with rows, cost and the costliest step marked.
- Chart any result as bars, a line, a pie or a pivot table, grouped and summarized without writing SQL.
- Compare two schemas table by table and get the script that makes one match the other.
- Redis Cluster and Redis Sentinel connections.
- Cryo AI can open Cryo's own tools for you, save queries and search your history.
- Import your connections from DBeaver, DataGrip or TablePlus (without passwords).
- Generate realistic test rows for a table from its columns and foreign keys.
- Vim mode for the SQL editor (Settings › Editor), with text objects, f/t, repeat with `.`, marks and named registers.
- SQL notebooks: notes and queries in one tab, each query with its result, saved automatically and exported as Markdown.
- Import a CSV, TSV, JSON or Excel file into a new or existing table, with a preview, from the explorer or the command palette.
- Glass appearance on Omarchy.
- "Try the demo" in the welcome window, and "Open the demo database" in the command palette, open a sample shop database in SQLite to explore Cryo without a server.
- `cryo` command-line tool: run SQL and scripts, list databases, schemas, tables and views, describe a table, explain, search objects by name, sizes, server info and health checks, schema as SQL, Markdown, HTML or JSON, dump and restore SQL databases, lint, validate and format SQL files, and manage saved connections. It uses the connections and passwords you saved in the app.
- Output is a table in a terminal and compact JSON when another program reads it, with stable exit codes, so scripts and AI agents can rely on it. `--read-only` makes the database itself refuse writes.
- `cryo context` prints a schema summary sized for an AI model, `cryo ask` asks Cryo AI for a query (and `--run` runs it), and `cryo guide` explains the tool to an AI agent.
- `cryo mcp` lets AI agents such as Claude Code, Codex or Cursor use your Cryo connections over MCP without ever seeing a password.
- `cryo shell`: an interactive SQL prompt with completion, highlighting, history and backslash commands.
- `cryo tui`: a full-screen terminal interface with the connection list, a schema explorer, a query editor, result tabs and Cryo AI. In a terminal large enough for it, it opens with the Cryo logo for a moment.
- Queries run from the command line show up in the app's history.
- Settings › About can install the `cryo` command for your terminal; the Windows installer offers to add it to PATH.
- Shell completion for bash, zsh, fish, elvish and PowerShell, including the names of your saved connections.
- Cryo updates itself. It checks for a new version when it starts (you can turn that off in Settings › About), downloads it, checks its signature and checksum, and restarts into it. If the new version does not open its window, the previous one is put back.
- Run as an AppImage, Cryo adds itself to the applications menu.
- Importing from CryoDB first keeps a private copy of CryoDB's folder inside Cryo's own folder.
- If CryoDB kept its settings somewhere else, the welcome window lets you pick that folder. The import says what it left out, such as history older than the latest 5,000 entries or connections to databases Cryo does not support. The copy it keeps of CryoDB's folder is capped at 256 MB.
