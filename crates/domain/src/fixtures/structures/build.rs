use std::sync::Arc;

use crate::{
    ColumnDefinition, ConstraintDefinition, ConstraintKind, ForeignKeyDefinition, ForeignKeyRef,
    IndexDefinition, ReferentialAction, TriggerDefinition, TriggerTiming,
};

pub(super) struct ColumnSeed {
    name: &'static str,
    data_type: &'static str,
    nullable: bool,
    default: Option<&'static str>,
    primary_key: bool,
    unique: bool,
    references: Option<(&'static str, &'static str)>,
    comment: Option<&'static str>,
}

impl ColumnSeed {
    pub(super) const fn required(name: &'static str, data_type: &'static str) -> Self {
        Self {
            name,
            data_type,
            nullable: false,
            default: None,
            primary_key: false,
            unique: false,
            references: None,
            comment: None,
        }
    }

    pub(super) const fn optional(name: &'static str, data_type: &'static str) -> Self {
        let mut seed = Self::required(name, data_type);
        seed.nullable = true;
        seed
    }

    pub(super) const fn with_default(mut self, value: &'static str) -> Self {
        self.default = Some(value);
        self
    }

    pub(super) const fn primary_key(mut self) -> Self {
        self.primary_key = true;
        self.unique = true;
        self
    }

    pub(super) const fn unique(mut self) -> Self {
        self.unique = true;
        self
    }

    pub(super) const fn references(mut self, table: &'static str, column: &'static str) -> Self {
        self.references = Some((table, column));
        self
    }

    pub(super) const fn comment(mut self, text: &'static str) -> Self {
        self.comment = Some(text);
        self
    }
}

pub(super) fn columns(seeds: &[ColumnSeed]) -> Vec<ColumnDefinition> {
    (1..)
        .zip(seeds)
        .map(|(position, seed)| ColumnDefinition {
            position,
            name: seed.name.into(),
            data_type: seed.data_type.into(),
            nullable: seed.nullable,
            default: seed.default.map(Into::into),
            primary_key: seed.primary_key,
            unique: seed.unique,
            foreign_key: seed.references.map(|(table, column)| ForeignKeyRef {
                table: table.into(),
                column: column.into(),
            }),
            comment: seed.comment.map(Into::into),
        })
        .collect()
}

pub(super) fn names(items: &[&str]) -> Vec<Arc<str>> {
    items.iter().map(|item| Arc::from(*item)).collect()
}

#[derive(Clone, Copy)]
pub(super) enum IndexFlavor {
    Primary,
    Unique,
    Plain,
}

pub(super) fn index(
    flavor: IndexFlavor,
    name: &str,
    columns: &[&str],
    method: &str,
    size: &str,
    scans: u64,
) -> IndexDefinition {
    IndexDefinition {
        name: name.into(),
        columns: names(columns),
        unique: matches!(flavor, IndexFlavor::Primary | IndexFlavor::Unique),
        primary: matches!(flavor, IndexFlavor::Primary),
        method: method.into(),
        size: size.into(),
        scans,
    }
}

pub(super) fn foreign_key(
    name: &str,
    columns: &[&str],
    references_table: &str,
    references_columns: &[&str],
    on_delete: ReferentialAction,
    on_update: ReferentialAction,
) -> ForeignKeyDefinition {
    ForeignKeyDefinition {
        name: name.into(),
        columns: names(columns),
        references_table: references_table.into(),
        references_columns: names(references_columns),
        on_delete,
        on_update,
    }
}

pub(super) fn constraint(
    name: &str,
    kind: ConstraintKind,
    definition: &str,
) -> ConstraintDefinition {
    ConstraintDefinition {
        name: name.into(),
        kind,
        definition: definition.into(),
    }
}

pub(super) fn trigger(
    name: &str,
    timing: TriggerTiming,
    events: &[&str],
    function: &str,
    enabled: bool,
) -> TriggerDefinition {
    TriggerDefinition {
        name: name.into(),
        timing,
        events: names(events),
        function: function.into(),
        enabled,
    }
}
