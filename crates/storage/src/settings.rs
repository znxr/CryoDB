use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const SETTINGS_FILE: &str = "settings.json";
pub(crate) const SETTINGS_VERSION: u32 = 1;

fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredSettings {
    #[serde(deserialize_with = "lenient")]
    pub appearance: AppearanceSection,
    #[serde(deserialize_with = "lenient")]
    pub editor: EditorSection,
    #[serde(deserialize_with = "lenient")]
    pub results: ResultsSection,
    #[serde(deserialize_with = "lenient")]
    pub connections: ConnectionsSection,
    #[serde(deserialize_with = "lenient")]
    pub assistant: AssistantSection,
    #[serde(deserialize_with = "lenient")]
    pub updates: UpdatesSection,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceSection {
    pub theme: String,
    pub light_theme: String,
    pub dark_theme: String,
    pub accent: String,
    pub ui_font_size: f32,
    pub mono_font_size: f32,
    pub density: String,
    pub show_status_bar: bool,
    pub glass: bool,
    pub glass_opacity: f32,
    pub language: String,
}

impl Default for AppearanceSection {
    fn default() -> Self {
        Self {
            theme: "Midnight".into(),
            light_theme: "Daylight".into(),
            dark_theme: "Midnight".into(),
            accent: "violet".into(),
            ui_font_size: 13.0,
            mono_font_size: 13.0,
            density: "comfortable".into(),
            glass: false,
            glass_opacity: 0.82,
            language: "system".into(),
            show_status_bar: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorSection {
    pub font_family: String,
    pub tab_size: u8,
    pub line_numbers: bool,
    pub highlight_active_line: bool,
    pub word_wrap: bool,
    pub format_on_run: bool,
    pub autocomplete: bool,
    pub ai_completions: bool,
    pub cli_completions: bool,
    pub uppercase_keywords: bool,
    pub vim_mode: bool,
    pub query_parameters: bool,
    pub notify_long_queries: bool,
}

impl Default for EditorSection {
    fn default() -> Self {
        Self {
            font_family: "Geist Mono".into(),
            tab_size: 4,
            line_numbers: true,
            highlight_active_line: true,
            word_wrap: false,
            format_on_run: false,
            autocomplete: true,
            ai_completions: false,
            cli_completions: false,
            uppercase_keywords: true,
            vim_mode: false,
            query_parameters: true,
            notify_long_queries: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultsSection {
    pub page_size: u32,
    pub null_display: String,
    pub date_format: String,
    pub row_numbers: bool,
    pub zebra_rows: bool,
    pub max_cell_chars: u32,
}

impl Default for ResultsSection {
    fn default() -> Self {
        Self {
            page_size: 500,
            null_display: "NULL".into(),
            date_format: "YYYY-MM-DD HH:mm:ss".into(),
            row_numbers: true,
            zebra_rows: true,
            max_cell_chars: 256,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionsSection {
    pub connect_timeout_secs: u32,
    pub keepalive_secs: u32,
    pub read_only_by_default: bool,
    pub confirm_destructive: bool,
    pub use_ssh_agent: bool,
    pub reconnect_automatically: bool,
}

impl Default for ConnectionsSection {
    fn default() -> Self {
        Self {
            connect_timeout_secs: 10,
            keepalive_secs: 30,
            read_only_by_default: false,
            confirm_destructive: true,
            use_ssh_agent: true,
            reconnect_automatically: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantSection {
    pub enabled: bool,
    pub allow_tools: bool,
    pub require_approval_for_writes: bool,
    pub share_schema: bool,
    pub share_rows: bool,
    pub temperature: f32,
    pub learn_from_feedback: bool,
    pub auto_compact: bool,
}

impl Default for AssistantSection {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_tools: true,
            require_approval_for_writes: true,
            share_schema: true,
            share_rows: true,
            learn_from_feedback: true,
            auto_compact: true,
            temperature: 0.2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatesSection {
    pub check_on_start: bool,
}

impl Default for UpdatesSection {
    fn default() -> Self {
        Self {
            check_on_start: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_section_falls_back_without_losing_others() {
        let settings: StoredSettings = serde_json::from_value(serde_json::json!({
            "appearance": {"theme": "Dawn", "ui_font_size": 15.0},
            "editor": {"tab_size": "wide"},
            "connections": {"confirm_destructive": false},
            "privacy": {"telemetry": true},
            "unknown": 1
        }))
        .unwrap();
        assert_eq!(settings.appearance.theme, "Dawn");
        assert_eq!(settings.appearance.ui_font_size, 15.0);
        assert_eq!(settings.appearance.accent, "violet");
        assert_eq!(settings.editor, EditorSection::default());
        assert!(!settings.connections.confirm_destructive);
        assert!(settings.connections.use_ssh_agent);
    }
}
