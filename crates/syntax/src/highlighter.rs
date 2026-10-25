use std::ops::Range;

use gpui::SharedString;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TokenKind {
    Keyword,
    Function,
    Type,
    String,
    Number,
    Comment,
    Operator,
    Punctuation,
    Constant,
}

#[derive(Clone, Debug)]
pub struct HighlightedLine {
    pub text: SharedString,
    pub tokens: Vec<(Range<usize>, TokenKind)>,
}

const KEYWORDS: &[&str] = &[
    "ALL",
    "AND",
    "AS",
    "ASC",
    "BETWEEN",
    "BY",
    "CASE",
    "COUNT",
    "CREATE",
    "DAY",
    "DELETE",
    "DESC",
    "DISTINCT",
    "ELSE",
    "END",
    "EXISTS",
    "FILTER",
    "FROM",
    "FULL",
    "GROUP",
    "HAVING",
    "HOUR",
    "ILIKE",
    "IN",
    "INNER",
    "INSERT",
    "INTERVAL",
    "INTO",
    "IS",
    "JOIN",
    "LEFT",
    "LIKE",
    "LIMIT",
    "MATCH",
    "MINUTE",
    "NOT",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OUTER",
    "OVER",
    "PARTITION",
    "RETURNING",
    "RIGHT",
    "SCAN",
    "SELECT",
    "SET",
    "TABLE",
    "THEN",
    "UNION",
    "UPDATE",
    "VALUES",
    "VIEW",
    "WHEN",
    "WHERE",
    "WITH",
];

const CONSTANTS: &[&str] = &["NULL", "TRUE", "FALSE"];

const TYPES: &[&str] = &[
    "BIGINT",
    "BOOLEAN",
    "DATE",
    "INT",
    "INTEGER",
    "JSONB",
    "NUMERIC",
    "TEXT",
    "TIMESTAMPTZ",
    "UUID",
    "VARCHAR",
];

pub fn highlight(source: &str) -> Vec<HighlightedLine> {
    if source.is_empty() {
        return vec![highlight_line("")];
    }
    source.lines().map(highlight_line).collect()
}

pub fn highlight_line(line: &str) -> HighlightedLine {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < len {
        let start = i;
        let byte = bytes[i];
        let kind = match byte {
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                i = len;
                TokenKind::Comment
            }
            b'\'' | b'"' => {
                i += 1;
                while i < len && bytes[i] != byte {
                    i += 1;
                }
                i = (i + 1).min(len);
                TokenKind::String
            }
            b'0'..=b'9' => {
                while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                TokenKind::Number
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let called = line[i..].trim_start().starts_with('(');
                match classify(&line[start..i], called) {
                    Some(kind) => kind,
                    None => continue,
                }
            }
            b' ' | b'\t' => {
                i += 1;
                continue;
            }
            b'=' | b'<' | b'>' | b'!' | b'+' | b'-' | b'*' | b'/' | b'%' | b'|' | b':' => {
                i += 1;
                TokenKind::Operator
            }
            _ => {
                i += line[i..].chars().next().map_or(1, char::len_utf8);
                TokenKind::Punctuation
            }
        };
        tokens.push((start..i, kind));
    }

    HighlightedLine {
        text: SharedString::from(line.to_owned()),
        tokens,
    }
}

fn classify(word: &str, called: bool) -> Option<TokenKind> {
    let matches = |set: &[&str]| set.iter().any(|item| item.eq_ignore_ascii_case(word));
    if matches(CONSTANTS) {
        Some(TokenKind::Constant)
    } else if matches(KEYWORDS) {
        Some(TokenKind::Keyword)
    } else if matches(TYPES) {
        Some(TokenKind::Type)
    } else if called {
        Some(TokenKind::Function)
    } else {
        None
    }
}
