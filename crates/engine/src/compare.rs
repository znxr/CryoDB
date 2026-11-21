use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use domain::{ColumnDefinition, DriverKind, ResultSet, Value};

use crate::{
    edits::value_literal,
    sql_text::{qualified_ident, quote_ident},
};

pub const DETAIL_ROWS: usize = 1_000;
const CANCEL_STRIDE: usize = 4_096;
const KEY_SEPARATOR: char = '\u{1f}';

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SchemaDiff {
    pub column: Arc<str>,
    pub source: Option<String>,
    pub target: Option<String>,
}

fn canonical_type(data_type: &str) -> String {
    let lower = data_type.trim().to_ascii_lowercase();
    let base = lower
        .split('(')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    let sized = lower.contains('(');
    let family = match base.as_str() {
        "text" | "string" | "clob" | "longtext" | "mediumtext" | "ntext" => "text",
        "varchar" | "character varying" | "nvarchar" | "varchar2" | "nvarchar2" if !sized => "text",
        "real" | "double" | "double precision" | "float" | "float8" | "binary_double"
        | "float64" => "float",
        "integer" | "int" | "int4" | "int32" | "mediumint" => "int",
        "bigint" | "int8" | "int64" => "bigint",
        "smallint" | "int2" | "int16" => "smallint",
        "boolean" | "bool" | "bit" => "bool",
        "timestamp without time zone" | "timestamp" | "datetime" | "datetime2" => "timestamp",
        "timestamp with time zone" | "timestamptz" => "timestamptz",
        "numeric" | "decimal" | "number" if !sized => "numeric",
        _ => return lower.replace(' ', ""),
    };
    family.to_string()
}

fn same_type(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || canonical_type(a) == canonical_type(b)
}

pub fn schema_diff(source: &[ColumnDefinition], target: &[ColumnDefinition]) -> Vec<SchemaDiff> {
    let shape = |column: &ColumnDefinition| {
        format!(
            "{}{}",
            column.data_type,
            if column.nullable { "" } else { " NOT NULL" }
        )
    };
    let mut diffs = Vec::new();
    for column in source {
        let other = target
            .iter()
            .find(|other| other.name.eq_ignore_ascii_case(&column.name));
        match other {
            None => diffs.push(SchemaDiff {
                column: column.name.clone(),
                source: Some(shape(column)),
                target: None,
            }),
            Some(other)
                if !same_type(&other.data_type, &column.data_type)
                    || other.nullable != column.nullable =>
            {
                diffs.push(SchemaDiff {
                    column: column.name.clone(),
                    source: Some(shape(column)),
                    target: Some(shape(other)),
                })
            }
            Some(_) => {}
        }
    }
    for column in target {
        if !source
            .iter()
            .any(|other| other.name.eq_ignore_ascii_case(&column.name))
        {
            diffs.push(SchemaDiff {
                column: column.name.clone(),
                source: None,
                target: Some(shape(column)),
            });
        }
    }
    diffs
}

#[derive(Clone, Debug)]
pub struct ChangedRow {
    pub source: usize,
    pub target: usize,
    pub columns: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct DataDiff {
    pub columns: Vec<(usize, usize)>,
    pub key: Vec<usize>,
    pub keyed: bool,
    pub changed: Vec<ChangedRow>,
    pub only_source: Vec<usize>,
    pub only_target: Vec<usize>,
    pub changed_total: usize,
    pub only_source_total: usize,
    pub only_target_total: usize,
    pub identical: usize,
}

impl DataDiff {
    pub fn is_identical(&self) -> bool {
        self.changed_total == 0 && self.only_source_total == 0 && self.only_target_total == 0
    }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Int(int) => Some(*int as f64),
        Value::Float(float) => Some(*float),
        Value::Bool(flag) => Some(f64::from(u8::from(*flag))),
        Value::Text(text) => text.trim().parse().ok(),
        Value::Null => None,
    }
}

pub fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Null, _) | (_, Value::Null) => false,
        (Value::Text(a), Value::Text(b)) => a == b,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::Bool(flag), Value::Text(text)) | (Value::Text(text), Value::Bool(flag)) => {
            let text = text.trim().to_ascii_lowercase();
            match text.as_str() {
                "t" | "true" | "1" | "yes" => *flag,
                "f" | "false" | "0" | "no" => !*flag,
                _ => false,
            }
        }
        _ => match (number(a), number(b)) {
            (Some(a), Some(b)) => a == b || (a - b).abs() <= f64::EPSILON * a.abs().max(b.abs()),
            _ => false,
        },
    }
}

