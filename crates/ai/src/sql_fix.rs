use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::complete::complete_text_with;
use crate::config::{AiConfig, ReasoningEffort};
use crate::error::AiError;
use crate::message::ChatMessage;
use crate::reasoning::split_reasoning;
use crate::schema::SchemaTable;
use crate::sql::{Token, tokenize};
use crate::text::strip_code_fence;
use crate::transport::{Transport, shared_transport};

pub const SQL_FIX_MAX_TABLES: usize = 8;
pub const SQL_FIX_MAX_COLUMNS: usize = 48;

pub const SQL_FIX_SYSTEM_PROMPT: &str = r#"You are the SQL repair assistant inside Cryo, a professional database client.

Analyze a failed SQL query and propose a corrected version based ONLY on the provided schema snapshot, the driver's dialect and the error message.

STRICT RULES:
1. Never invent tables, columns or schema elements that are not in the schema snapshot.
2. Respect the SQL dialect of the specified driver.
3. Prefer minimal fixes over rewriting the query.
4. If the query cannot be fixed safely, explain why and return null for fixed_query.
5. Do not add comments inside the SQL.
6. Preserve the original structure, formatting and intent.
7. If several fixes are possible, choose the safest and most conventional one.

OUTPUT FORMAT (STRICT JSON ONLY):
{
"explanation": "Short technical explanation of the problem.",
"confidence": 0.0,
"fix_type": "syntax | schema | alias | join | driver | unknown",
"fixed_query": "Corrected SQL query or null if no safe fix exists",
"diff_summary": ["Each minimal change made to the query"]
}

confidence is between 0 and 1. Output valid JSON only, without markdown or extra fields."#;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixType {
    Syntax,
    Schema,
    Alias,
    Join,
    Driver,
    #[default]
    Unknown,
}

impl FixType {
    fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "syntax" => Self::Syntax,
            "schema" => Self::Schema,
            "alias" => Self::Alias,
            "join" => Self::Join,
            "driver" => Self::Driver,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct SqlFix {
    pub explanation: String,
    pub confidence: f32,
    pub fix_type: FixType,
    pub fixed_query: Option<String>,
    pub diff_summary: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct SqlFixRequest {
    pub driver: String,
    pub query: String,
    pub error: String,
    pub schema: Vec<SchemaTable>,
    pub referenced_tables: Vec<String>,
    pub selected_table: Option<String>,
    pub database: Option<String>,
}

#[derive(Deserialize)]
struct RawFix {
    explanation: Option<String>,
    confidence: Option<f32>,
    fix_type: Option<String>,
    fixed_query: Option<String>,
    diff_summary: Option<Vec<String>>,
}

pub fn should_offer_sql_fix(error: &str) -> bool {
    let normalized = error.to_ascii_lowercase();
    normalized.contains("syntax error")
        || normalized.contains("error in your sql syntax")
        || normalized.contains("parse error")
        || (normalized.contains("near") && normalized.contains("syntax"))
        || normalized.contains("does not exist")
        || normalized.contains("unknown column")
        || normalized.contains("no such column")
        || normalized.contains("no such table")
        || normalized.contains("doesn't exist")
        || normalized.contains("ambiguous")
}

pub fn table_candidates(query: &str) -> Vec<String> {
    let tokens = tokenize(query);
    let mut output = Vec::new();
    let mut expect_table = false;
    let mut index = 0usize;
    while let Some(token) = tokens.get(index) {
        if let Some(word) = token.identifier() {
            let quoted = matches!(token, Token::Quoted(_));
            if expect_table {
                let keyword = !quoted
                    && ["select", "values", "set", "lateral", "only"]
                        .iter()
                        .any(|keyword| word.eq_ignore_ascii_case(keyword));
                if keyword {
                    expect_table =
                        word.eq_ignore_ascii_case("lateral") || word.eq_ignore_ascii_case("only");
                    index += 1;
                    continue;
                }
                let mut table = word.to_string();
                if tokens.get(index + 1) == Some(&Token::Dot)
                    && let Some(next) = tokens.get(index + 2).and_then(Token::identifier)
                {
                    table = format!("{word}.{next}");
                    index += 2;
                }
                if !table.trim().is_empty() {
                    output.push(table);
                }
                expect_table = false;
            } else if !quoted
                && ["from", "join", "update", "into", "table"]
                    .iter()
                    .any(|keyword| word.eq_ignore_ascii_case(keyword))
            {
                expect_table = true;
            }
        } else if *token == Token::LParen && expect_table {
            expect_table = false;
        } else if *token == Token::Comma && !output.is_empty() && follows_from_list(&tokens, index)
        {
            expect_table = true;
        }
        index += 1;
    }
    output
}

fn follows_from_list(tokens: &[Token], comma: usize) -> bool {
    let mut depth = 0i32;
    for token in tokens[..comma].iter().rev() {
        match token {
            Token::RParen => depth += 1,
            Token::LParen => depth -= 1,
            _ if depth != 0 => {}
            Token::Word(word) if word.eq_ignore_ascii_case("from") => return true,
            Token::Word(word)
                if [
                    "select", "where", "set", "values", "on", "group", "order", "join",
                ]
                .iter()
                .any(|keyword| word.eq_ignore_ascii_case(keyword)) =>
            {
                return false;
            }
            _ => {}
        }
        if depth < 0 {
            return false;
        }
    }
    false
}

pub fn referenced_tables(
    query: &str,
    known_tables: &[String],
    selected_table: Option<&str>,
) -> Vec<String> {
    let known = known_tables
        .iter()
        .map(|table| (table.to_ascii_lowercase(), table.clone()))
        .collect::<HashMap<_, _>>();
    let mut base_counts = HashMap::<String, usize>::new();
    for table in known_tables {
        if let Some((_, base)) = table.rsplit_once('.') {
            *base_counts.entry(base.to_ascii_lowercase()).or_default() += 1;
        }
    }
    let unique_bases = known_tables
        .iter()
        .filter_map(|table| {
            let (_, base) = table.rsplit_once('.')?;
            let key = base.to_ascii_lowercase();
            (base_counts.get(&key) == Some(&1)).then(|| (key, table.clone()))
        })
        .collect::<HashMap<_, _>>();

    let mut candidates = table_candidates(query);
    if candidates.is_empty()
        && let Some(table) = selected_table
    {
        candidates.push(table.to_string());
    }
    let mut resolved: Vec<String> = Vec::new();
    for candidate in candidates {
        let cleaned = candidate
            .trim()
            .trim_matches(|ch| matches!(ch, '`' | '"' | '\''))
            .to_string();
        if cleaned.is_empty() {
            continue;
        }
        let key = cleaned.to_ascii_lowercase();
        let base = key.rsplit('.').next().unwrap_or(&key).to_string();
        let table = known
            .get(&key)
            .or_else(|| known.get(&base))
            .or_else(|| unique_bases.get(&base))
            .cloned()
            .unwrap_or(cleaned);
        if resolved
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&table))
        {
            continue;
        }
        resolved.push(table);
        if resolved.len() >= SQL_FIX_MAX_TABLES {
            break;
        }
    }
    resolved
}

