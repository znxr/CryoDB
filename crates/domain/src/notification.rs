#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NotificationLevel {
    Info,
    Success,
    Warning,
    Error,
}

impl NotificationLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Success => "Success",
            Self::Warning => "Warning",
            Self::Error => "Error",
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
