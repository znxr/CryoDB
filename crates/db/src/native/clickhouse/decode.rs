use domain::{ColumnType, Value};

use crate::{
    error::DbError,
    native::common::{Table, column, json_value, text},
    result::ColumnInfo,
};

pub(crate) fn strip_wrappers(raw: &str) -> &str {
    let mut current = raw.trim();
    loop {
        let next = ["Nullable(", "LowCardinality(", "SimpleAggregateFunction("]
            .iter()
            .find_map(|prefix| {
                current
                    .strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(')'))
            });
        match next {
            Some(inner) if current.starts_with("SimpleAggregateFunction(") => {
                current = inner.split_once(',').map_or(inner, |(_, ty)| ty).trim();
            }
            Some(inner) => current = inner.trim(),
            None => return current,
        }
    }
}

pub(crate) fn column_type(raw: &str) -> ColumnType {
    let base = strip_wrappers(raw);
    let name = base.split('(').next().unwrap_or(base).trim();
    match name {
        "Bool" | "Boolean" => ColumnType::Boolean,
        "Int8" | "Int16" | "Int32" | "UInt8" | "UInt16" => ColumnType::Integer,
        "Int64" | "UInt32" | "UInt64" => ColumnType::BigInt,
        "Int128" | "Int256" | "UInt128" | "UInt256" | "Float32" | "Float64" | "BFloat16"
        | "Decimal" | "Decimal32" | "Decimal64" | "Decimal128" | "Decimal256" => {
            ColumnType::Decimal
        }
        "UUID" => ColumnType::Uuid,
        "Date" | "Date32" | "DateTime" | "DateTime32" | "DateTime64" | "Time" | "Time64" => {
            ColumnType::Timestamp
        }
        "Enum8" | "Enum16" | "Enum" => ColumnType::Enum,
        "JSON" | "Object" | "Map" | "Tuple" | "Array" | "Nested" | "Variant" | "Dynamic" => {
            ColumnType::Json
        }
        _ => ColumnType::Text,
    }
}

pub(crate) fn cell(value: &serde_json::Value, ty: ColumnType) -> Value {
    match (value, ty) {
        (serde_json::Value::String(raw), ColumnType::Integer | ColumnType::BigInt) => raw
            .parse::<i64>()
            .map_or_else(|_| text(raw.as_str()), Value::Int),
        (serde_json::Value::String(raw), ColumnType::Decimal) => text(raw.as_str()),
        (serde_json::Value::Number(number), ColumnType::Decimal) if number.is_f64() => number
            .as_f64()
            .map_or_else(|| text(number.to_string()), Value::Float),
        (serde_json::Value::Number(number), ColumnType::Decimal) => text(number.to_string()),
        (serde_json::Value::Number(number), ColumnType::Boolean) => {
            Value::Bool(number.as_i64() != Some(0))
        }
        (serde_json::Value::Array(_) | serde_json::Value::Object(_), _) => text(value.to_string()),
        _ => json_value(value),
    }
}

#[derive(Debug)]
pub(crate) enum Line {
    Row(Vec<serde_json::Value>),
    Error(DbError),
    Other(String),
}

pub(crate) fn classify_line(line: &str) -> Line {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(serde_json::Value::Array(values)) => Line::Row(values),
        _ if trimmed.contains("DB::Exception")
            || trimmed.starts_with("Code: ")
            || trimmed.starts_with("__exception__") =>
        {
            Line::Error(server_error(trimmed, "", 0))
        }
        _ => Line::Other(trimmed.to_owned()),
    }
}

pub(crate) struct Decoder {
    names: Option<Vec<String>>,
    columns: Option<Vec<ColumnInfo>>,
    fallback: Option<Vec<String>>,
}

impl Decoder {
    pub(crate) fn new() -> Self {
        Self {
            names: None,
            columns: None,
            fallback: None,
        }
    }

    pub(crate) fn into_table(self, table: Option<Table>, limit: Option<usize>) -> Option<Table> {
        if let Some(lines) = self.fallback {
            let mut fallback =
                Table::new(vec![column("result", "String", ColumnType::Text)], limit);
            for line in lines {
                if !fallback.push(vec![text(line)]) {
                    break;
                }
            }
            return Some(fallback);
        }
        match (table, self.columns, self.names) {
            (Some(table), _, _) => Some(table),
            (None, Some(columns), _) => Some(Table::new(columns, limit)),
            (None, None, Some(names)) => Some(Table::new(
                names
                    .into_iter()
                    .map(|name| column(name, "String", ColumnType::Text))
                    .collect(),
                limit,
            )),
            (None, None, None) => None,
        }
    }

