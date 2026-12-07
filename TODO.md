# Cryo — Roadmap

Goal: turn the Cryo design prototype into a real multi-driver database client by
migrating CryoDB's GUI functionality (not its CLI/TUI) and building every feature
of the new design for real. No design feature is dropped.

## Phase 0 — Repository

- [x] Push the design prototype to `master` on github.com/znxr/cryo
- [x] Work on `feat/real-client`

## Phase 1 — Audit

- [x] Remove AI slop: filler copy, fake stats, "coming soon" toasts, emoji
- [x] Remove repeated controls and duplicated entry points
- [x] Make every button, menu entry and setting do something meaningful
- [x] Consistent naming, Sentence case, icons and key hints across crates
- [x] Regression review (layout rules: `w_full` rows, no collapsing truncation)

## Phase 2 — Backends (gpui-free crates)

- [x] `runtime`: shared tokio runtime bridged to gpui
- [x] `db`: PostgreSQL, MySQL, MariaDB, SQLite, CockroachDB via sqlx
  - [x] connect (TLS modes, read-only sessions, timeouts)
  - [x] catalog tree, table structure, DDL, stats
  - [x] execute with row limit, cancellation, multi-statement, notices
  - [x] explain, completion columns
- [x] `storage`: connections (+ keyring secrets), history, saved queries,
  settings, AI config, workspace state, import from CryoDB
- [x] `ai`: Anthropic, OpenAI-compatible, Ollama; streaming; tool calling;
  approval gate; agent loop; DB tool specs

## Phase 3 — Wire the UI to real backends

- [x] `session` as the real state hub: storage-backed
  connections and stores, keyring secrets, connect/test/cancel/disconnect,
  catalog refresh, structure, explain, completions, database switch, execute
  with history and console logging, CryoDB import, real SQLite demo database
- [x] Connect screen and connection dialog save/test/connect for real
- [x] Explorer loads the real catalog per connection, with keyboard navigation
- [x] Query editor runs real SQL: selection, run selection / statement under cursor / all, cancel, explain, limits, read-only, manual transactions
- [x] Results grid on real result sets (filters, pagination, export CSV/XLSX/JSON/SQL/Markdown)
  - [x] Server-side pages for SELECTs with a trailing LIMIT / FETCH / TOP or cut by the row limit: COUNT(*) total, LIMIT/OFFSET navigation (Ctrl+PageUp/PageDown), page size, absolute row numbers
  - [x] Server-side sort and filter on paged results: the base query is wrapped with WHERE/ORDER BY, totals and pages follow the filters, edits keep working
- [x] Table structure from the real catalog; NULL and trigger toggles run real ALTER statements
- [x] History, saved queries, console and notifications driven by real events
- [x] Settings persisted and applied (UI font, editor font and density live)
- [x] Workspace state restored on start (tabs, active tab, active connection)

## Phase 4 — Cryo AI agent (10/10)

- [x] Real providers with streaming (verified live with Ollama)
- [x] Tools executed against the active connection, approvals for writes
- [x] Context chips from the active tab and schema (results rows and editor selection pending)
- [x] Conversation persistence and titles
- [x] Charts in the chat (bar, line, pie) from a read-only query, saved with the conversation
- [x] Save query rows to a file the user picks (Excel, CSV, TSV, JSON, Markdown)
- [x] Import a CSV, TSV, JSON or Excel file into a new or existing table (approved like other writes)
- [x] Tool calls written as JSON text by small local models run as real calls
- [x] More CryoAI reach: open_tool opens Transfer, the file import, Compare schemas, Backup, Server activity, Roles and the connection forms for the user to finish (the model never handles passwords); save_query keeps a query in Saved queries; search_history finds statements run before. Checked live with a local model

## Phase 5 — Drivers beyond CryoDB

- [x] SQL Server (tiberius)
- [x] ClickHouse (HTTP)
- [x] DuckDB
- [x] MongoDB
- [x] Redis
- [x] Cassandra
- [x] Oracle behind the `oracle` feature (needs Oracle Instant Client; untested live)

## Phase 6 — CryoDB GUI parity (inventory)