pub fn sql_fix_prompt(request: &SqlFixRequest) -> String {
    let schema = request
        .schema
        .iter()
        .take(SQL_FIX_MAX_TABLES)
        .map(|table| {
            json!({
                "table": table.qualified_name(),
                "columns": table.columns.iter().take(SQL_FIX_MAX_COLUMNS).map(|column| json!({
                    "name": column.name,
                    "data_type": column.data_type,
                    "nullable": column.nullable,
                    "primary_key": column.primary_key,
                })).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    let payload = json!({
        "driver": request.driver.trim().to_ascii_lowercase(),
        "original_query": request.query,
        "error_message": request.error,
        "schema_snapshot": schema,
        "context": {
            "tables_referenced": request.referenced_tables,
            "selected_table": request.selected_table,
            "active_database": request.database,
        },
    });
    serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
}

pub fn parse_sql_fix(response: &str) -> Result<SqlFix, AiError> {
    let (_, answer) = split_reasoning(response);
    let cleaned = strip_code_fence(&answer);
    let json = match (cleaned.find('{'), cleaned.rfind('}')) {
        (Some(start), Some(end)) if end > start => &cleaned[start..=end],
        _ => cleaned.as_str(),
    };
    let raw = serde_json::from_str::<RawFix>(json)
        .map_err(|error| AiError::Parse(format!("the SQL fix was not valid JSON ({error})")))?;
    let confidence = raw
        .confidence
        .filter(|value| value.is_finite())
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    Ok(SqlFix {
        explanation: raw
            .explanation
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| String::from("No explanation was provided.")),
        confidence,
        fix_type: raw
            .fix_type
            .as_deref()
            .map(FixType::parse)
            .unwrap_or_default(),
        fixed_query: raw
            .fixed_query
            .map(|query| strip_code_fence(&query))
            .filter(|query| !query.is_empty() && !query.eq_ignore_ascii_case("null")),
        diff_summary: raw
            .diff_summary
            .unwrap_or_default()
            .into_iter()
            .map(|entry| entry.trim().to_string())
            .filter(|entry| !entry.is_empty())
            .take(8)
            .collect(),
    })
}

pub async fn generate_sql_fix(
    config: &AiConfig,
    request: &SqlFixRequest,
) -> Result<SqlFix, AiError> {
    generate_sql_fix_with(shared_transport(), config, request).await
}

pub async fn generate_sql_fix_with(
    transport: Arc<dyn Transport>,
    config: &AiConfig,
    request: &SqlFixRequest,
) -> Result<SqlFix, AiError> {
    let config = AiConfig {
        reasoning: ReasoningEffort::Off,
        max_output_tokens: config.max_output_tokens.min(1_200),
        temperature: config.temperature.map(|_| 0.0),
        ..config.clone()
    };
    let messages = vec![ChatMessage::user(sql_fix_prompt(request))];
    let response = complete_text_with(transport, &config, SQL_FIX_SYSTEM_PROMPT, messages).await?;
    parse_sql_fix(&response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_and_schema_errors_offer_a_fix() {
        assert!(should_offer_sql_fix(
            "ERROR: syntax error at or near \"FORM\""
        ));
        assert!(should_offer_sql_fix(
            "You have an error in your SQL syntax; check the manual"
        ));
        assert!(should_offer_sql_fix("no such column: emial"));
        assert!(!should_offer_sql_fix("connection refused"));
    }

    #[test]
    fn table_candidates_cover_joins_updates_and_comma_lists() {
        assert_eq!(
            table_candidates("SELECT * FROM public.users u JOIN \"Orders\" o ON o.user_id = u.id"),
            vec![String::from("public.users"), String::from("Orders")]
        );
        assert_eq!(
            table_candidates("UPDATE accounts SET a = 1"),
            vec![String::from("accounts")]
        );
        assert_eq!(
            table_candidates("INSERT INTO logs (a) VALUES (1)"),
            vec![String::from("logs")]
        );
        assert_eq!(
            table_candidates("SELECT a, b FROM x, y WHERE x.id = y.id"),
            vec![String::from("x"), String::from("y")]
        );
        assert_eq!(
            table_candidates("SELECT * FROM (SELECT 1) t"),
            Vec::<String>::new()
        );
        assert_eq!(
            table_candidates("SELECT 'FROM fake' FROM real"),
            vec![String::from("real")]
        );
    }

    #[test]
    fn referenced_tables_resolve_against_known_names() {
        let known = vec![
            String::from("public.users"),
            String::from("public.orders"),
            String::from("audit.orders"),
        ];
        assert_eq!(
            referenced_tables("select * from USERS join orders on true", &known, None),
            vec![String::from("public.users"), String::from("orders")]
        );
        assert_eq!(
            referenced_tables("SELEC 1", &known, Some("public.users")),
            vec![String::from("public.users")]
        );
    }

    #[test]
    fn fixes_parse_from_noisy_model_output() {
        let fix = parse_sql_fix(
            "<think>typo</think>Here you go:\n```json\n{\"explanation\":\"FORM should be FROM\",\"confidence\":1.7,\"fix_type\":\"Syntax\",\"fixed_query\":\"SELECT * FROM users\",\"diff_summary\":[\"FORM -> FROM\",\" \"]}\n```",
        )
        .unwrap();
        assert_eq!(fix.explanation, "FORM should be FROM");
        assert_eq!(fix.confidence, 1.0);
        assert_eq!(fix.fix_type, FixType::Syntax);
        assert_eq!(fix.fixed_query.as_deref(), Some("SELECT * FROM users"));
        assert_eq!(fix.diff_summary, vec![String::from("FORM -> FROM")]);
    }

    #[test]
    fn unfixable_responses_have_no_query() {
        let fix = parse_sql_fix(
            "{\"explanation\":\"Unknown table\",\"fix_type\":\"weird\",\"fixed_query\":null}",
        )
        .unwrap();
        assert_eq!(fix.fixed_query, None);
        assert_eq!(fix.fix_type, FixType::Unknown);
        assert_eq!(fix.confidence, 0.0);
        assert!(parse_sql_fix("not json").is_err());
    }

    #[test]
    fn prompt_payload_is_bounded_json() {
        let request = SqlFixRequest {
            driver: String::from("PostgreSQL"),
            query: String::from("SELEC 1"),
            error: String::from("syntax error"),
            schema: (0..20)
                .map(|index| SchemaTable::new(None, format!("t{index}")))
                .collect(),
            ..SqlFixRequest::default()
        };
        let payload: serde_json::Value = serde_json::from_str(&sql_fix_prompt(&request)).unwrap();
        assert_eq!(payload["driver"], "postgresql");
        assert_eq!(
            payload["schema_snapshot"].as_array().unwrap().len(),
            SQL_FIX_MAX_TABLES
        );
    }
}
