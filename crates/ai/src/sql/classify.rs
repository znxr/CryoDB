use serde::{Deserialize, Serialize};

use super::tokens::{Token, statements, tokenize, tokenize_mysql};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatementKind {
    Read,
    Transaction,
    Session,
    Other,
    Write,
    Schema,
}

impl StatementKind {
    pub const fn is_read_only(self) -> bool {
        matches!(self, Self::Read)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Transaction => "transaction control",
            Self::Session => "session setting",
            Self::Other => "unrecognized statement",
            Self::Write => "data change",
            Self::Schema => "schema change",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SqlClassification {
    pub kind: StatementKind,
    pub statements: usize,
}

impl SqlClassification {
    pub const fn is_read_only(self) -> bool {
        self.statements > 0 && self.kind.is_read_only()
    }
}

const WRITE_KEYWORDS: [&str; 14] = [
    "INSERT", "UPDATE", "DELETE", "MERGE", "REPLACE", "UPSERT", "COPY", "LOAD", "CALL", "EXEC",
    "EXECUTE", "DO", "HANDLER", "LOCK",
];
const SCHEMA_KEYWORDS: [&str; 16] = [
    "CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME", "COMMENT", "GRANT", "REVOKE", "REINDEX",
    "VACUUM", "ANALYZE", "CLUSTER", "REFRESH", "OPTIMIZE", "ATTACH", "DETACH",
];
const TRANSACTION_KEYWORDS: [&str; 7] = [
    "BEGIN",
    "START",
    "COMMIT",
    "ROLLBACK",
    "SAVEPOINT",
    "RELEASE",
    "END",
];
const SESSION_KEYWORDS: [&str; 8] = [
    "SET",
    "RESET",
    "USE",
    "DISCARD",
    "PREPARE",
    "DEALLOCATE",
    "LISTEN",
    "UNLISTEN",
];
const READ_KEYWORDS: [&str; 6] = ["SELECT", "VALUES", "TABLE", "SHOW", "DESCRIBE", "DESC"];
const MUTATING_PRAGMAS: [&str; 5] = [
    "optimize",
    "wal_checkpoint",
    "incremental_vacuum",
    "shrink_memory",
    "vacuum",
];

pub fn classify_sql(sql: &str) -> SqlClassification {
    let plain = classify_tokens(&tokenize(sql));
    if !sql.contains(['#', '-', '"']) {
        return plain;
    }
    let mysql = classify_tokens(&tokenize_mysql(sql));
    SqlClassification {
        kind: plain.kind.max(mysql.kind),
        statements: plain.statements.max(mysql.statements),
    }
}

fn classify_tokens(tokens: &[Token]) -> SqlClassification {
    let mut kind = StatementKind::Read;
    let mut count = 0usize;
    for statement in statements(tokens) {
        count += 1;
        kind = kind.max(classify_statement(statement));
    }
    SqlClassification {
        kind: if count == 0 {
            StatementKind::Other
        } else {
            kind
        },
        statements: count,
    }
}

const OPAQUE_SQL: [&str; 5] = ["/*!", "/*m!", "u&\"", "u&'", "\\'"];

fn has_nested_comment(sql: &str) -> bool {
    sql.match_indices("/*").any(|(index, _)| {
        let inside = &sql[index + 2..];
        inside
            .find("/*")
            .is_some_and(|open| inside.find("*/").is_none_or(|close| open < close))
    })
}

pub fn is_single_statement(sql: &str) -> bool {
    !hides_statements(sql) && classify_sql(sql).statements <= 1
}

pub fn hides_statements(sql: &str) -> bool {
    let lower = sql.to_ascii_lowercase();
    OPAQUE_SQL.iter().any(|mark| lower.contains(mark))
        || has_nested_comment(sql)
        || sql.replace("\r\n", "").contains('\r')
}

pub fn is_read_only_sql(sql: &str) -> bool {
    !hides_statements(sql) && classify_sql(sql).is_read_only()
}

fn classify_statement(tokens: &[Token]) -> StatementKind {
    let start = tokens
        .iter()
        .position(|token| *token != Token::LParen)
        .unwrap_or(tokens.len());
    let tokens = &tokens[start..];
    let Some(first) = tokens.first().and_then(Token::keyword) else {
        return StatementKind::Other;
    };
    let first = first.to_ascii_uppercase();
    let first = first.as_str();
    if first == "EXPLAIN" {
        return classify_explain(&tokens[1..]);
    }
    if first == "WITH" {
        return if contains_keyword(tokens, &["INSERT", "UPDATE", "DELETE", "MERGE"]) {
            StatementKind::Write
        } else {
            classify_select(tokens)
        };
    }
    if first == "SELECT" {
        return classify_select(tokens);
    }
    if first == "PRAGMA" {
        return classify_pragma(&tokens[1..]);
    }
    if READ_KEYWORDS.contains(&first) {
        return StatementKind::Read;
    }
    if WRITE_KEYWORDS.contains(&first) {
        return StatementKind::Write;
    }
    if SCHEMA_KEYWORDS.contains(&first) {
        return StatementKind::Schema;
    }
    if TRANSACTION_KEYWORDS.contains(&first) {
        return StatementKind::Transaction;
    }
    if SESSION_KEYWORDS.contains(&first) {
        return StatementKind::Session;
    }
    StatementKind::Other
}

fn classify_explain(tokens: &[Token]) -> StatementKind {
    const OPTIONS: [&str; 12] = [
        "ANALYZE", "VERBOSE", "COSTS", "BUFFERS", "FORMAT", "SETTINGS", "WAL", "TIMING", "SUMMARY",
        "QUERY", "PLAN", "EXTENDED",
    ];
    let mut index = 0usize;
    if tokens.first() == Some(&Token::LParen) {
        let close = tokens
            .iter()
            .position(|token| *token == Token::RParen)
            .unwrap_or(tokens.len());
        index = close + 1;
    }
    while let Some(word) = tokens.get(index).and_then(Token::keyword) {
        let upper = word.to_ascii_uppercase();
        if OPTIONS.contains(&upper.as_str())
            || matches!(
                upper.as_str(),
                "TEXT" | "JSON" | "XML" | "YAML" | "TREE" | "TRADITIONAL"
            )
        {
            index += 1;
            continue;
        }
        break;
    }
    if tokens.get(index) == Some(&Token::Equals) {
        index += 2;
    }
    match tokens.get(index..) {
        Some(rest) if !rest.is_empty() => match classify_statement(rest) {
            StatementKind::Other => StatementKind::Read,
            kind => kind,
        },
        _ => StatementKind::Read,
    }
}

fn classify_select(tokens: &[Token]) -> StatementKind {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            Token::Word(word) if depth == 0 => {
                if word.eq_ignore_ascii_case("INTO") {
                    return StatementKind::Write;
                }
                if word.eq_ignore_ascii_case("FOR")
                    && tokens.get(index + 1).is_some_and(|next| {
                        next.is_keyword("UPDATE")
                            || next.is_keyword("SHARE")
                            || next.is_keyword("NO")
                            || next.is_keyword("KEY")
                    })
                {
                    return StatementKind::Write;
                }
            }
            _ => {}
        }
    }
    StatementKind::Read
}

