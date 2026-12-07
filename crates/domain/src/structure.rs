use std::sync::Arc;

use crate::ConnectionId;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TableKind {
    Table,
    View,
    MaterializedView,
}

impl TableKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Table => "Table",
            Self::View => "View",
            Self::MaterializedView => "Materialized view",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ForeignKeyRef {
    pub table: Arc<str>,
    pub column: Arc<str>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ColumnDefinition {
    pub position: u16,
    pub name: Arc<str>,
    pub data_type: Arc<str>,
    pub nullable: bool,
    pub default: Option<Arc<str>>,
    pub primary_key: bool,
    pub unique: bool,
    pub foreign_key: Option<ForeignKeyRef>,
    pub comment: Option<Arc<str>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IndexDefinition {
    pub name: Arc<str>,
    pub columns: Vec<Arc<str>>,
    pub unique: bool,
    pub primary: bool,
    pub method: Arc<str>,
    pub size: Arc<str>,
    pub scans: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ReferentialAction {
    NoAction,
    Restrict,
    Cascade,
    SetNull,
    SetDefault,
}

impl ReferentialAction {
    pub const fn label(self) -> &'static str {
        match self {
            Self::NoAction => "NO ACTION",
            Self::Restrict => "RESTRICT",
            Self::Cascade => "CASCADE",
            Self::SetNull => "SET NULL",
            Self::SetDefault => "SET DEFAULT",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ForeignKeyDefinition {
    pub name: Arc<str>,
    pub columns: Vec<Arc<str>>,
    pub references_table: Arc<str>,
    pub references_columns: Vec<Arc<str>>,
    pub on_delete: ReferentialAction,
    pub on_update: ReferentialAction,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ConstraintKind {
    Check,
    Unique,
    Exclusion,
    NotNull,
}

impl ConstraintKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Check => "CHECK",
            Self::Unique => "UNIQUE",
            Self::Exclusion => "EXCLUDE",
            Self::NotNull => "NOT NULL",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConstraintDefinition {
    pub name: Arc<str>,
    pub kind: ConstraintKind,
    pub definition: Arc<str>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TriggerTiming {
    Before,
    After,
    InsteadOf,
}

impl TriggerTiming {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Before => "BEFORE",
            Self::After => "AFTER",
            Self::InsteadOf => "INSTEAD OF",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TriggerDefinition {
    pub name: Arc<str>,
    pub timing: TriggerTiming,
    pub events: Vec<Arc<str>>,
    pub function: Arc<str>,
    pub enabled: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TableStats {
    pub rows_estimate: u64,
    pub total_size: Arc<str>,
    pub table_size: Arc<str>,
    pub index_size: Arc<str>,
    pub toast_size: Arc<str>,
    pub seq_scans: u64,
    pub index_scans: u64,
    pub live_tuples: u64,
    pub dead_tuples: u64,
    pub last_vacuum: Arc<str>,
    pub last_analyze: Arc<str>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TableStructure {
    pub connection: ConnectionId,
    pub schema: Arc<str>,
    pub name: Arc<str>,
    pub kind: TableKind,
    pub owner: Arc<str>,
    pub comment: Option<Arc<str>>,
    pub columns: Vec<ColumnDefinition>,
    pub indexes: Vec<IndexDefinition>,
    pub foreign_keys: Vec<ForeignKeyDefinition>,
    pub constraints: Vec<ConstraintDefinition>,
    pub triggers: Vec<TriggerDefinition>,
    pub stats: TableStats,
    pub ddl: Arc<str>,
}