- [x] Read-only connect from the connection list ("Connect read-only")
- [x] Cancel an in-flight connection attempt (button and Escape)
- [x] Run the statement under the cursor; run the selection; multi-statement scripts
- [x] Inline cell editing and row deletion with pending changes, saved atomically in one transaction (or inside the tab's open transaction); NULL, DEFAULT and `=expression` values, revert, copy SQL, read-only reasons, keyboard grid navigation, F6 editor/results focus
  - [x] Insert and duplicate rows (Insert, Ctrl+D), saved with the other changes and reloaded for generated keys
  - [x] Undo/redo history for pending changes (Ctrl+Z, Ctrl+Shift+Z / Ctrl+Y, toolbar buttons)
  - [x] Grid scrollbars (drag, track click) and keyboard navigation that keeps the active cell in view on both axes
- [x] Alter column type, nullability and default (structure column menu, NULL checkbox, explorer column menu) with SQL preview; keeps MySQL AUTO_INCREMENT/ON UPDATE/COMMENT
- [x] Table filters: any/all matching, raw SQL condition, filter badge in the bottom bar, ≥ ≤ starts/ends with
- [x] Cell menu: filter by value, exclude value, start a filter on the column
- [x] Keyboard paging (Ctrl+Arrow, Ctrl+Alt+Home/End)
- [x] Export result as CSV, TSV, JSON, XLSX, SQL INSERT, Markdown
- [x] Compare a table with the same table on another connection (tab: schema diff, changed rows, rows on one side, sync SQL for the target)
- [x] Data transfer: copy tables between connections (any SQL engine to any, creates tables with mapped types, empties first, chunked with progress and cancel), export tables to a .sql file, run a .sql file on a connection
- [x] Vector columns display (pgvector, MariaDB VECTOR, MySQL), inspector (norm, range, chart, copy) and "Find similar rows" (cosine distance per engine)
- [x] Semantic search with embeddings (Ollama, OpenAI, LM Studio, vLLM, OpenAI-compatible; Settings › Cryo AI › Embeddings), dimension check, opens and runs the nearest rows query
- [x] PostgreSQL roles management (tab: list, create, edit only what changed, memberships, session defaults, comment, drop with confirm, masked password preview)
- [x] DDL viewer for the current table (explorer "View DDL")
- [x] Rename query tabs (menu or double-click, renames the saved query too); tab icons per kind
- [x] AI modes: Ask, Draft to editor, Run read-only (composer "SQL in replies" menu, persisted); reasoning rendering; activity status
- [x] Learn from feedback: thumbs up/down (with an optional reason on thumbs down) are kept locally and guide later answers through the system prompt; opt-out in Settings
- [x] AI autocomplete in the editor (opt-in in Settings › Editor; chat provider except local CLIs; schema outline + SQL around the cursor; ghost text, Tab accepts, Escape dismisses)
- [x] Global AI kill switch (Settings › Cryo AI; hides entry points, silences shortcuts and palette commands)
- [x] Local CLI AI providers: Claude Code, Codex, OpenCode, Cursor Agent, Qwen Code, Copilot CLI
  - [x] Detection with version and sign-in state, custom executable path, model and effort per CLI
  - [x] Streaming (Claude stream-json, Codex JSONL), cancel kills the whole process group, idle timeout paused during approvals
  - [x] Locked down: empty temp working dir, built-in tools off, user hooks/settings and session history skipped
  - [x] Cryo database tools over a private loopback MCP server (random token URL) with Cryo's approvals and policies (Claude, Codex)
  - [x] CryoDB `local-cli` configs import into the new provider
  - [x] Live check of Codex (tools through the bridge, writes wait for Cryo's approval, denial respected)
  - [x] Local CLI agents are Claude Code and Codex only (OpenCode, Cursor, Qwen and Copilot removed); the model list comes from each CLI (Claude's aliases plus the extra models of the signed-in plan, Codex's model catalog)
- [x] Schema diagram: ER canvas per schema or connection, crow's foot, pan/zoom, minimap,
  auto layout (related tables grouped in layers), drag tables with saved positions,
  find a table, double-click/menu to open data or structure, export SVG
  - [x] Areas, notes, editing (tables, columns, composite FKs), PNG export, AI diagram agent
- [x] Onboarding on first run (theme, accent, density, add a connection or import from CryoDB) and "What's new" after updates from CHANGELOG.md (also in the command palette); language picker waits for translations
- [x] Translations: Spanish, Portuguese, Russian, Japanese (Settings › Appearance › Language, System default; ~1,080 interface strings)
  - [x] Dynamic messages built with format! (row counts, relative times) are translated
- [x] Per-section settings reset; folder rename for saved queries
- [ ] Updater (signed releases)

## Phase 7 — Remaining work (gap review, 2026-11-07)

Everything still missing to match CryoDB and to make every control in the app do what it says.

### Safety and connections

- [x] Confirm before running destructive statements (DROP, TRUNCATE, UPDATE/DELETE without WHERE) when "Confirm destructive statements" is on, and before any write on Production; grid saves on Production take a second click
- [x] Run the connection's startup SQL on every pooled connection; apply the time zone, MySQL charset and query timeout from the connection options
- [x] Apply the keepalive interval (ping idle connections; reconnect automatically when the setting is on)
- [x] SSH tunnels through the system OpenSSH client (password, key file with passphrase, ssh-agent, jump host): host keys checked against known_hosts (new hosts trusted on first use, changed keys refused), hardened options, no option injection, askpass never answers host-key prompts, secrets in a 0600 file removed right after use, tunnel killed with Cryo, automatic reconnect
- [x] SSH tunnels: TLS verify-full through a tunnel checks the certificate against the real database host (PostgreSQL, CockroachDB, MySQL, MariaDB forward to a private Unix socket; SQL Server dials the tunnel itself). Verified live for PostgreSQL and MariaDB behind an SSH bastion
- [x] SSH tunnels: verify-full through a tunnel for Redis (tunnel address given to the client's resolver) and ClickHouse (DNS override for host names); verified live behind an SSH bastion. Redis verify-ca with a CA file no longer checks the host name
- [ ] SSH tunnels: verify-full through a tunnel for MongoDB and Oracle (their drivers dial the host themselves) and on Windows (no Unix socket); Cassandra's driver checks certificates against node IPs by design; live check for SQL Server
- [x] Cloud/IAM tokens (static or from a command run without a shell on every connect; Entra ID tokens for SQL Server), LDAP and client-certificate sign-in, all forced over SSL/TLS
- [x] MongoDB X.509 sign-in (MONGODB-X509 with the client certificate PEM, $external source); verified live
- [ ] Kerberos/GSSAPI, Windows integrated (SQL Server), MongoDB AWS IAM, Oracle Wallet (hidden from the form until supported; need a KDC, Windows, AWS or Oracle client libraries to verify)

### Daily use (CryoDB parity)

- [x] One result tab per row-returning statement when a script returns several result sets
- [x] Follow a foreign key from a cell: opens the referenced table filtered by the value in an editable query tab (hidden for NULL)
- [x] Follow composite foreign keys, and follow keys on read-only connections or tables without a primary key
- [x] Fix with AI on a failed query; Explain with AI for Compare tables differences
- [x] Pin tabs and reorder them by dragging
- [x] Rebind keyboard shortcuts in Settings › Keyboard (record, remove, reset; saved in keymap.json; menus and buttons show the live keys)
- [x] Separate Cryo AI chat state per connection (drafts, streaming replies, activity)
- [x] AI inline completions: accept word by word (Ctrl+Right), reuse the last answer when retyping
- [x] AI inline completions with local CLI providers (opt-in in Settings › Editor); Fix with AI also works with CLI providers
- [x] Semantic search across the whole database (every vector column with matching dimensions, PostgreSQL/MySQL/MariaDB/DuckDB)
- [x] Translate the main dynamic messages (query results, row counts, relative times, status bar, notifications) and the Results, Messages and Plan tabs
- [x] Translate the dynamic messages in the explorer, transfer, compare, table structure, console, history, saved queries and roles
- [x] Translate the long tail of dynamic messages (connection and query errors, AI tool names, descriptions and titles, command palette, diagram, results, transfer and history labels); raw server messages stay as the server sends them

- [x] Hide the tab tooltip when its context menu opens (the tooltip covers the first menu entry); checked with the mouse

### Schema diagram (CryoDB parity)

- [x] Edit from the diagram: create, rename and drop tables; add, rename and drop columns; add (also composite) and drop foreign keys; pending changes shown live with undo/redo, reviewed as SQL and applied in one transaction where the engine allows it
- [x] Diagram editing: draw foreign keys by dragging from a column's handle to another column, change column type and NULL from the diagram (queued with the other pending changes)
- [x] SQLite "no such column" after ALTER on another pooled connection (ALTER RENAME/DROP COLUMN does not reload a stale schema; a read now refreshes it first)
- [x] Areas with colours and notes (drag, resize, retitle, recolor, delete; saved per diagram; included in SVG/PNG export)
- [x] Saved diagram views by name (own positions, notes and hidden tables)
- [x] List saved diagram layouts and views in Settings › Privacy (forget one or all)
- [x] PNG export, fit to selection, search tables and columns with next/previous
- [x] One-to-one vs many-to-one relations, constraint names on lines, unique/index markers on columns
- [x] AI diagram agent: diagram_open/focus/arrange/area/note/change tools (areas move their tables together when others are in the way; schema changes are validated, drawn as pending changes and only run when the user applies them). Verified live with a local model

### Settings that are stored but have no effect

- [x] Editor: tab size, line numbers, highlight active line, format on run, autocomplete, uppercase keywords
- [x] Editor: word wrap (breaks at spaces, works with clicks, selection, cursor and completions)
- [x] Results: max cell characters
- [x] Connections: reconnect automatically, read-only by default, confirm destructive default for new connections
- [x] Connections: use SSH agent

### Security review (2026-11)

- [x] SSH jump host cannot receive the askpass secret (secret bound to the outer ssh PID)
- [x] INSERT exports and copied rows escape backslashes and quote identifiers per engine
- [x] Semantic search comments strip line breaks from catalog names
- [x] AI writes to a Production connection need approval from any thread
- [x] Assistant SQL auto-run executes inside an enforced read-only transaction
- [x] DB errors sent to the model hide quoted values when row sharing is off
- [x] Test Connection reuses saved secrets only for the same host, user and tunnel
- [x] Minimum TLS 1.3 enforced (Postgres, MySQL, MariaDB; hidden for drivers that cannot verify it)
- [x] Passwords in URL query parameters go to the keyring field
- [x] Second review (2026-11-08): MongoDB tls=true / SQL Server Encrypt=mandatory verify certificates; production approval compares canonical connection ids and asks for unbound runs; Redis key names and ClickHouse identifiers quoted on open; PostgreSQL forces standard_conforming_strings; MySQL ALTER COLUMN quotes stored defaults; MCP token and system prompt kept out of argv; Codex runs without user config, rules, shell, apps, plugins, browser and web search
- [x] Third review (2026-11-09, complete-client work): the schema migration script keeps names, types and defaults read from the source database inert (comments are one line, odd types are refused, defaults are re-quoted or left out with a note); backup tools, session kill, cell viewer, Redis redirects and the new AI tools reviewed without findings
- [x] Fourth review (2026-11-09, whole codebase in four passes): MySQL charset and collation options are checked before they reach SET NAMES; column types copied between databases and written into scripts or diagram changes go through one allowlist; statements with PASSWORD or IDENTIFIED BY are masked in the console; drafts opened from the explorer, search and table structure quote and qualify every name; the console asks again before destructive statements and uses the active connection; Cryo AI treats MySQL executable comments, Unicode-escaped identifiers and backslash-quote strings as writes, hides more values in errors when row sharing is off and does not read files or URLs through DuckDB by itself; Redis behind any SSH tunnel refuses Sentinel and cluster redirects; an SSH tunnel whose local port belongs to another user is rejected
- [x] Fifth review (2026-11-10, whole codebase again, asked to break the earlier fixes): column types now pass only a list of known type words; a password with a backslash is masked whole; Elasticsearch read-only classifies the real request path (no fragments, encoded or dot segments, exact endpoint shapes) and verify-ca needs its CA file and trusts nothing else; SQL Server read-only batches must start with a read and call no procedure, also when names are bracketed; Oracle read-only refuses inline PL/SQL and fails if the read-only transaction can't start; blocked functions are found through comments and now include PostgreSQL's file readers; an SSH tunnel port must be ours on loopback only, wildcard and IPv6 listeners included; ClickHouse does not follow redirects; the explorer's comment line, trigger and foreign key drafts are quoted; the console's second Enter is tied to the connection; the editor's confirmation is dropped when the cursor moves; table maintenance, trigger switches and Alter column ask twice on Production; Cryo AI refuses ClickHouse statements that reach files, URLs or other servers and masks passwords in history it reads
- [x] macOS Apple silicon CI (manual dispatch): debug build, 537 tests and release build pass on macos-15-arm64

### Release

- [ ] Updater: see Phase 9 (Cryo ships as 1.0.0)

## Phase 8 — Complete client (gap review, 2026-11-09)

What daily-use clients have that Cryo still lacked.

### Daily use

- [x] Import a CSV, TSV, JSON or Excel file from the app (Transfer tab mode with a preview and inferred types, explorer menu on connections and tables, command palette); the file picker itself was not driven live
- [x] SQL editor: undo and redo (typing grouped by word), find and replace (match case, whole word, replace one or all), several cursors (Alt+click, add above or below, select next or all occurrences)
- [x] Cell viewer (Shift+Enter or the cell menu): wrapped long text, indented JSON, hex dump and image preview for binary values (the whole value is loaded by primary key, up to 16 MB), copy and save to a file; images over 40 megapixels are not decoded
- [x] Server activity tab (explorer menu, command palette): sessions with state, running time, who blocks whom and the statement; filter, active only, refresh every 3 s; cancel a query or kill a session with a second click, never on read-only connections. PostgreSQL, MySQL and MariaDB checked live (lock waits included); SQL Server and ClickHouse written from their catalogs, not run live
- [x] Backup tab (explorer menu, command palette): PostgreSQL with pg_dump (archive or plain SQL; structure, data or both), MySQL and MariaDB with mysqldump or mariadb-dump, SQLite with VACUUM INTO. PostgreSQL archives restore with pg_restore in one transaction, behind a second click and never on read-only connections. The password travels in the tool's environment or a private option file, never in the arguments; SSH tunnels are opened for the run. PostgreSQL checked live (dump, restore, failed restore leaves the database untouched, wrong password, cancel) and SQLite's copy checked; MySQL and MariaDB dumps are not run live (no client tools on the build machine)
- [x] Restore for MySQL and MariaDB dumps and for plain PostgreSQL SQL through Transfer › Run SQL file: COPY … FROM stdin blocks become INSERT batches, DELIMITER sections keep routine and trigger bodies whole, psql backslash commands are left out and listed, and the whole file runs on one database session so the dump's SET statements hold. Statements with an inner semicolon are sent as one. Round trip checked live against PostgreSQL 17 (pg_dump plain), MariaDB 11 (mariadb-dump) and MySQL 9 (mysqldump): a second dump of the restored database equals the first. Binary columns need --hex-blob (a file that is not UTF-8 is refused with that hint). The file picker itself was not driven by hand

### Professional

- [x] Query plan as a tree (PostgreSQL, MySQL tree format, SQLite): rows, cost, actual time, each node's own share of the cost, full scans and the costliest node marked; text view one click away
- [x] Chart tab on the results (Ctrl+Shift+G): bars, line, pie and a pivot table from the loaded rows; pick the label and value columns, split by a third column, summarize with sum, average, count, minimum or maximum; copy the data
- [x] Compare schemas (explorer menu, command palette): every table of two connections, tables missing or extra, column, index and foreign key differences, and the script that makes the target match the source (drops only when asked, opened in an editor, never run by itself). Checked live between two SQLite files; script syntax for PostgreSQL, MySQL and SQLite covered by tests
- [x] Redis Cluster: commands follow MOVED and ASK to the node that owns the key, the explorer samples keys from every master and a key's structure is read on its node; not available through an SSH tunnel. Checked live on a three-node Redis 6 cluster
- [x] Redis Sentinel: add the driver parameter `sentinel_master` and point the connection at a sentinel; Cryo asks it for the master and connects there. Checked live
- [x] Redis keys open with the command of their type (GET, HGETALL, SMEMBERS, LRANGE, ZRANGE … WITHSCORES, XRANGE) and those results are editable in the grid: change, add and remove hash fields, list items, set members, sorted-set members and scores, and string values (the TTL is kept). Saving checks the key still has the same type and the edited items still exist, then runs everything in one WATCH/MULTI/EXEC on the node that owns the key; only the commands Cryo generates are accepted. Driven by hand in the app for a hash and a list; opening a key from the explorer tree was not clicked
- [x] Redis Cluster sessions: MULTI … EXEC is queued by Cryo and sent as one transaction to the node that owns its keys (keys in different slots are refused by the server), and other commands in a session follow MOVED and ASK
- [x] Redis checked live on Redis 6.2, 7.4, 8.10 and Valkey 8.1, single node and three-node cluster (commands, catalog, structure, grid edits, redirects, transactions). Not checked: binary (non UTF-8) field names, which the grid shows as a preview and cannot address
- [ ] Oracle: live check with a container and decide whether it ships in the default build (blocked on this machine: no Oracle Instant Client and no room for the image)

### Reach

- [x] Elasticsearch: SQL through the server's SQL endpoint with cursors, console-style REST requests (GET /index/_search {…}) shown as rows, indices and their fields in the explorer, mapping and document counts in the structure tab, the translated query as the plan, basic or API key sign-in, read-only mode that only lets reads through. Results are read-only and tools that need full SQL (transfer, import, compare, diagram) leave it out. Checked live on Elasticsearch 8.17 with and without a password; TLS and OpenSearch (its own SQL endpoint and answer format) are written but not run live
- [ ] Snowflake and BigQuery: not started, they need an account to be checked against the real service
- [x] Import connections from DBeaver (data-sources.json), DataGrip (dataSources.xml) and TablePlus (Connections.plist): found in their usual folders or picked as a file, with host, port, database, user, environment, folder and SSH tunnel; passwords are never imported. DBeaver checked live; DataGrip and TablePlus covered by fixtures written from their documented formats, not by files from a real install
- [x] Test data generator (table menu: 10, 100 or 1,000 rows): values follow each column's type and name (emails, names, prices, dates, UUIDs), unique columns stay unique, serial columns are left to the server, numeric keys continue after the current maximum and foreign keys take existing values from the table they point to. The INSERT script opens in an editor for review; the generator has tests, the menu flow was not driven live
- [x] SQL notebooks (command palette: New notebook, Open the latest notebook): cells of SQL or notes, each SQL cell runs on its own with Ctrl+Enter or all in order, results shown under the cell, cells added, moved and deleted, the notebook renamed from its tab, saved as it changes, switched from a list, exported as Markdown and deleted after a second click. Statements the editor would confirm ask before running. Checked live; export and the cell menu were not driven live
- [x] Vim mode (Settings › Editor): normal, insert, visual and visual-line modes; h j k l w b e 0 ^ $ gg G with counts; d c y with motions and doubled for lines, x D C J r p P; i a I A o O; u and Ctrl+R on the editor's undo history; / n N on the find bar; block cursor and a mode label. Checked live
- [x] Vim: text objects after an operator or in visual mode (iw aw, i" a" i' a' i` a`, i( a( ib, i[ a[, i{ a{ iB, i< a<, ip ap); f F t T with ; and , alone, with counts and with operators; . repeats the last change including typed text, with a count; marks m{a-z} with ' and ` (also as motions for d c y); registers "{a-z} (uppercase appends), "0 for the last yank and "_ to discard. The completion list and AI suggestions stay closed outside insert mode so they no longer take the keys. Engine covered by tests and a short sequence typed in the app
- [ ] Vim: :ex commands, macros (q), the system clipboard register ("+), Ctrl+V block mode, counts on text objects
- [x] Export settings to a file and import them on another computer (appearance, editor, results, connections and Cryo AI preferences; keyboard shortcuts and connections are not in the file). Round trip covered by tests; the file dialogs were not driven live
- [ ] Settings sync between computers (needs a service to sync through)

## Phase 9 — Cryo 1.0.0 (replaces CryoDB 0.5.0)

Everything here happens in github.com/znxr/cryo. Nothing touches the CryoDB
repository until the owner allows the final migration.

### CLI and TUI (parity with CryoDB 0.5.0, improved)

- [x] `engine`: the GPUI-free half of `session` (connection mapping, dumps, SQL text, edits, transfer, compare, schema scripts) so the terminal tools share it
- [x] `cryo` console binary: query, run, connections (list, show, test, add, edit, remove, default), databases, schemas, tables, views, describe, indexes, relations, constraints, size, search, value, server-info, health, schema, docs, dump, restore, validate, lint, format, explain, ping, history (search, run, clear), doctor, guide, open, completion, version. Checked live on the local demo PostgreSQL, MySQL, MariaDB, SQLite, MongoDB and Redis; dump → restore round trips give identical tables and views on PostgreSQL, MySQL, MariaDB and SQLite
- [x] `cryo shell` (completion, highlighting, history, backslash commands) and `cryo tui` (connections, explorer, editor, result tabs, cell viewer, pickers, Cryo AI, new connection form)
- [x] Dynamic shell completion of saved connection names (`-c`, `open`, `connections show|test|edit|remove|default`), read from the connections file only; table names are left out on purpose, since completing them would connect to the server on every Tab
- [x] AI-first: compact JSON envelope and exit codes, `context`, `guide`, `ask`, `mcp` (tools run the command itself with SQL on stdin; values can't become flags)
- [ ] Import CryoDB's CLI config, folders and diagrams
- [x] TUI on the engine crate, CryoDB parity first
- [x] Screenshots and videos of the CLI and TUI
- No `cryodb` command in 1.0: its CLI had no users besides the owner, so scripts move to `cryo`

- [x] Security review of the CLI batch (2026-11-21): owner names quoted in PostgreSQL DDL, control characters from the database filtered before they reach a terminal, SSH askpass handled by the CLI, URL passwords split and redacted the way connections parse them (secrets in the query string refused), ids never fall back to name matching, bad URLs reported without their password, CRYO_PASSWORD only used when nothing is saved and never passed to MCP children, SQL for explain over stdin, dumps and docs written 0600, APPIMAGE trusted only from inside its own mount, macOS command only linked from an installed app, history writes under a file lock
- [x] Security review of the whole branch (2026-11-22): Cryo AI's DuckDB and ClickHouse guards read the SQL as tokens (comments, comma joins, double-quoted paths, DESCRIBE/SUMMARIZE, dollar strings), PostgreSQL read-only mode blocks query_to_xml, cursor_to_xml and ts_stat, Oracle uses TCPS when SSL is on (DN match for verify, wallet folder from the CA path) and refuses a non-TCPS descriptor, history search matches redacted statements
- [x] Security review after the icon and demo batch (2026-11-22): nothing at the reporting bar; checked the menu icon refresh, the actool step, the icon preview workflow, the demo action, the local model switch, the SVG export and again the assistant, bridge, MCP, updater, import and tunnel paths

### Installers

- [ ] Windows installer (Inno Setup, per user) with an option to put `cryo` on PATH: script written, not built yet
- [ ] macOS: `cryo` command installable from Settings: written, not run on a Mac yet
- [x] Linux AppImage: `--cli` dispatch and `cryo` command install from Settings › About
- [ ] Windows build passing (macOS is Apple silicon only)

### CryoDB → Cryo update

- [x] Self-updater in Cryo: signed `cryo.json` (cryo.znxr.dev, then cryodb.znxr.dev), size and checksum checked, swap with rollback when the new version does not open its window, Windows setup run silently with relaunch; checked end to end with the real AppImage on a virtual display
- [x] Self-update checked in the GUI on Linux (video in dist/preview/60): 1.0.0 → 1.0.1 from Settings › About
- [x] Self-update on macOS (Apple silicon, macOS 15): rehearsal run 44961742554, 31/31 checks
- [x] Passwords: CryoDB 0.4.0 and 0.5.0 keep them in plain text in `favorites.toml` and `settings.toml` (their `keyring` has no platform backend); the importer moves them into the system keychain
- [x] Importer finds Windows data in `%TEMP%\cryodb`
- [x] Copy CryoDB's folder into Cryo's data folder before importing
- [x] Pick another CryoDB folder from the welcome window; what was left out (history beyond the cap, history without a connection, unsupported databases, no keyring) summed up in one translated line
- [x] Bridge source: CryoDB 0.6.0 = v0.5.0 + `packaging/bridge/cryodb-0.6.0.patch` (`prepare.sh`), installs Cryo next to CryoDB from `cryo.json`
- [x] Bridge built and checked: the real CryoDB 0.5.0 and 0.4.0 AppImages verify a test-signed feed, install the bridge, the bridge installs Cryo next to CryoDB and opens it, Cryo imports and connects (local feeds, throwaway key, virtual display)
- [x] Bridge on macOS: the released CryoDB 0.5.0 and 0.4.0 replace themselves with the bridge in /Applications, the bridge installs Cryo.app next to them (valid ad-hoc signature, no quarantine), Cryo imports and updates itself; no App Management denials in the system log
- [x] Bump the workspace to 1.0.0 before the release (the changelog folds the unpublished 0.1.0 into 1.0.0)
- [x] Install Cryo next to CryoDB on every OS (no in-place swap); CryoDB and its files stay (checked on Linux with the released 1.0.0 and the 0.6.0 bridge, 2026-12-07)
- [x] Settings › About offers "Remove CryoDB" when the bridge recorded it: asks whether the connections work, checks the path really is CryoDB (AppImage header and name, `CryoDB.app` with bundle id `dev.znxr.cryodb`, `cryodb.exe`; never links, never the running program), then moves only the app to the Trash (freedesktop trash with DeletionDate, so file managers can restore it); CryoDB's data folder is never touched. Checked in the GUI on a virtual display: Cancel leaves it, confirm trashes it
- [x] Bridge plan reviewed (Claude + Codex) and written down in docs/cryodb-to-cryo.md
- [x] Upgrade tests from the real CryoDB 0.4/0.5 artifacts with a throwaway signing key: Linux locally, macOS in one prepared run; no Windows rehearsal (owner's call, a single Windows user)

### Launch

- [x] New icon and logo (2026-11-22): Linux hicolor set, Windows ico, macOS Icon Composer `Cryo.icon` compiled by actool on macos-26 (Assets.car + CFBundleIconName) with a rounded `Cryo.icns` for macOS 12 to 15; checked in the Dock and the app launcher on macOS 26 and 15 (dist/preview/90-93)
- [x] README screenshots retaken with the new logo, plus Cryo AI answering through Local CLI (Claude Code)
- [ ] Oracle stays out of 1.0 (hidden from the form); ship it once it is checked against a real server
- [x] Website rebranded to Cryo in ~/Documents/znxr.dev/cryo (logo without outline, favicon, OG image, shots, twelve engines, Cryo AI, cryo command and MCP); checked on desktop and phone, light and dark
- [x] DNS: proxied A record cryo.znxr.dev through the Cloudflare API (2026-11-22)
- [x] Caddy: `cryo.znxr.dev` block on the VPS (backup, validate, reload); until launch it answers 302 to cryodb.znxr.dev; /var/www/cryo-site created
- [x] Release workflows (release.yml for Cryo, bridge.yml for CryoDB 0.6.0): sign cryo.json and latest.json, check signatures against the baked keys and every artifact's checksum before publishing, tags only; AppImage tool and runtime pinned by SHA-256; actionlint clean
- [x] Rehearsal runs (throwaway key, publishes nothing): release.yml on release-rehearsal/**, bridge.yml on bridge-rehearsal/**. Both green at 795d8d6 on Linux, macOS and Windows (installer included), each signed and verified with a throwaway key
- [x] Security review of the release batch (2026-11-22): the update key is only in the environment of the signing step, never while cargo builds the signer; the bridge checks that v0.5.0 is still commit 6865b3a; the version must be plain x.y.z before any script uses it; TUI splash, AppImage tool pinning and the Inno Setup script reviewed, nothing else found
- [x] Logo inside the app drawn from pre-scaled images (gamma-correct, 2x of each size) instead of GPUI shrinking one 256 px PNG; at 22 and 36 px the creases thinner than a pixel are smoothed away (packaging/logo)
- [x] Light themes get a tonal logo (lavender-gray sheets instead of white) so it reads on Daylight's near-white surfaces (packaging/logo/tonal.py)
- [x] System icons on a rounded dark tile like the macOS icon, readable on light and dark launchers: Linux hicolor 16-512, Windows .ico (16-256, PNG entries) and the site favicon (packaging/logo/system_icons.py)
- [x] Security review (2026-12-06, whole codebase): ClickHouse table functions that leave the server are matched by family (urlCluster, icebergS3, deltaLake*, paimon*...); MySQL '#' and '--x' comments and backslash-escaped double-quoted strings no longer hide INTO OUTFILE from either read-only check; verify-ca without a CA file is refused for Redis and MongoDB like the other drivers; `cryo history` (and the MCP search_history tool) hides passwords like Cryo AI does
- [x] Legacy feed pinned (2026-12-07): `cryodb.znxr.dev/latest.json` answers 302 to the fixed `releases/download/v0.5.0/latest.json` instead of `releases/latest`, so publishing in znxr/cryodb offers nothing until the owner flips it (same manifest CryoDB users already had; Caddyfile backup `Caddyfile.bak-20261207-005128`)
- [x] Site staged in /var/www/cryo-site (not served yet; cryo.znxr.dev still answers 302)
- [x] Cryo replaces CryoDB in github.com/znxr/CryoDB (2026-12-07): master is a merge of CryoDB 0.5.0 (6865b3a) and Cryo's history, rewritten without private files; v0.4.0 and v0.5.0 tags and releases untouched. CI there runs the four checks the branch protection asks for (Public tree, Linux fmt/clippy/tests, Build macos-arm64, Build windows-x64); all green on the merge
- [x] Security review (2026-12-07, whole codebase, after the launch batch): Cryo AI's explain_query now refuses DuckDB/ClickHouse statements that reach files, URLs or other servers (EXPLAIN still binds url(), remote(), read_csv...); PostgreSQL failover and replication functions (pg_promote, pg_wal_replay_*, replication slots and origins, pg_switch_wal) blocked in read-only runs; `cryo ask --run` only runs SQL that changes data with --yes or a read-only connection; the `cryo` command is not installed from an AppImage in a folder other users can change; GUI backups are created 0600. Open: CSV/TSV exports keep values starting with = + - @ as they are (spreadsheet formula injection), owner's call
- [x] Dependency audit (2026-12-07): url 2.5.9, calamine 0.38.0, sqlx 0.9.1 with libsqlite3-sys 0.40.0 (SQLite CVE); weekly `cargo audit` workflow back
- [ ] calamine 0.39.0 (RUSTSEC-2026-0628) once two weeks old (2026-12-13), then drop its ignore from audit.yml
- [ ] curve25519-dalek 5.1 with ed25519-dalek 3 (RUSTSEC-2026-0620 only hits nightly AVX-512 builds, ours are stable) once two weeks old (2026-12-13), then drop its ignore
- [x] Cryo 1.0.0 released (2026-12-07, run 47739717457): cryo.json signed with the CryoDB key and verified
- [x] Launch Caddyfile applied (backup `Caddyfile.bak-20261207-070935-prelaunch`): cryo.znxr.dev serves the site, `cryo.json` on both hosts answers 302 to `releases/latest/download/cryo.json`, cryodb.znxr.dev pages go to cryo.znxr.dev
- [x] Legacy feed on v0.6.0 (owner's go, 2026-12-07, backup `Caddyfile.bak-20261207-071035-preflip`): CryoDB 0.5.0 offered the bridge, which installed Cryo next to it
- [ ] Legacy feed back to v0.5.0 to stop offering the bridge (owner's go)
- [x] README as a finished product: what Cryo does, screenshots of a sample shop database (GUI, chart, diagram, TUI), install on Linux, macOS and Windows, the `cryo` command, MCP for agents, Cryo AI, build from source; the trailer and a Cryo AI screenshot go in once there is a model that answers well (the local ones here do not)
- [x] English motion trailer, 61 s 1080p with an original synthesized soundtrack and synced SFX (dist/trailer): engines orbiting into the logo, in-app camera moves over query and results, chart, diagram, Cryo AI through Claude Code, the cryo command, the TUI with its splash, MCP typing, animated outro; no Oracle
- [ ] Embed the trailer in the README (GitHub only plays videos uploaded as user attachments)
- [ ] Wiki with Linux, macOS and Windows guides (after publishing)

## Later

- macOS disk image and Windows installer: scripts, artwork and the Installers workflow are in packaging/ and .github/workflows/package.yml. Apps ship unsigned, as CryoDB did (owner's decision for 1.0); updates stay verified by the ed25519-signed manifest.
