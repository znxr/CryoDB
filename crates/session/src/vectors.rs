use domain::{ConnectionId, DriverKind, ResultSet, Value};
use gpui::{Context, Task};

use crate::{
    Session,
    db::{CancelToken, ExecuteOptions},
    error::SessionError,
    sql_text::{qualified_ident, quote_ident},
};

pub const SEARCH_LIMIT: usize = 5;
const MAX_COLUMNS: usize = 40;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VectorColumn {
    pub schema: String,
    pub table: String,
    pub column: String,
    pub dims: Option<usize>,
}

pub fn supports_vector_search(driver: DriverKind) -> bool {
    vector_columns_sql(driver).is_some()
}

pub fn vector_columns_sql(driver: DriverKind) -> Option<&'static str> {
    Some(match driver {
        DriverKind::Postgres => {
            "SELECT n.nspname, c.relname, a.attname, a.atttypmod\nFROM pg_attribute a\nJOIN pg_class c ON c.oid = a.attrelid\nJOIN pg_namespace n ON n.oid = c.relnamespace\nJOIN pg_type t ON t.oid = a.atttypid\nWHERE t.typname = 'vector' AND c.relkind IN ('r', 'm', 'p') AND a.attnum > 0 AND NOT a.attisdropped\n  AND n.nspname NOT IN ('pg_catalog', 'information_schema')\nORDER BY 1, 2, 3"
        }
        DriverKind::MySql | DriverKind::MariaDb => {
            "SELECT table_schema, table_name, column_name, column_type\nFROM information_schema.columns\nWHERE data_type = 'vector' AND table_schema = DATABASE()\nORDER BY 1, 2, 3"
        }
        DriverKind::DuckDb => {
            "SELECT table_schema, table_name, column_name, data_type\nFROM information_schema.columns\nWHERE data_type LIKE 'FLOAT[%]'\nORDER BY 1, 2, 3"
        }
        _ => return None,
    })
}

fn text(value: Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(value) => value.to_string(),
        Value::Int(value) => value.to_string(),
        Value::Float(value) => value.to_string(),
        Value::Text(value) => value.into_owned(),
    }
}

pub fn parse_dims(raw: &str) -> Option<usize> {
    let raw = raw.trim();
    if let Ok(value) = raw.parse::<i64>() {
        return (value > 0).then_some(value as usize);
    }
    let open = raw.find(['(', '['])?;
    let close = raw[open..].find([')', ']'])? + open;
    raw[open + 1..close]
        .trim()
        .parse()
        .ok()
        .filter(|dims| *dims > 0)
}

pub fn vector_literal(values: &[f32]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub fn similar_rows_sql(
    driver: DriverKind,
    column: &VectorColumn,
    vector: &str,
    limit: usize,
) -> Option<String> {
    let table = qualified_ident(driver, &column.schema, &column.table);
    let name = quote_ident(driver, &column.column);
    Some(match driver {
        DriverKind::Postgres => format!(
            "SELECT *, {name} <=> '{vector}' AS distance\nFROM {table}\nORDER BY {name} <=> '{vector}'\nLIMIT {limit};"
        ),
        DriverKind::MariaDb => format!(
            "SELECT *, VEC_DISTANCE_COSINE({name}, VEC_FromText('{vector}')) AS distance\nFROM {table}\nORDER BY distance\nLIMIT {limit};"
        ),
        DriverKind::MySql => format!(
            "SELECT *, DISTANCE({name}, STRING_TO_VECTOR('{vector}'), 'COSINE') AS distance\nFROM {table}\nORDER BY distance\nLIMIT {limit};"
        ),
        DriverKind::DuckDb => format!(
            "SELECT *, array_cosine_distance({name}, {vector}::FLOAT[{}]) AS distance\nFROM {table}\nORDER BY distance\nLIMIT {limit};",
            vector.matches(',').count() + 1
        ),
        _ => return None,
    })
}

fn comment_text(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                ch
            }
        })
        .take(120)
        .collect()
}

pub fn search_script(
    driver: DriverKind,
    columns: &[VectorColumn],
    values: &[f32],
    question: &str,
) -> Option<String> {
    let vector = vector_literal(values);
    let matching: Vec<&VectorColumn> = columns
        .iter()
        .filter(|column| column.dims.is_none_or(|dims| dims == values.len()))
        .take(MAX_COLUMNS)
        .collect();
    if matching.is_empty() {
        return None;
    }
    let mut script = format!("-- Semantic search: {}\n", comment_text(question));
    for column in matching {
        script.push_str(&format!(
            "\n-- {}.{} · {}\n",
            comment_text(&column.schema),
            comment_text(&column.table),
            comment_text(&column.column)
        ));
        script.push_str(&similar_rows_sql(driver, column, &vector, SEARCH_LIMIT)?);
        script.push('\n');
    }
    Some(script)
}

impl Session {
    pub fn vector_columns(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<VectorColumn>, SessionError>> {
        let Some(driver) = self.connection(id).map(|connection| connection.driver) else {
            return Task::ready(Err(SessionError::UnknownConnection(id)));
        };
        let Some(sql) = vector_columns_sql(driver) else {
            return Task::ready(Ok(Vec::new()));
        };
        let run = self.execute_untracked(
            id,
            sql,
            ExecuteOptions::default().with_row_limit(Some(5_000)),
            CancelToken::new(),
            cx,
        );
        cx.spawn(async move |_, _| {
            let outcomes = run.await?;
            let Some(rows) = outcomes.iter().find_map(|outcome| outcome.rows()) else {
                if let Some(error) = outcomes.iter().find_map(|outcome| outcome.error()) {
                    return Err(SessionError::from(error.clone()));
                }
                return Ok(Vec::new());
            };
            let rows = rows.as_ref();
            Ok((0..rows.row_count())
                .map(|row| VectorColumn {
                    schema: text(rows.value(row, 0)),
                    table: text(rows.value(row, 1)),
                    column: text(rows.value(row, 2)),
                    dims: parse_dims(&text(rows.value(row, 3))),
                })
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_vector_dimensions() {
        assert_eq!(parse_dims("1536"), Some(1536));
        assert_eq!(parse_dims("-1"), None);
        assert_eq!(parse_dims("vector(768)"), Some(768));
        assert_eq!(parse_dims("FLOAT[384]"), Some(384));
        assert_eq!(parse_dims("text"), None);
    }

    #[test]
    fn builds_one_query_per_matching_column() {
        let columns = vec![
            VectorColumn {
                schema: String::from("public"),
                table: String::from("docs"),
                column: String::from("embedding"),
                dims: Some(3),
            },
            VectorColumn {
                schema: String::from("public"),
                table: String::from("images"),
                column: String::from("clip"),
                dims: Some(512),
            },
        ];
        let script =
            search_script(DriverKind::Postgres, &columns, &[0.1, 0.2, 0.3], "cats\n").unwrap();
        assert_eq!(script.matches("SELECT").count(), 1);
        assert!(script.contains("\"docs\""));
        assert!(script.contains("-- Semantic search: cats"));
        assert!(search_script(DriverKind::Postgres, &columns[1..], &[0.1], "x").is_none());
        let hostile = vec![VectorColumn {
            schema: String::from("me"),
            table: String::from("a\nALTER ROLE eve SUPERUSER;--"),
            column: String::from("v\r\nDROP TABLE t;"),
            dims: None,
        }];
        let script = search_script(DriverKind::Postgres, &hostile, &[0.1], "q").unwrap();
        assert!(script.contains("-- me.a ALTER ROLE eve SUPERUSER;-- · v  DROP TABLE t;\n"));
    }
}
