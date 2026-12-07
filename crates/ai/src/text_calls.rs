use serde_json::Value;

use crate::tool::ToolSpec;

const MAX_CALLS: usize = 8;
const OPEN_TAG: &str = "<tool_call>";
const CLOSE_TAG: &str = "</tool_call>";

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct TextCall {
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Recovered {
    pub prose: String,
    pub calls: Vec<TextCall>,
}

pub(crate) fn recover(text: &str, tools: &[ToolSpec]) -> Option<Recovered> {
    if tools.is_empty() || text.trim().is_empty() {
        return None;
    }
    if text.contains(OPEN_TAG) {
        return tagged(text, tools);
    }
    let body = unfence(text.trim())?;
    let calls = calls_in(body, tools)?;
    Some(Recovered {
        prose: String::new(),
        calls,
    })
}

fn tagged(text: &str, tools: &[ToolSpec]) -> Option<Recovered> {
    let mut prose = String::new();
    let mut calls = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(OPEN_TAG) {
        prose.push_str(&rest[..start]);
        let after = &rest[start + OPEN_TAG.len()..];
        let (inner, next) = match after.find(CLOSE_TAG) {
            Some(end) => (&after[..end], &after[end + CLOSE_TAG.len()..]),
            None => (after, ""),
        };
        calls.extend(calls_in(unfence(inner.trim())?, tools)?);
        rest = next;
    }
    prose.push_str(rest);
    (!calls.is_empty() && calls.len() <= MAX_CALLS).then(|| Recovered {
        prose: prose.trim().to_string(),
        calls,
    })
}

fn unfence(text: &str) -> Option<&str> {
    let Some(inner) = text.strip_prefix("```") else {
        return Some(text);
    };
    let inner = inner.strip_suffix("```")?;
    let (first, body) = inner.split_once('\n').unwrap_or(("", inner));
    let language = first.trim();
    if !language.is_empty() && !language.eq_ignore_ascii_case("json") {
        return None;
    }
    Some(body.trim())
}

fn calls_in(body: &str, tools: &[ToolSpec]) -> Option<Vec<TextCall>> {
    if !body.starts_with(['{', '[']) {
        return None;
    }
    let mut calls = Vec::new();
    for value in serde_json::Deserializer::from_str(body).into_iter::<Value>() {
        match value.ok()? {
            Value::Array(items) => {
                for item in items {
                    calls.push(call(&item, tools)?);
                }
            }
            item => calls.push(call(&item, tools)?),
        }
        if calls.len() > MAX_CALLS {
            return None;
        }
    }
    (!calls.is_empty()).then_some(calls)
}

fn call(value: &Value, tools: &[ToolSpec]) -> Option<TextCall> {
    let object = value.as_object()?;
    let function = object.get("function").filter(|value| value.is_object());
    let source = function.and_then(Value::as_object).unwrap_or(object);
    let name = ["name", "tool", "tool_name"]
        .iter()
        .find_map(|key| source.get(*key).and_then(Value::as_str))
        .or_else(|| object.get("function").and_then(Value::as_str))?
        .trim();
    tools.iter().find(|spec| spec.name == name)?;
    let arguments = ["arguments", "parameters", "args", "input"]
        .iter()
        .find_map(|key| source.get(*key))
        .cloned()
        .unwrap_or_else(|| Value::Object(Default::default()));
    let arguments = match arguments {
        Value::String(raw) if raw.trim().is_empty() => Value::Object(Default::default()),
        Value::String(raw) => serde_json::from_str::<Value>(&raw).ok()?,
        Value::Null => Value::Object(Default::default()),
        other => other,
    };
    arguments.is_object().then(|| TextCall {
        name: name.to_string(),
        arguments,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tools() -> Vec<ToolSpec> {
        ["list_tables", "describe_table"]
            .into_iter()
            .map(|name| ToolSpec::new(name, "", json!({"type": "object"})))
            .collect()
    }

    #[test]
    fn bare_and_fenced_json_calls_are_recovered() {
        let expected = vec![TextCall {
            name: String::from("describe_table"),
            arguments: json!({"table": "orders"}),
        }];
        for text in [
            r#"{"name": "describe_table", "arguments": {"table": "orders"}}"#,
            "```json\n{\"name\": \"describe_table\", \"arguments\": {\"table\": \"orders\"}}\n```",
            r#"{"function": {"name": "describe_table", "arguments": "{\"table\":\"orders\"}"}}"#,
            r#"[{"tool": "describe_table", "parameters": {"table": "orders"}}]"#,
        ] {
            assert_eq!(
                recover(text, &tools()).map(|found| found.calls),
                Some(expected.clone()),
                "{text}"
            );
        }
    }

    #[test]
    fn tagged_calls_keep_the_surrounding_prose() {
        let text = "Let me look.\n<tool_call>\n{\"name\": \"list_tables\", \"arguments\": {}}\n</tool_call>";
        let found = recover(text, &tools()).unwrap();
        assert_eq!(found.prose, "Let me look.");
        assert_eq!(found.calls[0].name, "list_tables");
    }

    #[test]
    fn prose_examples_and_unknown_tools_are_left_alone() {
        for text in [
            "Use this payload: {\"name\": \"list_tables\"}",
            r#"{"name": "drop_everything", "arguments": {}}"#,
            r#"{"name": "list_tables", "arguments": {}} and then more"#,
            "```sql\nSELECT 1\n```",
            r#"{"table": "orders"}"#,
            r#"{"name": "list_tables", "arguments": [1, 2]}"#,
        ] {
            assert_eq!(recover(text, &tools()), None, "{text}");
        }
        assert_eq!(recover(r#"{"name": "list_tables"}"#, &[]), None);
    }
}
