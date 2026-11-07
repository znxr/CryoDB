use std::{fmt::Write, path::PathBuf};

use ai::{ConnectionContext, ForeignKey, SchemaColumn, SchemaSummary, SchemaTable};
use domain::{Connection, ObjectKind, SchemaObject, TableStructure};
use ui::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ContextKind {
    Table,
    Results,
    Schema,
    File,
}

impl ContextKind {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::Results => "results",
            Self::Schema => "schema",
            Self::File => "file",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "table" => Some(Self::Table),
            "results" => Some(Self::Results),
            "schema" => Some(Self::Schema),
            "file" => Some(Self::File),
            _ => None,
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Table => IconName::Table2,
            Self::Results => IconName::Layers,
            Self::Schema => IconName::ListTree,
            Self::File => IconName::Paperclip,
        }
    }

    pub fn color(self) -> Color {
        match self {
            Self::Table => Color::Success,
            Self::Results => Color::Warning,
            Self::Schema | Self::File => Color::Muted,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct ContextChip {
    pub id: u32,
    pub kind: ContextKind,
    pub label: SharedString,
    pub path: Option<PathBuf>,
}

#[derive(Default)]
pub(crate) struct ContextState {
    pub chips: Vec<ContextChip>,
    pub hide_connection: bool,
    pub hide_tab: bool,
    next: u32,
}

impl ContextState {
    pub fn contains(&self, kind: ContextKind, label: &str) -> bool {
        self.chips
            .iter()
            .any(|chip| chip.kind == kind && chip.label == label)
    }

    pub fn add(&mut self, kind: ContextKind, label: SharedString) {
        self.add_with_path(kind, label, None);
    }

    pub fn add_with_path(&mut self, kind: ContextKind, label: SharedString, path: Option<PathBuf>) {
        if self.contains(kind, &label) {
            return;
        }
        self.next += 1;
        self.chips.push(ContextChip {
            id: self.next,
            kind,
            label,
            path,
        });
    }

    pub fn toggle(&mut self, kind: ContextKind, label: SharedString) {
        if self.contains(kind, &label) {
            self.chips
                .retain(|chip| !(chip.kind == kind && chip.label == label));
        } else {
            self.add(kind, label);
        }
    }

    pub fn remove(&mut self, id: u32) {
        self.chips.retain(|chip| chip.id != id);
    }

    pub fn clear(&mut self) {
        self.chips.clear();
        self.hide_connection = false;
        self.hide_tab = false;
    }
}

pub(crate) fn queryable(connection: &Connection, limit: usize) -> Vec<&SchemaObject> {
    let mut out = Vec::new();
    collect(&connection.objects, &mut out, limit);
    out
}

pub(crate) fn queryable_objects(connection: &Connection, limit: usize) -> Vec<SharedString> {
    queryable(connection, limit)
        .into_iter()
        .map(|object| SharedString::from(object.name.to_string()))
        .collect()
}

fn collect<'a>(objects: &'a [SchemaObject], out: &mut Vec<&'a SchemaObject>, limit: usize) {
    for object in objects {
        if out.len() >= limit {
            return;
        }
        if object.kind.is_queryable() {
            out.push(object);
        } else if object.kind != ObjectKind::Column {
            collect(&object.children, out, limit);
        }
    }
}

pub(crate) struct CatalogTable<'a> {
    pub schema: Option<&'a str>,
    pub object: &'a SchemaObject,
}

pub(crate) fn catalog_tables(connection: &Connection) -> Vec<CatalogTable<'_>> {
    let mut out = Vec::new();
    walk(&connection.objects, None, &mut out);
    out
}

fn walk<'a>(objects: &'a [SchemaObject], schema: Option<&'a str>, out: &mut Vec<CatalogTable<'a>>) {
    for object in objects {
        match object.kind {
            ObjectKind::Database | ObjectKind::Schema => {
                walk(&object.children, Some(object.name.as_ref()), out)
            }
            ObjectKind::Group => walk(&object.children, schema, out),
            kind if kind.is_queryable() => out.push(CatalogTable { schema, object }),
            _ => {}
        }
    }
}

