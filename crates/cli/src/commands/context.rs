use ai::{ForeignKey, SchemaColumn, SchemaSummary, SchemaTable};
use domain::{ObjectKind, TableStructure};
use futures::{StreamExt, stream};
use serde_json::json;

use crate::{
    args::ContextArgs,
    commands::{bounded, catalog, connect, kind_label, relations},
    error::CliError,
    output::Printer,
    target::Target,
};

const AUTO_DESCRIBE: usize = 25;
const PARALLEL: usize = 4;

pub fn run(target: &Target, printer: &Printer, args: &ContextArgs) -> Result<(), CliError> {
    let client = connect(target)?;
    let result = build(&client, target, args);
    crate::commands::release(&client);
    let (header, summary, described) = result?;
    let budget = args.budget.max(200);
    let body = summary.render(budget.saturating_sub(header.len() + 1));
    let text = format!("{header}\n{body}");
    if printer.is_json() {
        return printer.ok(json!({
            "connection": target.label,
            "driver": target.driver().name(),
            "described": described,
            "tables": summary.tables.len(),
            "context": text,
        }));
    }
    printer.line(text.trim_end())
}

fn build(
    client: &db::Client,
    target: &Target,
    args: &ContextArgs,
) -> Result<(String, SchemaSummary, Vec<String>), CliError> {
    let version = bounded(target.timeout, client.server_version())
        .map(|version| version.to_string())
        .unwrap_or_default();
    let objects = catalog::load_catalog(client, target)?;
    let all = relations(&objects);
    let wanted: Vec<String> = if args.tables.is_empty() {
        all.iter()
            .filter(|relation| relation.object.kind == ObjectKind::Table)
            .take(AUTO_DESCRIBE)
            .map(|relation| match relation.schema {
                Some(schema) => format!("{schema}.{}", relation.object.name),
                None => relation.object.name.to_string(),
            })
            .collect()
    } else {
        args.tables.clone()
    };
    let structures: Vec<Result<TableStructure, CliError>> = runtime::block_on(
        stream::iter(
            wanted
                .iter()
                .map(|name| catalog::fetch(client, target, name, Some(&objects))),
        )
        .buffered(PARALLEL)
        .collect(),
    );
    let mut described = Vec::new();
    let mut tables = Vec::new();
    let mut keys = Vec::new();
    for (name, structure) in wanted.iter().zip(structures) {
        match structure {
            Ok(structure) => {
                described.push(catalog::qualified(&structure));
                keys.extend(foreign_keys(&structure));
                tables.push(described_table(&structure));
            }
            Err(error) if !args.tables.is_empty() => {
                return Err(CliError::not_found(format!("{name}: {}", error.message)));
            }
            Err(_) => {}
        }
    }
    for relation in &all {
        let name = match relation.schema {
            Some(schema) => format!("{schema}.{}", relation.object.name),
            None => relation.object.name.to_string(),
        };
        if described.contains(&name) {
            continue;
        }
        let mut table = SchemaTable::new(relation.schema, relation.object.name.as_ref());
        table.kind = Some(kind_label(relation.object.kind).to_string());
        table.columns = relation
            .object
            .children
            .iter()
            .filter(|child| matches!(child.kind, ObjectKind::Column | ObjectKind::PrimaryKey))
            .map(|child| SchemaColumn {
                name: child.name.to_string(),
                data_type: child.detail.as_deref().unwrap_or_default().to_string(),
                nullable: true,
                primary_key: child.kind == ObjectKind::PrimaryKey,
            })
            .collect();
        tables.push(table);
    }
    let mut header = format!(
        "{} · {}",
        target.label,
        crate::commands::version_label(target.driver(), &version)
    );
    if let Some(database) = target
        .database
        .as_deref()
        .or(target.params.database.as_deref())
    {
        header.push_str(&format!(" · database {database}"));
    }
    if target.read_only {
        header.push_str(" · read-only");
    }
    Ok((
        header,
        SchemaSummary {
            tables,
            foreign_keys: keys,
        },
        described,
    ))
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

fn foreign_keys(structure: &TableStructure) -> Vec<ForeignKey> {
    structure
        .foreign_keys
        .iter()
        .flat_map(|key| {
            key.columns
                .iter()
                .zip(key.references_columns.iter())
                .map(|(column, referenced)| ForeignKey {
                    table: structure.name.to_string(),
                    column: column.to_string(),
                    referenced_table: key.references_table.to_string(),
                    referenced_column: referenced.to_string(),
                })
        })
        .collect()
}