fn key_text(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push('\u{0}'),
        Value::Bool(flag) => out.push(if *flag { '1' } else { '0' }),
        Value::Int(int) => out.push_str(&int.to_string()),
        Value::Float(float) if float.fract() == 0.0 && float.abs() < 9.0e15 => {
            out.push_str(&(*float as i64).to_string())
        }
        Value::Float(float) => out.push_str(&float.to_string()),
        Value::Text(text) => match text.trim().parse::<i64>() {
            Ok(int) if text.trim() == int.to_string() => out.push_str(&int.to_string()),
            _ => out.push_str(text),
        },
    }
}

fn row_key(result: &dyn ResultSet, row: usize, columns: &[usize]) -> String {
    let mut key = String::new();
    for (ix, column) in columns.iter().enumerate() {
        if ix > 0 {
            key.push(KEY_SEPARATOR);
        }
        key_text(&result.value(row, *column), &mut key);
    }
    key
}

pub fn common_columns(source: &dyn ResultSet, target: &dyn ResultSet) -> Vec<(usize, usize)> {
    source
        .columns()
        .iter()
        .enumerate()
        .filter_map(|(ix, column)| {
            target
                .columns()
                .iter()
                .position(|other| other.name.eq_ignore_ascii_case(&column.name))
                .map(|other| (ix, other))
        })
        .collect()
}

pub fn data_diff(
    source: &dyn ResultSet,
    target: &dyn ResultSet,
    key_names: &[Arc<str>],
    cancel: &AtomicBool,
) -> Option<DataDiff> {
    let columns = common_columns(source, target);
    let key: Vec<usize> = key_names
        .iter()
        .filter_map(|name| {
            columns
                .iter()
                .position(|(ix, _)| source.columns()[*ix].name.eq_ignore_ascii_case(name))
        })
        .collect();
    let keyed = !key.is_empty() && key.len() == key_names.len();
    let key = if keyed {
        key
    } else {
        (0..columns.len()).collect()
    };
    let source_key: Vec<usize> = key.iter().map(|ix| columns[*ix].0).collect();
    let target_key: Vec<usize> = key.iter().map(|ix| columns[*ix].1).collect();

    let mut index: HashMap<String, Vec<usize>> = HashMap::with_capacity(target.row_count());
    for row in 0..target.row_count() {
        if row % CANCEL_STRIDE == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        index
            .entry(row_key(target, row, &target_key))
            .or_default()
            .push(row);
    }
    let mut matched = vec![false; target.row_count()];
    let mut diff = DataDiff {
        columns: columns.clone(),
        key,
        keyed,
        ..DataDiff::default()
    };
    for row in 0..source.row_count() {
        if row % CANCEL_STRIDE == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let found = index
            .get_mut(&row_key(source, row, &source_key))
            .and_then(|rows| (!rows.is_empty()).then(|| rows.remove(0)));
        let Some(other) = found else {
            diff.only_source_total += 1;
            if diff.only_source.len() < DETAIL_ROWS {
                diff.only_source.push(row);
            }
            continue;
        };
        matched[other] = true;
        let changed: Vec<usize> = columns
            .iter()
            .enumerate()
            .filter(|(_, (a, b))| !same_value(&source.value(row, *a), &target.value(other, *b)))
            .map(|(ix, _)| ix)
            .collect();
        if changed.is_empty() {
            diff.identical += 1;
        } else {
            diff.changed_total += 1;
            if diff.changed.len() < DETAIL_ROWS {
                diff.changed.push(ChangedRow {
                    source: row,
                    target: other,
                    columns: changed,
                });
            }
        }
    }
    for (row, seen) in matched.iter().enumerate() {
        if !seen {
            diff.only_target_total += 1;
            if diff.only_target.len() < DETAIL_ROWS {
                diff.only_target.push(row);
            }
        }
    }
    Some(diff)
}

pub struct SyncTarget<'a> {
    pub driver: DriverKind,
    pub schema: &'a str,
    pub table: &'a str,
}

pub fn sync_sql(
    diff: &DataDiff,
    source: &dyn ResultSet,
    target: &dyn ResultSet,
    into: &SyncTarget,
) -> Vec<String> {
    let table = qualified_ident(into.driver, into.schema, into.table);
    let target_name =
        |ix: usize| quote_ident(into.driver, &target.columns()[diff.columns[ix].1].name);
    let source_value = |row: usize, ix: usize| source.value(row, diff.columns[ix].0);
    let target_value = |row: usize, ix: usize| target.value(row, diff.columns[ix].1);
    let condition = |values: &dyn Fn(usize) -> Value| {
        diff.key
            .iter()
            .map(|ix| match values(*ix) {
                Value::Null => format!("{} IS NULL", target_name(*ix)),
                value => format!(
                    "{} = {}",
                    target_name(*ix),
                    value_literal(into.driver, &value)
                ),
            })
            .collect::<Vec<_>>()
            .join(" AND ")
    };
    let mut statements = Vec::new();
    let names = (0..diff.columns.len())
        .map(target_name)
        .collect::<Vec<_>>()
        .join(", ");
    for row in &diff.only_source {
        let values = (0..diff.columns.len())
            .map(|ix| value_literal(into.driver, &source_value(*row, ix)))
            .collect::<Vec<_>>()
            .join(", ");
        statements.push(format!("INSERT INTO {table} ({names}) VALUES ({values});"));
    }
    if diff.keyed {
        for change in &diff.changed {
            let sets = change
                .columns
                .iter()
                .filter(|ix| !diff.key.contains(ix))
                .map(|ix| {
                    format!(
                        "{} = {}",
                        target_name(*ix),
                        value_literal(into.driver, &source_value(change.source, *ix))
                    )
                })
                .collect::<Vec<_>>();
            if sets.is_empty() {
                continue;
            }
            statements.push(format!(
                "UPDATE {table} SET {} WHERE {};",
                sets.join(", "),
                condition(&|ix| target_value(change.target, ix))
            ));
        }
    }
    for row in &diff.only_target {
        statements.push(format!(
            "DELETE FROM {table} WHERE {};",
            condition(&|ix| target_value(*row, ix))
        ));
    }
    statements
}

