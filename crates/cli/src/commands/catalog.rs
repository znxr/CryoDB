use std::sync::Arc;

use db::Client;
use domain::{ObjectKind, SchemaObject, TableStructure, Value};
use serde_json::{Value as Json, json};

use crate::{
    args::{DescribeArgs, Format, TablesArgs},
    commands::{bounded, connect, kind_label, limited, relations},
    error::CliError,
    output::{Grid, Printer, optional, text},
    target::Target,
};

pub fn databases(target: &Target, printer: &Printer) -> Result<(), CliError> {
    let client = connect(target)?;
    let names = bounded(target.timeout, client.databases());
    crate::commands::release(&client);
    let mut grid = Grid::new(&["database"]);
    for name in names? {
        grid.push(vec![text(name.as_ref())]);
    }
    printer.grid(&grid)
}

pub fn load_catalog(client: &Client, target: &Target) -> Result<Vec<SchemaObject>, CliError> {
    bounded(target.timeout, client.catalog(target.database.as_deref()))
}

pub fn schemas(target: &Target, printer: &Printer) -> Result<(), CliError> {
    let client = connect(target)?;
    let objects = load_catalog(&client, target);
    crate::commands::release(&client);
    let mut names: Vec<String> = Vec::new();
    collect_schemas(&objects?, &mut names);
    names.dedup();
    let mut grid = Grid::new(&["schema"]);
    for name in names {
        grid.push(vec![text(name)]);
    }
    printer.grid(&grid)
}

fn collect_schemas(objects: &[SchemaObject], out: &mut Vec<String>) {
    for object in objects {
        match object.kind {
            ObjectKind::Schema => out.push(object.name.to_string()),
            ObjectKind::Database | ObjectKind::Group => collect_schemas(&object.children, out),
            _ => {}
        }
    }
}

pub fn tables(target: &Target, printer: &Printer, args: &TablesArgs) -> Result<(), CliError> {
    let client = connect(target)?;
    let objects = load_catalog(&client, target);
    crate::commands::release(&client);
    let objects = objects?;
    let mut grid = Grid::new(&["schema", "name", "kind", "detail"]);
    for relation in relations(&objects) {
        let kind = relation.object.kind;
        if args.no_views && matches!(kind, ObjectKind::View | ObjectKind::MaterializedView) {
            continue;
        }
        if let Some(schema) = &args.schema
            && relation.schema != Some(schema.as_str())
        {
            continue;
        }
        grid.push(vec![
            optional(relation.schema),
            text(relation.object.name.as_ref()),
            text(kind_label(kind)),
            optional(relation.object.detail.as_deref()),
        ]);
    }
    printer.grid(&grid)
}

pub fn split_name(name: &str) -> (Option<&str>, &str) {
    match name.rsplit_once('.') {
        Some((schema, table)) if !schema.is_empty() && !table.is_empty() => (Some(schema), table),
        _ => (None, name),
    }
}

pub fn locate(target: &Target, name: &str, objects: Option<&[SchemaObject]>) -> (String, String) {
    let (schema, table) = split_name(name.trim());
    let schema = match (schema, objects) {
        (Some(schema), _) => Some(Arc::<str>::from(schema)),
        (None, Some(objects)) => engine::sql_text::relation_container(
            objects,
            table,
            target
                .database
                .as_deref()
                .or(target.params.database.as_deref()),
        ),
        (None, None) => None,
    };
    (
        schema.as_deref().unwrap_or_default().to_string(),
        table.to_string(),
    )
}

pub async fn fetch(
    client: &Client,
    target: &Target,
    name: &str,
    objects: Option<&[SchemaObject]>,
) -> Result<TableStructure, CliError> {
    let (schema, table) = locate(target, name, objects);
    limited(target.timeout, client.structure(&schema, &table))
        .await
        .map_err(|error| {
            if error.kind == crate::error::Kind::Query {
                CliError::not_found(format!("Could not describe {name}: {}", error.message))
                    .with_hint(
                        "`cryo tables` lists what is there; use schema.table when names repeat.",
                    )
            } else {
                error
            }
        })
}

