use gpui::{App, Global, Hsla, SharedString};

use crate::{Accent, Appearance, Theme, themes};

#[derive(Clone, Copy, Debug)]
pub struct ThemePreview {
    pub background: Hsla,
    pub surface: Hsla,
    pub border: Hsla,
    pub accent: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
}

#[derive(Clone, Debug)]
pub struct ThemeMeta {
    pub name: SharedString,
    pub appearance: Appearance,
    pub preview: ThemePreview,
}

pub struct ThemeRegistry {
    themes: Vec<Theme>,
}

impl Global for ThemeRegistry {}

impl ThemeRegistry {
    pub(crate) fn new() -> Self {
        Self {
            themes: themes::all(),
        }
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn theme(&self, name: &str) -> Option<&Theme> {
        self.themes.iter().find(|theme| theme.name == name)
    }

    pub fn metas(&self, accent: Accent) -> Vec<ThemeMeta> {
        self.themes
            .iter()
            .map(|theme| ThemeMeta {
                name: theme.name.clone(),
                appearance: theme.appearance,
                preview: ThemePreview {
                    background: theme.colors.background,
                    surface: theme.colors.surface,
                    border: theme.colors.border,
                    accent: accent.swatch(theme.appearance),
                    text: theme.colors.text,
                    text_muted: theme.colors.text_muted,
                },
            })
            .collect()
    }
}
