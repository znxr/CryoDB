use std::sync::Arc;

use super::{
    build::{IndexFlavor, foreign_key, index},
    ddl,
    dialect::Dialect,
};
use crate::{
    ColumnDefinition, Connection, ConnectionId, ForeignKeyDefinition, ForeignKeyRef,
    IndexDefinition, ObjectKind, ReferentialAction, SchemaObject, TableKind, TableStats,
    TableStructure, fixtures::connections,
};

const ROOT_SCHEMA: &str = "main";
const NEVER: &str = "never";
const NOT_APPLICABLE: &str = "n/a";

struct Located<'a> {
    schema: &'a str,
    object: &'a SchemaObject,
}

pub(super) fn structure(connection: ConnectionId, name: &str) -> TableStructure {
    let catalog = connections();
    catalog
        .iter()
        .find(|candidate| candidate.id == connection)
        .and_then(|owner| {
            locate(&owner.objects, ROOT_SCHEMA, name).map(|located| derive(owner, &located))
        })
        .unwrap_or_else(|| unknown(connection, name))
}

fn locate<'a>(objects: &'a [SchemaObject], schema: &'a str, name: &str) -> Option<Located<'a>> {
    objects.iter().find_map(|object| {
        if object.kind.is_queryable() && &*object.name == name {
            return Some(Located { schema, object });
        }
        let scope = match object.kind {
            ObjectKind::Database | ObjectKind::Schema => &*object.name,
            _ => schema,
        };
        locate(&object.children, scope, name)
    })
}

fn derive(owner: &Connection, located: &Located) -> TableStructure {
    let dialect = Dialect::for_driver(owner.driver);
    let object = located.object;
    let kind = table_kind(object.kind);
    let columns = derive_columns(owner, dialect, kind, object);
    let indexes = derive_indexes(dialect, object, &columns);
    let foreign_keys = derive_foreign_keys(located, &columns);
    let rows = if kind == TableKind::Table {
        parse_rows(object.detail.as_deref())
    } else {
        0
    };

    let mut structure = TableStructure {
        connection: owner.id,
        schema: located.schema.into(),
        name: object.name.clone(),
        kind,
        owner: dialect.owner(owner),
        comment: None,
        stats: estimate_stats(dialect, &object.name, rows, columns.len(), indexes.len()),
        columns,
        indexes,
        foreign_keys,
        constraints: Vec::new(),
        triggers: Vec::new(),
        ddl: Arc::from(""),
    };
    structure.ddl = ddl::render(dialect, &structure).into();
    structure
}

fn derive_columns(
    owner: &Connection,
    dialect: Dialect,
    kind: TableKind,
    object: &SchemaObject,
) -> Vec<ColumnDefinition> {
    let mut columns: Vec<ColumnDefinition> = (1..)
        .zip(
            object
                .children
                .iter()
                .filter(|child| matches!(child.kind, ObjectKind::Column | ObjectKind::PrimaryKey)),
        )
        .map(|(position, child)| {
            let primary_key = kind == TableKind::Table && child.kind == ObjectKind::PrimaryKey;
            let foreign_key = if kind == TableKind::Table {
                infer_reference(owner, &child.name)
            } else {
                None
            };
            ColumnDefinition {
                position,
                name: child.name.clone(),
                data_type: dialect.column_type(child.detail.as_deref().unwrap_or("text")),
                nullable: !primary_key && foreign_key.is_none(),
                default: None,
                primary_key,
                unique: primary_key,
                foreign_key,
                comment: None,
            }
        })
        .collect();

    if columns.is_empty() && dialect == Dialect::Document {
        columns.push(ColumnDefinition {
            position: 1,
            name: "_id".into(),
            data_type: "objectId".into(),
            nullable: false,
            default: Some("ObjectId()".into()),
            primary_key: true,
            unique: true,
            foreign_key: None,
            comment: None,
        });
    }
    columns
}

fn infer_reference(owner: &Connection, column: &str) -> Option<ForeignKeyRef> {
    let stem = column.strip_suffix("_id")?;
    let table = format!("{stem}s");
    let target = locate(&owner.objects, ROOT_SCHEMA, &table)?;
    (target.object.kind == ObjectKind::Table).then(|| ForeignKeyRef {
        table: table.into(),
        column: "id".into(),
    })
}

