use domain::{ColumnType, Value};
use tiberius::{
    ColumnData, ColumnType as TdsType, FromSql,
    time::chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime},
};

use crate::{format::binary_preview, native::common::text};

pub(crate) fn wire_name(ty: TdsType) -> &'static str {
    match ty {
        TdsType::Null => "null",
        TdsType::Bit | TdsType::Bitn => "bit",
        TdsType::Int1 => "tinyint",
        TdsType::Int2 => "smallint",
        TdsType::Int4 | TdsType::Intn => "int",
        TdsType::Int8 => "bigint",
        TdsType::Datetime4 => "smalldatetime",
        TdsType::Float4 => "real",
        TdsType::Float8 | TdsType::Floatn => "float",
        TdsType::Money => "money",
        TdsType::Money4 => "smallmoney",
        TdsType::Datetime | TdsType::Datetimen => "datetime",
        TdsType::Guid => "uniqueidentifier",
        TdsType::Decimaln => "decimal",
        TdsType::Numericn => "numeric",
        TdsType::Daten => "date",
        TdsType::Timen => "time",
        TdsType::Datetime2 => "datetime2",
        TdsType::DatetimeOffsetn => "datetimeoffset",
        TdsType::BigVarBin => "varbinary",
        TdsType::BigVarChar => "varchar",
        TdsType::BigBinary => "binary",
        TdsType::BigChar => "char",
        TdsType::NVarchar => "nvarchar",
        TdsType::NChar => "nchar",
        TdsType::Xml => "xml",
        TdsType::Udt => "udt",
        TdsType::Text => "text",
        TdsType::Image => "image",
        TdsType::NText => "ntext",
        TdsType::SSVariant => "sql_variant",
    }
}

pub(crate) fn column_type(name: &str) -> ColumnType {
    let base = name
        .split('(')
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "bit" => ColumnType::Boolean,
        "tinyint" | "smallint" | "int" => ColumnType::Integer,
        "bigint" => ColumnType::BigInt,
        "real" | "float" | "money" | "smallmoney" | "decimal" | "numeric" => ColumnType::Decimal,
        "uniqueidentifier" => ColumnType::Uuid,
        "date" | "time" | "datetime" | "datetime2" | "smalldatetime" | "datetimeoffset" => {
            ColumnType::Timestamp
        }
        _ => ColumnType::Text,
    }
}

pub(crate) fn type_label(name: &str, max_length: i64, precision: i64, scale: i64) -> String {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "varchar" | "char" | "varbinary" | "binary" => {
            if max_length < 0 {
                format!("{name}(max)")
            } else {
                format!("{name}({max_length})")
            }
        }
        "nvarchar" | "nchar" => {
            if max_length < 0 {
                format!("{name}(max)")
            } else {
                format!("{name}({})", max_length / 2)
            }
        }
        "decimal" | "numeric" => format!("{name}({precision},{scale})"),
        "datetime2" | "time" | "datetimeoffset" if scale != 7 => format!("{name}({scale})"),
        _ => name.to_owned(),
    }
}

fn float(value: f32) -> Value {
    value
        .to_string()
        .parse::<f64>()
        .map_or(Value::Float(f64::from(value)), Value::Float)
}

fn converted<'a, T: FromSql<'a>>(
    data: &'a ColumnData<'static>,
    format: impl Fn(T) -> String,
) -> Value {
    match T::from_sql(data) {
        Ok(Some(value)) => text(format(value)),
        Ok(None) => Value::Null,
        Err(error) => text(format!("<{error}>")),
    }
}

