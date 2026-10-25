use ui::IconName;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    All,
    Commands,
    Tables,
    Saved,
    History,
    Line,
}

impl Mode {
    pub(crate) const PREFIXED: [Mode; 5] = [
        Mode::Commands,
        Mode::Tables,
        Mode::Saved,
        Mode::History,
        Mode::Line,
    ];

    pub(crate) const fn prefix(self) -> &'static str {
        match self {
            Mode::All => "",
            Mode::Commands => ">",
            Mode::Tables => "@",
            Mode::Saved => "#",
            Mode::History => "!",
            Mode::Line => ":",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Mode::All => "Everything",
            Mode::Commands => "Commands",
            Mode::Tables => "Tables & objects",
            Mode::Saved => "Saved queries",
            Mode::History => "History",
            Mode::Line => "Go to line",
        }
    }

    pub(crate) const fn short_label(self) -> &'static str {
        match self {
            Mode::All => "all",
            Mode::Commands => "commands",
            Mode::Tables => "tables",
            Mode::Saved => "saved",
            Mode::History => "history",
            Mode::Line => "line",
        }
    }

    pub(crate) const fn icon(self) -> IconName {
        match self {
            Mode::All => IconName::Search,
            Mode::Commands => IconName::Command,
            Mode::Tables => IconName::Table,
            Mode::Saved => IconName::Bookmark,
            Mode::History => IconName::History,
            Mode::Line => IconName::Hash,
        }
    }

    pub(crate) fn parse(text: &str) -> (Mode, &str) {
        for mode in Mode::PREFIXED {
            if let Some(rest) = text.strip_prefix(mode.prefix()) {
                return (mode, rest);
            }
        }
        (Mode::All, text)
    }
}
