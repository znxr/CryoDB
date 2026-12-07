use domain::{
    ConnectionStatus, ConsoleLevel, DocumentKind, DriverKind, Environment, ExecutionStatus,
    NotificationLevel, ObjectKind, ToolStatus,
};
use gpui::{Hsla, rgb};
use ui::{Color, DriverMark, DriverMarkSize, IconName, Tag};

pub fn driver_color(driver: DriverKind) -> Hsla {
    rgb(driver.brand()).into()
}

pub fn driver_icon(driver: DriverKind) -> IconName {
    match driver {
        DriverKind::Postgres => IconName::DriverPostgres,
        DriverKind::MySql => IconName::DriverMySql,
        DriverKind::MariaDb => IconName::DriverMariaDb,
        DriverKind::Sqlite => IconName::DriverSqlite,
        DriverKind::SqlServer => IconName::DriverSqlServer,
        DriverKind::Oracle => IconName::DriverOracle,
        DriverKind::CockroachDb => IconName::DriverCockroach,
        DriverKind::ClickHouse => IconName::DriverClickHouse,
        DriverKind::DuckDb => IconName::DriverDuckDb,
        DriverKind::MongoDb => IconName::DriverMongoDb,
        DriverKind::Redis => IconName::DriverRedis,
        DriverKind::Cassandra => IconName::DriverCassandra,
        DriverKind::Elasticsearch => IconName::DriverElasticsearch,
    }
}

pub fn driver_mark(driver: DriverKind, size: DriverMarkSize) -> DriverMark {
    DriverMark::new(driver.initials(), driver_color(driver))
        .icon(driver_icon(driver))
        .size(size)
}

pub fn environment_color(environment: Environment) -> Color {
    match environment {
        Environment::Production => Color::Danger,
        Environment::Staging => Color::Warning,
        Environment::Development => Color::Info,
        Environment::Local => Color::Success,
    }
}

pub fn environment_tag(environment: Environment) -> Tag {
    Tag::new(environment.label()).color(environment_color(environment))
}

pub fn status_color(status: ConnectionStatus) -> Color {
    match status {
        ConnectionStatus::Connected => Color::Success,
        ConnectionStatus::Connecting => Color::Warning,
        ConnectionStatus::Disconnected => Color::Disabled,
        ConnectionStatus::Failed => Color::Danger,
    }
}

pub fn object_icon(kind: ObjectKind) -> (IconName, Color) {
    match kind {
        ObjectKind::Database => (IconName::Database, Color::Icon),
        ObjectKind::Schema => (IconName::Layers, Color::IconMuted),
        ObjectKind::Group => (IconName::Folder, Color::IconMuted),
        ObjectKind::Table => (IconName::Table, Color::Info),
        ObjectKind::View => (IconName::Eye, Color::Accent),
        ObjectKind::MaterializedView => (IconName::Zap, Color::Accent),
        ObjectKind::Function => (IconName::Function, Color::Warning),
        ObjectKind::Sequence => (IconName::Hash, Color::IconMuted),
        ObjectKind::Index => (IconName::List, Color::IconMuted),
        ObjectKind::Column => (IconName::Columns, Color::IconMuted),
        ObjectKind::PrimaryKey => (IconName::Key, Color::Warning),
        ObjectKind::Collection => (IconName::Braces, Color::Success),
        ObjectKind::Key => (IconName::Key, Color::Danger),
    }
}

pub fn document_icon(kind: DocumentKind) -> (IconName, Color) {
    match kind {
        DocumentKind::Query => (IconName::FileCode, Color::Accent),
        DocumentKind::Table => (IconName::Table, Color::Info),
    }
}

pub fn notification_icon(level: NotificationLevel) -> (IconName, Color) {
    match level {
        NotificationLevel::Info => (IconName::Info, Color::Info),
        NotificationLevel::Success => (IconName::CheckCircle, Color::Success),
        NotificationLevel::Warning => (IconName::AlertTriangle, Color::Warning),
        NotificationLevel::Error => (IconName::XCircle, Color::Danger),
    }
}

pub fn console_level_color(level: ConsoleLevel) -> Color {
    match level {
        ConsoleLevel::Debug => Color::Placeholder,
        ConsoleLevel::Info => Color::Info,
        ConsoleLevel::Notice => Color::Accent,
        ConsoleLevel::Warning => Color::Warning,
        ConsoleLevel::Error => Color::Danger,
        ConsoleLevel::Query => Color::Success,
    }
}

pub fn execution_status_icon(status: ExecutionStatus) -> (IconName, Color) {
    match status {
        ExecutionStatus::Success => (IconName::CheckCircle, Color::Success),
        ExecutionStatus::Failed => (IconName::XCircle, Color::Danger),
        ExecutionStatus::Cancelled => (IconName::Stop, Color::Muted),
    }
}

pub fn tool_status_icon(status: ToolStatus) -> (IconName, Color) {
    match status {
        ToolStatus::AwaitingApproval => (IconName::Shield, Color::Warning),
        ToolStatus::Running => (IconName::Loader, Color::Accent),
        ToolStatus::Succeeded => (IconName::CheckCircle, Color::Success),
        ToolStatus::Failed => (IconName::XCircle, Color::Danger),
    }
}
