use domain::QueryLanguage;
use syntax::{TokenKind, highlight_line};

const INDENT: usize = 4;
const JOIN_PREFIXES: [&str; 6] = ["LEFT", "RIGHT", "INNER", "FULL", "CROSS", "OUTER"];
const CLAUSES: [&str; 8] = [
    "FROM",
    "WHERE",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "UNION",
    "EXCEPT",
    "RETURNING",
];

pub(crate) const SNIPPETS: [(&str, &str); 3] = [
    (
        "SELECT *",
        "SELECT *\nFROM public.users\nWHERE created_at >= now() - INTERVAL '7 days'\nLIMIT 100;",
    ),
    (
        "JOIN",
        "SELECT\n    u.id,\n    u.email,\n    o.total\nFROM public.users AS u\nJOIN public.orders AS o ON o.user_id = u.id\nORDER BY o.total DESC\nLIMIT 100;",
    ),
    (
        "CTE",
        "WITH recent AS (\n    SELECT *\n    FROM public.orders\n    WHERE placed_at >= now() - INTERVAL '30 days'\n)\nSELECT\n    status,\n    count(*) AS orders\nFROM recent\nGROUP BY status;",
    ),
];

fn split_indent(line: &str) -> (&str, &str) {
    let trimmed = line.trim_start();
    (&line[..line.len() - trimmed.len()], trimmed)
}

fn top_level_words(line: &str) -> Vec<(usize, &str)> {
    let bytes = line.as_bytes();
    let mut words = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(open) = quote {
            if byte == open {
                quote = None;
            }
            index += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' | b'`' => quote = Some(byte),
            b'-' if bytes.get(index + 1) == Some(&b'-') => break,
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                let boundary = start == 0 || !matches!(bytes[start - 1], b'.' | b'@' | b'$');
                if depth == 0 && boundary {
                    words.push((start, &line[start..index]));
                }
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    words
}

fn starts_clause(word: &str, previous: Option<&str>, next: Option<&str>) -> bool {
    let is = |candidate: Option<&str>, set: &[&str]| {
        candidate.is_some_and(|word| set.iter().any(|item| item.eq_ignore_ascii_case(word)))
    };
    let word_is = |set: &[&str]| is(Some(word), set);
    if word_is(&["FROM"]) {
        return !is(previous, &["DELETE", "DISTINCT"]);
    }
    if word_is(&CLAUSES) {
        return true;
    }
    if word_is(&["GROUP", "ORDER"]) {
        return is(next, &["BY"]);
    }
    if word_is(&JOIN_PREFIXES[..5]) {
        return is(next, &["JOIN", "OUTER"]);
    }
    if word_is(&["JOIN"]) {
        return !is(previous, &JOIN_PREFIXES);
    }
    false
}

fn split_clauses(line: &str, out: &mut Vec<String>) {
    let (indent, rest) = split_indent(line);
    let words = top_level_words(line);
    let breaks: Vec<usize> = words
        .iter()
        .enumerate()
        .filter(|(ix, (start, word))| {
            let previous = ix.checked_sub(1).and_then(|p| words.get(p)).map(|w| w.1);
            let next = words.get(ix + 1).map(|w| w.1);
            *start > indent.len() && starts_clause(word, previous, next)
        })
        .map(|(_, (start, _))| *start)
        .collect();
    if breaks.is_empty() {
        out.push(format!("{indent}{rest}"));
        return;
    }
    let mut from = indent.len();
    for at in breaks.into_iter().chain(std::iter::once(line.len())) {
        let piece = line[from..at].trim();
        if !piece.is_empty() {
            out.push(format!("{indent}{piece}"));
        }
        from = at;
    }
}

fn uppercase_keywords(line: &str) -> String {
    let highlighted = highlight_line(line);
    let mut text = line.to_string();
    for (range, kind) in highlighted.tokens {
        if matches!(kind, TokenKind::Keyword | TokenKind::Constant)
            && let Some(word) = text.get(range.clone())
        {
            let upper = word.to_ascii_uppercase();
            text.replace_range(range, &upper);
        }
    }
    text
}

fn normalize_indent(line: &str) -> String {
    let (indent, rest) = split_indent(line);
    if rest.is_empty() {
        return String::new();
    }
    let width: usize = indent
        .chars()
        .map(|ch| if ch == '\t' { INDENT } else { 1 })
        .sum();
    let width = width.div_ceil(INDENT) * INDENT;
    format!("{}{rest}", " ".repeat(width))
}

pub(crate) fn format_sql(text: &str) -> String {
    let mut split = Vec::new();
    for line in text.split('\n') {
        split_clauses(line.trim_end(), &mut split);
    }
    let mut out: Vec<String> = Vec::with_capacity(split.len());
    for line in split {
        let line = uppercase_keywords(&normalize_indent(&line));
        let blank = line.is_empty();
        if blank && out.last().is_none_or(|last| last.is_empty()) {
            continue;
        }
        out.push(line);
    }
    while out.last().is_some_and(|last| last.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

pub(crate) fn toggle_comment(line: &str) -> String {
    let (indent, rest) = split_indent(line);
    if let Some(uncommented) = rest.strip_prefix("-- ") {
        format!("{indent}{uncommented}")
    } else if let Some(uncommented) = rest.strip_prefix("--") {
        format!("{indent}{uncommented}")
    } else {
        format!("{indent}-- {rest}")
    }
}

pub(crate) fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("--"))
        .unwrap_or_default();
    if line.chars().count() > 80 {
        let cut: String = line.chars().take(79).collect();
        format!("{cut}…")
    } else {
        line.to_string()
    }
}

pub(crate) fn from_table(text: &str) -> Option<String> {
    let mut words = text.split_whitespace();
    while let Some(word) = words.next() {
        if word.eq_ignore_ascii_case("FROM") {
            let name = words.next()?;
            let name = name.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '.');
            let table = name.rsplit('.').next().unwrap_or(name);
            return (!table.is_empty()).then(|| table.to_string());
        }
    }
    None
}

const EXTENSIONS: [&str; 4] = ["sql", "cql", "js", "redis"];

pub(crate) const fn extension(language: QueryLanguage) -> &'static str {
    match language {
        QueryLanguage::Sql => EXTENSIONS[0],
        QueryLanguage::Cql => EXTENSIONS[1],
        QueryLanguage::MongoQuery => EXTENSIONS[2],
        QueryLanguage::RedisCommands => EXTENSIONS[3],
    }
}

pub(crate) fn split_extension(title: &str) -> (&str, Option<&str>) {
    match title.rsplit_once('.') {
        Some((stem, extension)) if EXTENSIONS.contains(&extension) => (stem, Some(extension)),
        _ => (title, None),
    }
}

pub(crate) fn file_name(title: &str, language: QueryLanguage) -> String {
    match split_extension(title) {
        (_, Some(_)) => title.to_owned(),
        (stem, None) => format!("{stem}.{}", extension(language)),
    }
}
