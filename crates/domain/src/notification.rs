#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NotificationLevel {
    Info,
    Success,
    Warning,
    Error,
}

impl NotificationLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => i18n::t("Info"),
            Self::Success => i18n::t("Success"),
            Self::Warning => i18n::t("Warning"),
            Self::Error => i18n::t("Error"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NotificationSeed {
    pub level: NotificationLevel,
    pub title: &'static str,
    pub body: &'static str,
    pub source: &'static str,
    pub age: &'static str,
}
