use settings::{
    AppearanceSettings, AssistantSettings, ConnectionSettings, EditorSettings, ResultsSettings,
    Settings,
};
use ui::prelude::*;

use crate::{
    ai, appearance,
    controls::{segmented, select, switch},
    fields::Field,
    row::SettingRow,
    section::Section,
};

const TAB_SIZES: &[(&str, u8)] = &[("2", 2), ("4", 4), ("8", 8)];
const DATE_FORMATS: &[&str] = &[
    "YYYY-MM-DD HH:mm:ss",
    "YYYY-MM-DDTHH:mm:ssZ",
    "DD/MM/YYYY HH:mm",
    "MM/DD/YYYY h:mm A",
    "Relative (3 minutes ago)",
];

pub(crate) fn rows(
    section: Section,
    settings: &Settings,
    inputs: &[Entity<TextInput>],
    ai_inputs: &[Entity<TextInput>],
    cx: &App,
) -> Vec<SettingRow> {
    match section {
        Section::Appearance => appearance::rows(settings, cx),
        Section::Editor => editor(&settings.editor, inputs),
        Section::Results => results(&settings.results, inputs),
        Section::Connections => connections(&settings.connections, inputs),
        Section::Assistant => ai::rows(&settings.assistant, ai_inputs, cx),
        Section::Privacy => privacy(cx),
        Section::Keyboard | Section::About => Vec::new(),
    }
}

pub(crate) fn reset(section: Section, cx: &mut App) {
    Settings::update(cx, |s| match section {
        Section::Appearance => s.appearance = AppearanceSettings::default(),
        Section::Editor => s.editor = EditorSettings::default(),
        Section::Results => s.results = ResultsSettings::default(),
        Section::Connections => s.connections = ConnectionSettings::default(),
        Section::Assistant => s.assistant = AssistantSettings::default(),
        Section::Keyboard | Section::Privacy | Section::About => {}
    });
}

fn input(inputs: &[Entity<TextInput>], field: Field) -> Div {
    div()
        .w(px(220.))
        .children(inputs.get(field.index()).cloned())
}

