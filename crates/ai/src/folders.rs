use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::complete::complete_text_with;
use crate::config::{AiConfig, ReasoningEffort};
use crate::error::AiError;
use crate::message::ChatMessage;
use crate::reasoning::split_reasoning;
use crate::text::strip_code_fence;
use crate::transport::{Transport, shared_transport};

pub const FOLDER_GROUPING_SYSTEM_PROMPT: &str =
    "You group database tables into folders. Respond ONLY with valid JSON.";
const MAX_EXISTING_FOLDERS: usize = 60;
const GENERIC_TOKENS: [&str; 18] = [
    "tbl", "table", "tables", "app", "apps", "core", "data", "db", "dbo", "mysql", "public",
    "schema", "main", "prod", "dev", "test", "tmp", "temp",
];

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct GeneratedFolder {
    pub folder: String,
    pub tables: Vec<String>,
}

pub fn folder_grouping_messages(
    tables: &[String],
    existing_folders: &[String],
) -> Vec<ChatMessage> {
    let mut existing = String::new();
    for folder in existing_folders.iter().take(MAX_EXISTING_FOLDERS) {
        let _ = writeln!(existing, "- {}", folder.trim());
    }
    let mut listed = String::new();
    for table in tables {
        let _ = writeln!(listed, "{table}");
    }
    vec![ChatMessage::user(format!(
        "Assign each table to one folder.\n\
         Return ONLY JSON in this exact shape:\n\
         {{\"assignments\":{{\"table_a\":\"Folder Name\",\"table_b\":\"Other Folder\"}}}}\n\
         Rules:\n\
         - Include every provided table exactly once.\n\
         - Use only provided table names as assignment keys.\n\
         - Reuse existing folder names when they fit.\n\
         - Keep folder names short and stable.\n\
         Existing folders:\n{}\n\
         Tables:\n{}",
        existing.trim_end(),
        listed.trim_end()
    ))]
}

pub fn folder_grouping_max_tokens(table_count: usize) -> u32 {
    (80 + table_count.saturating_mul(7)).clamp(160, 1_100) as u32
}

pub async fn generate_folder_groups(
    config: &AiConfig,
    tables: &[String],
    existing_folders: &[String],
) -> Result<Vec<GeneratedFolder>, AiError> {
    generate_folder_groups_with(shared_transport(), config, tables, existing_folders).await
}

pub async fn generate_folder_groups_with(
    transport: Arc<dyn Transport>,
    config: &AiConfig,
    tables: &[String],
    existing_folders: &[String],
) -> Result<Vec<GeneratedFolder>, AiError> {
    if tables.is_empty() {
        return Ok(Vec::new());
    }
    let config = AiConfig {
        reasoning: ReasoningEffort::Off,
        max_output_tokens: folder_grouping_max_tokens(tables.len()),
        temperature: config.temperature.map(|_| 0.0),
        ..config.clone()
    };
    let messages = folder_grouping_messages(tables, existing_folders);
    let response =
        complete_text_with(transport, &config, FOLDER_GROUPING_SYSTEM_PROMPT, messages).await?;
    parse_folder_groups(&response, tables)
}

pub fn parse_folder_groups(
    response: &str,
    tables: &[String],
) -> Result<Vec<GeneratedFolder>, AiError> {
    let (_, answer) = split_reasoning(response);
    let cleaned = strip_code_fence(&answer);
    let value = serde_json::from_str::<Value>(&cleaned).map_err(|error| {
        AiError::Parse(format!("the folder groups were not valid JSON ({error})"))
    })?;
    let mut collected = Collected::default();
    match &value {
        Value::Object(map) => collected.object(map),
        Value::Array(items) => items.iter().for_each(|item| collected.item(item)),
        _ => {}
    }
    let output = collected.resolve(tables);
    if output.is_empty() {
        return Err(AiError::Parse(String::from(
            "the response did not include any valid table groups",
        )));
    }
    Ok(output)
}

#[derive(Default)]
struct Collected {
    groups: Vec<(String, Vec<String>)>,
    assignments: Vec<(String, String)>,
}

impl Collected {
    fn object(&mut self, map: &Map<String, Value>) {
        match map.get("assignments") {
            Some(Value::Object(assign)) => self.assignments.extend(string_pairs(assign)),
            Some(Value::Array(items)) => items.iter().for_each(|item| self.item(item)),
            _ => {}
        }
        if let Some(groups) = map.get("groups") {
            if let Some(items) = groups.as_array() {
                items.iter().for_each(|item| self.item(item));
            }
            return;
        }
        if map.contains_key("assignments") {
            return;
        }
        let has_strings = map.values().any(Value::is_string);
        let has_arrays = map.values().any(Value::is_array);
        if has_strings && !has_arrays {
            self.assignments.extend(string_pairs(map));
            return;
        }
        for (folder, value) in map {
            let folder = folder.trim();
            if !folder.is_empty() {
                self.groups.push((folder.to_string(), string_list(value)));
            }
        }
    }

