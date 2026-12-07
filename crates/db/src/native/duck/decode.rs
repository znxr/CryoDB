use domain::{ColumnType, Value};
use duckdb::{
    arrow::{
        array::{Array, ArrayRef, AsArray},
        datatypes::{
            DataType, Float32Type, Float64Type, Int8Type, Int16Type, Int32Type, Int64Type,
            UInt8Type, UInt16Type, UInt32Type, UInt64Type,
        },
        util::display::{ArrayFormatter, FormatOptions},
    },
    core::{LogicalTypeHandle, LogicalTypeId},
};

use crate::{
    format::bytes_display,
    native::common::{Table, column, text, unsigned},
    result::ColumnInfo,
};

pub(crate) enum Collected {
    Affected(u64),
    Rows(Table),
}

pub(crate) fn type_name(logical: &LogicalTypeHandle) -> String {
    if let Some(alias) = logical.get_alias().filter(|alias| !alias.is_empty()) {
        return alias.to_ascii_uppercase();
    }
    let Ok(id) = logical.try_id() else {
        return String::from("UNKNOWN");
    };
    let simple = match id {
        LogicalTypeId::Boolean => "BOOLEAN",
        LogicalTypeId::Tinyint => "TINYINT",
        LogicalTypeId::Smallint => "SMALLINT",
        LogicalTypeId::Integer => "INTEGER",
        LogicalTypeId::Bigint => "BIGINT",
        LogicalTypeId::UTinyint => "UTINYINT",
        LogicalTypeId::USmallint => "USMALLINT",
        LogicalTypeId::UInteger => "UINTEGER",
        LogicalTypeId::UBigint => "UBIGINT",
        LogicalTypeId::Float => "FLOAT",
        LogicalTypeId::Double => "DOUBLE",
        LogicalTypeId::Timestamp => "TIMESTAMP",
        LogicalTypeId::TimestampS => "TIMESTAMP_S",
        LogicalTypeId::TimestampMs => "TIMESTAMP_MS",
        LogicalTypeId::TimestampNs => "TIMESTAMP_NS",
        LogicalTypeId::TimestampTZ => "TIMESTAMP WITH TIME ZONE",
        LogicalTypeId::Date => "DATE",
        LogicalTypeId::Time => "TIME",
        LogicalTypeId::TimeTZ => "TIME WITH TIME ZONE",
        LogicalTypeId::TimeNs => "TIME_NS",
        LogicalTypeId::Interval => "INTERVAL",
        LogicalTypeId::Hugeint => "HUGEINT",
        LogicalTypeId::UHugeint => "UHUGEINT",
        LogicalTypeId::Varchar => "VARCHAR",
        LogicalTypeId::Blob => "BLOB",
        LogicalTypeId::Enum => "ENUM",
        LogicalTypeId::Struct => "STRUCT",
        LogicalTypeId::Map => "MAP",
        LogicalTypeId::Uuid => "UUID",
        LogicalTypeId::Union => "UNION",
        LogicalTypeId::Bit => "BIT",
        LogicalTypeId::Bignum => "BIGNUM",
        LogicalTypeId::Geometry => "GEOMETRY",
        LogicalTypeId::Variant => "VARIANT",
        LogicalTypeId::SqlNull => "NULL",
        LogicalTypeId::Decimal => {
            return format!(
                "DECIMAL({},{})",
                logical.decimal_width(),
                logical.decimal_scale()
            );
        }
        LogicalTypeId::List => return format!("{}[]", type_name(&logical.child(0))),
        LogicalTypeId::Array => return format!("{}[]", type_name(&logical.child(0))),
        _ => "UNKNOWN",
    };
    simple.to_owned()
}

pub(crate) fn column_type(name: &str) -> ColumnType {
    let base = name.split('(').next().unwrap_or(name).trim();
    if base.ends_with("[]") {
        return ColumnType::Json;
    }
    match base {
        "BOOLEAN" => ColumnType::Boolean,
        "TINYINT" | "SMALLINT" | "INTEGER" | "UTINYINT" | "USMALLINT" => ColumnType::Integer,
        "BIGINT" | "UINTEGER" | "UBIGINT" => ColumnType::BigInt,
        "HUGEINT" | "UHUGEINT" | "BIGNUM" | "FLOAT" | "DOUBLE" | "DECIMAL" => ColumnType::Decimal,
        "UUID" => ColumnType::Uuid,
        "JSON" | "STRUCT" | "MAP" | "UNION" | "VARIANT" => ColumnType::Json,
        "ENUM" => ColumnType::Enum,
        "DATE" | "TIME" | "TIME_NS" | "INTERVAL" | "TIME WITH TIME ZONE" => ColumnType::Timestamp,
        other if other.starts_with("TIMESTAMP") => ColumnType::Timestamp,
        _ => ColumnType::Text,
    }
}

