#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CodeBlock {
    pub language: String,
    pub code: String,
}

pub fn strip_code_fence(text: &str) -> String {
    let trimmed = text.trim();
    if !trimmed.starts_with("```") {
        return trimmed.to_string();
    }
    let mut lines = trimmed.lines();
    let _ = lines.next();
    let mut body: Vec<&str> = lines.collect();
    if body
        .last()
        .is_some_and(|line| line.trim().starts_with("```"))
    {
        body.pop();
    }
    body.join("\n").trim().to_string()
}

pub fn extract_code_blocks(markdown: &str) -> Vec<CodeBlock> {
    let mut blocks = Vec::new();
    let mut current: Option<(String, Vec<&str>)> = None;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        match current.take() {
            None => {
                if let Some(info) = trimmed.strip_prefix("```") {
                    let language = info
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    current = Some((language, Vec::new()));
                }
            }
            Some((language, lines)) if trimmed.starts_with("```") => {
                blocks.push(CodeBlock {
                    language,
                    code: lines.join("\n").trim().to_string(),
                });
            }
            Some((language, mut lines)) => {
                lines.push(line);
                current = Some((language, lines));
            }
        }
    }
    if let Some((language, lines)) = current {
        blocks.push(CodeBlock {
            language,
            code: lines.join("\n").trim().to_string(),
        });
    }
    blocks.retain(|block| !block.code.is_empty());
    blocks
}

pub fn extract_sql_blocks(markdown: &str) -> Vec<String> {
    extract_code_blocks(markdown)
        .into_iter()
        .filter(|block| {
            matches!(
                block.language.as_str(),
                "sql" | "postgresql" | "postgres" | "mysql" | "sqlite" | "pgsql" | "plpgsql"
            )
        })
        .map(|block| block.code)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_fences_are_stripped() {
        assert_eq!(strip_code_fence("```sql\nSELECT 1\n```"), "SELECT 1");
        assert_eq!(strip_code_fence("  SELECT 1  "), "SELECT 1");
        assert_eq!(strip_code_fence("```\n{\"a\":1}"), "{\"a\":1}");
    }

    #[test]
    fn sql_blocks_are_extracted_from_markdown() {
        let markdown = "Try:\n```sql\nSELECT *\nFROM users;\n```\nor\n```python\nprint()\n```\n```SQL\nSELECT 2\n```\n```sql\n\n```";
        assert_eq!(
            extract_sql_blocks(markdown),
            vec![
                String::from("SELECT *\nFROM users;"),
                String::from("SELECT 2")
            ]
        );
    }

    #[test]
    fn an_unterminated_block_is_still_returned() {
        let blocks = extract_code_blocks("```sql\nSELECT 1");
        assert_eq!(
            blocks,
            vec![CodeBlock {
                language: String::from("sql"),
                code: String::from("SELECT 1")
            }]
        );
    }
}
