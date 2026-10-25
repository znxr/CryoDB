use std::fmt::Write;
use std::sync::Arc;

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::truncate_chars;

pub const DEFAULT_TOOL_OUTPUT_CHARS: usize = 16_000;
const TABLE_CELL_CHARS: usize = 200;
const TABLE_MAX_ROWS: usize = 200;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    #[serde(default)]
    pub requires_approval: bool,
}

impl ToolSpec {
    pub fn new(name: impl Into<String>, description: impl Into<String>, parameters: Value) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters,
            requires_approval: false,
        }
    }

    pub fn with_approval(mut self) -> Self {
        self.requires_approval = true;
        self
    }

    pub fn validate_arguments(&self, arguments: &Value) -> Result<(), String> {
        let Some(object) = arguments.as_object() else {
            return Err(String::from("Arguments must be a JSON object."));
        };
        let required = self
            .parameters
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let missing = required
            .filter(|key| object.get(*key).is_none_or(Value::is_null))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(format!(
                "Missing required argument(s): {}.",
                missing.join(", ")
            ));
        }
        let Some(properties) = self.parameters.get("properties").and_then(Value::as_object) else {
            return Ok(());
        };
        for (key, value) in object {
            if value.is_null() {
                continue;
            }
            let Some(expected) = properties
                .get(key)
                .and_then(|schema| schema.get("type"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if !matches_json_type(expected, value) {
                return Err(format!("Argument `{key}` must be of type {expected}."));
            }
        }
        Ok(())
    }
}

fn matches_json_type(expected: &str, value: &Value) -> bool {
    match expected {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    Text {
        text: String,
    },
    Json {
        value: Value,
    },
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
        #[serde(default)]
        total_rows: Option<u64>,
    },
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ToolResult {
    pub content: ToolContent,
    #[serde(default)]
    pub is_error: bool,
}

impl ToolResult {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: ToolContent::Text { text: text.into() },
            is_error: false,
        }
    }

    pub fn json(value: Value) -> Self {
        Self {
            content: ToolContent::Json { value },
            is_error: false,
        }
    }

    pub fn table(
        columns: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
        total_rows: Option<u64>,
    ) -> Self {
        Self {
            content: ToolContent::Table {
                columns,
                rows,
                total_rows,
            },
            is_error: false,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            content: ToolContent::Text {
                text: message.into(),
            },
            is_error: true,
        }
    }

    pub fn render_for_model(&self, max_chars: usize) -> String {
        let rendered = match &self.content {
            ToolContent::Text { text } => text.clone(),
            ToolContent::Json { value } => value.to_string(),
            ToolContent::Table {
                columns,
                rows,
                total_rows,
            } => render_table(columns, rows, *total_rows, max_chars),
        };
        let rendered = if rendered.trim().is_empty() {
            String::from(if self.is_error { "Error." } else { "(empty)" })
        } else {
            rendered
        };
        limit_output(rendered, max_chars)
    }
}

fn render_table(
    columns: &[String],
    rows: &[Vec<Option<String>>],
    total_rows: Option<u64>,
    max_chars: usize,
) -> String {
    let mut output = String::new();
    output.push_str(&columns.join(" | "));
    let mut shown = 0usize;
    for row in rows.iter().take(TABLE_MAX_ROWS) {
        let mut line = String::from("\n");
        for (index, cell) in row.iter().enumerate() {
            if index > 0 {
                line.push_str(" | ");
            }
            match cell {
                Some(value) => {
                    line.push_str(&truncate_chars(&value.replace('\n', " "), TABLE_CELL_CHARS))
                }
                None => line.push_str("NULL"),
            }
        }
        if output.len() + line.len() > max_chars.saturating_sub(80) {
            break;
        }
        output.push_str(&line);
        shown += 1;
    }
    let total = total_rows.unwrap_or(rows.len() as u64);
    if shown == 0 && total == 0 {
        output.push_str("\n(0 rows)");
    } else if (shown as u64) < total {
        let _ = write!(output, "\n(showing {shown} of {total} rows)");
    } else {
        let _ = write!(output, "\n({total} rows)");
    }
    output
}