    pub(crate) fn feed(
        &mut self,
        line: &str,
        table: &mut Option<Table>,
        limit: Option<usize>,
    ) -> Result<bool, DbError> {
        if line.trim().is_empty() {
            return Ok(true);
        }
        if let Some(lines) = &mut self.fallback {
            lines.push(line.trim_end_matches(['\r', '\n']).to_owned());
            return Ok(limit.is_none_or(|limit| lines.len() <= limit));
        }
        match classify_line(line) {
            Line::Error(error) => Err(error),
            Line::Other(raw) => {
                let mut lines: Vec<String> = Vec::new();
                if let Some(names) = self.names.take() {
                    lines.push(names.join("\t"));
                }
                lines.push(raw);
                self.fallback = Some(lines);
                Ok(true)
            }
            Line::Row(values) => {
                if self.names.is_none() {
                    let names: Option<Vec<String>> = values
                        .iter()
                        .map(|value| value.as_str().map(str::to_owned))
                        .collect();
                    match names {
                        Some(names) => self.names = Some(names),
                        None => {
                            self.fallback =
                                Some(vec![serde_json::Value::Array(values).to_string()]);
                        }
                    }
                    return Ok(true);
                }
                if self.columns.is_none() {
                    let types: Option<Vec<String>> = values
                        .iter()
                        .map(|value| value.as_str().map(str::to_owned))
                        .collect();
                    let names = self.names.clone().unwrap_or_default();
                    match types {
                        Some(types) if types.len() == names.len() => {
                            let columns: Vec<ColumnInfo> = names
                                .into_iter()
                                .zip(types)
                                .map(|(name, ty)| {
                                    let kind = column_type(&ty);
                                    column(name, ty, kind)
                                })
                                .collect();
                            *table = Some(Table::new(columns.clone(), limit));
                            self.columns = Some(columns);
                            return Ok(true);
                        }
                        _ => {
                            self.fallback = Some(vec![
                                names.join("\t"),
                                serde_json::Value::Array(values).to_string(),
                            ]);
                            return Ok(true);
                        }
                    }
                }
                let Some(current) = table.as_mut() else {
                    return Ok(true);
                };
                let kinds: Vec<ColumnType> = self
                    .columns
                    .as_ref()
                    .map(|columns| columns.iter().map(|column| column.ty).collect())
                    .unwrap_or_default();
                let row: Vec<Value> = values
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        cell(value, kinds.get(index).copied().unwrap_or(ColumnType::Text))
                    })
                    .collect();
                Ok(current.push(row))
            }
        }
    }
}

fn code_name(message: &str) -> Option<String> {
    let before_version = message
        .rsplit_once("(version")
        .map_or(message, |(head, _)| head)
        .trim_end();
    let open = before_version.rfind('(')?;
    let inner = before_version[open + 1..].strip_suffix(')')?;
    inner
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        .then(|| inner.to_owned())
        .filter(|name| !name.is_empty())
}