pub(crate) fn kind_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::View => "view",
        ObjectKind::MaterializedView => "materialized view",
        ObjectKind::Collection => "collection",
        ObjectKind::Key => "key",
        _ => "table",
    }
}

pub(crate) fn parse_compact_count(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, scale) = match text.chars().last()? {
        'K' | 'k' => (&text[..text.len() - 1], 1_000.0),
        'M' | 'm' => (&text[..text.len() - 1], 1_000_000.0),
        'B' | 'b' | 'G' | 'g' => (&text[..text.len() - 1], 1_000_000_000.0),
        _ => (text, 1.0),
    };
    let value = number.trim().replace(',', "").parse::<f64>().ok()?;
    (value.is_finite() && value >= 0.0).then(|| (value * scale).round() as u64)
}

fn summary_table(table: &CatalogTable<'_>) -> SchemaTable {
    let object = table.object;
    SchemaTable {
        schema: table.schema.map(str::to_string),
        name: object.name.to_string(),
        kind: Some(kind_label(object.kind).to_string()),
        row_estimate: object.detail.as_deref().and_then(parse_compact_count),
        columns: object
            .children
            .iter()
            .filter(|child| matches!(child.kind, ObjectKind::Column | ObjectKind::PrimaryKey))
            .map(|child| SchemaColumn {
                name: child.name.to_string(),
                data_type: child.detail.as_deref().unwrap_or_default().to_string(),
                nullable: true,
                primary_key: child.kind == ObjectKind::PrimaryKey,
            })
            .collect(),
    }
}

fn described_table(structure: &TableStructure) -> SchemaTable {
    SchemaTable {
        schema: (!structure.schema.is_empty()).then(|| structure.schema.to_string()),
        name: structure.name.to_string(),
        kind: Some(structure.kind.label().to_ascii_lowercase()),
        row_estimate: (structure.stats.rows_estimate > 0).then_some(structure.stats.rows_estimate),
        columns: structure
            .columns
            .iter()
            .map(|column| SchemaColumn {
                name: column.name.to_string(),
                data_type: column.data_type.to_string(),
                nullable: column.nullable,
                primary_key: column.primary_key,
            })
            .collect(),
    }
}

fn same_table(table: &SchemaTable, structure: &TableStructure) -> bool {
    table.name == structure.name.as_ref()
        && table
            .schema
            .as_deref()
            .is_none_or(|schema| structure.schema.is_empty() || schema == structure.schema.as_ref())
}

pub(crate) fn schema_summary(
    connection: &Connection,
    focus: &[SharedString],
    described: &[TableStructure],
    include_catalog: bool,
) -> Option<SchemaSummary> {
    let mut tables: Vec<SchemaTable> = described.iter().map(described_table).collect();
    if include_catalog {
        let mut catalog: Vec<SchemaTable> = catalog_tables(connection)
            .iter()
            .map(summary_table)
            .filter(|table| {
                !described
                    .iter()
                    .any(|structure| same_table(table, structure))
            })
            .collect();
        catalog.sort_by_key(|table| {
            !focus
                .iter()
                .any(|name| name.as_ref() == table.name || *name == table.qualified_name())
        });
        tables.extend(catalog);
    }
    let foreign_keys = described
        .iter()
        .flat_map(|structure| {
            structure.foreign_keys.iter().flat_map(move |key| {
                key.columns.iter().zip(key.references_columns.iter()).map(
                    move |(column, referenced)| ForeignKey {
                        table: structure.name.to_string(),
                        column: column.to_string(),
                        referenced_table: key.references_table.to_string(),
                        referenced_column: referenced.to_string(),
                    },
                )
            })
        })
        .collect();
    let summary = SchemaSummary {
        tables,
        foreign_keys,
    };
    (!summary.is_empty()).then_some(summary)
}

pub(crate) fn connection_context(connection: &Connection) -> ConnectionContext {
    ConnectionContext {
        name: connection.name.to_string(),
        driver: connection.driver.name().to_string(),
        version: (!connection.server_version.is_empty())
            .then(|| connection.server_version.to_string()),
        database: connection.database.as_deref().map(str::to_string),
        schema: None,
        read_only: connection.read_only,
        environment: Some(connection.environment.name().to_string()),
    }
}

