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
    brackets: bool,
    nested: bool,
    quoted_backslash: bool,
    hash_comments: &'static [&'static str],
}

impl<'a> Scanner<'a> {
    fn new(input: &'a str, driver: Option<DriverKind>) -> Self {
        Self {
            input,
            bytes: input.as_bytes(),
            index: 0,
            backslash: driver.is_none_or(backslash_escapes),
            brackets: matches!(driver, Some(DriverKind::SqlServer | DriverKind::Sqlite)),
            quoted_backslash: driver.is_some_and(backslash_escapes),
            hash_comments: match driver {
                Some(DriverKind::MySql | DriverKind::MariaDb) => &["#"],
                Some(DriverKind::ClickHouse) => &["# ", "#!"],
                _ => &[],
            },
            nested: matches!(
                driver,
                Some(
                    DriverKind::Postgres
                        | DriverKind::CockroachDb
                        | DriverKind::DuckDb
                        | DriverKind::SqlServer
                )
            ),
        }
    }

    fn at_block_comment(&self) -> bool {
        self.bytes[self.index..].starts_with(b"/*")
    }

    fn skip_comment(&mut self) -> bool {
        let rest = &self.bytes[self.index..];
        if rest.starts_with(b"--")
            || self
                .hash_comments
                .iter()
                .any(|mark| rest.starts_with(mark.as_bytes()))
        {
            self.skip_line_comment();
        } else if self.at_block_comment() {
            self.skip_block_comment();
        } else {
            return false;
        }
        true
    }

    fn only_comments(mut self) -> bool {
        while let Some(next) = self.input[self.index..].chars().next() {
            if next.is_whitespace() {
                self.index += next.len_utf8();
            } else if !self.skip_comment() {
                return false;
            }
        }
        true
    }

    fn skip_token(&mut self) -> bool {
        if self.skip_comment() {
            return true;
        }
        match self.bytes[self.index] {
            b'\'' => self.skip_string(),
            quote @ (b'"' | b'`') => self.skip_quoted(quote),
            b'[' if self.brackets => self.skip_quoted(b']'),
            b'$' if !self.input[..self.index]
                .ends_with(|c: char| is_identifier_char(c) || !c.is_ascii()) =>
            {
                self.skip_dollar_quote()
            }
            _ => return false,
        }
        true
    }

    fn skip_line_comment(&mut self) {
        while self.index < self.bytes.len() && self.bytes[self.index] != b'\n' {
            self.index += 1;
        }
    }

