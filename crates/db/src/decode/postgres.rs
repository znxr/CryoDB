use std::fmt::{Display, Write};

use domain::Value;
use sqlx::{
    Column, Decode, Postgres, Row, TypeInfo, ValueRef,
    postgres::{
        PgRow, PgTypeInfo, PgTypeKind,
        types::{Oid, PgInterval, PgMoney, PgRange, PgTimeTz},
    },
    types::{
        BigDecimal, Uuid,
        chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc},
    },
};

use super::{date_time, lossy, single, text, time};
use crate::{
    format::{binary_preview, bytes_display, printable_text},
    params::Backend,
    result::ColumnInfo,
    types,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Decoder {
    Bool,
    Int2,
    Int4,
    Int8,
    Oid,
    Float4,
    Float8,
    Numeric,
    Money,
    Text,
    Json,
    Jsonb,
    Uuid,
    Bytes,
    Date,
    Time,
    TimeTz,
    Timestamp,
    TimestampTz,
    Interval,
    Range,
    Array,
    Other,
}

pub(crate) fn decoder_for(name: &str) -> Decoder {
    let upper = name.to_ascii_uppercase();
    if upper.ends_with("[]") {
        return Decoder::Array;
    }
    match upper.as_str() {
        "BOOL" => Decoder::Bool,
        "INT2" => Decoder::Int2,
        "INT4" => Decoder::Int4,
        "INT8" => Decoder::Int8,
        "OID" | "REGCLASS" | "REGTYPE" | "REGPROC" | "XID" | "CID" => Decoder::Oid,
        "FLOAT4" => Decoder::Float4,
        "FLOAT8" => Decoder::Float8,
        "NUMERIC" => Decoder::Numeric,
        "MONEY" => Decoder::Money,
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "CHAR" | "CITEXT" | "XML" | "UNKNOWN"
        | "LTREE" | "LQUERY" | "TSVECTOR" => Decoder::Text,
        "JSON" => Decoder::Json,
        "JSONB" => Decoder::Jsonb,
        "UUID" => Decoder::Uuid,
        "BYTEA" => Decoder::Bytes,
        "DATE" => Decoder::Date,
        "TIME" => Decoder::Time,
        "TIMETZ" => Decoder::TimeTz,
        "TIMESTAMP" => Decoder::Timestamp,
        "TIMESTAMPTZ" => Decoder::TimestampTz,
        "INTERVAL" => Decoder::Interval,
        "INT4RANGE" | "INT8RANGE" | "NUMRANGE" | "DATERANGE" | "TSRANGE" | "TSTZRANGE" => {
            Decoder::Range
        }
        _ => Decoder::Other,
    }
}

fn decoder(info: &PgTypeInfo) -> Decoder {
    match info.kind() {
        PgTypeKind::Enum(_) => Decoder::Text,
        PgTypeKind::Domain(inner) => decoder(inner),
        PgTypeKind::Array(_) => Decoder::Array,
        _ => decoder_for(info.name()),
    }
}

fn source_name(info: &PgTypeInfo) -> String {
    match info.kind() {
        PgTypeKind::Domain(inner) => source_name(inner),
        _ => info.name().to_owned(),
    }
}

pub(crate) struct Layout {
    pub(crate) columns: Vec<ColumnInfo>,
    decoders: Vec<Decoder>,
    type_names: Vec<String>,
}

impl Layout {
    pub(crate) fn of(row: &PgRow) -> Self {
        let mut columns = Vec::with_capacity(row.columns().len());
        let mut decoders = Vec::with_capacity(row.columns().len());
        let mut type_names = Vec::with_capacity(row.columns().len());
        for column in row.columns() {
            let info = column.type_info();
            let decoder = decoder(info);
            let source = source_name(info);
            let mut ty = types::column_type(Backend::Postgres, &source);
            if matches!(info.kind(), PgTypeKind::Enum(_)) {
                ty = domain::ColumnType::Enum;
            }
            decoders.push(decoder);
            type_names.push(info.name().to_ascii_uppercase());
            columns.push(ColumnInfo {
                name: column.name().into(),
                source_type: info.name().into(),
                ty,
            });
        }
        Self {
            columns,
            decoders,
            type_names,
        }
    }

    pub(crate) fn row(&self, row: &PgRow) -> Box<[Value]> {
        self.decoders
            .iter()
            .enumerate()
            .map(|(index, decoder)| cell(row, index, *decoder, &self.type_names[index]))
            .collect()
    }
}

fn decode<'r, T: Decode<'r, Postgres>>(row: &'r PgRow, index: usize) -> Option<T> {
    T::decode(row.try_get_raw(index).ok()?).ok()
}

fn raw_bytes(row: &PgRow, index: usize) -> Option<&[u8]> {
    row.try_get_raw(index).ok()?.as_bytes().ok()
}

fn display<T: Display>(value: T) -> Value {
    text(value.to_string())
}

fn cell(row: &PgRow, index: usize, decoder: Decoder, type_name: &str) -> Value {
    match row.try_get_raw(index) {
        Ok(raw) if !raw.is_null() => {}
        _ => return Value::Null,
    }
    let decoded = match decoder {
        Decoder::Bool => decode::<bool>(row, index).map(Value::Bool),
        Decoder::Int2 => decode::<i16>(row, index).map(|value| Value::Int(value.into())),
        Decoder::Int4 => decode::<i32>(row, index).map(|value| Value::Int(value.into())),
        Decoder::Int8 => decode::<i64>(row, index).map(Value::Int),
        Decoder::Oid => decode::<Oid>(row, index).map(|value| Value::Int(value.0.into())),
        Decoder::Float4 => decode::<f32>(row, index).map(single),
        Decoder::Float8 => decode::<f64>(row, index).map(Value::Float),
        Decoder::Numeric => numeric(row, index),
        Decoder::Money => {
            decode::<PgMoney>(row, index).map(|value| display(value.to_bigdecimal(2)))
        }
        Decoder::Text | Decoder::Json => raw_bytes(row, index).map(lossy),
        Decoder::Jsonb => {
            raw_bytes(row, index).map(|bytes| lossy(bytes.get(1..).unwrap_or_default()))
        }
        Decoder::Uuid => decode::<Uuid>(row, index).map(|value| display(value.hyphenated())),
        Decoder::Bytes => raw_bytes(row, index).map(|bytes| text(bytes_display(bytes))),
        Decoder::Date => {
            decode::<NaiveDate>(row, index).map(|value| display(value.format("%Y-%m-%d")))
        }
        Decoder::Time => decode::<NaiveTime>(row, index).map(|value| text(time(value))),
        Decoder::TimeTz => decode::<PgTimeTz>(row, index)
            .map(|value| text(format!("{}{}", time(value.time), value.offset))),
        Decoder::Timestamp => {
            decode::<NaiveDateTime>(row, index).map(|value| text(date_time(value)))
        }
        Decoder::TimestampTz => decode::<DateTime<Utc>>(row, index)
            .map(|value| text(format!("{}+00", date_time(value.naive_utc())))),
        Decoder::Interval => decode::<PgInterval>(row, index).map(|value| text(interval(value))),
        Decoder::Range => range(row, index, type_name),
        Decoder::Array => array(row, index, type_name),
        Decoder::Other => None,
    };
    decoded
        .or_else(|| raw_fallback(row, index, type_name))
        .unwrap_or_else(|| {
            raw_bytes(row, index).map_or(Value::Null, |bytes| text(binary_preview(bytes)))
        })
}

fn numeric(row: &PgRow, index: usize) -> Option<Value> {
    let value = decode::<BigDecimal>(row, index)?;
    let scale = raw_bytes(row, index)
        .and_then(|bytes| bytes.get(6..8))
        .and_then(|bytes| <[u8; 2]>::try_from(bytes).ok())
        .map(i16::from_be_bytes);
    Some(display(scale.map_or(value.clone(), |scale| {
        value.with_scale(scale.into())
    })))
}

fn range(row: &PgRow, index: usize, type_name: &str) -> Option<Value> {
    match type_name {
        "INT4RANGE" => decode::<PgRange<i32>>(row, index).map(display),
        "INT8RANGE" => decode::<PgRange<i64>>(row, index).map(display),
        "NUMRANGE" => decode::<PgRange<BigDecimal>>(row, index).map(display),
        "DATERANGE" => decode::<PgRange<NaiveDate>>(row, index).map(display),
        "TSRANGE" => decode::<PgRange<NaiveDateTime>>(row, index).map(display),
        "TSTZRANGE" => decode::<PgRange<DateTime<Utc>>>(row, index).map(display),
        _ => None,
    }
}

fn quote_element(value: &str) -> String {
    let needs_quotes = value.is_empty()
        || value.eq_ignore_ascii_case("null")
        || value
            .chars()
            .any(|c| matches!(c, ',' | '{' | '}' | '"' | '\\') || c.is_whitespace());
    if needs_quotes {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_owned()
    }
}

pub(crate) fn array_literal<T>(items: Vec<Option<T>>, render: impl Fn(T) -> String) -> String {
    let mut output = String::from("{");
    for (position, item) in items.into_iter().enumerate() {
        if position > 0 {
            output.push(',');
        }
        match item {
            Some(item) => output.push_str(&render(item)),
            None => output.push_str("NULL"),
        }
    }
    output.push('}');
    output
}

fn listed<'r, T: Decode<'r, Postgres>>(
    row: &'r PgRow,
    index: usize,
    render: impl Fn(T) -> String,
) -> Option<String>
where
    Vec<Option<T>>: Decode<'r, Postgres>,
{
    decode::<Vec<Option<T>>>(row, index).map(|items| array_literal(items, render))
}

fn array(row: &PgRow, index: usize, type_name: &str) -> Option<Value> {
    let element = type_name.strip_suffix("[]").unwrap_or(type_name);
    let plain = |value: &dyn Display| value.to_string();
    let rendered = match element {
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "CITEXT" | "CHAR" => {
            listed::<String>(row, index, |item| quote_element(&item))
        }
        "INT8" => listed::<i64>(row, index, |item| plain(&item)),
        "INT4" => listed::<i32>(row, index, |item| plain(&item)),
        "INT2" => listed::<i16>(row, index, |item| plain(&item)),
        "FLOAT8" => listed::<f64>(row, index, |item| plain(&item)),
        "FLOAT4" => listed::<f32>(row, index, |item| plain(&item)),
        "BOOL" => listed::<bool>(row, index, |item| {
            String::from(if item { "t" } else { "f" })
        }),
        "NUMERIC" => listed::<BigDecimal>(row, index, |item| plain(&item)),
        "UUID" => listed::<Uuid>(row, index, |item| item.hyphenated().to_string()),
        "DATE" => listed::<NaiveDate>(row, index, |item| item.to_string()),
        "TIMESTAMP" => listed::<NaiveDateTime>(row, index, |item| quote_element(&date_time(item))),
        "TIMESTAMPTZ" => listed::<DateTime<Utc>>(row, index, |item| {
            quote_element(&format!("{}+00", date_time(item.naive_utc())))
        }),
        "JSON" | "JSONB" => {
            listed::<sqlx::types::JsonValue>(row, index, |item| quote_element(&item.to_string()))
        }
        _ => None,
    };
    rendered.map(text)
}

pub(crate) fn interval(value: PgInterval) -> String {
    let unit = |amount: i64, name: &str| {
        format!(
            "{amount} {name}{}",
            if amount.abs() == 1 { "" } else { "s" }
        )
    };
    let mut parts = Vec::new();
    let (years, months) = (value.months / 12, value.months % 12);
    if years != 0 {
        parts.push(unit(years.into(), "year"));
    }
    if months != 0 {
        parts.push(unit(months.into(), "mon"));
    }
    if value.days != 0 {
        parts.push(unit(value.days.into(), "day"));
    }
    if value.microseconds != 0 || parts.is_empty() {
        let sign = if value.microseconds < 0 { "-" } else { "" };
        let micros = value.microseconds.unsigned_abs();
        let seconds = micros / 1_000_000;
        let mut clock = format!(
            "{sign}{:02}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        );
        let fraction = micros % 1_000_000;
        if fraction != 0 {
            clock.push_str(format!(".{fraction:06}").trim_end_matches('0'));
        }
        parts.push(clock);
    }
    parts.join(" ")
}

fn raw_fallback(row: &PgRow, index: usize, type_name: &str) -> Option<Value> {
    let bytes = raw_bytes(row, index)?;
    let rendered = match type_name {
        "NUMERIC" => match bytes.get(4..6)? {
            [0xC0, 0] => String::from("NaN"),
            [0xD0, 0] => String::from("Infinity"),
            [0xF0, 0] => String::from("-Infinity"),
            _ => return None,
        },
        "TIMESTAMP" | "TIMESTAMPTZ" => infinity(
            i64::from_be_bytes(bytes.try_into().ok()?),
            i64::MAX,
            i64::MIN,
        )?,
        "DATE" => infinity(
            i32::from_be_bytes(bytes.try_into().ok()?),
            i32::MAX,
            i32::MIN,
        )?,
        "INET" | "CIDR" => inet(bytes)?,
        "MACADDR" => bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(":"),
        "BIT" | "VARBIT" => bit_string(bytes)?,
        "VECTOR" => vector(bytes)?,
        _ => printable_text(bytes)?.to_owned(),
    };
    Some(text(rendered))
}

fn infinity<T: PartialEq>(value: T, max: T, min: T) -> Option<String> {
    if value == max {
        Some(String::from("infinity"))
    } else if value == min {
        Some(String::from("-infinity"))
    } else {
        None
    }
}

pub(crate) fn inet(bytes: &[u8]) -> Option<String> {
    let (bits, is_cidr, address) = (*bytes.get(1)?, *bytes.get(2)?, bytes.get(4..)?);
    let address = match address.len() {
        4 => std::net::IpAddr::from(<[u8; 4]>::try_from(address).ok()?),
        16 => std::net::IpAddr::from(<[u8; 16]>::try_from(address).ok()?),
        _ => return None,
    };
    let max_bits = if address.is_ipv4() { 32 } else { 128 };
    Some(if is_cidr == 0 && bits == max_bits {
        address.to_string()
    } else {
        format!("{address}/{bits}")
    })
}

pub(crate) fn bit_string(bytes: &[u8]) -> Option<String> {
    let length = usize::try_from(i32::from_be_bytes(bytes.get(..4)?.try_into().ok()?)).ok()?;
    let mut bits = String::with_capacity(length + 8);
    for byte in bytes.get(4..)? {
        let _ = write!(bits, "{byte:08b}");
    }
    bits.truncate(length);
    Some(bits)
}

fn vector(bytes: &[u8]) -> Option<String> {
    let dimensions = usize::from(u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?));
    let values = bytes.get(4..4 + dimensions * 4)?;
    let rendered: Vec<String> = values
        .chunks_exact(4)
        .map(|chunk| f32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]).to_string())
        .collect();
    Some(format!("[{}]", rendered.join(",")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_names_pick_a_decoder() {
        assert_eq!(decoder_for("INT4"), Decoder::Int4);
        assert_eq!(decoder_for("TIMESTAMPTZ"), Decoder::TimestampTz);
        assert_eq!(decoder_for("TEXT[]"), Decoder::Array);
        assert_eq!(decoder_for("jsonb"), Decoder::Jsonb);
        assert_eq!(decoder_for("tstzrange"), Decoder::Range);
        assert_eq!(decoder_for("geometry"), Decoder::Other);
    }

    #[test]
    fn intervals_render_like_psql() {
        let value = PgInterval {
            months: 14,
            days: 3,
            microseconds: 3_723_500_000,
        };
        assert_eq!(interval(value), "1 year 2 mons 3 days 01:02:03.5");
        assert_eq!(
            interval(PgInterval {
                months: 0,
                days: 0,
                microseconds: 0
            }),
            "00:00:00"
        );
    }

    #[test]
    fn arrays_render_as_postgres_literals() {
        assert_eq!(
            array_literal(
                vec![Some(String::from("a b")), None, Some(String::from("c"))],
                |item| quote_element(&item)
            ),
            "{\"a b\",NULL,c}"
        );
        assert_eq!(
            array_literal(vec![Some(1), Some(2)], |item| item.to_string()),
            "{1,2}"
        );
    }

    #[test]
    fn network_and_bit_values_decode_from_binary() {
        assert_eq!(
            inet(&[2, 32, 0, 4, 10, 0, 0, 1]).as_deref(),
            Some("10.0.0.1")
        );
        assert_eq!(
            inet(&[2, 24, 1, 4, 10, 0, 0, 0]).as_deref(),
            Some("10.0.0.0/24")
        );
        assert_eq!(
            bit_string(&[0, 0, 0, 3, 0b1010_0000]).as_deref(),
            Some("101")
        );
    }
}
