use domain::{Column, ColumnType, Value};
use gpui::{Pixels, SharedString, px};

pub(crate) const MONO_TEXT_SIZE: Pixels = px(12.5);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CellTone {
    Null,
    Number,
    Text,
    Muted,
    Json,
    BoolTrue,
    BoolFalse,
    Badge,
}

pub(crate) struct Cell {
    pub text: SharedString,
    pub tone: CellTone,
    pub align_right: bool,
}

pub(crate) fn cell(column: &Column, value: Value) -> Cell {
    let align_right = column.ty.is_numeric();
    let (text, tone): (SharedString, CellTone) = match value {
        Value::Null => ("NULL".into(), CellTone::Null),
        Value::Bool(true) => ("true".into(), CellTone::BoolTrue),
        Value::Bool(false) => ("false".into(), CellTone::BoolFalse),
        Value::Int(value) => (value.to_string().into(), CellTone::Number),
        Value::Float(value) => (format!("{value:.2}").into(), CellTone::Number),
        Value::Text(text) => {
            let tone = match column.ty {
                ColumnType::Json => CellTone::Json,
                ColumnType::Enum => CellTone::Badge,
                ColumnType::Timestamp | ColumnType::Uuid => CellTone::Muted,
                _ => CellTone::Text,
            };
            (SharedString::from(text), tone)
        }
    };
    Cell {
        text,
        tone,
        align_right,
    }
}

pub(crate) fn plain(value: Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(value) => Some(value.to_string()),
        Value::Int(value) => Some(value.to_string()),
        Value::Float(value) => Some(format!("{value:.2}")),
        Value::Text(text) => Some(text.into_owned()),
    }
}

pub(crate) fn numeric(value: &Value) -> Option<f64> {
    match value {
        Value::Int(value) => Some(*value as f64),
        Value::Float(value) => Some(*value),
        _ => None,
    }
}

pub(crate) fn column_width(column: &Column) -> Pixels {
    let base: usize = match column.ty {
        ColumnType::Integer => 104,
        ColumnType::BigInt => 112,
        ColumnType::Decimal => 116,
        ColumnType::Text => 232,
        ColumnType::Uuid => 312,
        ColumnType::Boolean => 92,
        ColumnType::Timestamp => 188,
        ColumnType::Json => 300,
        ColumnType::Enum => 128,
    };
    let by_header = (column.name.len() + column.type_label().len()) * 7 + 76;
    px(base.max(by_header) as f32)
}

fn group(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn thousands(value: usize) -> String {
    group(&value.to_string())
}

pub(crate) fn number(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let sign = if value < 0.0 { "-" } else { "" };
    let text = format!("{:.2}", value.abs());
    let (int, frac) = text.split_once('.').unwrap_or((text.as_str(), "00"));
    if frac == "00" {
        format!("{sign}{}", group(int))
    } else {
        format!("{sign}{}.{frac}", group(int))
    }
}
