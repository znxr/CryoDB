use domain::{NotificationLevel, fixtures};
use settings::{
    AssistantSettings, ConnectionSettings, EditorSettings, PrivacySettings, ResultsSettings,
    Settings,
};
use ui::prelude::*;

use crate::{
    appearance,
    controls::{checkbox, segmented, select, switch},
    fields::Field,
    row::SettingRow,
    section::Section,
};

const TAB_SIZES: &[(&str, u8)] = &[("2", 2), ("4", 4), ("8", 8)];
const TEMPERATURES: &[(&str, f32)] = &[("0.0", 0.0), ("0.3", 0.3), ("0.7", 0.7), ("1.0", 1.0)];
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
        Section::Privacy => privacy(&settings.privacy),
        Section::Keyboard | Section::About => Vec::new(),
    }
}

pub(crate) fn reset(section: Section, cx: &mut App) {
    let body = match section {
        Section::Appearance => {
            Settings::update(cx, |s| s.appearance = Default::default());
            "Theme, accent, font sizes and density were restored."
        }
        Section::Editor => {
            Settings::update(cx, |s| s.editor = EditorSettings::default());
            "Editor preferences were restored to their defaults."
        }
        Section::Results => {
            Settings::update(cx, |s| s.results = ResultsSettings::default());
            "Result grid preferences were restored to their defaults."
        }
        Section::Connections => {
            Settings::update(cx, |s| s.connections = ConnectionSettings::default());
            "Connection preferences were restored to their defaults."
        }
        Section::Assistant => {
            Settings::update(cx, |s| s.assistant = AssistantSettings::default());
            "Assistant provider, model and permissions were restored."
        }
        Section::Privacy => {
            Settings::update(cx, |s| s.privacy = PrivacySettings::default());
            "Telemetry and crash reporting were restored to their defaults."
        }
        Section::Keyboard => "Every shortcut already matches the default Cryo keymap.",
        Section::About => return,
    };
    session::notify(
        cx,
        NotificationLevel::Success,
        format!("{} reset", section.label()),
        body,
    );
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
            "Monospace family for the editor and grids. Press Enter to apply.",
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
        .reset(|s| s.editor.tab_size = 4),
        SettingRow::new(
            "editor.line_numbers",
            "Line numbers",
            "Show the gutter with line numbers.",
            switch("line-numbers", editor.line_numbers, |s| {
                s.editor.line_numbers = !s.editor.line_numbers
            }),
        )
        .reset(|s| s.editor.line_numbers = true),
        SettingRow::new(
            "editor.highlight_active_line",
            "Highlight active line",
            "Tint the line that holds the cursor.",
            switch("highlight-active-line", editor.highlight_active_line, |s| {
                s.editor.highlight_active_line = !s.editor.highlight_active_line
            }),
        )
        .reset(|s| s.editor.highlight_active_line = true),
        SettingRow::new(
            "editor.word_wrap",
            "Word wrap",
            "Wrap long lines instead of scrolling horizontally.",
            switch("word-wrap", editor.word_wrap, |s| {
                s.editor.word_wrap = !s.editor.word_wrap
            }),
        )
        .reset(|s| s.editor.word_wrap = false),
        SettingRow::new(
            "editor.format_on_run",
            "Format on run",
            "Reformat the statement before it is executed.",
            switch("format-on-run", editor.format_on_run, |s| {
                s.editor.format_on_run = !s.editor.format_on_run
            }),
        )
        .reset(|s| s.editor.format_on_run = false),
        SettingRow::new(
            "editor.autocomplete",
            "Autocomplete",
            "Suggest tables, columns and keywords while typing.",
            switch("autocomplete", editor.autocomplete, |s| {
                s.editor.autocomplete = !s.editor.autocomplete
            }),
        )
        .reset(|s| s.editor.autocomplete = true),
        SettingRow::new(
            "editor.uppercase_keywords",
            "Uppercase keywords",
            "Write SELECT, FROM and WHERE in capitals when formatting.",
            checkbox(
                "uppercase-keywords",
                editor.uppercase_keywords,
                "Uppercase",
                |s| s.editor.uppercase_keywords = !s.editor.uppercase_keywords,
            ),
        )
        .reset(|s| s.editor.uppercase_keywords = true),
    ]
}

fn results(results: &ResultsSettings, inputs: &[Entity<TextInput>]) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "results.page_size",
            "Page size",
            "Rows fetched per page, between 10 and 100000. Press Enter to apply.",
            input(inputs, Field::PageSize),
        )
        .reset(|s| s.results.page_size = 500),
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
            "How timestamp and date columns are rendered.",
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
            "Show a numbered column on the left of every grid.",
            switch("row-numbers", results.row_numbers, |s| {
                s.results.row_numbers = !s.results.row_numbers
            }),
        )
        .reset(|s| s.results.row_numbers = true),
        SettingRow::new(
            "results.zebra_rows",
            "Zebra rows",
            "Alternate row backgrounds for easier scanning.",
            switch("zebra-rows", results.zebra_rows, |s| {
                s.results.zebra_rows = !s.results.zebra_rows
            }),
        )
        .reset(|s| s.results.zebra_rows = true),
        SettingRow::new(
            "results.confirm_destructive",
            "Confirm destructive statements",
            "Ask before running DELETE, DROP or TRUNCATE without a WHERE clause.",
            checkbox(
                "confirm-destructive",
                results.confirm_destructive,
                "Always ask",
                |s| s.results.confirm_destructive = !s.results.confirm_destructive,
            ),
        )
        .reset(|s| s.results.confirm_destructive = true),
        SettingRow::new(
            "results.max_cell_chars",
            "Max cell characters",
            "Longer values are truncated in the grid, between 16 and 65536.",
            input(inputs, Field::MaxCellChars),
        )
        .reset(|s| s.results.max_cell_chars = 256),
    ]
}