fn numeric_code(message: &str) -> Option<u32> {
    let rest = message.split("Code: ").nth(1)?;
    rest.split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

fn failed_position(message: &str) -> Option<usize> {
    let rest = message.split("failed at position ").nth(1)?;
    rest.split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

pub(crate) fn server_error(raw: &str, statement: &str, base: usize) -> DbError {
    let message = raw
        .trim()
        .trim_start_matches("__exception__")
        .trim()
        .to_owned();
    let code = numeric_code(&message);
    let name = code_name(&message);
    let short = message
        .split_once("DB::Exception: ")
        .map_or(message.as_str(), |(_, rest)| rest)
        .rsplit_once(". (")
        .map_or_else(|| message.clone(), |(head, _)| format!("{head}."));
    let short = short
        .split(" (version")
        .next()
        .unwrap_or(&short)
        .trim()
        .to_owned();
    match code {
        Some(62) => DbError::Syntax {
            position: failed_position(&message)
                .filter(|_| !statement.is_empty())
                .map(|position| base + position.saturating_sub(1).min(statement.len())),
            message: short,
        },
        Some(192..=194) | Some(516) => DbError::AuthFailed {
            driver: "ClickHouse",
        },
        Some(164) => DbError::ReadOnlyRejected(short),
        Some(497) => DbError::PermissionDenied {
            driver: "ClickHouse",
        },
        Some(394) => DbError::Cancelled,
        Some(159) => DbError::Timeout {
            operation: "ClickHouse query",
            seconds: 0,
        },
        _ => DbError::Server {
            code: name.or_else(|| code.map(|code| code.to_string())),
            message: short,
            detail: None,
            hint: None,
            position: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use domain::ResultSet;

    use super::*;

    fn decode(body: &str, limit: Option<usize>) -> std::sync::Arc<crate::result::QueryResult> {
        let mut decoder = Decoder::new();
        let mut table = None;
        for line in body.lines() {
            if !decoder.feed(line, &mut table, limit).expect("decodes") {
                if let Some(table) = table.as_mut() {
                    table.mark_truncated();
                }
                break;
            }
        }
        decoder
            .into_table(table, limit)
            .expect("table")
            .into_result("q", std::time::Duration::ZERO)
    }

    #[test]
    fn compact_rows_use_the_declared_types() {
        let body = "[\"id\",\"name\",\"big\",\"price\",\"ok\",\"tags\",\"at\"]\n\
            [\"UInt32\",\"Nullable(String)\",\"UInt64\",\"Decimal(10, 2)\",\"Bool\",\"Array(String)\",\"DateTime\"]\n\
            [1,\"ada\",\"18446744073709551615\",\"12.50\",true,[\"a\",\"b\"],\"2024-01-02 03:04:05\"]\n\
            [2,null,\"7\",\"0.10\",false,[],\"2024-01-03 00:00:00\"]\n";
        let result = decode(body, None);
        assert_eq!(result.row_count(), 2);
        assert_eq!(result.columns()[0].ty, ColumnType::BigInt);
        assert_eq!(result.columns()[1].ty, ColumnType::Text);
        assert_eq!(&*result.source_types()[1], "Nullable(String)");
        assert_eq!(result.value(0, 0), Value::Int(1));
        assert_eq!(result.value(0, 2), text("18446744073709551615"));
        assert_eq!(result.value(1, 2), Value::Int(7));
        assert_eq!(result.value(0, 3), text("12.50"));
        assert_eq!(result.value(0, 4), Value::Bool(true));
        assert_eq!(result.value(0, 5), text("[\"a\",\"b\"]"));
        assert_eq!(result.value(1, 1), Value::Null);
        assert_eq!(result.columns()[6].ty, ColumnType::Timestamp);
    }

    #[test]
    fn limits_and_header_only_results_are_handled() {
        let body = "[\"n\"]\n[\"UInt8\"]\n[1]\n[2]\n[3]\n";
        let limited = decode(body, Some(2));
        assert_eq!(limited.row_count(), 2);
        assert!(limited.is_truncated());
        let empty = decode("[\"n\"]\n[\"Int64\"]\n", None);
        assert_eq!(empty.row_count(), 0);
        assert_eq!(empty.columns()[0].ty, ColumnType::BigInt);
    }

    #[test]
    fn explicit_formats_fall_back_to_text_lines() {
        let result = decode("1,ada\n2,linus\n", None);
        assert_eq!(&*result.columns()[0].name, "result");
        assert_eq!(result.value(1, 0), text("2,linus"));
    }

    #[test]
    fn exceptions_in_the_stream_become_errors() {
        let mut decoder = Decoder::new();
        let mut table = None;
        decoder.feed("[\"n\"]", &mut table, None).expect("names");
        decoder
            .feed("[\"UInt8\"]", &mut table, None)
            .expect("types");
        let error = decoder
            .feed("Code: 241. DB::Exception: Memory limit exceeded. (MEMORY_LIMIT_EXCEEDED) (version 24.8.1.1)", &mut table, None)
            .expect_err("fails");
        assert_eq!(
            error,
            DbError::Server {
                code: Some(String::from("MEMORY_LIMIT_EXCEEDED")),
                message: String::from("Memory limit exceeded."),
                detail: None,
                hint: None,
                position: None,
            }
        );
    }

    #[test]
    fn syntax_errors_point_into_the_statement() {
        let statement = "SELECT * FORM t";
        let error = server_error(
            "Code: 62. DB::Exception: Syntax error: failed at position 10 ('FORM'): FORM t. Expected one of: token. (SYNTAX_ERROR) (version 24.8.4.13 (official build))",
            statement,
            100,
        );
        assert_eq!(error.position(), Some(109));
        assert!(matches!(
            server_error(
                "Code: 516. DB::Exception: default: Authentication failed. (AUTHENTICATION_FAILED)",
                "",
                0
            ),
            DbError::AuthFailed { .. }
        ));
        assert!(matches!(
            server_error(
                "Code: 164. DB::Exception: Cannot execute query in readonly mode. (READONLY)",
                "",
                0
            ),
            DbError::ReadOnlyRejected(_)
        ));
    }

    #[test]
    fn wrapped_types_map_to_domain_types() {
        let cases = [
            ("LowCardinality(Nullable(String))", ColumnType::Text),
            ("Nullable(Int32)", ColumnType::Integer),
            ("UInt64", ColumnType::BigInt),
            ("Int256", ColumnType::Decimal),
            ("Float64", ColumnType::Decimal),
            ("Decimal(38, 4)", ColumnType::Decimal),
            ("DateTime64(3, 'UTC')", ColumnType::Timestamp),
            ("Date32", ColumnType::Timestamp),
            ("Enum8('a' = 1, 'b' = 2)", ColumnType::Enum),
            ("Map(String, UInt64)", ColumnType::Json),
            ("Tuple(a Int8, b String)", ColumnType::Json),
            ("UUID", ColumnType::Uuid),
            ("Bool", ColumnType::Boolean),
            ("IPv4", ColumnType::Text),
            ("SimpleAggregateFunction(sum, UInt64)", ColumnType::BigInt),
        ];
        for (name, expected) in cases {
            assert_eq!(column_type(name), expected, "{name}");
        }
    }
}