fn limit_output(text: String, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text;
    }
    let kept = truncate_chars(&text, max_chars);
    format!("{kept}\n[truncated {} characters]", count - max_chars)
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ToolInvocation {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

pub trait ToolExecutor: Send + Sync {
    fn execute(&self, call: ToolInvocation) -> BoxFuture<'_, ToolResult>;

    fn requires_approval(&self, _call: &ToolInvocation) -> bool {
        false
    }
}

impl<T: ToolExecutor + ?Sized> ToolExecutor for Arc<T> {
    fn execute(&self, call: ToolInvocation) -> BoxFuture<'_, ToolResult> {
        (**self).execute(call)
    }

    fn requires_approval(&self, call: &ToolInvocation) -> bool {
        (**self).requires_approval(call)
    }
}

impl<T: ToolExecutor + ?Sized> ToolExecutor for Box<T> {
    fn execute(&self, call: ToolInvocation) -> BoxFuture<'_, ToolResult> {
        (**self).execute(call)
    }

    fn requires_approval(&self, call: &ToolInvocation) -> bool {
        (**self).requires_approval(call)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoTools;

impl ToolExecutor for NoTools {
    fn execute(&self, call: ToolInvocation) -> BoxFuture<'_, ToolResult> {
        Box::pin(
            async move { ToolResult::error(format!("Tool `{}` is not available.", call.name)) },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec() -> ToolSpec {
        ToolSpec::new(
            "describe_table",
            "d",
            json!({
                "type": "object",
                "properties": {
                    "table": {"type": "string"},
                    "limit": {"type": "integer"}
                },
                "required": ["table"]
            }),
        )
    }

    #[test]
    fn validation_reports_missing_and_mistyped_arguments() {
        assert!(
            spec()
                .validate_arguments(&json!({"table": "users"}))
                .is_ok()
        );
        assert_eq!(
            spec().validate_arguments(&json!({})),
            Err(String::from("Missing required argument(s): table."))
        );
        assert_eq!(
            spec().validate_arguments(&json!({"table": "u", "limit": "ten"})),
            Err(String::from("Argument `limit` must be of type integer."))
        );
        assert!(spec().validate_arguments(&json!("raw")).is_err());
        assert!(
            spec()
                .validate_arguments(&json!({"table": "u", "extra": 1}))
                .is_ok()
        );
    }

    #[test]
    fn tables_render_compactly_with_row_counts() {
        let result = ToolResult::table(
            vec![String::from("id"), String::from("email")],
            vec![
                vec![Some(String::from("1")), Some(String::from("a@x.io"))],
                vec![Some(String::from("2")), None],
            ],
            Some(10),
        );
        assert_eq!(
            result.render_for_model(10_000),
            "id | email\n1 | a@x.io\n2 | NULL\n(showing 2 of 10 rows)"
        );
    }

    #[test]
    fn wide_tables_stop_before_the_char_budget() {
        let rows = (0..500)
            .map(|index| vec![Some(format!("row-{index}-{}", "x".repeat(40)))])
            .collect();
        let rendered =
            ToolResult::table(vec![String::from("c")], rows, None).render_for_model(2_000);
        assert!(rendered.chars().count() <= 2_000);
        assert!(rendered.ends_with("of 500 rows)"));
    }

    #[test]
    fn long_text_is_truncated_with_a_marker() {
        let rendered = ToolResult::text("a".repeat(50)).render_for_model(10);
        assert_eq!(
            rendered,
            format!("{}…\n[truncated 40 characters]", "a".repeat(10))
        );
    }

    #[test]
    fn empty_outputs_are_never_blank() {
        assert_eq!(ToolResult::text("").render_for_model(100), "(empty)");
        assert_eq!(ToolResult::error(" ").render_for_model(100), "Error.");
        assert_eq!(
            ToolResult::json(json!({"a": 1})).render_for_model(100),
            r#"{"a":1}"#
        );
    }
}
