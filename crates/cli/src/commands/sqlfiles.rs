use std::{
    io::{IsTerminal, Read},
    path::PathBuf,
};

use db::sql::split_statements;
use engine::sql_format::format_sql;

use crate::{
    commands::{connect, limited},
    error::CliError,
    output::{Grid, Printer, text},
    target::Target,
};

pub struct Input {
    pub label: String,
    pub path: Option<PathBuf>,
    pub sql: String,
}

pub fn inputs(files: &[String]) -> Result<Vec<Input>, CliError> {
    if files.is_empty() || files == ["-"] {
        if std::io::stdin().is_terminal() {
            return Err(CliError::usage("No SQL given.")
                .with_hint("Pass one or more files, or pipe SQL through stdin."));
        }
        let mut sql = String::new();
        std::io::stdin()
            .read_to_string(&mut sql)
            .map_err(|error| CliError::usage(format!("Could not read stdin: {error}")))?;
        return Ok(vec![Input {
            label: String::from("stdin"),
            path: None,
            sql,
        }]);
    }
    files
        .iter()
        .map(|file| {
            let path = PathBuf::from(file);
            let sql = std::fs::read_to_string(&path).map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => {
                    CliError::not_found(format!("{file} does not exist."))
                }
                std::io::ErrorKind::InvalidData => {
                    CliError::usage(format!("{file} is not UTF-8 text."))
                }
                _ => CliError::general(format!("Could not read {file}: {error}")),
            })?;
            Ok(Input {
                label: file.clone(),
                path: Some(path),
                sql,
            })
        })
        .collect()
}

fn statements(sql: &str) -> Vec<String> {
    split_statements(sql)
        .into_iter()
        .map(|statement| statement.text.trim().to_string())
        .filter(|statement| !statement.is_empty())
        .collect()
}

fn normalized(statement: &str) -> String {
    let mut out = String::with_capacity(statement.len());
    let mut quote: Option<char> = None;
    for ch in statement.chars() {
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                quote = Some(ch);
                out.push(' ');
            }
            ch if ch.is_ascii_alphanumeric() || ch == '_' || ch == '*' => {
                out.push(ch.to_ascii_lowercase())
            }
            _ => out.push(' '),
        }
    }
    let words: Vec<&str> = out.split_whitespace().collect();
    format!(" {} ", words.join(" "))
}

fn comma_join(statement: &str) -> bool {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut word = String::new();
    let mut in_from = false;
    for ch in statement.chars().chain(std::iter::once(' ')) {
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            }
            continue;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' {
            word.push(ch.to_ascii_lowercase());
            continue;
        }
        if depth == 0 && !word.is_empty() {
            match word.as_str() {
                "from" => in_from = true,
                "where" | "group" | "order" | "limit" | "having" | "join" | "union" | "on" => {
                    in_from = false
                }
                _ => {}
            }
        }
        word.clear();
        match ch {
            '\'' | '"' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 && in_from => return true,
            _ => {}
        }
    }
    false
}

pub fn lint_statement(statement: &str) -> Vec<(&'static str, &'static str)> {
    let text = normalized(statement);
    let starts = |word: &str| text.starts_with(&format!(" {word} "));
    let has = |word: &str| text.contains(&format!(" {word} "));
    let mut issues = Vec::new();
    if text.contains(" select * from ") || text.contains(" select distinct * from ") {
        issues.push((
            "select_star",
            "Avoid `SELECT *`; select explicit columns instead.",
        ));
    }
    if (starts("select") || starts("with")) && !has("limit") && !has("fetch") && !has("top") {
        issues.push(("missing_limit", "SELECT query has no LIMIT."));
    }
    if starts("delete") && !has("where") {
        issues.push((
            "delete_without_where",
            "DELETE statement has no WHERE clause.",
        ));
    }
    if starts("update") && !has("where") {
        issues.push((
            "update_without_where",
            "UPDATE statement has no WHERE clause.",
        ));
    }
    if has("join") && !has("on") && !has("using") && !has("cross") && !has("natural") {
        issues.push((
            "join_without_condition",
            "JOIN statement has no ON/USING condition.",
        ));
    }
    if (starts("select") || starts("with")) && comma_join(statement) {
        issues.push((
            "implicit_join",
            "Comma joins are harder to review; use explicit JOIN syntax.",
        ));
    }
    if has("and") && has("or") && !statement.contains('(') {
        issues.push((
            "boolean_precedence",
            "Mixed AND/OR without parentheses can be ambiguous.",
        ));
    }
    if starts("drop") || starts("truncate") || starts("delete") || starts("alter") {
        issues.push((
            "destructive_statement",
            "Statement removes or changes data or schema.",
        ));
    }
    if format_sql(statement, true).trim() != statement.trim() {
        issues.push((
            "formatter_diff",
            "Statement differs from `cryo format` output.",
        ));
    }
    issues
}

fn report_grid() -> Grid {
    Grid::new(&["input", "statement", "status", "rule", "message"])
}

