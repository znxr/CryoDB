# Cryo

Cryo is a prototype UI for a database client that supports several drivers. It is built with [GPUI](https://gpui.rs) 0.2.2.
Everything is placeholder: there is no driver, no network, no real query execution and no real AI.
The data comes from the mock fixtures in `crates/domain`. Behaviour is simulated with timers,
state toggles and toast notifications. The results grid builds each cell on demand, and only for visible rows.

## Run

```sh
cargo run
cargo run --release
```

On Linux you need Vulkan and the Wayland/X11 development libraries that GPUI links against.
The default theme uses the `Geist` and `Geist Mono` fonts. If they are missing, system fonts are used instead.

## Features

- **Workspace shell**: client-side window frame, title bar with the connection and database pickers,
  activity bar, left/right docks with resize handles, tabbed center pane, status bar and a toast layer.
- **Explorer**: virtualized tree of connections, databases, schemas, tables, views, functions and sequences.
  It has a live filter, a refresh with a spinner, collapse all, a menu to toggle system schemas and row counts and to choose the sort order,
  a Retry button on failed connections, and a context menu on every kind of row.
- **Query editor**: SQL tabs with syntax highlighting, a cursor, basic typing, completion popovers for tables and columns,
  run, explain, format, save and cancel, connection, database and limit selects, auto-commit, and a resizable results split.
- **Results**: spreadsheet-like virtualized grid with cell and range selection, copy, sorting,
  column freezing and hiding, resize, filter chips, pagination, and Messages and Plan tabs.
- **Table structure**: Columns, Indexes, Foreign keys (with a relationship diagram), Constraints, Triggers,
  DDL (a highlighted code block) and Stats.
- **Console**: virtualized log of every simulated statement and event, with level, source and text filters,
  pause and auto-scroll, and a REPL prompt.
- **Connection dialog**: searchable driver list with recent drivers, a form for each driver, URL import,
  a simulated connection test, and validation. Connecting adds a mock connection to the explorer.
- **Command palette** (`ctrl-k`): commands, connections, tables, saved queries and history, with the
  prefixes `>` (commands), `@` (connections and tables), `#` (saved queries), `!` (history) and `:` (go to line).
- **Side panels**: global search, query history (grouped by day, status and connection filters)
  and saved queries (folders, starring, tags, sort).
- **Notifications**: popover above the status bar with All, Unread and Errors filters, read and unread state, muting by source,
  and toasts with an auto-dismiss countdown.
- **Cryo AI assistant**: an agent chat docked on the right, with a full-screen mode, a conversation sidebar,
  simulated tool calls, approval cards, highlighted SQL answers, context chips, and Ask and Agent modes.
- **Settings**: appearance (theme, accent, font sizes, density, status bar), editor, results, connections,
  AI assistant, keyboard shortcuts (read from the live keymap), privacy and about, with search across all sections.
  Changes apply immediately.

## Layout

```
assets/icons/            SVG icons, embedded at build time (rust-embed)
assets/images/           bitmap assets (logo)
assets/linux/            desktop icon (dev.cryo.Cryo)
crates/
  cryo/                  binary: bootstrap, window options, keymap, feature init
  workspace/             app shell: title bar, activity bar, docks, panes, status bar, modals, CSD frame
  explorer/              connection/schema tree (virtualized)
  query_editor/          query tabs, toolbar, SQL editor, completions
  results/               results grid (virtualized, lazy cells), selection, filters, messages, plan
  table_structure/       table structure item (columns, indexes, keys, DDL, stats)
  console/               console item: statement/event log and REPL
  connection_dialog/     "New connection" modal with per-driver form
  command_palette/       ctrl-k palette over commands, catalog, saved queries and history
  search_panel/          left-dock global search panel
  history_panel/         left-dock query history panel
  saved_queries/         left-dock saved queries panel
  notifications/         notification popover and toasts
  assistant/             Cryo AI agent chat panel (docked and full-screen)
  settings_ui/           settings item
  settings/              persisted-in-memory settings model (Settings::get / update)
  session/               shared state: connections, console, history, saved queries, notifications
  syntax/                SQL highlighter and CodeBlock
  domain/                pure models (drivers, connections, schema, results) and fixtures, no GPUI
  domain_ui/             maps domain values to icons, colors and badges
  ui/                    design system components (Button, Tab, ListItem, ContextMenu, Select, ...)
  theme/                 theme tokens (colors, syntax, fonts, accents) as a GPUI global
  actions/               app-wide actions shared by every crate
  assets/                AssetSource implementation
```

Dependencies point one way: `cryo → features → workspace/session/settings/domain_ui/ui/syntax → domain/theme`.
Features do not depend on each other. Each one registers its items and panels in its own `init`, through
`cx.observe_new::<Workspace>`, and features talk to each other through the shared actions.

## Keyboard shortcuts

| Key                  | Action                         |
| -------------------- | ------------------------------ |
| `ctrl-k`, `ctrl-shift-p` | Command palette           |
| `ctrl-n`             | New connection                 |
| `ctrl-t`             | New query tab                  |
| `ctrl-w`             | Close active tab               |
| `ctrl-tab` / `ctrl-shift-tab` | Next / previous tab   |
| `ctrl-enter`         | Run query                      |
| `ctrl-shift-enter`   | Explain query                  |
| `ctrl-shift-i`       | Format query                   |
| `ctrl-s`             | Save query                     |
| `ctrl-j`             | Toggle results panel           |
| `ctrl-b`             | Toggle left dock               |
| `ctrl-alt-b`         | Toggle right dock              |
| `ctrl-shift-e`       | Explorer                       |
| `ctrl-shift-f`       | Search panel                   |
| `ctrl-shift-h`       | History panel                  |
| `ctrl-shift-s`       | Saved queries panel            |
| `ctrl-shift-n`       | Notifications                  |
| `ctrl-l`             | Toggle Cryo AI                 |
| `ctrl-shift-l`       | Cryo AI full screen            |
| `ctrl-n` (in Cryo AI) | New chat                      |
| ``ctrl-` ``          | Console                        |
| `ctrl-,`             | Settings                       |
| `ctrl-a` / `ctrl-c` / `escape` (grid) | Select all / copy / clear selection |
| `ctrl-q`             | Quit                           |

Menus, pickers and dialogs use `up`/`down`/`home`/`end`, `enter` and `escape`.

## Notes

`Cargo.lock` pins `libc` to `0.2.189`. `gpui 0.2.2` pulls in `xattr 0.2.3`, which no longer
builds against newer `libc` versions because `ENOATTR` was removed on Linux. Keep the pin until gpui updates.