pub(crate) fn cell(data: &ColumnData<'static>) -> Value {
    match data {
        ColumnData::U8(value) => value.map_or(Value::Null, |value| Value::Int(i64::from(value))),
        ColumnData::I16(value) => value.map_or(Value::Null, |value| Value::Int(i64::from(value))),
        ColumnData::I32(value) => value.map_or(Value::Null, |value| Value::Int(i64::from(value))),
        ColumnData::I64(value) => value.map_or(Value::Null, Value::Int),
        ColumnData::F32(value) => value.map_or(Value::Null, float),
        ColumnData::F64(value) => value.map_or(Value::Null, Value::Float),
        ColumnData::Bit(value) => value.map_or(Value::Null, Value::Bool),
        ColumnData::String(value) => value.as_deref().map_or(Value::Null, text),
        ColumnData::Guid(value) => value.map_or(Value::Null, |value| {
            text(value.hyphenated().to_string().to_ascii_uppercase())
        }),
        ColumnData::Binary(value) => value
            .as_deref()
            .map_or(Value::Null, |bytes| text(binary_preview(bytes))),
        ColumnData::Numeric(value) => value.map_or(Value::Null, |value| text(value.to_string())),
        ColumnData::Xml(value) => value
            .as_deref()
            .map_or(Value::Null, |xml| text(xml.to_string())),
        ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => {
            converted::<NaiveDateTime>(data, |value| {
                value.format("%Y-%m-%d %H:%M:%S%.f").to_string()
            })
        }
        ColumnData::Date(_) => {
            converted::<NaiveDate>(data, |value| value.format("%Y-%m-%d").to_string())
        }
        ColumnData::Time(_) => {
            converted::<NaiveTime>(data, |value| value.format("%H:%M:%S%.f").to_string())
        }
        ColumnData::DateTimeOffset(_) => converted::<DateTime<FixedOffset>>(data, |value| {
            value.format("%Y-%m-%d %H:%M:%S%.f %:z").to_string()
        }),
    }
}

pub(crate) fn cell_text(data: &ColumnData<'static>) -> Option<String> {
    match cell(data) {
        Value::Null => None,
        Value::Bool(value) => Some(if value {
            String::from("1")
        } else {
            String::from("0")
        }),
        Value::Int(value) => Some(value.to_string()),
        Value::Float(value) => Some(value.to_string()),
        Value::Text(value) => Some(value.into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_server_types_map_to_domain_types() {
        let cases = [
            ("int", ColumnType::Integer),
            ("tinyint", ColumnType::Integer),
            ("bigint", ColumnType::BigInt),
            ("bit", ColumnType::Boolean),
            ("decimal(18,2)", ColumnType::Decimal),
            ("money", ColumnType::Decimal),
            ("float", ColumnType::Decimal),
            ("uniqueidentifier", ColumnType::Uuid),
            ("datetime2(3)", ColumnType::Timestamp),
            ("datetimeoffset", ColumnType::Timestamp),
            ("nvarchar(max)", ColumnType::Text),
            ("xml", ColumnType::Text),
        ];
        for (name, expected) in cases {
            assert_eq!(column_type(name), expected, "{name}");
        }
        assert_eq!(column_type(wire_name(TdsType::Int8)), ColumnType::BigInt);
    }

    #[test]
    fn declared_types_render_like_ssms() {
        assert_eq!(type_label("nvarchar", 100, 0, 0), "nvarchar(50)");
        assert_eq!(type_label("varchar", -1, 0, 0), "varchar(max)");
        assert_eq!(type_label("decimal", 9, 18, 2), "decimal(18,2)");
        assert_eq!(type_label("datetime2", 8, 27, 7), "datetime2");
        assert_eq!(type_label("datetime2", 7, 23, 3), "datetime2(3)");
        assert_eq!(type_label("int", 4, 10, 0), "int");
    }

    #[test]
    fn values_decode_to_grid_cells() {
        assert_eq!(cell(&ColumnData::I32(Some(7))), Value::Int(7));
        assert_eq!(cell(&ColumnData::I32(None)), Value::Null);
        assert_eq!(cell(&ColumnData::Bit(Some(true))), Value::Bool(true));
        assert_eq!(cell(&ColumnData::F32(Some(0.1))), Value::Float(0.1));
        assert_eq!(cell(&ColumnData::String(Some("x".into()))), text("x"));
        assert_eq!(
            cell(&ColumnData::Binary(Some(vec![0xde, 0xad].into()))),
            text("0xdead (2 bytes)")
        );
        assert_eq!(
            cell(&ColumnData::Numeric(Some(
                tiberius::numeric::Numeric::new_with_scale(1250, 2)
            ))),
            text("12.50")
        );
        assert_eq!(
            cell_text(&ColumnData::Bit(Some(false))).as_deref(),
            Some("0")
        );
    }
}