fn editor(editor: &EditorSettings, inputs: &[Entity<TextInput>]) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "editor.font_family",
            t("Editor font"),
            t("Monospace family for the editor and result grids."),
            input(inputs, Field::FontFamily),
        )
        .reset(|s| s.editor.font_family = EditorSettings::default().font_family),
        SettingRow::new(
            "editor.tab_size",
            t("Tab size"),
            t("Number of spaces inserted for a tab."),
            segmented("tab-size", TAB_SIZES, editor.tab_size, |s, size| {
                s.editor.tab_size = size
            }),
        )
        .reset(|s| s.editor.tab_size = EditorSettings::default().tab_size),
        SettingRow::new(
            "editor.line_numbers",
            t("Line numbers"),
            t("Show line numbers in the gutter."),
            switch("line-numbers", editor.line_numbers, |s| {
                s.editor.line_numbers = !s.editor.line_numbers
            }),
        )
        .reset(|s| s.editor.line_numbers = EditorSettings::default().line_numbers),
        SettingRow::new(
            "editor.highlight_active_line",
            t("Highlight active line"),
            t("Tint the line that holds the cursor."),
            switch("highlight-active-line", editor.highlight_active_line, |s| {
                s.editor.highlight_active_line = !s.editor.highlight_active_line
            }),
        )
        .reset(|s| {
            s.editor.highlight_active_line = EditorSettings::default().highlight_active_line
        }),
        SettingRow::new(
            "editor.word_wrap",
            t("Word wrap"),
            t("Wrap long lines instead of scrolling horizontally."),
            switch("word-wrap", editor.word_wrap, |s| {
                s.editor.word_wrap = !s.editor.word_wrap
            }),
        )
        .reset(|s| s.editor.word_wrap = EditorSettings::default().word_wrap),
        SettingRow::new(
            "editor.format_on_run",
            t("Format on run"),
            t("Reformat the statement before it runs."),
            switch("format-on-run", editor.format_on_run, |s| {
                s.editor.format_on_run = !s.editor.format_on_run
            }),
        )
        .reset(|s| s.editor.format_on_run = EditorSettings::default().format_on_run),
        SettingRow::new(
            "editor.autocomplete",
            t("Autocomplete"),
            t("Suggest tables, columns and keywords while typing."),
            switch("autocomplete", editor.autocomplete, |s| {
                s.editor.autocomplete = !s.editor.autocomplete
            }),
        )
        .reset(|s| s.editor.autocomplete = EditorSettings::default().autocomplete),
        SettingRow::new(
            "editor.ai_completions",
            t("AI completions"),
            t("Cryo AI suggests the rest of the statement after a short pause. Tab accepts, Escape dismisses. Sends the SQL around the cursor and table names to your provider."),
            switch("ai-completions", editor.ai_completions, |s| {
                s.editor.ai_completions = !s.editor.ai_completions
            }),
        )
        .reset(|s| s.editor.ai_completions = EditorSettings::default().ai_completions),
        SettingRow::new(
            "editor.cli_completions",
            t("AI completions with a local CLI"),
            t("Also suggest completions when Cryo AI runs through a local CLI agent. CLI agents are slower, so suggestions wait a little longer."),
            switch("cli-completions", editor.cli_completions, |s| {
                s.editor.cli_completions = !s.editor.cli_completions
            }),
        )
        .reset(|s| s.editor.cli_completions = EditorSettings::default().cli_completions),
        SettingRow::new(
            "editor.uppercase_keywords",
            t("Uppercase keywords"),
            t("Write SQL keywords in capitals when formatting."),
            switch("uppercase-keywords", editor.uppercase_keywords, |s| {
                s.editor.uppercase_keywords = !s.editor.uppercase_keywords
            }),
        )
        .reset(|s| s.editor.uppercase_keywords = EditorSettings::default().uppercase_keywords),
        SettingRow::new(
            "editor.vim_mode",
            t("Vim mode"),
            t("Edit with Vim's normal, insert and visual modes: motions, counts, d c y with p, u and Ctrl+R, and / to search."),
            switch("vim-mode", editor.vim_mode, |s| {
                s.editor.vim_mode = !s.editor.vim_mode
            }),
        )
        .reset(|s| s.editor.vim_mode = EditorSettings::default().vim_mode),
        SettingRow::new(
            "editor.query_parameters",
            t("Query parameters"),
            t("Ask for a value when a query has names like :id."),
            switch("query-parameters", editor.query_parameters, |s| {
                s.editor.query_parameters = !s.editor.query_parameters
            }),
        )
        .reset(|s| s.editor.query_parameters = EditorSettings::default().query_parameters),
        SettingRow::new(
            "editor.notify_long_queries",
            t("Notify when a long query ends"),
            t("Show a system notification when a query takes more than 10 seconds and Cryo is in the background."),
            switch("notify-long-queries", editor.notify_long_queries, |s| {
                s.editor.notify_long_queries = !s.editor.notify_long_queries
            }),
        )
        .reset(|s| {
            s.editor.notify_long_queries = EditorSettings::default().notify_long_queries
        }),
    ]
}

