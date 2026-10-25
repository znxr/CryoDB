use domain::Value;
use sqlx::{
    Column, Decode, MySql, Row, TypeInfo, ValueRef,
    mysql::{MySqlRow, types::MySqlTime},
    types::chrono::{NaiveDate, NaiveDateTime},
};

use super::{date_time, lossy, single, text, unsigned};
use crate::{format::bytes_display, params::Backend, result::ColumnInfo, types};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Decoder {
    Bool,
    Int,
    UInt,
    Float,
    Double,
    Exact,
    Text,
    Bytes,
    Bit,
    Date,
    Time,
    DateTime,
    Other,
}

pub(crate) fn decoder(type_name: &str) -> Decoder {
    let base = types::base_name(type_name);
    let unsigned = base.ends_with("UNSIGNED");
    match base.split_whitespace().next().unwrap_or("") {
        "BOOLEAN" | "BOOL" => Decoder::Bool,
        "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "INTEGER" | "BIGINT" | "YEAR"
            if unsigned =>
        {
            Decoder::UInt
        }
        "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "INTEGER" | "BIGINT" | "YEAR" => {
            Decoder::Int
        }
        "FLOAT" => Decoder::Float,
        "DOUBLE" | "REAL" => Decoder::Double,
        "DECIMAL" | "NUMERIC" => Decoder::Exact,
        "CHAR" | "VARCHAR" | "TINYTEXT" | "TEXT" | "MEDIUMTEXT" | "LONGTEXT" | "ENUM" | "SET"
        | "JSON" => Decoder::Text,
        "BINARY" | "VARBINARY" | "TINYBLOB" | "BLOB" | "MEDIUMBLOB" | "LONGBLOB" | "GEOMETRY" => {
            Decoder::Bytes
        }
        "BIT" => Decoder::Bit,
        "DATE" => Decoder::Date,
        "TIME" => Decoder::Time,
        "DATETIME" | "TIMESTAMP" => Decoder::DateTime,
        _ => Decoder::Other,
    }
}

pub(crate) struct Layout {
    pub(crate) columns: Vec<ColumnInfo>,
    decoders: Vec<Decoder>,
}

impl Layout {
    pub(crate) fn of(row: &MySqlRow) -> Self {
        let mut columns = Vec::with_capacity(row.columns().len());
        let mut decoders = Vec::with_capacity(row.columns().len());
        for column in row.columns() {
            let name = column.type_info().name();
            decoders.push(decoder(name));
            columns.push(ColumnInfo {
                name: column.name().into(),
                source_type: name.into(),
                ty: types::column_type(Backend::MySql, name),
            });
        }
        Self { columns, decoders }
    }

    pub(crate) fn row(&self, row: &MySqlRow) -> Box<[Value]> {
        self.decoders
            .iter()
            .enumerate()
            .map(|(index, decoder)| cell(row, index, *decoder))
            .collect()
    }
}

fn decode<'r, T: Decode<'r, MySql>>(row: &'r MySqlRow, index: usize) -> Option<T> {
    T::decode(row.try_get_raw(index).ok()?).ok()
}

fn bits(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .take(8)
        .fold(0u64, |acc, byte| (acc << 8) | u64::from(*byte))
}

fn textual(row: &MySqlRow, index: usize) -> Option<Value> {
    decode::<&str>(row, index)
        .map(text)
        .or_else(|| decode::<&[u8]>(row, index).map(lossy))
}

fn cell(row: &MySqlRow, index: usize, decoder: Decoder) -> Value {
    match row.try_get_raw(index) {
        Ok(raw) if !raw.is_null() => {}
        _ => return Value::Null,
    }
    let decoded = match decoder {
        Decoder::Bool => decode::<i64>(row, index).map(|value| match value {
            0 | 1 => Value::Bool(value == 1),
            other => Value::Int(other),
        }),
        Decoder::Int => decode::<i64>(row, index).map(Value::Int),
        Decoder::UInt => decode::<u64>(row, index).map(unsigned),
        Decoder::Float => decode::<f32>(row, index).map(single),
        Decoder::Double => decode::<f64>(row, index).map(Value::Float),
        Decoder::Exact | Decoder::Text => textual(row, index),
        Decoder::Bytes => decode::<&[u8]>(row, index).map(|bytes| text(bytes_display(bytes))),
        Decoder::Bit => decode::<&[u8]>(row, index).map(|bytes| unsigned(bits(bytes))),
        Decoder::Date => decode::<NaiveDate>(row, index)
            .map(|date| text(date.format("%Y-%m-%d").to_string()))
            .or_else(|| textual(row, index))
            .or_else(|| Some(text("0000-00-00"))),
        Decoder::Time => decode::<MySqlTime>(row, index)
            .map(|time| text(time.to_string()))
            .or_else(|| textual(row, index)),
        Decoder::DateTime => decode::<NaiveDateTime>(row, index)
            .map(|value| text(date_time(value)))
            .or_else(|| textual(row, index))
            .or_else(|| Some(text("0000-00-00 00:00:00"))),
        Decoder::Other => decode::<i64>(row, index)
            .map(Value::Int)
            .or_else(|| decode::<f64>(row, index).map(Value::Float))
            .or_else(|| textual(row, index)),
    };
    decoded.unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_names_pick_a_decoder() {
        assert_eq!(decoder("BIGINT UNSIGNED"), Decoder::UInt);
        assert_eq!(decoder("BOOLEAN"), Decoder::Bool);
        assert_eq!(decoder("DECIMAL"), Decoder::Exact);
        assert_eq!(decoder("LONGBLOB"), Decoder::Bytes);
        assert_eq!(decoder("TIMESTAMP"), Decoder::DateTime);
        assert_eq!(decoder("JSON"), Decoder::Text);
        assert_eq!(decoder("NULL"), Decoder::Other);
    }

    #[test]
    fn bit_values_are_big_endian() {
        assert_eq!(bits(&[0b101]), 5);
        assert_eq!(bits(&[1, 0]), 256);
    }
}
