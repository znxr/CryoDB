use std::{borrow::Cow, sync::Arc, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ColumnType {
    Integer,
    BigInt,
    Decimal,
    Text,
    Uuid,
    Boolean,
    Timestamp,
    Json,
    Enum,
}

impl ColumnType {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Integer => "int4",
            Self::BigInt => "int8",
            Self::Decimal => "numeric",
            Self::Text => "text",
            Self::Uuid => "uuid",
            Self::Boolean => "bool",
            Self::Timestamp => "timestamptz",
            Self::Json => "jsonb",
            Self::Enum => "enum",
        }
    }

    pub const fn is_numeric(self) -> bool {
        matches!(self, Self::Integer | Self::BigInt | Self::Decimal)
    }
}

#[derive(Clone, Debug)]
pub struct Column {
    pub name: Arc<str>,
    pub ty: ColumnType,
    pub primary_key: bool,
    pub nullable: bool,
    pub source_type: Option<Arc<str>>,
}

impl Column {
    pub fn new(name: &str, ty: ColumnType) -> Self {
        Self {
            name: name.into(),
            ty,
            primary_key: false,
            nullable: false,
            source_type: None,
        }
    }

    pub fn with_source_type(mut self, source_type: &str) -> Self {
        let source_type = source_type.trim();
        if !source_type.is_empty() {
            self.source_type = Some(source_type.to_ascii_lowercase().into());
        }
        self
    }

    pub fn type_label(&self) -> &str {
        self.source_type.as_deref().unwrap_or(self.ty.label())
    }

    pub fn primary_key(mut self) -> Self {
        self.primary_key = true;
        self
    }

    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Cow<'static, str>),
}

pub trait ResultSet: Send + Sync {
    fn columns(&self) -> &[Column];
    fn row_count(&self) -> usize;
    fn value(&self, row: usize, column: usize) -> Value;
    fn elapsed(&self) -> Duration;
    fn statement(&self) -> &str;
    fn is_truncated(&self) -> bool {
        false
    }
}
