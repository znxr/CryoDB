use domain::ConsoleLevel;
use ui::t;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum LevelFilter {
    #[default]
    All,
    Queries,
    Notices,
    Warnings,
    Errors,
}

impl LevelFilter {
    pub(crate) const ALL: [Self; 5] = [
        Self::All,
        Self::Queries,
        Self::Notices,
        Self::Warnings,
        Self::Errors,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => t("All"),
            Self::Queries => t("Queries"),
            Self::Notices => t("Notices"),
            Self::Warnings => t("Warnings"),
            Self::Errors => t("Errors"),
        }
    }

    pub(crate) fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|filter| *filter == self)
            .unwrap_or(0)
    }

    pub(crate) fn matches(self, level: ConsoleLevel) -> bool {
        match self {
            Self::All => true,
            Self::Queries => level == ConsoleLevel::Query,
            Self::Notices => matches!(
                level,
                ConsoleLevel::Debug | ConsoleLevel::Info | ConsoleLevel::Notice
            ),
            Self::Warnings => level == ConsoleLevel::Warning,
            Self::Errors => level == ConsoleLevel::Error,
        }
    }

    pub(crate) fn for_level(level: ConsoleLevel) -> Self {
        match level {
            ConsoleLevel::Query => Self::Queries,
            ConsoleLevel::Debug | ConsoleLevel::Info | ConsoleLevel::Notice => Self::Notices,
            ConsoleLevel::Warning => Self::Warnings,
            ConsoleLevel::Error => Self::Errors,
        }
    }
}