fn connections(connections: &ConnectionSettings, inputs: &[Entity<TextInput>]) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "connections.connect_timeout_secs",
            "Connect timeout",
            "Seconds to wait for a server before giving up, between 1 and 300.",
            input(inputs, Field::ConnectTimeout),
        )
        .reset(|s| s.connections.connect_timeout_secs = 10),
        SettingRow::new(
            "connections.keepalive_secs",
            "Keepalive interval",
            "Seconds between keepalive pings. 0 disables them.",
            input(inputs, Field::Keepalive),
        )
        .reset(|s| s.connections.keepalive_secs = 30),
        SettingRow::new(
            "connections.read_only_by_default",
            "Read-only by default",
            "New connections block writes until you unlock them.",
            switch("read-only", connections.read_only_by_default, |s| {
                s.connections.read_only_by_default = !s.connections.read_only_by_default
            }),
        )
        .reset(|s| s.connections.read_only_by_default = false),
        SettingRow::new(
            "connections.use_ssh_agent",
            "Use SSH agent",
            "Authenticate SSH tunnels with keys from the running agent.",
            switch("ssh-agent", connections.use_ssh_agent, |s| {
                s.connections.use_ssh_agent = !s.connections.use_ssh_agent
            }),
        )
        .reset(|s| s.connections.use_ssh_agent = true),
        SettingRow::new(
            "connections.reconnect_automatically",
            "Reconnect automatically",
            "Restore dropped connections in the background.",
            switch("reconnect", connections.reconnect_automatically, |s| {
                s.connections.reconnect_automatically = !s.connections.reconnect_automatically
            }),
        )
        .reset(|s| s.connections.reconnect_automatically = true),
    ]
}

fn assistant(assistant: &AssistantSettings) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "assistant.provider",
            "Provider",
            "Where assistant requests are sent.",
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
            "Model used for chat, explanations and query generation.",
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
            "Lower is more precise, higher is more creative.",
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
            "Let the assistant inspect schemas and run read-only queries.",
            switch("allow-tools", assistant.allow_tools, |s| {
                s.assistant.allow_tools = !s.assistant.allow_tools
            }),
        )
        .reset(|s| s.assistant.allow_tools = true),
        SettingRow::new(
            "assistant.require_approval_for_writes",
            "Require approval for writes",
            "Statements that change data always wait for your confirmation.",
            checkbox(
                "approval-writes",
                assistant.require_approval_for_writes,
                "Ask first",
                |s| {
                    s.assistant.require_approval_for_writes =
                        !s.assistant.require_approval_for_writes
                },
            ),
        )
        .reset(|s| s.assistant.require_approval_for_writes = true),
        SettingRow::new(
            "assistant.share_schema",
            "Share schema",
            "Send table and column names as context with each request.",
            switch("share-schema", assistant.share_schema, |s| {
                s.assistant.share_schema = !s.assistant.share_schema
            }),
        )
        .reset(|s| s.assistant.share_schema = true),
        SettingRow::new(
            "assistant.share_results",
            "Share results",
            "Include sample rows from the active result grid.",
            switch("share-results", assistant.share_results, |s| {
                s.assistant.share_results = !s.assistant.share_results
            }),
        )
        .reset(|s| s.assistant.share_results = false),
    ]
}

fn privacy(privacy: &PrivacySettings) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "privacy.telemetry",
            "Usage telemetry",
            "Send anonymous feature usage to help prioritise work. Never includes queries or data.",
            switch("telemetry", privacy.telemetry, |s| {
                s.privacy.telemetry = !s.privacy.telemetry
            }),
        )
        .reset(|s| s.privacy.telemetry = false),
        SettingRow::new(
            "privacy.crash_reports",
            "Crash reports",
            "Send a stack trace when Cryo stops unexpectedly.",
            switch("crash-reports", privacy.crash_reports, |s| {
                s.privacy.crash_reports = !s.privacy.crash_reports
            }),
        )
        .reset(|s| s.privacy.crash_reports = true),
        SettingRow::new(
            "privacy.query_history",
            "Query history",
            "Statements you ran are kept on this machine only.",
            Button::new("clear-history", "Clear history")
                .icon(IconName::Trash)
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Outlined)
                .on_click(|_, _, cx| {
                    let history = session::HistoryStore::global(cx);
                    let count = history.read(cx).entries().len();
                    history.update(cx, |history, cx| history.clear(cx));
                    session::notify(
                        cx,
                        NotificationLevel::Success,
                        "History cleared",
                        format!("{count} statements were removed from this machine."),
                    );
                }),
        ),
    ]
}