pub fn lint(printer: &Printer, files: &[String]) -> Result<(), CliError> {
    let mut grid = report_grid();
    let mut problems = false;
    for input in inputs(files)? {
        let statements = statements(&input.sql);
        if statements.is_empty() {
            grid.push(vec![
                text(input.label.as_str()),
                text("0"),
                text("warn"),
                text("empty"),
                text("No SQL statements found."),
            ]);
            continue;
        }
        let mut clean = true;
        for (ix, statement) in statements.iter().enumerate() {
            for (rule, message) in lint_statement(statement) {
                clean = false;
                grid.push(vec![
                    text(input.label.as_str()),
                    text((ix + 1).to_string()),
                    text("warn"),
                    text(rule),
                    text(message),
                ]);
            }
        }
        problems |= !clean;
        if clean {
            grid.push(vec![
                text(input.label.as_str()),
                text("*"),
                text("ok"),
                text("clean"),
                text("No lint issues found."),
            ]);
        }
    }
    printer.grid(&grid)?;
    if problems {
        Err(CliError::shown(crate::error::Kind::Usage))
    } else {
        Ok(())
    }
}

fn checkable(statement: &str) -> bool {
    let text = normalized(statement);
    [
        "select", "with", "insert", "update", "delete", "values", "table",
    ]
    .iter()
    .any(|word| text.starts_with(&format!(" {word} ")))
}

pub fn validate(target: &Target, printer: &Printer, files: &[String]) -> Result<(), CliError> {
    let inputs = inputs(files)?;
    let client = connect(target)?;
    let mut grid = report_grid();
    let mut failed = false;
    for input in &inputs {
        let statements = statements(&input.sql);
        if statements.is_empty() {
            failed = true;
            grid.push(vec![
                text(input.label.as_str()),
                text("0"),
                text("error"),
                text("empty"),
                text("No SQL statements found."),
            ]);
            continue;
        }
        let mut clean = true;
        for (ix, statement) in statements.iter().enumerate() {
            let number = text((ix + 1).to_string());
            if !checkable(statement) {
                grid.push(vec![
                    text(input.label.as_str()),
                    number,
                    text("skipped"),
                    text("not_checkable"),
                    text("Only queries and data changes can be checked without running them."),
                ]);
                continue;
            }
            if let Err(error) =
                runtime::block_on(limited(target.timeout, client.explain(statement)))
            {
                clean = false;
                grid.push(vec![
                    text(input.label.as_str()),
                    number,
                    text("error"),
                    text("server"),
                    text(error.message),
                ]);
            }
        }
        failed |= !clean;
        if clean {
            grid.push(vec![
                text(input.label.as_str()),
                text("*"),
                text("ok"),
                text("validated"),
                text("The server accepted every checkable statement."),
            ]);
        }
    }
    crate::commands::release(&client);
    printer.grid(&grid)?;
    if failed {
        Err(CliError::shown(crate::error::Kind::Query))
    } else {
        Ok(())
    }
}

pub fn format(
    printer: &Printer,
    files: &[String],
    write: bool,
    lowercase: bool,
) -> Result<(), CliError> {
    let inputs = inputs(files)?;
    if write && inputs.iter().any(|input| input.path.is_none()) {
        return Err(CliError::usage(
            "`format --write` needs file paths, not stdin.",
        ));
    }
    for (ix, input) in inputs.iter().enumerate() {
        let mut formatted = format_sql(&input.sql, !lowercase);
        if !formatted.ends_with('\n') {
            formatted.push('\n');
        }
        match (&input.path, write) {
            (Some(path), true) => std::fs::write(path, formatted.as_bytes()).map_err(|error| {
                CliError::general(format!("Could not write {}: {error}", path.display()))
            })?,
            _ => {
                if ix > 0 {
                    printer.line("")?;
                }
                printer.line(formatted.trim_end_matches('\n'))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(sql: &str) -> Vec<&'static str> {
        lint_statement(sql)
            .into_iter()
            .map(|(rule, _)| rule)
            .collect()
    }

    #[test]
    fn lint_finds_the_usual_mistakes() {
        assert!(rules("select * from users").contains(&"select_star"));
        assert!(rules("SELECT id FROM users").contains(&"missing_limit"));
        assert!(rules("DELETE FROM users").contains(&"delete_without_where"));
        assert!(rules("UPDATE users SET a = 1").contains(&"update_without_where"));
        assert!(!rules("UPDATE users SET a = 1 WHERE id = 2").contains(&"update_without_where"));
        assert!(rules("SELECT a FROM x, y LIMIT 1").contains(&"implicit_join"));
        assert!(!rules("SELECT f(a, b) FROM x LIMIT 1").contains(&"implicit_join"));
    }

    #[test]
    fn words_inside_strings_do_not_count() {
        assert!(!rules("SELECT 'where' FROM t WHERE a = 'limit' LIMIT 1").contains(&"select_star"));
    }
}
