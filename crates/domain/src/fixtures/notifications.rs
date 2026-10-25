use crate::{NotificationLevel, NotificationSeed};

const NOTIFICATIONS: &[NotificationSeed] = &[
    NotificationSeed {
        level: NotificationLevel::Error,
        title: "Legacy ERP connection failed",
        body: "TLS handshake with erp-sql01.corp:1433 failed: certificate signed by unknown authority. Gave up after 3 attempts.",
        source: "Legacy ERP",
        age: "2m",
    },
    NotificationSeed {
        level: NotificationLevel::Success,
        title: "Export finished",
        body: "orders_2026-10.csv · 184,302 rows · 21.4 MB saved to ~/Downloads",
        source: "Production · Core",
        age: "6m",
    },
    NotificationSeed {
        level: NotificationLevel::Info,
        title: "Schema refreshed",
        body: "2 schemas, 8 tables, 3 views and 3 functions loaded from cryo_core in 58 ms.",
        source: "Production · Core",
        age: "14m",
    },
    NotificationSeed {
        level: NotificationLevel::Warning,
        title: "Slow query on public.orders",
        body: "Last statement took 1,842 ms with a sequential scan over 184k rows. Consider an index on orders (user_id, placed_at).",
        source: "Production · Core",
        age: "21m",
    },
    NotificationSeed {
        level: NotificationLevel::Info,
        title: "New driver version available",
        body: "ClickHouse driver 2.4.0 adds JSON type support and faster native protocol streaming.",
        source: "Drivers",
        age: "1h",
    },
    NotificationSeed {
        level: NotificationLevel::Success,
        title: "Assistant finished analysis",
        body: "Churn by plan is ready: starter accounts churn 25.9% in their first 3 months.",
        source: "Assistant",
        age: "1h",
    },
    NotificationSeed {
        level: NotificationLevel::Warning,
        title: "Backup reminder",
        body: "Playground (~/data/playground.db) has not been backed up in 14 days.",
        source: "Playground",
        age: "3h",
    },
    NotificationSeed {
        level: NotificationLevel::Info,
        title: "Read-only mode enabled",
        body: "Production · Core sessions now run with default_transaction_read_only = on. Write tools require approval.",
        source: "Production · Core",
        age: "Yesterday",
    },
];

pub fn notifications() -> &'static [NotificationSeed] {
    NOTIFICATIONS
}
