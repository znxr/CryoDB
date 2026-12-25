use gpui::{App, Global, SharedString};
use storage::{
    AppearanceSection, AssistantSection, ConnectionsSection, EditorSection, LoadIssue,
    ResultsSection, Storage, StoredSettings, UpdatesSection,
};
use theme::Accent;

use crate::{
    AppearanceSettings, AssistantSettings, ConnectionSettings, Density, EditorSettings,
    ResultsSettings, Settings, UpdateSettings,
};

pub(crate) struct SettingsStorage(pub(crate) Storage);

impl Global for SettingsStorage {}

pub fn accent_slug(accent: Accent) -> String {
    accent.label().to_ascii_lowercase()
}

pub fn accent_from_slug(slug: &str) -> Accent {
    Accent::ALL
        .into_iter()
        .find(|accent| accent.label().eq_ignore_ascii_case(slug.trim()))
        .unwrap_or_default()
}

pub const fn density_slug(density: Density) -> &'static str {
    match density {
        Density::Compact => "compact",
        Density::Comfortable => "comfortable",
    }
}

pub fn density_from_slug(slug: &str) -> Density {
    if slug.trim().eq_ignore_ascii_case("compact") {
        Density::Compact
    } else {
        Density::Comfortable
    }
}

impl From<&Settings> for StoredSettings {
    fn from(settings: &Settings) -> Self {
        let appearance = &settings.appearance;
        let editor = &settings.editor;
        let results = &settings.results;
        let connections = &settings.connections;
        let assistant = &settings.assistant;
        Self {
            appearance: AppearanceSection {
                theme: appearance.theme.to_string(),
                light_theme: appearance.light_theme.to_string(),
                dark_theme: appearance.dark_theme.to_string(),
                accent: accent_slug(appearance.accent),
                ui_font_size: appearance.ui_font_size,
                mono_font_size: appearance.mono_font_size,
                density: density_slug(appearance.density).into(),
                show_status_bar: appearance.show_status_bar,
                glass: appearance.glass,
                glass_opacity: appearance.glass_opacity,
                language: appearance.language.to_string(),
            },
            editor: EditorSection {
                font_family: editor.font_family.to_string(),
                tab_size: editor.tab_size,
                line_numbers: editor.line_numbers,
                highlight_active_line: editor.highlight_active_line,
                word_wrap: editor.word_wrap,
                format_on_run: editor.format_on_run,
                autocomplete: editor.autocomplete,
                ai_completions: editor.ai_completions,
                cli_completions: editor.cli_completions,
                uppercase_keywords: editor.uppercase_keywords,
                vim_mode: editor.vim_mode,
                query_parameters: editor.query_parameters,
                notify_long_queries: editor.notify_long_queries,
            },
            results: ResultsSection {
                page_size: results.page_size,
                null_display: results.null_display.to_string(),
                date_format: results.date_format.to_string(),
                row_numbers: results.row_numbers,
                zebra_rows: results.zebra_rows,
                max_cell_chars: results.max_cell_chars,
            },
            connections: ConnectionsSection {
                connect_timeout_secs: connections.connect_timeout_secs,
                keepalive_secs: connections.keepalive_secs,
                read_only_by_default: connections.read_only_by_default,
                confirm_destructive: connections.confirm_destructive,
                use_ssh_agent: connections.use_ssh_agent,
                reconnect_automatically: connections.reconnect_automatically,
            },
            assistant: AssistantSection {
                enabled: assistant.enabled,
                allow_tools: assistant.allow_tools,
                require_approval_for_writes: assistant.require_approval_for_writes,
                share_schema: assistant.share_schema,
                share_rows: assistant.share_rows,
                temperature: assistant.temperature,
                learn_from_feedback: assistant.learn_from_feedback,
                auto_compact: assistant.auto_compact,
            },
            updates: UpdatesSection {
                check_on_start: settings.updates.check_on_start,
            },
        }
    }
}

