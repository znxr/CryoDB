use domain::{ColumnType, Value};
use mongodb::bson::{Bson, Document, spec::BinarySubtype};

use super::json::{render, uuid_text};
use crate::{
    format::bytes_display,
    native::common::{Table, column, text},
};

const MAX_COLUMNS: usize = 256;

pub(crate) fn type_name(value: &Bson) -> &'static str {
    match value {
        Bson::Double(_) => "double",
        Bson::String(_) => "string",
        Bson::Array(_) => "array",
        Bson::Document(_) => "object",
        Bson::Boolean(_) => "bool",
        Bson::Null => "null",
        Bson::Undefined => "undefined",
        Bson::RegularExpression(_) => "regex",
        Bson::JavaScriptCode(_) | Bson::JavaScriptCodeWithScope(_) => "javascript",
        Bson::Int32(_) => "int",
        Bson::Int64(_) => "long",
        Bson::Timestamp(_) => "timestamp",
        Bson::Binary(binary) if binary.subtype == BinarySubtype::Uuid => "uuid",
        Bson::Binary(_) => "binData",
        Bson::ObjectId(_) => "objectId",
        Bson::DateTime(_) => "date",
        Bson::Symbol(_) => "symbol",
        Bson::Decimal128(_) => "decimal",
        Bson::MaxKey => "maxKey",
        Bson::MinKey => "minKey",
        Bson::DbPointer(_) => "dbPointer",
    }
}

