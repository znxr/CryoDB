use std::sync::Arc;

use crate::{Connection, DriverKind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    Postgres,
    MySql,
    ClickHouse,
    Sqlite,
    DuckDb,
    Document,
    KeyValue,
}

impl Dialect {
    pub(super) const fn for_driver(driver: DriverKind) -> Self {
        match driver {
            DriverKind::MySql | DriverKind::MariaDb => Self::MySql,
            DriverKind::ClickHouse => Self::ClickHouse,
            DriverKind::Sqlite => Self::Sqlite,
            DriverKind::DuckDb => Self::DuckDb,
            DriverKind::MongoDb => Self::Document,
            DriverKind::Redis => Self::KeyValue,
            DriverKind::Postgres
            | DriverKind::CockroachDb
            | DriverKind::SqlServer
            | DriverKind::Oracle
            | DriverKind::Cassandra
            | DriverKind::Elasticsearch => Self::Postgres,
        }
    }

    pub(super) const fn index_method(self) -> &'static str {
        match self {
            Self::Postgres | Self::Sqlite | Self::Document => "btree",
            Self::MySql => "BTREE",
            Self::ClickHouse => "sparse",
            Self::DuckDb => "art",
            Self::KeyValue => "hash",
        }
    }

    pub(super) fn primary_index_name(self, table: &str) -> String {
        match self {
            Self::MySql => "PRIMARY".to_owned(),
            Self::ClickHouse => "primary".to_owned(),
            Self::Document => "_id_".to_owned(),
            Self::Postgres | Self::Sqlite | Self::DuckDb | Self::KeyValue => {
                format!("{table}_pkey")
            }
        }
    }

    pub(super) const fn tracks_vacuum(self) -> bool {
        matches!(self, Self::Postgres)
    }

    pub(super) fn owner(self, connection: &Connection) -> Arc<str> {
        match self {
            Self::Postgres => "cryo_owner".into(),
            Self::ClickHouse => "default".into(),
            Self::Sqlite | Self::DuckDb => "local".into(),
            Self::MySql | Self::Document | Self::KeyValue => connection
                .user
                .clone()
                .unwrap_or_else(|| Arc::from("default")),
        }
    }

    pub(super) fn column_type(self, raw: &str) -> Arc<str> {
        match (self, raw) {
            (Self::MySql, "varchar") => "varchar(255)".into(),
            (Self::MySql, "decimal") => "decimal(12,2)".into(),
            (Self::MySql, "enum") => "enum('pending','in_transit','paid','failed')".into(),
            _ => raw.into(),
        }
    }
}
