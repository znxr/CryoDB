use std::ops::Range;

use domain::DriverKind;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Statement<'a> {
    pub text: &'a str,
    pub span: Range<usize>,
}

impl<'a> Statement<'a> {
    pub fn executable(&self) -> &'a str {
        self.text
            .trim_end_matches(|c: char| c == ';' || c.is_whitespace())
    }
}

pub fn strip_leading_comments(mut input: &str) -> &str {
    loop {
        let trimmed = input.trim_start();
        if let Some(rest) = trimmed.strip_prefix("--") {
            match rest.find('\n') {
                Some(pos) => input = &rest[pos + 1..],
                None => return "",
            }
        } else if let Some(rest) = trimmed.strip_prefix("/*") {
            match rest.find("*/") {
                Some(pos) => input = &rest[pos + 2..],
                None => return "",
            }
        } else {
            return trimmed;
        }
    }
}

fn is_identifier_char(value: char) -> bool {
    value.is_ascii_alphanumeric() || value == '_' || value == '$'
}

fn next_word(input: &str) -> String {
    let rest = strip_leading_comments(input);
    let end = rest
        .find(|value: char| !is_identifier_char(value))
        .unwrap_or(rest.len());
    rest[..end].to_ascii_lowercase()
}

fn keyword_at(input: &str, index: usize, keyword: &str) -> bool {
    let bytes = input.as_bytes();
    let end = index + keyword.len();
    let Some(candidate) = input.get(index..end) else {
        return false;
    };
    if !candidate.eq_ignore_ascii_case(keyword) {
        return false;
    }
    let before = index
        .checked_sub(1)
        .map_or(' ', |previous| bytes[previous] as char);
    let after = bytes.get(end).map_or(' ', |next| *next as char);
    !is_identifier_char(before) && !is_identifier_char(after)
}

const TRANSACTION_WORDS: &[&str] = &[
    "",
    "transaction",
    "work",
    "deferred",
    "immediate",
    "exclusive",
    "isolation",
    "read",
    "deferrable",
    "not",
];

const NON_BLOCK_ENDS: &[&str] = &["if", "case", "loop", "while", "repeat"];

struct Scanner<'a> {
    input: &'a str,
    bytes: &'a [u8],
    index: usize,
    backslash: bool,
}

impl Scanner<'_> {
    fn skip_line_comment(&mut self) {
        self.index += 2;
        while self.index < self.bytes.len() && self.bytes[self.index] != b'\n' {
            self.index += 1;
        }
    }

    fn skip_block_comment(&mut self) {
        self.index += 2;
        while self.index + 1 < self.bytes.len()
            && !(self.bytes[self.index] == b'*' && self.bytes[self.index + 1] == b'/')
        {
            self.index += 1;
        }
        self.index = (self.index + 2).min(self.bytes.len());
    }

    fn escape_prefix(&self) -> bool {
        self.input[..self.index]
            .strip_suffix(['e', 'E'])
            .is_some_and(|before| !before.ends_with(is_identifier_char))
    }

    fn skip_string(&mut self) {
        let backslash = self.backslash || self.escape_prefix();
        self.index += 1;
        while self.index < self.bytes.len() {
            match self.bytes[self.index] {
                b'\\' if backslash => self.index = (self.index + 2).min(self.bytes.len()),
                b'\'' => {
                    self.index += 1;
                    return;
                }
                _ => self.index += 1,
            }
        }
    }

    fn skip_quoted(&mut self, quote: u8) {
        self.index += 1;
        while self.index < self.bytes.len() {
            if self.bytes[self.index] == quote {
                if self.bytes.get(self.index + 1) == Some(&quote) {
                    self.index += 2;
                    continue;
                }
                self.index += 1;
                return;
            }
            self.index += 1;
        }
    }

    fn skip_dollar_quote(&mut self) {
        let start = self.index;
        let mut end = start + 1;
        while end < self.bytes.len()
            && (self.bytes[end].is_ascii_alphanumeric() || self.bytes[end] == b'_')
        {
            end += 1;
        }
        if self.bytes.get(end) != Some(&b'$') {
            self.index += 1;
            return;
        }
        let tag = &self.bytes[start..=end];
        self.index = end + 1;
        while self.index + tag.len() <= self.bytes.len() {
            if &self.bytes[self.index..self.index + tag.len()] == tag {
                self.index += tag.len();
                return;
            }
            self.index += 1;
        }
        self.index = self.bytes.len();
    }
}