fn results(results: &ResultsSettings, inputs: &[Entity<TextInput>]) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "results.page_size",
            t("Page size"),
            t("Rows fetched per page."),
            input(inputs, Field::PageSize),
        )
        .reset(|s| s.results.page_size = ResultsSettings::default().page_size),
        SettingRow::new(
            "results.null_display",
            t("NULL display"),
            t("Text shown in cells that hold NULL."),
            input(inputs, Field::NullDisplay),
        )
        .reset(|s| s.results.null_display = ResultsSettings::default().null_display),
        SettingRow::new(
            "results.date_format",
            t("Date format"),
            t("How date and timestamp columns are shown."),
            select(
                "date-format",
                IconName::Calendar,
                results.date_format.clone(),
                DATE_FORMATS,
                |s, format| s.results.date_format = format,
            ),
        )
        .reset(|s| s.results.date_format = ResultsSettings::default().date_format),
        SettingRow::new(
            "results.row_numbers",
            t("Row numbers"),
            t("Show a numbered column on the left of result grids."),
            switch("row-numbers", results.row_numbers, |s| {
                s.results.row_numbers = !s.results.row_numbers
            }),
        )
        .reset(|s| s.results.row_numbers = ResultsSettings::default().row_numbers),
        SettingRow::new(
            "results.zebra_rows",
            t("Zebra rows"),
            t("Alternate row backgrounds."),
            switch("zebra-rows", results.zebra_rows, |s| {
                s.results.zebra_rows = !s.results.zebra_rows
            }),
        )
        .reset(|s| s.results.zebra_rows = ResultsSettings::default().zebra_rows),
        SettingRow::new(
            "results.max_cell_chars",
            t("Max cell characters"),
            t("Longer values are cut off in the grid."),
            input(inputs, Field::MaxCellChars),
        )
        .reset(|s| s.results.max_cell_chars = ResultsSettings::default().max_cell_chars),
    ]
}

fn connections(connections: &ConnectionSettings, inputs: &[Entity<TextInput>]) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "connections.connect_timeout_secs",
            t("Connect timeout"),
            t("Seconds to wait for the server to answer."),
            input(inputs, Field::ConnectTimeout),
        )
        .reset(|s| {
            s.connections.connect_timeout_secs = ConnectionSettings::default().connect_timeout_secs
        }),
        SettingRow::new(
            "connections.keepalive_secs",
            t("Keepalive interval"),
            t("Seconds between keepalive pings, 0 to disable."),
            input(inputs, Field::Keepalive),
        )
        .reset(|s| s.connections.keepalive_secs = ConnectionSettings::default().keepalive_secs),
        SettingRow::new(
            "connections.read_only_by_default",
            t("Read-only by default"),
            t("New connections reject writes until you allow them."),
            switch("read-only", connections.read_only_by_default, |s| {
                s.connections.read_only_by_default = !s.connections.read_only_by_default
            }),
        )
        .reset(|s| {
            s.connections.read_only_by_default = ConnectionSettings::default().read_only_by_default
        }),
        SettingRow::new(
            "connections.confirm_destructive",
            t("Confirm destructive statements"),
            t("Ask before running DROP, TRUNCATE, or DELETE and UPDATE without WHERE."),
            switch(
                "confirm-destructive",
                connections.confirm_destructive,
                |s| s.connections.confirm_destructive = !s.connections.confirm_destructive,
            ),
        )
        .reset(|s| {
            s.connections.confirm_destructive = ConnectionSettings::default().confirm_destructive
        }),
        SettingRow::new(
            "connections.use_ssh_agent",
            t("Use SSH agent"),
            t("Authenticate SSH tunnels with keys from the running agent."),
            switch("ssh-agent", connections.use_ssh_agent, |s| {
                s.connections.use_ssh_agent = !s.connections.use_ssh_agent
            }),
        )
        .reset(|s| s.connections.use_ssh_agent = ConnectionSettings::default().use_ssh_agent),
        SettingRow::new(
            "connections.reconnect_automatically",
            t("Reconnect automatically"),
            t("Reconnect when the server drops the connection."),
            switch("reconnect", connections.reconnect_automatically, |s| {
                s.connections.reconnect_automatically = !s.connections.reconnect_automatically
            }),
        )
        .reset(|s| {
            s.connections.reconnect_automatically =
                ConnectionSettings::default().reconnect_automatically
        }),
    ]
}

type DiagramDocs = std::collections::BTreeMap<String, serde_json::Value>;