pub(crate) fn column_type(types: &[&'static str]) -> ColumnType {
    let present: Vec<&str> = types
        .iter()
        .copied()
        .filter(|name| !matches!(*name, "null" | "undefined"))
        .collect();
    let Some(first) = present.first() else {
        return ColumnType::Text;
    };
    if present.iter().all(|name| name == first) {
        return match *first {
            "int" => ColumnType::Integer,
            "long" => ColumnType::BigInt,
            "double" | "decimal" => ColumnType::Decimal,
            "bool" => ColumnType::Boolean,
            "date" | "timestamp" => ColumnType::Timestamp,
            "uuid" => ColumnType::Uuid,
            "object" | "array" => ColumnType::Json,
            _ => ColumnType::Text,
        };
    }
    if present.iter().all(|name| matches!(*name, "int" | "long")) {
        ColumnType::BigInt
    } else if present
        .iter()
        .all(|name| matches!(*name, "int" | "long" | "double" | "decimal"))
    {
        ColumnType::Decimal
    } else {
        ColumnType::Text
    }
}

pub(crate) fn cell(value: &Bson) -> Value {
    match value {
        Bson::Null | Bson::Undefined => Value::Null,
        Bson::Int32(number) => Value::Int(i64::from(*number)),
        Bson::Int64(number) => Value::Int(*number),
        Bson::Double(number) => Value::Float(*number),
        Bson::Boolean(flag) => Value::Bool(*flag),
        Bson::String(value) | Bson::Symbol(value) => text(value.as_str()),
        Bson::ObjectId(id) => text(id.to_hex()),
        Bson::DateTime(date) => text(
            date.try_to_rfc3339_string()
                .unwrap_or_else(|_| date.timestamp_millis().to_string()),
        ),
        Bson::Timestamp(stamp) => text(format!("Timestamp({}, {})", stamp.time, stamp.increment)),
        Bson::Decimal128(decimal) => text(decimal.to_string()),
        Bson::Binary(binary)
            if binary.subtype == BinarySubtype::Uuid && binary.bytes.len() == 16 =>
        {
            text(uuid_text(&binary.bytes))
        }
        Bson::Binary(binary) => text(bytes_display(&binary.bytes)),
        other => text(render(other)),
    }
}

pub(crate) fn field_types(documents: &[Document]) -> Vec<(String, Vec<&'static str>, usize)> {
    let mut fields: Vec<(String, Vec<&'static str>, usize)> = Vec::new();
    for document in documents {
        for (key, value) in document {
            let name = type_name(value);
            match fields.iter().position(|(field, _, _)| field == key) {
                Some(index) => {
                    let (_, types, seen) = &mut fields[index];
                    if !types.contains(&name) {
                        types.push(name);
                    }
                    *seen += 1;
                }
                None if fields.len() < MAX_COLUMNS => fields.push((key.clone(), vec![name], 1)),
                None => {}
            }
        }
    }
    fields
}

pub(crate) fn tabulate(documents: &[Document], limit: Option<usize>, more: bool) -> Table {
    let fields = field_types(documents);
    let columns = fields
        .iter()
        .map(|(name, types, _)| {
            let source = if types.len() == 1 {
                types[0].to_owned()
            } else {
                types.join(" | ")
            };
            column(name.as_str(), source, column_type(types))
        })
        .collect();
    let mut table = Table::new(columns, limit);
    for document in documents {
        let row = fields
            .iter()
            .map(|(name, _, _)| document.get(name).map_or(Value::Null, cell))
            .collect();
        if !table.push(row) {
            break;
        }
    }
    if more {
        table.mark_truncated();
    }
    table
}

pub(crate) fn scalar_table(header: &str, values: &[Bson], limit: Option<usize>) -> Table {
    let types: Vec<&'static str> = values.iter().map(type_name).collect();
    let mut table = Table::new(
        vec![column(
            header,
            types.first().copied().unwrap_or("null"),
            column_type(&types),
        )],
        limit,
    );
    for value in values {
        if !table.push(vec![cell(value)]) {
            break;
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use domain::ResultSet;
    use mongodb::bson::{doc, oid::ObjectId};

    use super::*;

    #[test]
    fn documents_flatten_to_top_level_columns() {
        let id = ObjectId::parse_str("65a1b2c3d4e5f60718293a4b").expect("oid");
        let documents = vec![
            doc! { "_id": id, "name": "Ada", "age": 36, "address": { "city": "London" } },
            doc! { "_id": id, "name": "Linus", "age": 54_i64, "tags": ["kernel"] },
        ];
        let result =
            tabulate(&documents, Some(10), false).into_result("q", std::time::Duration::ZERO);
        let names: Vec<&str> = result
            .columns()
            .iter()
            .map(|column| &*column.name)
            .collect();
        assert_eq!(names, ["_id", "name", "age", "address", "tags"]);
        assert_eq!(result.value(0, 0), text("65a1b2c3d4e5f60718293a4b"));
        assert_eq!(result.columns()[2].ty, ColumnType::BigInt);
        assert_eq!(&*result.source_types()[2], "int | long");
        assert_eq!(result.value(0, 3), text("{\"city\": \"London\"}"));
        assert_eq!(result.columns()[3].ty, ColumnType::Json);
        assert_eq!(result.value(1, 3), Value::Null);
        assert_eq!(result.value(1, 4), text("[\"kernel\"]"));
    }

    #[test]
    fn row_limits_mark_the_result_as_truncated() {
        let documents: Vec<Document> = (0..5).map(|n| doc! { "n": n }).collect();
        let result =
            tabulate(&documents, Some(3), false).into_result("q", std::time::Duration::ZERO);
        assert_eq!(result.row_count(), 3);
        assert!(result.is_truncated());
        assert!(
            tabulate(&documents[..1], Some(3), true)
                .into_result("q", std::time::Duration::ZERO)
                .is_truncated()
        );
    }

    #[test]
    fn mixed_types_fall_back_sensibly() {
        assert_eq!(column_type(&["int", "double"]), ColumnType::Decimal);
        assert_eq!(column_type(&["string", "int"]), ColumnType::Text);
        assert_eq!(column_type(&["null", "date"]), ColumnType::Timestamp);
        assert_eq!(column_type(&["objectId"]), ColumnType::Text);
    }
}
