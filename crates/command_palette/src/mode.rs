use ui::IconName;
use ui::t;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    All,
    Commands,
    Tables,
    Saved,
    History,
}

impl Mode {
    pub(crate) const PREFIXED: [Mode; 4] =
        [Mode::Commands, Mode::Tables, Mode::Saved, Mode::History];

    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Mode::All => "",
            Mode::Commands => ">",
            Mode::Tables => "@",
            Mode::Saved => "#",
            Mode::History => "!",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Mode::All => t("Everything"),
            Mode::Commands => t("Commands"),
            Mode::Tables => t("Tables & views"),
            Mode::Saved => t("Saved queries"),
            Mode::History => t("History"),
        }
    }

    pub(crate) const fn short_label(self) -> &'static str {
        match self {
            Mode::All => "all",
            Mode::Commands => "commands",
            Mode::Tables => "tables",
            Mode::Saved => "saved",
            Mode::History => "history",
        }
    }

    pub(crate) const fn icon(self) -> IconName {
        match self {
            Mode::All => IconName::Search,
            Mode::Commands => IconName::Command,
            Mode::Tables => IconName::Table,
            Mode::Saved => IconName::Bookmark,
            Mode::History => IconName::History,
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