fn push_range(input: &str, start: usize, end: usize, ranges: &mut Vec<Range<usize>>) {
    let raw = &input[start..end];
    if strip_leading_comments(raw).is_empty() {
        return;
    }
    let leading = raw.len() - raw.trim_start().len();
    let trailing = raw.len() - raw.trim_end().len();
    ranges.push(start + leading..end - trailing);
}

const DELIMITER_KEYWORD: &str = "delimiter";

fn delimiter_directive(input: &str, index: usize) -> Option<(usize, &str)> {
    if !keyword_at(input, index, DELIMITER_KEYWORD) {
        return None;
    }
    let after = index + DELIMITER_KEYWORD.len();
    let line_end = input[after..]
        .find('\n')
        .map_or(input.len(), |offset| after + offset);
    let line = &input[after..line_end];
    if !line.starts_with([' ', '\t']) {
        return None;
    }
    let token = line.split_whitespace().next()?;
    Some((line_end, token))
}

pub fn has_nested_comment(input: &str) -> bool {
    input.match_indices("/*").any(|(index, _)| {
        let inside = &input[index + 2..];
        inside
            .find("/*")
            .is_some_and(|open| inside.find("*/").is_none_or(|close| open < close))
    })
}

pub const fn backslash_escapes(driver: DriverKind) -> bool {
    matches!(
        driver,
        DriverKind::MySql | DriverKind::MariaDb | DriverKind::ClickHouse
    )
}

pub fn statement_ranges(input: &str) -> Vec<Range<usize>> {
    ranges(input, true)
}

fn ranges(input: &str, backslash: bool) -> Vec<Range<usize>> {
    let mut scanner = Scanner {
        input,
        bytes: input.as_bytes(),
        index: 0,
        backslash,
    };
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut delimiter: Option<&str> = None;

    while scanner.index < scanner.bytes.len() {
        let index = scanner.index;
        if let Some(custom) = delimiter
            && scanner.bytes[index..].starts_with(custom.as_bytes())
        {
            push_range(input, start, index, &mut ranges);
            scanner.index = index + custom.len();
            start = scanner.index;
            continue;
        }
        if matches!(scanner.bytes[index], b'd' | b'D')
            && strip_leading_comments(&input[start..index]).is_empty()
            && let Some((line_end, token)) = delimiter_directive(input, index)
        {
            delimiter = (token != ";").then_some(token);
            depth = 0;
            scanner.index = line_end;
            start = line_end;
            continue;
        }
        let custom = delimiter.is_some();
        match scanner.bytes[index] {
            b'-' if scanner.bytes.get(index + 1) == Some(&b'-') => scanner.skip_line_comment(),
            b'/' if scanner.bytes.get(index + 1) == Some(&b'*') => scanner.skip_block_comment(),
            b'\'' => scanner.skip_string(),
            quote @ (b'"' | b'`') => scanner.skip_quoted(quote),
            b'$' => scanner.skip_dollar_quote(),
            b'b' | b'B' if !custom && keyword_at(scanner.input, index, "begin") => {
                if !TRANSACTION_WORDS.contains(&next_word(&scanner.input[index + 5..]).as_str()) {
                    depth += 1;
                }
                scanner.index += 5;
            }
            b'e' | b'E' if !custom && keyword_at(scanner.input, index, "end") => {
                if depth > 0
                    && !NON_BLOCK_ENDS.contains(&next_word(&scanner.input[index + 3..]).as_str())
                {
                    depth -= 1;
                }
                scanner.index += 3;
            }
            b';' if !custom && depth == 0 => {
                push_range(input, start, index + 1, &mut ranges);
                start = index + 1;
                scanner.index += 1;
            }
            _ => scanner.index += 1,
        }
    }

    if start < input.len() {
        push_range(input, start, input.len(), &mut ranges);
    }
    ranges
}