#[cfg(test)]
mod tests {
    use std::{borrow::Cow, time::Duration};

    use domain::{Column, ColumnType};

    use super::*;

    struct Rows {
        columns: Vec<Column>,
        rows: Vec<Vec<Value>>,
    }

    impl ResultSet for Rows {
        fn columns(&self) -> &[Column] {
            &self.columns
        }
        fn row_count(&self) -> usize {
            self.rows.len()
        }
        fn value(&self, row: usize, column: usize) -> Value {
            self.rows[row][column].clone()
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn statement(&self) -> &str {
            ""
        }
    }

    fn column(name: &str) -> Column {
        Column {
            name: Arc::from(name),
            ty: ColumnType::Text,
            primary_key: false,
            nullable: true,
            source_type: None,
        }
    }

    fn text(value: &str) -> Value {
        Value::Text(Cow::Owned(value.to_string()))
    }

    fn sample() -> (Rows, Rows) {
        let source = Rows {
            columns: vec![column("id"), column("name"), column("active")],
            rows: vec![
                vec![Value::Int(1), text("Ann"), Value::Bool(true)],
                vec![Value::Int(2), text("Bob"), Value::Bool(false)],
                vec![Value::Int(3), text("Cid"), Value::Bool(true)],
            ],
        };
        let target = Rows {
            columns: vec![column("ID"), column("active"), column("name")],
            rows: vec![
                vec![text("1"), Value::Int(1), text("Ann")],
                vec![Value::Int(2), Value::Int(0), text("Bobby")],
                vec![Value::Int(4), Value::Int(1), text("Dee")],
            ],
        };
        (source, target)
    }

    #[test]
    fn keyed_diff_matches_across_types_and_order() {
        let (source, target) = sample();
        let diff = data_diff(
            &source,
            &target,
            &[Arc::from("id")],
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(diff.keyed);
        assert_eq!(diff.identical, 1);
        assert_eq!(diff.changed_total, 1);
        assert_eq!(diff.changed[0].source, 1);
        assert_eq!(diff.changed[0].columns, vec![1]);
        assert_eq!(diff.only_source, vec![2]);
        assert_eq!(diff.only_target, vec![2]);
    }

    #[test]
    fn sync_sql_makes_target_match_source() {
        let (source, target) = sample();
        let diff = data_diff(
            &source,
            &target,
            &[Arc::from("id")],
            &AtomicBool::new(false),
        )
        .unwrap();
        let sql = sync_sql(
            &diff,
            &source,
            &target,
            &SyncTarget {
                driver: DriverKind::Postgres,
                schema: "public",
                table: "people",
            },
        );
        assert_eq!(
            sql,
            vec![
                "INSERT INTO \"public\".\"people\" (\"ID\", \"name\", \"active\") VALUES (3, 'Cid', TRUE);",
                "UPDATE \"public\".\"people\" SET \"name\" = 'Bob' WHERE \"ID\" = 2;",
                "DELETE FROM \"public\".\"people\" WHERE \"ID\" = 4;",
            ]
        );
    }

    #[test]
    fn type_synonyms_are_not_differences() {
        assert!(same_type("TEXT", "VARCHAR"));
        assert!(same_type("REAL", "DOUBLE"));
        assert!(same_type("character varying", "text"));
        assert!(!same_type("varchar(20)", "text"));
        assert!(!same_type("INTEGER", "BIGINT"));
    }

    #[test]
    fn unkeyed_diff_compares_whole_rows() {
        let (source, target) = sample();
        let diff = data_diff(&source, &target, &[], &AtomicBool::new(false)).unwrap();
        assert!(!diff.keyed);
        assert_eq!(diff.identical, 1);
        assert_eq!(diff.changed_total, 0);
        assert_eq!(diff.only_source_total, 2);
        assert_eq!(diff.only_target_total, 2);
    }
}
