use ui::IconName;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Section {
    #[default]
    Appearance,
    Editor,
    Results,
    Connections,
    Assistant,
    Keyboard,
    Privacy,
    About,
}

impl Section {
    pub(crate) const ALL: [Section; 8] = [
        Section::Appearance,
        Section::Editor,
        Section::Results,
        Section::Connections,
        Section::Assistant,
        Section::Keyboard,
        Section::Privacy,
        Section::About,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Section::Appearance => "Appearance",
            Section::Editor => "Editor",
            Section::Results => "Results",
            Section::Connections => "Connections",
            Section::Assistant => "Cryo AI",
            Section::Keyboard => "Keyboard shortcuts",
            Section::Privacy => "Privacy",
            Section::About => "About",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Section::Appearance => "appearance",
            Section::Editor => "editor",
            Section::Results => "results",
            Section::Connections => "connections",
            Section::Assistant => "assistant",
            Section::Keyboard => "keyboard",
            Section::Privacy => "privacy",
            Section::About => "about",
        }
    }

    pub(crate) fn icon(self) -> IconName {
        match self {
            Section::Appearance => IconName::Palette,
            Section::Editor => IconName::Code,
            Section::Results => IconName::Table2,
            Section::Connections => IconName::Plug,
            Section::Assistant => IconName::Sparkles,
            Section::Keyboard => IconName::Keyboard,
            Section::Privacy => IconName::Shield,
            Section::About => IconName::Info,
        }
    }

    pub(crate) fn description(self) -> &'static str {
        match self {
            Section::Appearance => "Theme, accent, font sizes and density.",
            Section::Editor => "Query editor behaviour.",
            Section::Results => "Paging and formatting of result grids.",
            Section::Connections => "Defaults for every driver.",
            Section::Assistant => "Provider, model and what Cryo AI can see and do.",
            Section::Keyboard => "Bindings in the active keymap.",
            Section::Privacy => "Data Cryo keeps on this machine.",
            Section::About => "Version, build and licenses.",
        }
    }

    pub(crate) fn resettable(self) -> bool {
        !matches!(self, Section::Keyboard | Section::Privacy | Section::About)
    }
}