fn derive_indexes(
    dialect: Dialect,
    object: &SchemaObject,
    columns: &[ColumnDefinition],
) -> Vec<IndexDefinition> {
    let rows = parse_rows(object.detail.as_deref());
    let fingerprint = fingerprint(&object.name);
    let primary = columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| {
            index(
                IndexFlavor::Primary,
                &dialect.primary_index_name(&object.name),
                &[&column.name],
                dialect.index_method(),
                &pretty_size(rows.saturating_mul(16)),
                rows.saturating_mul(3) + fingerprint % 9_000,
            )
        });
    let referencing = columns
        .iter()
        .filter(|column| column.foreign_key.is_some())
        .map(|column| {
            index(
                IndexFlavor::Plain,
                &format!("idx_{}_{}", object.name, column.name),
                &[&column.name],
                dialect.index_method(),
                &pretty_size(rows.saturating_mul(10)),
                rows / 4 + fingerprint % 700,
            )
        });
    primary.chain(referencing).collect()
}

fn derive_foreign_keys(
    located: &Located,
    columns: &[ColumnDefinition],
) -> Vec<ForeignKeyDefinition> {
    columns
        .iter()
        .filter_map(|column| {
            let reference = column.foreign_key.as_ref()?;
            Some(foreign_key(
                &format!("{}_{}_fkey", located.object.name, column.name),
                &[&column.name],
                &format!("{}.{}", located.schema, reference.table),
                &[&reference.column],
                ReferentialAction::NoAction,
                ReferentialAction::NoAction,
            ))
        })
        .collect()
}

fn estimate_stats(
    dialect: Dialect,
    name: &str,
    rows: u64,
    column_count: usize,
    index_count: usize,
) -> TableStats {
    let row_width = 24 + 12 * column_count as u64;
    let table_bytes = rows.saturating_mul(row_width);
    let index_bytes = rows.saturating_mul(16 * index_count as u64);
    let fingerprint = fingerprint(name);
    let (last_vacuum, last_analyze) = if rows == 0 {
        (NEVER.into(), NEVER.into())
    } else if dialect.tracks_vacuum() {
        let vacuumed_at = 3_600 + fingerprint % (6 * 3_600);
        (
            format!("2026-10-24 {} (autovacuum)", clock(vacuumed_at)).into(),
            format!("2026-10-24 {} (autoanalyze)", clock(vacuumed_at + 3)).into(),
        )
    } else {
        (NOT_APPLICABLE.into(), NOT_APPLICABLE.into())
    };
    let scanned = rows > 0;

    TableStats {
        rows_estimate: rows,
        total_size: pretty_size(table_bytes + index_bytes).into(),
        table_size: pretty_size(table_bytes).into(),
        index_size: pretty_size(index_bytes).into(),
        toast_size: pretty_size(0).into(),
        seq_scans: if scanned { 12 + fingerprint % 2_400 } else { 0 },
        index_scans: if scanned {
            rows.saturating_mul(3) + fingerprint % 9_000
        } else {
            0
        },
        live_tuples: rows,
        dead_tuples: rows / 40,
        last_vacuum,
        last_analyze,
    }
}

fn unknown(connection: ConnectionId, name: &str) -> TableStructure {
    TableStructure {
        connection,
        schema: "public".into(),
        name: name.into(),
        kind: TableKind::Table,
        owner: NOT_APPLICABLE.into(),
        comment: None,
        columns: Vec::new(),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        constraints: Vec::new(),
        triggers: Vec::new(),
        stats: estimate_stats(Dialect::Postgres, name, 0, 0, 0),
        ddl: format!("-- No structure is available for {name}").into(),
    }
}

const fn table_kind(kind: ObjectKind) -> TableKind {
    match kind {
        ObjectKind::View => TableKind::View,
        ObjectKind::MaterializedView => TableKind::MaterializedView,
        _ => TableKind::Table,
    }
}

fn parse_rows(detail: Option<&str>) -> u64 {
    let Some(token) = detail.and_then(|detail| detail.split_whitespace().next()) else {
        return 0;
    };
    let (digits, scale) = if let Some(digits) = token.strip_suffix('k') {
        (digits, 1e3)
    } else if let Some(digits) = token.strip_suffix('M') {
        (digits, 1e6)
    } else if let Some(digits) = token.strip_suffix('B') {
        (digits, 1e9)
    } else {
        (token, 1.0)
    };
    digits
        .parse::<f64>()
        .map_or(0, |value| (value * scale).round() as u64)
}

fn pretty_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    const THRESHOLD: f64 = 10.0 * 1024.0;
    if bytes < 10 * 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= THRESHOLD && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.0} {}", UNITS[unit])
}

fn clock(seconds_of_day: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds_of_day / 3_600,
        seconds_of_day % 3_600 / 60,
        seconds_of_day % 60
    )
}

fn fingerprint(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}
