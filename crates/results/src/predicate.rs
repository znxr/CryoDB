use std::{
    borrow::Cow,
    cmp::Ordering as CmpOrdering,
    fmt::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use domain::{ColumnType, ResultSet, Value};

use crate::{
    columns::SortDirection,
    filters::{FilterChip, FilterOp},
    format,
};

const CANCEL_STRIDE: usize = 4096;
const NUMERIC_EPSILON: f64 = 0.005;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cmp {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
}

impl Cmp {
    fn number(self, value: f64, target: f64) -> bool {
        let equal = (value - target).abs() < NUMERIC_EPSILON;
        match self {
            Cmp::Eq => equal,
            Cmp::Ne => !equal,
            Cmp::Gt => value > target && !equal,
            Cmp::Ge => value > target || equal,
            Cmp::Lt => value < target && !equal,
            Cmp::Le => value < target || equal,
        }
    }

    fn text(self, value: &str, target: &str) -> bool {
        match self {
            Cmp::Eq => value == target,
            Cmp::Ne => value != target,
            Cmp::Gt => value > target,
            Cmp::Ge => value >= target,
            Cmp::Lt => value < target,
            Cmp::Le => value <= target,
        }
    }
}

#[derive(Clone, Debug)]
enum Test {
    Null,
    NotNull,
    Number(Cmp, f64),
    Text(Cmp, String),
    Like(Vec<char>),
}

#[derive(Clone, Debug)]
pub(crate) struct Predicate {
    column: usize,
    test: Test,
}

#[derive(Default)]
struct Scratch {
    text: String,
    chars: Vec<char>,
}

fn text_of<'a>(value: &'a Value, buf: &'a mut String) -> &'a str {
    buf.clear();
    match value {
        Value::Text(text) => return text,
        Value::Null => {}
        Value::Bool(value) => {
            let _ = write!(buf, "{value}");
        }
        Value::Int(value) => {
            let _ = write!(buf, "{value}");
        }
        Value::Float(value) => {
            let _ = write!(buf, "{value:.2}");
        }
    }
    buf
}

fn like(text: &[char], pattern: &[char]) -> bool {
    let (mut t, mut p) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('%') => {
                star = Some((p, t));
                p += 1;
            }
            Some(ch) if *ch == '_' || *ch == text[t] => {
                t += 1;
                p += 1;
            }
            _ => match star {
                Some((star_p, star_t)) => {
                    p = star_p + 1;
                    t = star_t + 1;
                    star = Some((star_p, star_t + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|ch| *ch == '%')
}

fn like_pattern(value: &str) -> Vec<char> {
    let lower = value.to_lowercase();
    if lower.contains('%') || lower.contains('_') {
        lower.chars().collect()
    } else {
        format!("%{lower}%").chars().collect()
    }
}

impl Predicate {
    fn matches(&self, value: &Value, scratch: &mut Scratch) -> bool {
        let Scratch { text, chars } = scratch;
        match (&self.test, value) {
            (Test::Null, value) => matches!(value, Value::Null),
            (Test::NotNull, value) => !matches!(value, Value::Null),
            (_, Value::Null) => false,
            (Test::Number(cmp, target), value) => {
                format::numeric(value).is_some_and(|value| cmp.number(value, *target))
            }
            (Test::Text(cmp, target), value) => cmp.text(text_of(value, text), target),
            (Test::Like(pattern), value) => {
                let value = text_of(value, text);
                chars.clear();
                chars.extend(value.chars().flat_map(char::to_lowercase));
                like(chars, pattern)
            }
        }
    }
}

fn test_for(chip: &FilterChip, ty: ColumnType) -> Option<Test> {
    let value = chip.text();
    let cmp = match chip.op {
        FilterOp::Sql => return None,
        FilterOp::IsNull => return Some(Test::Null),
        FilterOp::IsNotNull => return Some(Test::NotNull),
        _ if value.is_empty() => return None,
        FilterOp::Like => return Some(Test::Like(like_pattern(value))),
        FilterOp::StartsWith => {
            return Some(Test::Like(
                format!("{}%", value.to_lowercase()).chars().collect(),
            ));
        }
        FilterOp::EndsWith => {
            return Some(Test::Like(
                format!("%{}", value.to_lowercase()).chars().collect(),
            ));
        }
        FilterOp::Eq => Cmp::Eq,
        FilterOp::Ne => Cmp::Ne,
        FilterOp::Gt => Cmp::Gt,
        FilterOp::Ge => Cmp::Ge,
        FilterOp::Lt => Cmp::Lt,
        FilterOp::Le => Cmp::Le,
    };
    Some(match value.trim().parse::<f64>() {
        Ok(number) if ty.is_numeric() => Test::Number(cmp, number),
        _ if ty == ColumnType::Boolean => Test::Text(cmp, value.trim().to_ascii_lowercase()),
        _ => Test::Text(cmp, value.to_owned()),
    })
}

pub(crate) fn compile(result: &dyn ResultSet, chips: &[FilterChip]) -> Vec<Predicate> {
    let columns = result.columns();
    chips
        .iter()
        .filter_map(|chip| {
            let column = columns.get(chip.column)?;
            Some(Predicate {
                column: chip.column,
                test: test_for(chip, column.ty)?,
            })
        })
        .collect()
}

#[derive(PartialEq, PartialOrd)]
enum SortKey {
    Bool(bool),
    Number(f64),
    Text(Cow<'static, str>),
}

fn sort_key(value: Value) -> Option<SortKey> {
    match value {
        Value::Null => None,
        Value::Bool(value) => Some(SortKey::Bool(value)),
        Value::Int(value) => Some(SortKey::Number(value as f64)),
        Value::Float(value) => Some(SortKey::Number(value)),
        Value::Text(text) => Some(SortKey::Text(text)),
    }
}

fn compare_keys(a: &Option<SortKey>, b: &Option<SortKey>) -> CmpOrdering {
    match (a, b) {
        (None, None) => CmpOrdering::Equal,
        (None, Some(_)) => CmpOrdering::Greater,
        (Some(_), None) => CmpOrdering::Less,
        (Some(a), Some(b)) => a.partial_cmp(b).unwrap_or(CmpOrdering::Equal),
    }
}

fn sort_rows(
    result: &dyn ResultSet,
    rows: Vec<u32>,
    (column, direction): (usize, SortDirection),
    cancel: &AtomicBool,
) -> Option<Vec<u32>> {
    let mut keyed = Vec::with_capacity(rows.len());
    for (ix, row) in rows.into_iter().enumerate() {
        if ix % CANCEL_STRIDE == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        keyed.push((sort_key(result.value(row as usize, column)), row));
    }
    keyed.sort_by(|a, b| {
        let ordering = compare_keys(&a.0, &b.0);
        match direction {
            SortDirection::Ascending => ordering,
            SortDirection::Descending => ordering.reverse(),
        }
    });
    Some(keyed.into_iter().map(|(_, row)| row).collect())
}

pub(crate) fn run(
    result: &dyn ResultSet,
    predicates: &[Predicate],
    match_any: bool,
    sort: Option<(usize, SortDirection)>,
    cancel: &AtomicBool,
) -> Option<Arc<[u32]>> {
    let mut scratch = Scratch::default();
    let mut rows = Vec::new();
    for row in 0..result.row_count() {
        if row % CANCEL_STRIDE == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let mut test = |predicate: &Predicate| {
            predicate.matches(&result.value(row, predicate.column), &mut scratch)
        };
        let keep = predicates.is_empty()
            || if match_any {
                predicates.iter().any(&mut test)
            } else {
                predicates.iter().all(&mut test)
            };
        if keep {
            rows.push(row as u32);
        }
    }
    let rows = match sort {
        Some(sort) => sort_rows(result, rows, sort, cancel)?,
        None => rows,
    };
    Some(rows.into())
}
