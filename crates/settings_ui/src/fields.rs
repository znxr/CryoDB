use std::ops::RangeInclusive;

use gpui::SharedString;
use settings::Settings;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Field {
    FontFamily,
    PageSize,
    NullDisplay,
    MaxCellChars,
    ConnectTimeout,
    Keepalive,
}

impl Field {
    pub(crate) const ALL: [Field; 6] = [
        Field::FontFamily,
        Field::PageSize,
        Field::NullDisplay,
        Field::MaxCellChars,
        Field::ConnectTimeout,
        Field::Keepalive,
    ];

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Field::FontFamily => "Editor font",
            Field::PageSize => "Page size",
            Field::NullDisplay => "NULL display",
            Field::MaxCellChars => "Max cell characters",
            Field::ConnectTimeout => "Connect timeout",
            Field::Keepalive => "Keepalive interval",
        }
    }

    pub(crate) fn placeholder(self) -> &'static str {
        match self {
            Field::FontFamily => "Font family",
            Field::NullDisplay => "Text for NULL",
            Field::PageSize | Field::MaxCellChars => "Number",
            Field::ConnectTimeout | Field::Keepalive => "Seconds",
        }
    }

    pub(crate) fn mono(self) -> bool {
        !matches!(self, Field::FontFamily)
    }

    pub(crate) fn current(self, settings: &Settings) -> String {
        match self {
            Field::FontFamily => settings.editor.font_family.to_string(),
            Field::PageSize => settings.results.page_size.to_string(),
            Field::NullDisplay => settings.results.null_display.to_string(),
            Field::MaxCellChars => settings.results.max_cell_chars.to_string(),
            Field::ConnectTimeout => settings.connections.connect_timeout_secs.to_string(),
            Field::Keepalive => settings.connections.keepalive_secs.to_string(),
        }
    }

    pub(crate) fn apply(self, text: &str, settings: &mut Settings) -> Result<String, String> {
        let text = text.trim();
        match self {
            Field::FontFamily => {
                if text.is_empty() {
                    return Err("The editor font needs a family name.".into());
                }
                settings.editor.font_family = SharedString::from(text.to_string());
                Ok(text.to_string())
            }
            Field::NullDisplay => {
                if text.is_empty() || text.chars().count() > 16 {
                    return Err("NULL display must be between 1 and 16 characters.".into());
                }
                settings.results.null_display = SharedString::from(text.to_string());
                Ok(text.to_string())
            }
            Field::PageSize => {
                settings.results.page_size = number(self, text, 10..=100_000)?;
                Ok(format!("{} rows", settings.results.page_size))
            }
            Field::MaxCellChars => {
                settings.results.max_cell_chars = number(self, text, 16..=65_536)?;
                Ok(format!("{} characters", settings.results.max_cell_chars))
            }
            Field::ConnectTimeout => {
                settings.connections.connect_timeout_secs = number(self, text, 1..=300)?;
                Ok(format!("{}s", settings.connections.connect_timeout_secs))
            }
            Field::Keepalive => {
                settings.connections.keepalive_secs = number(self, text, 0..=3_600)?;
                Ok(format!("{}s", settings.connections.keepalive_secs))
            }
        }
    }
}

fn number(field: Field, text: &str, range: RangeInclusive<u32>) -> Result<u32, String> {
    text.parse::<u32>()
        .ok()
        .filter(|value| range.contains(value))
        .ok_or_else(|| {
            format!(
                "{} must be a whole number between {} and {}.",
                field.label(),
                range.start(),
                range.end()
            )
        })
}