fn classify_pragma(tokens: &[Token]) -> StatementKind {
    if tokens.contains(&Token::Equals) {
        return StatementKind::Session;
    }
    let name = tokens
        .iter()
        .take_while(|token| **token != Token::LParen)
        .filter_map(Token::identifier)
        .last();
    match name {
        Some(name)
            if MUTATING_PRAGMAS
                .iter()
                .any(|pragma| name.eq_ignore_ascii_case(pragma)) =>
        {
            StatementKind::Write
        }
        _ => StatementKind::Read,
    }
}

fn contains_keyword(tokens: &[Token], keywords: &[&str]) -> bool {
    tokens.iter().filter_map(Token::keyword).any(|word| {
        keywords
            .iter()
            .any(|keyword| word.eq_ignore_ascii_case(keyword))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(sql: &str) -> StatementKind {
        classify_sql(sql).kind
    }

    #[test]
    fn reads_are_recognized() {
        for sql in [
            "SELECT 1",
            "  select * from users where id = 1;",
            "(SELECT 1) UNION (SELECT 2)",
            "WITH t AS (SELECT 1) SELECT * FROM t",
            "SHOW TABLES",
            "DESCRIBE users",
            "VALUES (1), (2)",
            "EXPLAIN SELECT * FROM users",
            "EXPLAIN (ANALYZE, BUFFERS) SELECT 1",
            "EXPLAIN FORMAT=JSON SELECT 1",
            "PRAGMA table_info('users')",
            "SELECT 'DELETE FROM x' AS text -- DROP TABLE y",
            "SELECT \"update\" FROM t",
        ] {
            assert_eq!(kind(sql), StatementKind::Read, "{sql}");
            assert!(is_read_only_sql(sql), "{sql}");
        }
    }

    #[test]
    fn writes_and_schema_changes_are_caught() {
        assert_eq!(kind("INSERT INTO t VALUES (1)"), StatementKind::Write);
        assert_eq!(kind("update users set name = 'x'"), StatementKind::Write);
        assert_eq!(
            kind("WITH gone AS (DELETE FROM t RETURNING *) SELECT * FROM gone"),
            StatementKind::Write
        );
        assert_eq!(
            kind("SELECT * INTO backup FROM users"),
            StatementKind::Write
        );
        assert_eq!(
            kind("SELECT * FROM jobs FOR UPDATE SKIP LOCKED"),
            StatementKind::Write
        );
        assert_eq!(
            kind("EXPLAIN ANALYZE DELETE FROM users"),
            StatementKind::Write
        );
        assert_eq!(
            kind("CREATE INDEX CONCURRENTLY i ON t (a)"),
            StatementKind::Schema
        );
        assert_eq!(kind("drop table users"), StatementKind::Schema);
        assert_eq!(kind("CALL refresh()"), StatementKind::Write);
        assert_eq!(kind("DO $$ BEGIN PERFORM 1; END $$"), StatementKind::Write);
        assert_eq!(kind("PRAGMA journal_mode = WAL"), StatementKind::Session);
        assert_eq!(
            kind("PRAGMA wal_checkpoint(TRUNCATE)"),
            StatementKind::Write
        );
        assert_eq!(kind("BEGIN"), StatementKind::Transaction);
        assert_eq!(kind("SET search_path TO app"), StatementKind::Session);
    }

    #[test]
    fn the_most_dangerous_statement_wins() {
        let classification = classify_sql("SELECT 1; DROP TABLE users; SELECT 2");
        assert_eq!(classification.kind, StatementKind::Schema);
        assert_eq!(classification.statements, 3);
        assert!(!classification.is_read_only());
    }

    #[test]
    fn empty_or_comment_only_sql_is_not_read_only() {
        assert!(!is_read_only_sql(""));
        assert!(!is_read_only_sql("-- nothing"));
        assert_eq!(kind("frobnicate"), StatementKind::Other);
    }

    #[test]
    fn constructs_that_can_hide_a_write_are_not_read_only() {
        for sql in [
            "SELECT 'x' /*!INTO*/ /*!OUTFILE '/tmp/x'*/",
            "SELECT 1 /*M!100100 INTO OUTFILE '/tmp/x' */",
            "SELECT U&\"dbl\\0069nk_exec\"('dbname=x', 'DELETE FROM t')",
            "SELECT u&'\\0041'",
            "SELECT '\\'; ATTACH DATABASE '/tmp/other.db' AS o; --'",
            "SELECT * FROM users #'\nINTO #\nOUTFILE '/var/lib/mysql-files/x' -- '",
            "SELECT 1 --1 INTO OUTFILE '/tmp/x'",
            "SELECT \"a\\\"\" INTO OUTFILE '/tmp/x' -- \"",
            "--\rCOPY(SELECT 1) TO '/tmp/x' /*\nSELECT 1 */",
        ] {
            assert!(!is_read_only_sql(sql), "{sql}");
        }
        assert!(is_read_only_sql("-- note\r\nSELECT 1\r\n"));
        assert!(is_read_only_sql(
            "SELECT 1 /* note */ FROM t WHERE a = 'it''s'"
        ));
    }
}