    fn skip_block_comment(&mut self) {
        self.index += 2;
        let mut depth = 1;
        while self.index < self.bytes.len() && depth > 0 {
            let rest = &self.bytes[self.index..];
            if rest.starts_with(b"*/") {
                depth -= 1;
                self.index += 2;
            } else if self.nested && rest.starts_with(b"/*") {
                depth += 1;
                self.index += 2;
            } else {
                self.index += 1;
            }
        }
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
            if self.quoted_backslash && quote == b'"' && self.bytes[self.index] == b'\\' {
                self.index = (self.index + 2).min(self.bytes.len());
                continue;
            }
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

fn opens_block(before: &str) -> bool {
    const PLAIN: &[&str] = &[
        "select", "with", "insert", "update", "delete", "from", "values", "explain", "merge",
        "replace",
    ];
    const ROUTINES: &[&str] = &[
        "procedure",
        "proc",
        "function",
        "trigger",
        "event",
        "package",
    ];
    let first = next_word(before);
    if matches!(first.as_str(), "create" | "alter") {
        return before
            .split(|c: char| !is_identifier_char(c))
            .any(|word| ROUTINES.iter().any(|name| word.eq_ignore_ascii_case(name)));
    }
    !PLAIN.contains(&first.as_str())
}

fn push_range(
    input: &str,
    driver: Option<DriverKind>,
    start: usize,
    end: usize,
    ranges: &mut Vec<Range<usize>>,
) {
    let raw = &input[start..end];
    if Scanner::new(raw, driver).only_comments() {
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

pub fn has_nested_comment(driver: DriverKind, input: &str) -> bool {
    let mut scanner = Scanner::new(input, Some(driver));
    while scanner.index < scanner.bytes.len() {
        if scanner.at_block_comment() {
            let inside = &input[scanner.index + 2..];
            if inside
                .find("/*")
                .is_some_and(|open| inside.find("*/").is_none_or(|close| open < close))
            {
                return true;
            }
        }
        if !scanner.skip_token() {
            scanner.index += 1;
        }
    }
    false
}

pub fn keywords_only(driver: DriverKind, input: &str) -> String {
    let mut scanner = Scanner::new(input, Some(driver));
    let mut out = String::with_capacity(input.len());
    let mut copied = 0;
    while scanner.index < scanner.bytes.len() {
        let start = scanner.index;
        if scanner.skip_token() {
            out.push_str(&input[copied..start]);
            out.push(' ');
            copied = scanner.index;
        } else {
            scanner.index += 1;
        }
    }
    out.push_str(&input[copied..]);
    out
}

pub fn has_lone_return(input: &str) -> bool {
    input.replace("\r\n", "").contains('\r')
}

pub const fn backslash_escapes(driver: DriverKind) -> bool {
    matches!(
        driver,
        DriverKind::MySql | DriverKind::MariaDb | DriverKind::ClickHouse
    )
}

pub fn statement_ranges(input: &str) -> Vec<Range<usize>> {
    ranges(input, None)
}

fn ranges(input: &str, driver: Option<DriverKind>) -> Vec<Range<usize>> {
    let mut scanner = Scanner::new(input, driver);
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut delimiter: Option<&str> = None;

    while scanner.index < scanner.bytes.len() {
        let index = scanner.index;
        if let Some(custom) = delimiter
            && scanner.bytes[index..].starts_with(custom.as_bytes())
        {
            push_range(input, driver, start, index, &mut ranges);
            scanner.index = index + custom.len();
            start = scanner.index;
            continue;
        }
        if matches!(scanner.bytes[index], b'd' | b'D')
            && Scanner::new(&input[start..index], driver).only_comments()
            && let Some((line_end, token)) = delimiter_directive(input, index)
        {
            delimiter = (token != ";").then_some(token);
            depth = 0;
            scanner.index = line_end;
            start = line_end;
            continue;
        }
        if scanner.skip_token() {
            continue;
        }
        let custom = delimiter.is_some();
        match scanner.bytes[index] {
            b'b' | b'B' if !custom && keyword_at(scanner.input, index, "begin") => {
                if !TRANSACTION_WORDS.contains(&next_word(&scanner.input[index + 5..]).as_str())
                    && opens_block(&input[start..index])
                {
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
                push_range(input, driver, start, index + 1, &mut ranges);
                start = index + 1;
                scanner.index += 1;
            }
            _ => scanner.index += 1,
        }
    }

    if start < input.len() {
        push_range(input, driver, start, input.len(), &mut ranges);
    }
    ranges
}

pub fn split_statements(input: &str) -> Vec<Statement<'_>> {
    statements(input, statement_ranges(input))
}

pub fn split_statements_for(driver: DriverKind, input: &str) -> Vec<Statement<'_>> {
    statements(input, ranges(input, Some(driver)))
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
        let nested = |sql: &str| has_nested_comment(DriverKind::DuckDb, sql);
        assert!(nested("SELECT 1 /* /* */ ' */; DROP TABLE t; --'"));
        assert!(nested("SELECT 2*/* x /* */ 1"));
        assert!(nested("/*/ /* */"));
        assert!(!nested("/* a */ SELECT 1 /* b */"));
        assert!(!nested("SELECT * FROM 'data/*/*.parquet'"));
        assert!(nested("SELECT '\\' /* /* */ ' */, 2 --'"));
    }

    #[test]
    fn brackets_and_dollars_in_names_hide_nothing() {
        let count = |driver, sql: &str| split_statements_for(driver, sql).len();
        let sql = "SELECT 1 AS [a'b]; DELETE FROM t; --'";
        assert_eq!(count(DriverKind::Sqlite, sql), 2);
        assert_eq!(count(DriverKind::SqlServer, sql), 2);
        assert_eq!(count(DriverKind::DuckDb, "SELECT [1, 2]; SELECT 2"), 2);
        for sql in [
            "SELECT 1 AS a$b$; DELETE FROM t; --$b$",
            "SELECT 1 AS é$$; DELETE FROM t; --$$",
            "SELECT 1 /* /* */ ' */; DELETE FROM t; --'",
        ] {
            assert_eq!(count(DriverKind::DuckDb, sql), 2, "{sql}");
        }
        assert_eq!(count(DriverKind::MySql, "SELECT 1 /* /* */; SELECT 2"), 2);
        assert_eq!(count(DriverKind::MySql, "# don't\nSELECT 1; SELECT 2"), 2);
        assert_eq!(
            count(DriverKind::ClickHouse, "# don't\nSELECT 1; SELECT 2"),
            2
        );
        let routine = "# note\nDELIMITER //\nSELECT 1; SELECT 2 //";
        assert_eq!(count(DriverKind::MySql, routine), 1);
        assert_eq!(count(DriverKind::SqlServer, "/* /* */ -- */ SELECT 1"), 1);
        assert_eq!(count(DriverKind::Postgres, "SELECT 1; /* /* */ */"), 1);
    }

    #[test]
    fn unusual_spaces_after_the_last_statement_are_ignored() {
        for space in ["\u{a0}", "\u{3000}", "\u{b}", "\u{feff}"] {
            for tail in ["", "-- note", "\n"] {
                let sql = format!("SELECT 1;{space}{tail}");
                let _ = split_statements_for(DriverKind::MySql, &sql);
                if space != "\u{feff}" {
                    assert_eq!(texts(&sql), ["SELECT 1;"], "{sql:?}");
                }
            }
        }
    }

    #[test]
    fn any_mix_of_tokens_gives_ordered_ranges() {
        const PIECES: &[&str] = &[
            "'",
            "\"",
            "`",
            "[",
            "]",
            "$",
            "$$",
            "$a$",
            "\\",
            "/*",
            "*/",
            "--",
            "#",
            "# ",
            "\n",
            "\r",
            " ",
            ";",
            "\u{a0}",
            "\u{3000}",
            "\u{b}",
            "é",
            "漢",
            "E'",
            "begin",
            " begin ",
            " end ",
            "create trigger ",
            "select ",
            "delimiter ",
            "DELIMITER $$\n",
            "/*!50000 ",
            "a",
            "1",
        ];
        let mut seed = 7u64;
        for _ in 0..20_000 {
            let mut sql = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                sql.push_str(PIECES[(seed >> 33) as usize % PIECES.len()]);
            }
            for driver in [
                None,
                Some(DriverKind::MySql),
                Some(DriverKind::Postgres),
                Some(DriverKind::Sqlite),
                Some(DriverKind::SqlServer),
                Some(DriverKind::ClickHouse),
            ] {
                let mut last = 0;
                for range in ranges(&sql, driver) {
                    assert!(last <= range.start && range.start < range.end, "{sql:?}");
                    assert!(sql.get(range.clone()).is_some(), "{sql:?}");
                    last = range.end;
                }
                if let Some(driver) = driver {
                    keywords_only(driver, &sql);
                    has_nested_comment(driver, &sql);
                }
            }
        }
    }

    #[test]
    fn a_column_called_begin_does_not_open_a_block() {
        for sql in [
            "SELECT * FROM e ORDER BY begin DESC; DELETE FROM e",
            "CREATE TABLE e (begin TEXT); DELETE FROM e",
        ] {
            assert_eq!(texts(sql).len(), 2, "{sql}");
        }
        assert_eq!(
            texts("# note\nCREATE PROCEDURE p() BEGIN SELECT 1; END; SELECT 2").len(),
            2
        );
        assert_eq!(texts("DECLARE x INT; SELECT 1").len(), 2);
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
