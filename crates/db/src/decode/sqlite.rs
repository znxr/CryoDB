use domain::{ColumnType, Value};
use sqlx::{Column, Decode, Row, Sqlite, TypeInfo, ValueRef, sqlite::SqliteRow};

use super::{lossy, text};
use crate::{format::bytes_display, params::Backend, result::ColumnInfo, types};

pub(crate) fn columns(row: &SqliteRow) -> Vec<ColumnInfo> {
    row.columns()
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let declared = column.type_info().name();
            let source = if declared == "NULL" {
                row.try_get_raw(index)
                    .map(|raw| raw.type_info().name().to_owned())
                    .unwrap_or_else(|_| declared.to_owned())
            } else {
                declared.to_owned()
            };
            ColumnInfo {
                name: column.name().into(),
                ty: types::column_type(Backend::Sqlite, &source),
                source_type: source.into(),
            }
        })
        .collect()
}

pub(crate) fn row(row: &SqliteRow, columns: &[ColumnInfo]) -> Box<[Value]> {
    (0..columns.len())
        .map(|index| cell(row, index, columns[index].ty))
        .collect()
}

fn decode<'r, T: Decode<'r, Sqlite>>(row: &'r SqliteRow, index: usize) -> Option<T> {
    T::decode(row.try_get_raw(index).ok()?).ok()
}

fn cell(row: &SqliteRow, index: usize, ty: ColumnType) -> Value {
    let storage = match row.try_get_raw(index) {
        Ok(raw) if !raw.is_null() => raw.type_info().name().to_owned(),
        _ => return Value::Null,
    };
    match storage.as_str() {
        "INTEGER" => match decode::<i64>(row, index) {
            Some(value) if ty == ColumnType::Boolean && (value == 0 || value == 1) => {
                Value::Bool(value == 1)
            }
            Some(value) => Value::Int(value),
            None => Value::Null,
        },
        "REAL" => decode::<f64>(row, index).map_or(Value::Null, Value::Float),
        "BLOB" => {
            decode::<&[u8]>(row, index).map_or(Value::Null, |bytes| text(bytes_display(bytes)))
        }
        _ => decode::<&str>(row, index)
            .map(text)
            .or_else(|| decode::<&[u8]>(row, index).map(lossy))
            .unwrap_or(Value::Null),
    }
}