pub fn describe(target: &Target, printer: &Printer, args: &DescribeArgs) -> Result<(), CliError> {
    let client = connect(target)?;
    let objects = match split_name(&args.table).0 {
        Some(_) => None,
        None => load_catalog(&client, target).ok(),
    };
    let result = runtime::block_on(fetch(&client, target, &args.table, objects.as_deref()));
    crate::commands::release(&client);
    let structure = result?;
    if args.ddl {
        return if printer.is_json() {
            printer.ok(json!({ "ddl": structure.ddl.as_ref() }))
        } else {
            printer.line(structure.ddl.trim_end())
        };
    }
    if printer.is_json() {
        return printer.ok(structure_json(&structure));
    }
    let mut columns = Grid::new(&["column", "type", "null", "default", "key", "comment"]);
    for column in &structure.columns {
        let key = match (&column.foreign_key, column.primary_key, column.unique) {
            (_, true, _) => String::from("PK"),
            (Some(reference), _, _) => format!("→ {}.{}", reference.table, reference.column),
            (None, false, true) => String::from("unique"),
            _ => String::new(),
        };
        columns.push(vec![
            text(column.name.as_ref()),
            text(column.data_type.as_ref()),
            text(if column.nullable { "yes" } else { "no" }),
            optional(column.default.as_deref()),
            text(key),
            optional(column.comment.as_deref()),
        ]);
    }
    if printer.format != Format::Table {
        return printer.grid(&columns);
    }
    let title = qualified(&structure);
    let mut heading = format!("{} {title}", structure.kind.label());
    if structure.stats.rows_estimate > 0 {
        heading.push_str(&format!(" · ~{} rows", structure.stats.rows_estimate));
    }
    if !structure.stats.total_size.is_empty() {
        heading.push_str(&format!(" · {}", structure.stats.total_size));
    }
    printer.styled(&printer.bold(&heading))?;
    if let Some(comment) = &structure.comment {
        printer.styled(&printer.dim(comment))?;
    }
    printer.line("")?;
    printer.grid(&columns)?;
    if !structure.indexes.is_empty() {
        printer.line("")?;
        let mut indexes = Grid::new(&["index", "columns", "unique", "method"]);
        for index in &structure.indexes {
            indexes.push(vec![
                text(index.name.as_ref()),
                text(join(&index.columns)),
                Value::Bool(index.unique || index.primary),
                text(index.method.as_ref()),
            ]);
        }
        printer.grid(&indexes)?;
    }
    if !structure.foreign_keys.is_empty() {
        printer.line("")?;
        let mut keys = Grid::new(&["foreign key", "columns", "references"]);
        for key in &structure.foreign_keys {
            keys.push(vec![
                text(key.name.as_ref()),
                text(join(&key.columns)),
                text(format!(
                    "{}({})",
                    key.references_table,
                    join(&key.references_columns)
                )),
            ]);
        }
        printer.grid(&keys)?;
    }
    Ok(())
}

