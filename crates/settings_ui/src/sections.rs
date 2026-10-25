use domain::fixtures;
use settings::{
    AppearanceSettings, AssistantSettings, ConnectionSettings, EditorSettings, ResultsSettings,
    Settings,
};
use ui::prelude::*;

use crate::{
    appearance,
    controls::{segmented, select, switch},
    fields::Field,
    row::SettingRow,
    section::Section,
};

const TAB_SIZES: &[(&str, u8)] = &[("2", 2), ("4", 4), ("8", 8)];
const TEMPERATURES: &[(&str, f32)] = &[("0.0", 0.0), ("0.2", 0.2), ("0.5", 0.5), ("1.0", 1.0)];
const DATE_FORMATS: &[&str] = &[
    "YYYY-MM-DD HH:mm:ss",
    "YYYY-MM-DDTHH:mm:ssZ",
    "DD/MM/YYYY HH:mm",
    "MM/DD/YYYY h:mm A",
    "Relative (3 minutes ago)",
];
const PROVIDERS: &[&str] = &["Anthropic", "Amazon Bedrock", "Google Vertex AI"];

pub(crate) fn rows(
    section: Section,
    settings: &Settings,
    inputs: &[Entity<TextInput>],
    cx: &App,
) -> Vec<SettingRow> {
    match section {
        Section::Appearance => appearance::rows(settings, cx),
        Section::Editor => editor(&settings.editor, inputs),
        Section::Results => results(&settings.results, inputs),
        Section::Connections => connections(&settings.connections, inputs),
        Section::Assistant => assistant(&settings.assistant),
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
            "Editor font",
            "Monospace family for the editor and result grids.",
            input(inputs, Field::FontFamily),
        )
        .reset(|s| s.editor.font_family = EditorSettings::default().font_family),
        SettingRow::new(
            "editor.tab_size",
            "Tab size",
            "Number of spaces inserted for a tab.",
            segmented("tab-size", TAB_SIZES, editor.tab_size, |s, size| {
                s.editor.tab_size = size
            }),
        )
        .reset(|s| s.editor.tab_size = EditorSettings::default().tab_size),
        SettingRow::new(
            "editor.line_numbers",
            "Line numbers",
            "Show line numbers in the gutter.",
            switch("line-numbers", editor.line_numbers, |s| {
                s.editor.line_numbers = !s.editor.line_numbers
            }),
        )
        .reset(|s| s.editor.line_numbers = EditorSettings::default().line_numbers),
        SettingRow::new(
            "editor.highlight_active_line",
            "Highlight active line",
            "Tint the line that holds the cursor.",
            switch("highlight-active-line", editor.highlight_active_line, |s| {
                s.editor.highlight_active_line = !s.editor.highlight_active_line
            }),
        )
        .reset(|s| {
            s.editor.highlight_active_line = EditorSettings::default().highlight_active_line
        }),
        SettingRow::new(
            "editor.word_wrap",
            "Word wrap",
            "Wrap long lines instead of scrolling horizontally.",
            switch("word-wrap", editor.word_wrap, |s| {
                s.editor.word_wrap = !s.editor.word_wrap
            }),
        )
        .reset(|s| s.editor.word_wrap = EditorSettings::default().word_wrap),
        SettingRow::new(
            "editor.format_on_run",
            "Format on run",
            "Reformat the statement before it runs.",
            switch("format-on-run", editor.format_on_run, |s| {
                s.editor.format_on_run = !s.editor.format_on_run
            }),
        )
        .reset(|s| s.editor.format_on_run = EditorSettings::default().format_on_run),
        SettingRow::new(
            "editor.autocomplete",
            "Autocomplete",
            "Suggest tables, columns and keywords while typing.",
            switch("autocomplete", editor.autocomplete, |s| {
                s.editor.autocomplete = !s.editor.autocomplete
            }),
        )
        .reset(|s| s.editor.autocomplete = EditorSettings::default().autocomplete),
        SettingRow::new(
            "editor.uppercase_keywords",
            "Uppercase keywords",
            "Write SQL keywords in capitals when formatting.",
            switch("uppercase-keywords", editor.uppercase_keywords, |s| {
                s.editor.uppercase_keywords = !s.editor.uppercase_keywords
            }),
        )
        .reset(|s| s.editor.uppercase_keywords = EditorSettings::default().uppercase_keywords),
    ]
}

fn results(results: &ResultsSettings, inputs: &[Entity<TextInput>]) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "results.page_size",
            "Page size",
            "Rows fetched per page.",
            input(inputs, Field::PageSize),
        )
        .reset(|s| s.results.page_size = ResultsSettings::default().page_size),
        SettingRow::new(
            "results.null_display",
            "NULL display",
            "Text shown in cells that hold NULL.",
            input(inputs, Field::NullDisplay),
        )
        .reset(|s| s.results.null_display = ResultsSettings::default().null_display),
        SettingRow::new(
            "results.date_format",
            "Date format",
            "How date and timestamp columns are shown.",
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
            "Row numbers",
            "Show a numbered column on the left of result grids.",
            switch("row-numbers", results.row_numbers, |s| {
                s.results.row_numbers = !s.results.row_numbers
            }),
        )
        .reset(|s| s.results.row_numbers = ResultsSettings::default().row_numbers),
        SettingRow::new(
            "results.zebra_rows",
            "Zebra rows",
            "Alternate row backgrounds.",
            switch("zebra-rows", results.zebra_rows, |s| {
                s.results.zebra_rows = !s.results.zebra_rows
            }),
        )
        .reset(|s| s.results.zebra_rows = ResultsSettings::default().zebra_rows),
        SettingRow::new(
            "results.max_cell_chars",
            "Max cell characters",
            "Longer values are cut off in the grid.",
            input(inputs, Field::MaxCellChars),
        )
        .reset(|s| s.results.max_cell_chars = ResultsSettings::default().max_cell_chars),
    ]
}