    fn item(&mut self, item: &Value) {
        if let Some(pair) = item.as_array() {
            if let [Value::String(table), Value::String(folder), ..] = pair.as_slice()
                && !table.trim().is_empty()
                && !folder.trim().is_empty()
            {
                self.assignments
                    .push((table.trim().to_string(), folder.trim().to_string()));
            }
            return;
        }
        let Some(map) = item.as_object() else {
            return;
        };
        let table = pick(map, &["table", "table_name", "name"]);
        let folder = pick(map, &["folder", "group", "category"]);
        if let (Some(table), Some(folder)) = (table, folder)
            && !map.contains_key("tables")
        {
            self.assignments
                .push((table.to_string(), folder.to_string()));
            return;
        }
        let Some(folder) = pick(map, &["folder", "name", "group"]) else {
            return;
        };
        let tables = ["tables", "table_names", "items"]
            .iter()
            .find_map(|key| map.get(*key))
            .map(string_list)
            .unwrap_or_default();
        self.groups.push((folder.to_string(), tables));
    }

    fn resolve(self, tables: &[String]) -> Vec<GeneratedFolder> {
        let lookup = tables
            .iter()
            .map(|name| (name.to_ascii_lowercase(), name.clone()))
            .collect::<HashMap<_, _>>();
        let mut grouped = HashMap::<String, BTreeSet<String>>::new();
        let pairs = self
            .groups
            .into_iter()
            .flat_map(|(folder, names)| names.into_iter().map(move |name| (name, folder.clone())))
            .chain(self.assignments);
        for (table, folder) in pairs {
            let folder = folder.trim();
            if folder.is_empty() {
                continue;
            }
            if let Some(actual) = lookup.get(&table.trim().to_ascii_lowercase()) {
                grouped
                    .entry(folder.to_string())
                    .or_default()
                    .insert(actual.clone());
            }
        }
        let mut output = grouped
            .into_iter()
            .filter(|(_, tables)| !tables.is_empty())
            .map(|(folder, tables)| GeneratedFolder {
                folder,
                tables: tables.into_iter().collect(),
            })
            .collect::<Vec<_>>();
        output.sort_by_key(|group| group.folder.to_ascii_lowercase());
        output
    }
}

fn pick<'a>(map: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| map.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn string_pairs(map: &Map<String, Value>) -> impl Iterator<Item = (String, String)> + '_ {
    map.iter().filter_map(|(table, folder)| {
        let folder = folder.as_str()?.trim();
        (!folder.is_empty()).then(|| (table.trim().to_string(), folder.to_string()))
    })
}

fn string_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

pub fn fast_folder_groups(tables: &[String]) -> Vec<GeneratedFolder> {
    if tables.len() < 2 {
        return Vec::new();
    }
    let mut grouped = HashMap::<String, Vec<String>>::new();
    for table in tables {
        if let Some(key) = group_key(table) {
            grouped.entry(key).or_default().push(table.clone());
        }
    }
    let mut output = grouped
        .into_iter()
        .filter(|(_, tables)| tables.len() >= 2)
        .filter_map(|(key, mut tables)| {
            tables.sort_by_key(|table| table.to_ascii_lowercase());
            let folder = capitalize(&key);
            (!folder.is_empty()).then_some(GeneratedFolder { folder, tables })
        })
        .collect::<Vec<_>>();
    output.sort_by_key(|group| group.folder.to_ascii_lowercase());
    output
}

pub fn fallback_folder(table: &str) -> String {
    group_key(table)
        .map(|key| capitalize(&key))
        .filter(|folder| !folder.is_empty())
        .unwrap_or_else(|| String::from("Misc"))
}

fn group_key(table: &str) -> Option<String> {
    let name = table.rsplit('.').next().unwrap_or(table);
    let mut fallback = None;
    for token in split_tokens(name).into_iter().take(3) {
        let normalized = normalize_token(&token);
        if normalized.len() < 2 {
            continue;
        }
        if !GENERIC_TOKENS.contains(&normalized.as_str()) {
            return Some(normalized);
        }
        fallback.get_or_insert(normalized);
    }
    fallback
}

