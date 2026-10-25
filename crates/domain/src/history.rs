use std::sync::Arc;

use crate::ConnectionId;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ExecutionStatus {
    Success,
    Failed,
    Cancelled,
}

impl ExecutionStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Success => "Success",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum HistoryDay {
    Today,
    Yesterday,
    ThisWeek,
    Older,
}

impl HistoryDay {
    pub const ALL: [Self; 4] = [Self::Today, Self::Yesterday, Self::ThisWeek, Self::Older];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::ThisWeek => "Earlier this week",
            Self::Older => "Older",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HistoryEntry {
    pub id: u32,
    pub connection: ConnectionId,
    pub statement: Arc<str>,
    pub time: Arc<str>,
    pub day: HistoryDay,
    pub started_at: i64,
    pub database: Option<Arc<str>>,
    pub duration_ms: u32,
    pub rows: Option<u64>,
    pub status: ExecutionStatus,
    pub error: Option<Arc<str>>,
}
