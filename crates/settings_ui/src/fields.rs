use std::ops::RangeInclusive;
use ui::t;

use gpui::SharedString;
use settings::Settings;

const PAGE_SIZE: RangeInclusive<u32> = 10..=100_000;
const MAX_CELL_CHARS: RangeInclusive<u32> = 16..=65_536;
const CONNECT_TIMEOUT: RangeInclusive<u32> = 1..=300;
const KEEPALIVE: RangeInclusive<u32> = 0..=3_600;
const MAX_NULL_DISPLAY_CHARS: usize = 16;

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
            Field::FontFamily => t("Editor font"),
            Field::PageSize => t("Page size"),
            Field::NullDisplay => t("NULL display"),
            Field::MaxCellChars => t("Max cell characters"),
            Field::ConnectTimeout => t("Connect timeout"),
            Field::Keepalive => t("Keepalive interval"),
        }
    }

    pub(crate) fn placeholder(self) -> &'static str {
        match self {
            Field::FontFamily => t("Font family"),
            Field::NullDisplay => t("Text for NULL"),
            Field::PageSize | Field::MaxCellChars => t("Number"),
            Field::ConnectTimeout | Field::Keepalive => t("Seconds"),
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

    pub(crate) fn apply(self, text: &str, settings: &mut Settings) -> Result<(), String> {
        let text = text.trim();
        match self {
            Field::FontFamily => {
                if text.is_empty() {
                    return Err(t("The editor font needs a family name.").into());
                }
                settings.editor.font_family = SharedString::from(text.to_string());
            }
            Field::NullDisplay => {
                if text.is_empty() || text.chars().count() > MAX_NULL_DISPLAY_CHARS {
                    return Err(ui::tf(
                        "NULL display must be between 1 and {} characters.",
                        &[&MAX_NULL_DISPLAY_CHARS],
                    ));
                }
                settings.results.null_display = SharedString::from(text.to_string());
            }
            Field::PageSize => settings.results.page_size = number(self, text, PAGE_SIZE)?,
            Field::MaxCellChars => {
                settings.results.max_cell_chars = number(self, text, MAX_CELL_CHARS)?
            }
            Field::ConnectTimeout => {
                settings.connections.connect_timeout_secs = number(self, text, CONNECT_TIMEOUT)?
            }
            Field::Keepalive => {
                settings.connections.keepalive_secs = number(self, text, KEEPALIVE)?
            }
        }
        Ok(())
    }
}

fn number(field: Field, text: &str, range: RangeInclusive<u32>) -> Result<u32, String> {
    text.parse::<u32>()
        .ok()
        .filter(|value| range.contains(value))
        .ok_or_else(|| {
            ui::tf(
                "{} must be a whole number between {} and {}.",
                &[&field.label(), &range.start(), &range.end()],
            )
        })
}