fn connections(connections: &ConnectionSettings, inputs: &[Entity<TextInput>]) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "connections.connect_timeout_secs",
            "Connect timeout",
            "Seconds to wait for the server to answer.",
            input(inputs, Field::ConnectTimeout),
        )
        .reset(|s| {
            s.connections.connect_timeout_secs = ConnectionSettings::default().connect_timeout_secs
        }),
        SettingRow::new(
            "connections.keepalive_secs",
            "Keepalive interval",
            "Seconds between keepalive pings, 0 to disable.",
            input(inputs, Field::Keepalive),
        )
        .reset(|s| s.connections.keepalive_secs = ConnectionSettings::default().keepalive_secs),
        SettingRow::new(
            "connections.read_only_by_default",
            "Read-only by default",
            "New connections reject writes until you allow them.",
            switch("read-only", connections.read_only_by_default, |s| {
                s.connections.read_only_by_default = !s.connections.read_only_by_default
            }),
        )
        .reset(|s| {
            s.connections.read_only_by_default = ConnectionSettings::default().read_only_by_default
        }),
        SettingRow::new(
            "connections.confirm_destructive",
            "Confirm destructive statements",
            "Ask before running DROP, TRUNCATE, or DELETE and UPDATE without WHERE.",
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
            "Use SSH agent",
            "Authenticate SSH tunnels with keys from the running agent.",
            switch("ssh-agent", connections.use_ssh_agent, |s| {
                s.connections.use_ssh_agent = !s.connections.use_ssh_agent
            }),
        )
        .reset(|s| s.connections.use_ssh_agent = ConnectionSettings::default().use_ssh_agent),
        SettingRow::new(
            "connections.reconnect_automatically",
            "Reconnect automatically",
            "Reconnect when the server drops the connection.",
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

fn assistant(assistant: &AssistantSettings) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "assistant.provider",
            "Provider",
            "Where Cryo AI requests are sent.",
            select(
                "provider",
                IconName::Globe,
                assistant.provider.clone(),
                PROVIDERS,
                |s, provider| s.assistant.provider = provider,
            ),
        )
        .reset(|s| s.assistant.provider = AssistantSettings::default().provider),
        SettingRow::new(
            "assistant.model",
            "Model",
            "Model used for chat and query generation.",
            select(
                "model",
                IconName::Brain,
                assistant.model.clone(),
                fixtures::assistant_models(),
                |s, model| s.assistant.model = model,
            ),
        )
        .reset(|s| s.assistant.model = AssistantSettings::default().model),
        SettingRow::new(
            "assistant.temperature",
            "Temperature",
            "Lower values give more predictable answers.",
            segmented(
                "temperature",
                TEMPERATURES,
                assistant.temperature,
                |s, value| s.assistant.temperature = value,
            ),
        )
        .reset(|s| s.assistant.temperature = AssistantSettings::default().temperature),
        SettingRow::new(
            "assistant.allow_tools",
            "Allow tools",
            "Let Cryo AI inspect schemas and run read-only queries.",
            switch("allow-tools", assistant.allow_tools, |s| {
                s.assistant.allow_tools = !s.assistant.allow_tools
            }),
        )
        .reset(|s| s.assistant.allow_tools = AssistantSettings::default().allow_tools),
        SettingRow::new(
            "assistant.require_approval_for_writes",
            "Require approval for writes",
            "Statements that change data wait for your confirmation.",
            switch(
                "approval-writes",
                assistant.require_approval_for_writes,
                |s| {
                    s.assistant.require_approval_for_writes =
                        !s.assistant.require_approval_for_writes
                },
            ),
        )
        .reset(|s| {
            s.assistant.require_approval_for_writes =
                AssistantSettings::default().require_approval_for_writes
        }),
        SettingRow::new(
            "assistant.share_schema",
            "Share schema",
            "Send table and column names with each request.",
            switch("share-schema", assistant.share_schema, |s| {
                s.assistant.share_schema = !s.assistant.share_schema
            }),
        )
        .reset(|s| s.assistant.share_schema = AssistantSettings::default().share_schema),
        SettingRow::new(
            "assistant.share_results",
            "Share results",
            "Send sample rows from the active result grid.",
            switch("share-results", assistant.share_results, |s| {
                s.assistant.share_results = !s.assistant.share_results
            }),
        )
        .reset(|s| s.assistant.share_results = AssistantSettings::default().share_results),
    ]
}

fn privacy(cx: &App) -> Vec<SettingRow> {
    let empty = session::HistoryStore::global(cx)
        .read(cx)
        .entries()
        .is_empty();
    vec![SettingRow::new(
        "privacy.query_history",
        "Query history",
        "Statements you run are kept on this machine only.",
        Button::new("clear-history", "Clear history")
            .icon(IconName::Trash)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Outlined)
            .disabled(empty)
            .on_click(|_, _, cx| {
                let history = session::HistoryStore::global(cx);
                history.update(cx, |history, cx| history.clear(cx));
            }),
    )]
}
