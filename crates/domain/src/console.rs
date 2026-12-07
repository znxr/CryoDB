use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum ConsoleLevel {
    Debug,
    Info,
    Notice,
    Warning,
    Error,
    Query,
}

impl ConsoleLevel {
    pub const ALL: [Self; 6] = [
        Self::Debug,
        Self::Info,
        Self::Notice,
        Self::Warning,
        Self::Error,
        Self::Query,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Notice => "NOTICE",
            Self::Warning => "WARN",
            Self::Error => "ERROR",
            Self::Query => "QUERY",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConsoleLine {
    pub time: Arc<str>,
    pub level: ConsoleLevel,
    pub source: Arc<str>,
    pub message: Arc<str>,
    pub duration_ms: Option<u32>,
}