impl From<StoredSettings> for Settings {
    fn from(stored: StoredSettings) -> Self {
        let StoredSettings {
            appearance,
            editor,
            results,
            connections,
            assistant,
            updates,
        } = stored;
        let defaults = Settings::default();
        let mut settings = Settings {
            appearance: AppearanceSettings {
                theme: SharedString::from(appearance.theme),
                light_theme: non_empty_or(appearance.light_theme, defaults.appearance.light_theme),
                dark_theme: non_empty_or(appearance.dark_theme, defaults.appearance.dark_theme),
                accent: accent_from_slug(&appearance.accent),
                ui_font_size: finite_or(appearance.ui_font_size, defaults.appearance.ui_font_size),
                mono_font_size: finite_or(
                    appearance.mono_font_size,
                    defaults.appearance.mono_font_size,
                ),
                density: density_from_slug(&appearance.density),
                show_status_bar: appearance.show_status_bar,
                glass: appearance.glass,
                glass_opacity: if appearance.glass_opacity.is_finite() {
                    appearance.glass_opacity.clamp(0.5, 0.98)
                } else {
                    defaults.appearance.glass_opacity
                },
                language: non_empty_or(appearance.language, defaults.appearance.language),
            },
            editor: EditorSettings {
                font_family: non_empty_or(editor.font_family, defaults.editor.font_family),
                tab_size: if (1..=16).contains(&editor.tab_size) {
                    editor.tab_size
                } else {
                    defaults.editor.tab_size
                },
                line_numbers: editor.line_numbers,
                highlight_active_line: editor.highlight_active_line,
                word_wrap: editor.word_wrap,
                format_on_run: editor.format_on_run,
                autocomplete: editor.autocomplete,
                ai_completions: editor.ai_completions,
                cli_completions: editor.cli_completions,
                uppercase_keywords: editor.uppercase_keywords,
                vim_mode: editor.vim_mode,
                query_parameters: editor.query_parameters,
                notify_long_queries: editor.notify_long_queries,
            },
            results: ResultsSettings {
                page_size: if results.page_size == 0 {
                    defaults.results.page_size
                } else {
                    results.page_size
                },
                null_display: SharedString::from(results.null_display),
                date_format: non_empty_or(results.date_format, defaults.results.date_format),
                row_numbers: results.row_numbers,
                zebra_rows: results.zebra_rows,
                max_cell_chars: results.max_cell_chars,
            },
            connections: ConnectionSettings {
                connect_timeout_secs: connections.connect_timeout_secs,
                keepalive_secs: connections.keepalive_secs,
                read_only_by_default: connections.read_only_by_default,
                confirm_destructive: connections.confirm_destructive,
                use_ssh_agent: connections.use_ssh_agent,
                reconnect_automatically: connections.reconnect_automatically,
            },
            assistant: AssistantSettings {
                enabled: assistant.enabled,
                allow_tools: assistant.allow_tools,
                require_approval_for_writes: assistant.require_approval_for_writes,
                share_schema: assistant.share_schema,
                share_rows: assistant.share_rows,
                learn_from_feedback: assistant.learn_from_feedback,
                auto_compact: assistant.auto_compact,
                temperature: if assistant.temperature.is_finite() {
                    assistant.temperature.clamp(0.0, 2.0)
                } else {
                    defaults.assistant.temperature
                },
            },
            updates: UpdateSettings {
                check_on_start: updates.check_on_start,
            },
        };
        settings.appearance.clamp_font_sizes();
        settings
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn non_empty_or(value: String, fallback: SharedString) -> SharedString {
    if value.trim().is_empty() {
        fallback
    } else {
        SharedString::from(value)
    }
}

pub(crate) fn load(storage: &Storage) -> (Settings, Option<LoadIssue>) {
    let loaded = storage.load_settings::<StoredSettings>();
    (Settings::from(loaded.value), loaded.issue)
}

const EXPORT_MARK: &str = "cryo_settings";
const MAX_IMPORT_BYTES: usize = 1024 * 1024;

pub fn export_text(settings: &Settings) -> String {
    let document = serde_json::json!({
        EXPORT_MARK: 1,
        "settings": StoredSettings::from(settings),
    });
    serde_json::to_string_pretty(&document).unwrap_or_default()
}

pub fn import_text(text: &str) -> Result<Settings, String> {
    if text.len() > MAX_IMPORT_BYTES {
        return Err(String::from(i18n::t(
            "The file is too large to be a settings file.",
        )));
    }
    let document: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| String::from(i18n::t("This file is not a Cryo settings export.")))?;
    let stored = document
        .get(EXPORT_MARK)
        .and_then(|_| document.get("settings"))
        .cloned()
        .ok_or_else(|| String::from(i18n::t("This file is not a Cryo settings export.")))?;
    let stored: StoredSettings = serde_json::from_value(stored)
        .map_err(|error| i18n::tf("The settings in this file can't be read: {}", &[&error]))?;
    let mut settings = Settings::from(stored);
    settings.appearance.clamp_font_sizes();
    Ok(settings)
}

pub(crate) fn save(cx: &App) {
    let Some(SettingsStorage(storage)) = cx.try_global::<SettingsStorage>() else {
        return;
    };
    let stored = StoredSettings::from(Settings::get(cx));
    if let Err(error) = storage.save_settings_later(&stored) {
        eprintln!("cryo: failed to save settings: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_through_storage_schema() {
        let mut settings = Settings::default();
        settings.appearance.accent = Accent::Teal;
        settings.appearance.density = Density::Compact;
        settings.appearance.ui_font_size = 15.0;
        settings.editor.tab_size = 2;
        settings.results.null_display = SharedString::from("∅");
        settings.connections.confirm_destructive = false;
        settings.assistant.temperature = 0.7;
        let stored = StoredSettings::from(&settings);
        assert_eq!(stored.appearance.accent, "teal");
        assert_eq!(stored.appearance.density, "compact");
        let json = serde_json::to_value(&stored).unwrap();
        let back: StoredSettings = serde_json::from_value(json).unwrap();
        assert_eq!(Settings::from(back), settings);
    }

    #[test]
    fn defaults_agree_with_storage_defaults() {
        assert_eq!(
            Settings::from(StoredSettings::default()),
            Settings::default()
        );
        assert_eq!(
            StoredSettings::from(&Settings::default()),
            StoredSettings::default()
        );
    }

    #[test]
    fn out_of_range_values_are_repaired() {
        let mut stored = StoredSettings::default();
        stored.appearance.ui_font_size = 400.0;
        stored.appearance.accent = "chartreuse".into();
        stored.editor.tab_size = 0;
        stored.results.page_size = 0;
        let settings = Settings::from(stored);
        assert_eq!(settings.appearance.accent, Accent::default());
        assert!(settings.appearance.ui_font_size <= 22.0);
        assert_eq!(settings.editor.tab_size, 4);
        assert_eq!(settings.results.page_size, 500);
    }

    #[test]
    fn exported_settings_come_back_and_other_files_are_refused() {
        let mut settings = Settings::default();
        settings.editor.tab_size = 2;
        settings.editor.vim_mode = true;
        settings.appearance.density = Density::Compact;
        let text = export_text(&settings);
        assert_eq!(import_text(&text), Ok(settings));
        assert!(import_text("{}").is_err());
        assert!(import_text("not json").is_err());
        assert!(import_text("{\"cryo_settings\": 1, \"settings\": 5}").is_err());
        let partial =
            import_text("{\"cryo_settings\": 1, \"settings\": {\"editor\": {\"tab_size\": 8}}}")
                .unwrap();
        assert_eq!(partial.editor.tab_size, 8);
        assert_eq!(partial.results, Settings::default().results);
    }
}