pub(crate) fn column_info(
    name: &str,
    logical: &LogicalTypeHandle,
    _arrow: &DataType,
) -> ColumnInfo {
    let source = type_name(logical);
    let ty = column_type(&source);
    column(name, source, ty)
}

pub(crate) fn formatters(arrays: &[ArrayRef]) -> Vec<Option<ArrayFormatter<'_>>> {
    let options = FormatOptions::default().with_null("");
    arrays
        .iter()
        .map(|array| ArrayFormatter::try_new(array.as_ref(), &options).ok())
        .collect()
}

fn float(value: f32) -> Value {
    value
        .to_string()
        .parse::<f64>()
        .map_or(Value::Float(f64::from(value)), Value::Float)
}

pub(crate) fn cell(array: &dyn Array, formatter: Option<&ArrayFormatter<'_>>, row: usize) -> Value {
    if array.is_null(row) {
        return Value::Null;
    }
    let formatted =
        || formatter.map_or_else(String::new, |formatter| formatter.value(row).to_string());
    match array.data_type() {
        DataType::Boolean => Value::Bool(array.as_boolean().value(row)),
        DataType::Int8 => Value::Int(i64::from(array.as_primitive::<Int8Type>().value(row))),
        DataType::Int16 => Value::Int(i64::from(array.as_primitive::<Int16Type>().value(row))),
        DataType::Int32 => Value::Int(i64::from(array.as_primitive::<Int32Type>().value(row))),
        DataType::Int64 => Value::Int(array.as_primitive::<Int64Type>().value(row)),
        DataType::UInt8 => Value::Int(i64::from(array.as_primitive::<UInt8Type>().value(row))),
        DataType::UInt16 => Value::Int(i64::from(array.as_primitive::<UInt16Type>().value(row))),
        DataType::UInt32 => Value::Int(i64::from(array.as_primitive::<UInt32Type>().value(row))),
        DataType::UInt64 => unsigned(array.as_primitive::<UInt64Type>().value(row)),
        DataType::Float32 => float(array.as_primitive::<Float32Type>().value(row)),
        DataType::Float64 => Value::Float(array.as_primitive::<Float64Type>().value(row)),
        DataType::Utf8 => text(array.as_string::<i32>().value(row)),
        DataType::LargeUtf8 => text(array.as_string::<i64>().value(row)),
        DataType::Utf8View => text(array.as_string_view().value(row)),
        DataType::Binary => text(bytes_display(array.as_binary::<i32>().value(row))),
        DataType::LargeBinary => text(bytes_display(array.as_binary::<i64>().value(row))),
        _ => text(formatted()),
    }
}

pub(crate) fn row(
    arrays: &[ArrayRef],
    formatters: &[Option<ArrayFormatter<'_>>],
    index: usize,
) -> Vec<Value> {
    arrays
        .iter()
        .zip(formatters)
        .map(|(array, formatter)| cell(array.as_ref(), formatter.as_ref(), index))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duckdb_type_names_map_to_domain_types() {
        let cases = [
            ("INTEGER", ColumnType::Integer),
            ("BIGINT", ColumnType::BigInt),
            ("UBIGINT", ColumnType::BigInt),
            ("HUGEINT", ColumnType::Decimal),
            ("DECIMAL(18,3)", ColumnType::Decimal),
            ("DOUBLE", ColumnType::Decimal),
            ("VARCHAR", ColumnType::Text),
            ("UUID", ColumnType::Uuid),
            ("BOOLEAN", ColumnType::Boolean),
            ("TIMESTAMP WITH TIME ZONE", ColumnType::Timestamp),
            ("DATE", ColumnType::Timestamp),
            ("JSON", ColumnType::Json),
            ("INTEGER[]", ColumnType::Json),
            ("STRUCT", ColumnType::Json),
            ("ENUM", ColumnType::Enum),
            ("BLOB", ColumnType::Text),
        ];
        for (name, expected) in cases {
            assert_eq!(column_type(name), expected, "{name}");
        }
    }
}
