use std::{
    fmt::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use domain::{ColumnType, ResultSet, Value};

use crate::{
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
    Lt,
}

impl Cmp {
    fn number(self, value: f64, target: f64) -> bool {
        let equal = (value - target).abs() < NUMERIC_EPSILON;
        match self {
            Cmp::Eq => equal,
            Cmp::Ne => !equal,
            Cmp::Gt => value > target && !equal,
            Cmp::Lt => value < target && !equal,
        }
    }

    fn text(self, value: &str, target: &str) -> bool {
        match self {
            Cmp::Eq => value == target,
            Cmp::Ne => value != target,
            Cmp::Gt => value > target,
            Cmp::Lt => value < target,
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
    if lower.contains('%') {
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

fn test_for(chip: &FilterChip, ty: ColumnType) -> Test {
    let value = chip.text();
    let cmp = match chip.op {
        FilterOp::IsNull => return Test::Null,
        FilterOp::IsNotNull => return Test::NotNull,
        FilterOp::Like => return Test::Like(like_pattern(value)),
        FilterOp::Eq => Cmp::Eq,
        FilterOp::Ne => Cmp::Ne,
        FilterOp::Gt => Cmp::Gt,
        FilterOp::Lt => Cmp::Lt,
    };
    match value.trim().parse::<f64>() {
        Ok(number) if ty.is_numeric() => Test::Number(cmp, number),
        _ if ty == ColumnType::Boolean => Test::Text(cmp, value.trim().to_ascii_lowercase()),
        _ => Test::Text(cmp, value.to_owned()),
    }
}

pub(crate) fn compile(result: &dyn ResultSet, chips: &[FilterChip]) -> Vec<Predicate> {
    let columns = result.columns();
    chips
        .iter()
        .filter_map(|chip| {
            let column = columns.get(chip.column)?;
            Some(Predicate {
                column: chip.column,
                test: test_for(chip, column.ty),
            })
        })
        .collect()
}

pub(crate) fn run(
    result: &dyn ResultSet,
    predicates: &[Predicate],
    cancel: &AtomicBool,
) -> Option<Arc<[u32]>> {
    let mut scratch = Scratch::default();
    let mut rows = Vec::new();
    for row in 0..result.row_count() {
        if row % CANCEL_STRIDE == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let keep = predicates
            .iter()
            .all(|predicate| predicate.matches(&result.value(row, predicate.column), &mut scratch));
        if keep {
            rows.push(row as u32);
        }
    }
    Some(rows.into())
}