fn diagram_entries(cx: &App) -> Vec<(String, String)> {
    let session = session::Session::global(cx);
    let session = session.read(cx);
    let storage = session.storage();
    let mut keys: Vec<String> = storage
        .load_diagrams::<DiagramDocs>()
        .value
        .into_keys()
        .chain(
            storage
                .load_diagram_notes::<DiagramDocs>()
                .value
                .into_keys(),
        )
        .collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .map(|key| {
            let (base, view) = match key.split_once('#') {
                Some((base, view)) => (base.to_string(), Some(view.to_string())),
                None => (key.clone(), None),
            };
            let (connection, schema) = base.split_once(':').unwrap_or((base.as_str(), ""));
            let name = connection
                .parse::<u32>()
                .ok()
                .and_then(|id| session.connection(domain::ConnectionId(id)))
                .map_or_else(
                    || String::from(t("Removed connection")),
                    |found| found.name.to_string(),
                );
            let schema = if schema.is_empty() {
                t("all schemas")
            } else {
                schema
            };
            let view = view.unwrap_or_else(|| String::from(t("Default")));
            (key.clone(), format!("{name} · {schema} · {view}"))
        })
        .collect()
}

fn forget_diagram(key: Option<&str>, cx: &mut App) {
    let storage = session::Session::global(cx).read(cx).storage().clone();
    let mut layouts = storage.load_diagrams::<DiagramDocs>().value;
    let mut notes = storage.load_diagram_notes::<DiagramDocs>().value;
    match key {
        Some(key) => {
            layouts.remove(key);
            notes.remove(key);
        }
        None => {
            layouts.clear();
            notes.clear();
        }
    }
    if let Err(error) = storage
        .save_diagrams(&layouts)
        .and_then(|()| storage.save_diagram_notes(&notes))
    {
        session::notify(
            cx,
            domain::NotificationLevel::Warning,
            t("Couldn't update the saved diagrams"),
            error.to_string(),
        );
    }
    cx.refresh_windows();
}

fn diagram_list(cx: &App) -> AnyElement {
    let entries = diagram_entries(cx);
    if entries.is_empty() {
        return Label::new(t("No saved diagram layouts yet."))
            .size(LabelSize::Small)
            .color(Color::Muted)
            .into_any_element();
    }
    v_flex()
        .w_full()
        .gap_1()
        .children(entries.into_iter().enumerate().map(|(ix, (key, label))| {
            h_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Label::new(label).size(LabelSize::Small).truncate()),
                )
                .child(
                    IconButton::new(("forget-diagram", ix), IconName::Trash)
                        .size(ButtonSize::Compact)
                        .tooltip(t("Forget this layout, its notes and hidden tables"))
                        .on_click(move |_, _, cx| forget_diagram(Some(&key), cx)),
                )
        }))
        .child(
            h_flex().pt_1().child(
                Button::new("forget-all-diagrams", t("Forget all"))
                    .icon(IconName::Trash)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Outlined)
                    .on_click(|_, _, cx| forget_diagram(None, cx)),
            ),
        )
        .into_any_element()
}

fn privacy(cx: &App) -> Vec<SettingRow> {
    let empty = session::HistoryStore::global(cx)
        .read(cx)
        .entries()
        .is_empty();
    vec![
        SettingRow::new(
            "privacy.diagrams",
            t("Saved diagram layouts and views"),
            t("Table positions, named views, notes and hidden tables of schema diagrams."),
            diagram_list(cx),
        )
        .stacked(),
        SettingRow::new(
            "privacy.query_history",
            t("Query history"),
            t("Statements you run are kept on this machine only."),
            Button::new("clear-history", t("Clear history"))
                .icon(IconName::Trash)
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Outlined)
                .disabled(empty)
                .on_click(|_, _, cx| {
                    let history = session::HistoryStore::global(cx);
                    history.update(cx, |history, cx| history.clear(cx));
                }),
        ),
    ]
}