pub fn split_statements(input: &str) -> Vec<Statement<'_>> {
    statements(input, statement_ranges(input))
}

pub fn split_statements_for(driver: DriverKind, input: &str) -> Vec<Statement<'_>> {
    statements(input, ranges(input, backslash_escapes(driver)))
}

fn statements(input: &str, spans: Vec<Range<usize>>) -> Vec<Statement<'_>> {
    spans
        .into_iter()
        .map(|span| Statement {
            text: &input[span.clone()],
            span,
        })
        .collect()
}

pub fn statement_at_offset(input: &str, offset: usize) -> Option<Statement<'_>> {
    let ranges = statement_ranges(input);
    let span = ranges
        .iter()
        .find(|span| offset <= span.end)
        .or(ranges.last())?
        .clone();
    Some(Statement {
        text: &input[span.clone()],
        span,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(sql: &str) -> Vec<&str> {
        split_statements(sql).into_iter().map(|s| s.text).collect()
    }

    #[test]
    fn splits_on_top_level_semicolons() {
        assert_eq!(
            texts("CREATE TABLE t (id INT);\nINSERT INTO t VALUES (1);"),
            ["CREATE TABLE t (id INT);", "INSERT INTO t VALUES (1);"]
        );
    }

    #[test]
    fn ignores_semicolons_in_strings_identifiers_and_comments() {
        assert_eq!(
            texts("SELECT 'a;b', \"c;d\", `e;f` FROM t -- x;y\n;\nSELECT 1"),
            ["SELECT 'a;b', \"c;d\", `e;f` FROM t -- x;y\n;", "SELECT 1"]
        );
        assert_eq!(texts("SELECT 1 /* ; */;"), ["SELECT 1 /* ; */;"]);
    }

    #[test]
    fn keeps_dollar_quoted_bodies_together() {
        let sql = "DO $$ BEGIN PERFORM 1; END $$;\nCREATE FUNCTION f() RETURNS int AS $body$ SELECT 1; $body$ LANGUAGE sql;\nSELECT 2;";
        let statements = texts(sql);
        assert_eq!(statements.len(), 3);
        assert!(statements[0].starts_with("DO $$"));
        assert!(statements[1].ends_with("LANGUAGE sql;"));
        assert_eq!(statements[2], "SELECT 2;");
    }

    #[test]
    fn keeps_compound_blocks_but_not_transaction_begins() {
        let sql = "CREATE PROCEDURE p() BEGIN IF 1 THEN SELECT 1; END IF; SELECT 2; END; SELECT 3;";
        assert_eq!(texts(sql).len(), 2);
        assert_eq!(
            texts("BEGIN ISOLATION LEVEL SERIALIZABLE; SELECT 1; COMMIT;").len(),
            3
        );
        assert_eq!(texts("BEGIN; SELECT 1; END;").len(), 3);
        let trigger =
            "CREATE TRIGGER t AFTER INSERT ON a BEGIN UPDATE b SET n = n + 1; END; SELECT 1";
        assert_eq!(texts(trigger).len(), 2);
    }

    #[test]
    fn identifiers_containing_keywords_do_not_open_blocks() {
        assert_eq!(texts("SELECT begin_at, ended FROM t; SELECT 2").len(), 2);
    }

    #[test]
    fn comment_only_tails_are_dropped() {
        assert_eq!(texts("SELECT 1; -- note"), ["SELECT 1;"]);
        assert!(texts("  -- only\n/* comments */ ").is_empty());
    }

    #[test]
    fn spans_point_back_into_the_input() {
        let sql = "  SELECT 1;\n\n  SELECT 2  ";
        for statement in split_statements(sql) {
            assert_eq!(&sql[statement.span.clone()], statement.text);
        }
        assert_eq!(split_statements(sql)[1].span, 15..23);
    }

    #[test]
    fn a_backslash_only_escapes_where_the_engine_says_so() {
        let sql = r"INSERT INTO t VALUES ('evil\', '; DROP TABLE p; --'); SELECT 1";
        let count = |driver, sql: &str| split_statements_for(driver, sql).len();
        for driver in [
            DriverKind::Postgres,
            DriverKind::Sqlite,
            DriverKind::DuckDb,
            DriverKind::SqlServer,
        ] {
            assert_eq!(count(driver, sql), 2, "{driver:?}");
        }
        assert_eq!(count(DriverKind::MySql, r"SELECT 'it\'s; x'; SELECT 2"), 2);
        assert_eq!(
            count(DriverKind::Postgres, r"SELECT E'it\'s; x'; SELECT 2"),
            2
        );
        assert_eq!(count(DriverKind::Postgres, r"SELECT name'a\'; SELECT 2"), 2);
    }

    #[test]
    fn nested_comments_are_noticed() {
        assert!(has_nested_comment(
            "SELECT 1 /* /* */ ' */; DROP TABLE t; --'"
        ));
        assert!(has_nested_comment("SELECT 2*/* x /* */ 1"));
        assert!(has_nested_comment("/*/ /* */"));
        assert!(!has_nested_comment("/* a */ SELECT 1 /* b */"));
    }

    #[test]
    fn executable_text_drops_the_terminator() {
        let statement = &split_statements("SELECT 1 ;")[0];
        assert_eq!(statement.executable(), "SELECT 1");
    }

    #[test]
    fn finds_the_statement_under_the_cursor() {
        let sql = "SELECT 1;\nSELECT 2";
        assert_eq!(
            statement_at_offset(sql, 2).map(|s| s.text),
            Some("SELECT 1;")
        );
        let second = sql.find("SELECT 2").unwrap_or_default() + 2;
        assert_eq!(
            statement_at_offset(sql, second).map(|s| s.text),
            Some("SELECT 2")
        );
        assert_eq!(
            statement_at_offset(sql, 999).map(|s| s.text),
            Some("SELECT 2")
        );
        assert_eq!(statement_at_offset("  ", 0), None);
    }

    #[test]
    fn strips_leading_comments() {
        assert_eq!(
            strip_leading_comments("-- a\n/* b */\n  SELECT * FROM users;"),
            "SELECT * FROM users;"
        );
        assert_eq!(strip_leading_comments("/* open"), "");
    }

    #[test]
    fn mysql_delimiter_directives_change_the_terminator() {
        let sql = "DELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END //\nDELIMITER ;\nSELECT 3;\nSELECT 4";
        assert_eq!(
            texts(sql),
            [
                "CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END",
                "SELECT 3;",
                "SELECT 4"
            ]
        );
    }

    #[test]
    fn custom_delimiters_win_over_dollar_quotes_and_respect_strings() {
        let sql = "delimiter $$\nSELECT '$$;' $$\nSELECT 2;\nSELECT 3 $$";
        assert_eq!(texts(sql), ["SELECT '$$;'", "SELECT 2;\nSELECT 3"]);
    }

    #[test]
    fn delimiter_is_only_a_directive_at_statement_start() {
        assert_eq!(
            texts("SELECT delimiter FROM t; SELECT 1"),
            ["SELECT delimiter FROM t;", "SELECT 1"]
        );
        assert_eq!(
            texts("-- note\nDELIMITER ;;\nSELECT 1;; SELECT 2"),
            ["SELECT 1", "SELECT 2"]
        );
    }

    #[test]
    fn unicode_input_is_safe() {
        assert_eq!(
            texts("SELECT 'ñandú'; SELECT 'café' AS señal"),
            ["SELECT 'ñandú';", "SELECT 'café' AS señal"]
        );
    }
}