fn split_tokens(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && previous_lower && !current.is_empty() {
                tokens.push(std::mem::take(&mut current).to_ascii_lowercase());
            }
            current.push(ch);
            previous_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        } else {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current).to_ascii_lowercase());
            }
            previous_lower = false;
        }
    }
    if !current.is_empty() {
        tokens.push(current.to_ascii_lowercase());
    }
    tokens
}

fn normalize_token(token: &str) -> String {
    let trimmed = token.trim_matches(|ch: char| ch.is_ascii_digit());
    singularize(&trimmed.to_ascii_lowercase())
}

fn singularize(token: &str) -> String {
    let len = token.len();
    if len > 6 && token.ends_with("series") {
        return token.to_string();
    }
    if len > 4 && token.ends_with("ies") {
        return format!("{}y", &token[..len - 3]);
    }
    if len > 4 && token.ends_with("sses") {
        return token[..len - 2].to_string();
    }
    if len > 4 && token.ends_with("ses") {
        let stem = &token[..len - 2];
        if stem.ends_with("us") || stem.ends_with("is") {
            return token.to_string();
        }
    }
    if len > 3
        && token.ends_with('s')
        && !token.ends_with("ss")
        && !token.ends_with("us")
        && !token.ends_with("is")
    {
        return token[..len - 1].to_string();
    }
    token.to_string()
}

fn capitalize(key: &str) -> String {
    let mut chars = key.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables() -> Vec<String> {
        [
            "users",
            "user_roles",
            "orders",
            "order_items",
            "Invoices",
            "audit_log",
        ]
        .into_iter()
        .map(String::from)
        .collect()
    }

    #[test]
    fn assignment_maps_are_resolved_case_insensitively() {
        let groups = parse_folder_groups(
            "{\"assignments\":{\"USERS\":\"Accounts\",\"user_roles\":\"Accounts\",\"invoices\":\"Billing\",\"ghost\":\"Billing\"}}",
            &tables(),
        )
        .unwrap();
        assert_eq!(
            groups,
            vec![
                GeneratedFolder {
                    folder: String::from("Accounts"),
                    tables: vec![String::from("user_roles"), String::from("users")]
                },
                GeneratedFolder {
                    folder: String::from("Billing"),
                    tables: vec![String::from("Invoices")]
                },
            ]
        );
    }

    #[test]
    fn group_lists_arrays_and_pairs_are_all_understood() {
        let from_groups = parse_folder_groups(
            "```json\n{\"groups\":[{\"name\":\"Sales\",\"tables\":[\"orders\",\"order_items\"]}]}\n```",
            &tables(),
        )
        .unwrap();
        assert_eq!(
            from_groups[0].tables,
            vec![String::from("order_items"), String::from("orders")]
        );

        let from_array =
            parse_folder_groups("[{\"table\":\"audit_log\",\"folder\":\"Ops\"}]", &tables())
                .unwrap();
        assert_eq!(from_array[0].folder, "Ops");

        let from_pairs =
            parse_folder_groups("{\"assignments\":[[\"orders\",\"Sales\"]]}", &tables()).unwrap();
        assert_eq!(from_pairs[0].tables, vec![String::from("orders")]);

        let keyed = parse_folder_groups(
            "{\"Sales\":[\"orders\"],\"Ops\":[\"audit_log\"]}",
            &tables(),
        )
        .unwrap();
        assert_eq!(keyed.len(), 2);

        assert!(parse_folder_groups("{\"assignments\":{\"ghost\":\"X\"}}", &tables()).is_err());
        assert!(parse_folder_groups("nope", &tables()).is_err());
    }

    #[test]
    fn fast_groups_use_shared_prefixes() {
        let groups = fast_folder_groups(&tables());
        assert_eq!(
            groups,
            vec![
                GeneratedFolder {
                    folder: String::from("Order"),
                    tables: vec![String::from("order_items"), String::from("orders")]
                },
                GeneratedFolder {
                    folder: String::from("User"),
                    tables: vec![String::from("user_roles"), String::from("users")]
                },
            ]
        );
    }

    #[test]
    fn fallback_folders_skip_generic_tokens() {
        assert_eq!(fallback_folder("tbl_categories"), "Category");
        assert_eq!(fallback_folder("public.CustomerAddresses"), "Customer");
        assert_eq!(fallback_folder("x"), "Misc");
        assert_eq!(singularize("statuses"), "statuses");
        assert_eq!(singularize("classes"), "class");
    }

    #[test]
    fn token_budget_scales_with_table_count() {
        assert_eq!(folder_grouping_max_tokens(1), 160);
        assert_eq!(folder_grouping_max_tokens(1_000), 1_100);
    }
}