fn join(names: &[Arc<str>]) -> String {
    names
        .iter()
        .map(|name| name.as_ref())
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn qualified(structure: &TableStructure) -> String {
    if structure.schema.is_empty() {
        structure.name.to_string()
    } else {
        format!("{}.{}", structure.schema, structure.name)
    }
}

pub fn structure_json(structure: &TableStructure) -> Json {
    json!({
        "schema": structure.schema.as_ref(),
        "name": structure.name.as_ref(),
        "kind": structure.kind.label().to_ascii_lowercase(),
        "comment": structure.comment.as_deref(),
        "rows_estimate": structure.stats.rows_estimate,
        "size": structure.stats.total_size.as_ref(),
        "columns": structure.columns.iter().map(|column| json!({
            "name": column.name.as_ref(),
            "type": column.data_type.as_ref(),
            "nullable": column.nullable,
            "default": column.default.as_deref(),
            "primary_key": column.primary_key,
            "unique": column.unique,
            "references": column.foreign_key.as_ref().map(|reference| json!({
                "table": reference.table.as_ref(),
                "column": reference.column.as_ref(),
            })),
            "comment": column.comment.as_deref(),
        })).collect::<Vec<_>>(),
        "indexes": structure.indexes.iter().map(|index| json!({
            "name": index.name.as_ref(),
            "columns": index.columns.iter().map(|name| name.as_ref()).collect::<Vec<_>>(),
            "unique": index.unique || index.primary,
            "primary": index.primary,
            "method": index.method.as_ref(),
        })).collect::<Vec<_>>(),
        "foreign_keys": structure.foreign_keys.iter().map(|key| json!({
            "name": key.name.as_ref(),
            "columns": key.columns.iter().map(|name| name.as_ref()).collect::<Vec<_>>(),
            "references_table": key.references_table.as_ref(),
            "references_columns": key.references_columns.iter().map(|name| name.as_ref()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "ddl": structure.ddl.as_ref(),
    })
}

pub fn views(target: &Target, printer: &Printer, schema: Option<&str>) -> Result<(), CliError> {
    let client = connect(target)?;
    let objects = load_catalog(&client, target);
    crate::commands::release(&client);
    let objects = objects?;
    let mut grid = Grid::new(&["schema", "name", "kind"]);
    for relation in relations(&objects) {
        let kind = relation.object.kind;
        if !matches!(kind, ObjectKind::View | ObjectKind::MaterializedView) {
            continue;
        }
        if schema.is_some_and(|schema| relation.schema != Some(schema)) {
            continue;
        }
        grid.push(vec![
            optional(relation.schema),
            text(relation.object.name.as_ref()),
            text(kind_label(kind)),
        ]);
    }
    printer.grid(&grid)
}

const PARALLEL: usize = 4;

pub fn structures(
    client: &Client,
    target: &Target,
    table: Option<&str>,
) -> Result<Vec<TableStructure>, CliError> {
    structures_of(client, target, table, |kind| kind == ObjectKind::Table)
}

pub fn view_structures(client: &Client, target: &Target) -> Result<Vec<TableStructure>, CliError> {
    structures_of(client, target, None, |kind| {
        matches!(kind, ObjectKind::View | ObjectKind::MaterializedView)
    })
}

fn structures_of(
    client: &Client,
    target: &Target,
    table: Option<&str>,
    wanted: fn(ObjectKind) -> bool,
) -> Result<Vec<TableStructure>, CliError> {
    use futures::{StreamExt, stream};
    let objects = load_catalog(client, target)?;
    if let Some(table) = table {
        return runtime::block_on(fetch(client, target, table, Some(&objects)))
            .map(|one| vec![one]);
    }
    let names: Vec<String> = relations(&objects)
        .iter()
        .filter(|relation| wanted(relation.object.kind))
        .map(|relation| match relation.schema {
            Some(schema) => format!("{schema}.{}", relation.object.name),
            None => relation.object.name.to_string(),
        })
        .collect();
    let fetched: Vec<Result<TableStructure, CliError>> = runtime::block_on(
        stream::iter(
            names
                .iter()
                .map(|name| fetch(client, target, name, Some(&objects))),
        )
        .buffered(PARALLEL)
        .collect(),
    );
    fetched.into_iter().collect()
}

fn with_structures(target: &Target, table: Option<&str>) -> Result<Vec<TableStructure>, CliError> {
    let client = connect(target)?;
    let result = structures(&client, target, table);
    crate::commands::release(&client);
    result
}

pub fn indexes(target: &Target, printer: &Printer, table: Option<&str>) -> Result<(), CliError> {
    let mut grid = Grid::new(&["table", "index", "columns", "unique", "primary", "method"]);
    for structure in with_structures(target, table)? {
        let owner = qualified(&structure);
        for index in &structure.indexes {
            grid.push(vec![
                text(owner.as_str()),
                text(index.name.as_ref()),
                text(join(&index.columns)),
                Value::Bool(index.unique || index.primary),
                Value::Bool(index.primary),
                text(index.method.as_ref()),
            ]);
        }
    }
    printer.grid(&grid)
}

pub fn foreign_keys(target: &Target, printer: &Printer) -> Result<(), CliError> {
    let mut grid = Grid::new(&[
        "table",
        "constraint",
        "columns",
        "references_table",
        "references_columns",
        "on_delete",
        "on_update",
    ]);
    for structure in with_structures(target, None)? {
        let owner = qualified(&structure);
        for key in &structure.foreign_keys {
            grid.push(vec![
                text(owner.as_str()),
                text(key.name.as_ref()),
                text(join(&key.columns)),
                text(key.references_table.as_ref()),
                text(join(&key.references_columns)),
                text(key.on_delete.label()),
                text(key.on_update.label()),
            ]);
        }
    }
    printer.grid(&grid)
}

pub fn constraints(
    target: &Target,
    printer: &Printer,
    table: Option<&str>,
) -> Result<(), CliError> {
    let mut grid = Grid::new(&["table", "constraint", "kind", "definition"]);
    for structure in with_structures(target, table)? {
        let owner = qualified(&structure);
        for constraint in &structure.constraints {
            grid.push(vec![
                text(owner.as_str()),
                text(constraint.name.as_ref()),
                text(constraint.kind.label()),
                text(constraint.definition.as_ref()),
            ]);
        }
    }
    printer.grid(&grid)
}