pub(crate) fn describe_text(structure: &TableStructure) -> String {
    let mut out = String::new();
    let qualified = if structure.schema.is_empty() {
        structure.name.to_string()
    } else {
        format!("{}.{}", structure.schema, structure.name)
    };
    let _ = write!(out, "{} {qualified}", structure.kind.label());
    if structure.stats.rows_estimate > 0 {
        let _ = write!(out, " (~{} rows", structure.stats.rows_estimate);
        if !structure.stats.total_size.is_empty() {
            let _ = write!(out, ", {}", structure.stats.total_size);
        }
        out.push(')');
    }
    if let Some(comment) = structure.comment.as_deref().filter(|text| !text.is_empty()) {
        let _ = write!(out, "\nComment: {comment}");
    }
    out.push_str("\nColumns:");
    for column in &structure.columns {
        let _ = write!(out, "\n- {} {}", column.name, column.data_type);
        if column.primary_key {
            out.push_str(" PRIMARY KEY");
        } else if !column.nullable {
            out.push_str(" NOT NULL");
        }
        if column.unique && !column.primary_key {
            out.push_str(" UNIQUE");
        }
        if let Some(default) = column.default.as_deref().filter(|text| !text.is_empty()) {
            let _ = write!(out, " DEFAULT {default}");
        }
        if let Some(target) = &column.foreign_key {
            let _ = write!(out, " REFERENCES {}({})", target.table, target.column);
        }
        if let Some(comment) = column.comment.as_deref().filter(|text| !text.is_empty()) {
            let _ = write!(out, " -- {comment}");
        }
    }
    if !structure.indexes.is_empty() {
        out.push_str("\nIndexes:");
        for index in &structure.indexes {
            let columns = index
                .columns
                .iter()
                .map(|column| column.as_ref())
                .collect::<Vec<_>>()
                .join(", ");
            let kind = if index.primary {
                "primary"
            } else if index.unique {
                "unique"
            } else {
                "index"
            };
            let _ = write!(out, "\n- {} ({kind}", index.name);
            if !index.method.is_empty() {
                let _ = write!(out, ", {}", index.method);
            }
            let _ = write!(out, ") on ({columns})");
        }
    }
    if !structure.foreign_keys.is_empty() {
        out.push_str("\nForeign keys:");
        for key in &structure.foreign_keys {
            let _ = write!(
                out,
                "\n- {} ({}) -> {} ({}) ON DELETE {}",
                key.name,
                key.columns
                    .iter()
                    .map(|c| c.as_ref())
                    .collect::<Vec<_>>()
                    .join(", "),
                key.references_table,
                key.references_columns
                    .iter()
                    .map(|c| c.as_ref())
                    .collect::<Vec<_>>()
                    .join(", "),
                key.on_delete.label()
            );
        }
    }
    if !structure.constraints.is_empty() {
        out.push_str("\nConstraints:");
        for constraint in &structure.constraints {
            let _ = write!(
                out,
                "\n- {} {} {}",
                constraint.name,
                constraint.kind.label(),
                constraint.definition
            );
        }
    }
    if !structure.triggers.is_empty() {
        out.push_str("\nTriggers:");
        for trigger in &structure.triggers {
            let _ = write!(
                out,
                "\n- {} {} {} -> {}",
                trigger.name,
                trigger.timing.label(),
                trigger
                    .events
                    .iter()
                    .map(|event| event.as_ref())
                    .collect::<Vec<_>>()
                    .join(" OR "),
                trigger.function
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_counts_parse_back() {
        assert_eq!(parse_compact_count("12.4K"), Some(12_400));
        assert_eq!(parse_compact_count("3M"), Some(3_000_000));
        assert_eq!(parse_compact_count("812"), Some(812));
        assert_eq!(parse_compact_count("n/a"), None);
        assert_eq!(parse_compact_count(""), None);
    }
}
