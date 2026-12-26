use super::split::{has_lone_return, strip_leading_comments};

const ROW_KEYWORDS: &[&str] = &[
    "select", "show", "describe", "desc", "with", "explain", "pragma", "values", "table",
];

const DML_KEYWORDS: &[&str] = &["insert", "update", "delete", "replace", "merge"];

const BLOCKED_TERMS: &[&str] = &[
    "into outfile",
    "into dumpfile",
    "dblink",
    "lo_export",
    "lo_import",
    "lo_unlink",
    "lo_create",
    "lo_put",
    "lo_from_bytea",
    "lo_truncate",
    "pg_terminate_backend",
    "pg_cancel_backend",
    "pg_reload_conf",
    "pg_promote",
    "pg_wal_replay_",
    "pg_switch_wal",
    "pg_create_restore_point",
    "pg_rotate_logfile",
    "pg_drop_replication_slot",
    "pg_create_physical_replication_slot",
    "pg_create_logical_replication_slot",
    "pg_copy_physical_replication_slot",
    "pg_copy_logical_replication_slot",
    "pg_replication_slot_advance",
    "pg_logical_slot_get_",
    "pg_replication_origin_",
    "pg_file_write",
    "set_config",
    "load_file",
    "query_only",
    "pg_read_file",
    "pg_read_binary_file",
    "pg_ls_dir",
    "pg_ls_logdir",
    "pg_ls_waldir",
    "pg_ls_tmpdir",
    "pg_stat_file",
    "pg_execute_server_program",
    "copy_from_program",
    "query_to_xml",
    "cursor_to_xml",
    "ts_stat",
    "/*!",
    "/*m!",
    "u&\"",
    "u&'",
];

fn normalized_words(query: &str) -> String {
    let mut normalized = String::with_capacity(query.len());
    for word in query.split_whitespace() {
        if !normalized.is_empty() {
            normalized.push(' ');
        }
        normalized.extend(word.chars().map(|c| c.to_ascii_lowercase()));
    }
    normalized
}

fn first_keyword(query: &str) -> String {
    strip_leading_comments(query)
        .trim_start_matches('(')
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn returns_rows(query: &str) -> bool {
    let keyword = first_keyword(query);
    if ROW_KEYWORDS.contains(&keyword.as_str()) {
        return true;
    }
    if DML_KEYWORDS.contains(&keyword.as_str()) {
        let normalized = normalized_words(query.trim().trim_end_matches(';'));
        return normalized.contains(" returning ") || normalized.ends_with(" returning");
    }
    false
}

fn without_comments(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    let mut rest = query;
    loop {
        let block = rest.find("/*");
        let line = rest.find("--");
        match (block, line) {
            (Some(at), other) if other.is_none_or(|line| at < line) => {
                out.push_str(&rest[..at]);
                out.push(' ');
                rest = match rest[at + 2..].find("*/") {
                    Some(end) => &rest[at + 2 + end + 2..],
                    None => "",
                };
            }
            (_, Some(at)) => {
                out.push_str(&rest[..at]);
                out.push(' ');
                rest = match rest[at..].find('\n') {
                    Some(end) => &rest[at + end..],
                    None => "",
                };
            }
            _ => {
                out.push_str(rest);
                return out;
            }
        }
    }
}

fn without_mysql_comments(query: &str) -> String {
    let chars: Vec<char> = query.chars().collect();
    let mut out = String::with_capacity(query.len());
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        let next = chars.get(index + 1).copied();
        let dash_comment = ch == '-'
            && next == Some('-')
            && chars
                .get(index + 2)
                .is_none_or(|after| after.is_whitespace() || after.is_control());
        if ch == '#' || dash_comment {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            out.push(' ');
        } else if ch == '/' && next == Some('*') {
            index += 2;
            while index < chars.len()
                && !(chars[index] == '*' && chars.get(index + 1) == Some(&'/'))
            {
                index += 1;
            }
            index = (index + 2).min(chars.len());
            out.push(' ');
        } else if matches!(ch, '\'' | '"' | '`') {
            out.push(ch);
            index += 1;
            while index < chars.len() {
                let inner = chars[index];
                out.push(inner);
                index += 1;
                if inner == '\\' && ch != '`' {
                    if let Some(&escaped) = chars.get(index) {
                        out.push(escaped);
                        index += 1;
                    }
                } else if inner == ch {
                    if chars.get(index) == Some(&ch) {
                        out.push(ch);
                        index += 1;
                    } else {
                        break;
                    }
                }
            }
        } else {
            out.push(ch);
            index += 1;
        }
    }
    out
}

pub fn read_only_blocked_term(query: &str) -> Option<&'static str> {
    if has_lone_return(query) {
        return Some("carriage return");
    }
    let normalized = normalized_words(query);
    let readings = [
        normalized_words(&without_comments(query)),
        normalized_words(&without_mysql_comments(query)),
    ];
    BLOCKED_TERMS.iter().copied().find(|term| {
        normalized.contains(term)
            || readings.iter().any(|stripped| {
                let glued: String = stripped.split(' ').collect();
                stripped.contains(term) || glued.contains(&term.replace(' ', ""))
            })
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SchemaChange {
    pub objects: bool,
    pub databases: bool,
}

impl SchemaChange {
    pub const fn any(self) -> bool {
        self.objects || self.databases
    }
}

const DDL_VERBS: &[&str] = &["create", "drop", "alter", "rename"];
const DATABASE_NOUNS: &[&str] = &["database", "schema"];
const OBJECT_NOUNS: &[&str] = &[
    "table",
    "view",
    "index",
    "sequence",
    "function",
    "procedure",
    "trigger",
    "type",
    "extension",
    "materialized",
    "temporary",
    "temp",
    "unique",
    "virtual",
    "or",
];

pub fn schema_change(query: &str) -> SchemaChange {
    let mut normalized = String::with_capacity(query.len());
    for c in query.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            normalized.push(c.to_ascii_lowercase());
        } else {
            normalized.push(' ');
        }
    }
    let words: Vec<&str> = normalized.split_whitespace().collect();
    let mut change = SchemaChange::default();
    for pair in words.windows(2) {
        let (verb, noun) = (pair[0], pair[1]);
        if DDL_VERBS.contains(&verb) {
            if DATABASE_NOUNS.contains(&noun) {
                change.databases = true;
                change.objects = true;
            } else if OBJECT_NOUNS.contains(&noun) {
                change.objects = true;
            }
        } else if (verb == "truncate" && noun == "table")
            || (verb == "refresh" && noun == "materialized")
            || ((verb == "attach" || verb == "detach") && noun == "database")
        {
            change.objects = true;
        }
    }
    change
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_returning_statements_are_detected() {
        for sql in [
            "SELECT 1",
            "  -- c\n select 1",
            "VALUES (1), (2)",
            "TABLE public.users",
            "WITH x AS (SELECT 1) SELECT * FROM x",
            "(SELECT 1) UNION (SELECT 2)",
            "PRAGMA table_info('t')",
            "SHOW TABLES",
            "EXPLAIN SELECT 1",
            "INSERT INTO users(name) VALUES ('a') RETURNING id",
            "UPDATE users SET name = 'b' WHERE id = 1 RETURNING *",
            "DELETE FROM users WHERE id = 1\nRETURNING\nid;",
        ] {
            assert!(returns_rows(sql), "{sql}");
        }
        for sql in [
            "UPDATE users SET name = 'b'",
            "DELETE FROM users WHERE id = 1",
            "CREATE TABLE t (id int)",
            "SET search_path = public",
            "",
        ] {
            assert!(!returns_rows(sql), "{sql}");
        }
    }

    #[test]
    fn side_effect_functions_are_blocked() {
        assert_eq!(
            read_only_blocked_term("SELECT * FROM t INTO   OUTFILE '/tmp/x'"),
            Some("into outfile")
        );
        assert_eq!(
            read_only_blocked_term("SELECT dblink_exec('x', 'DELETE FROM t')"),
            Some("dblink")
        );
        assert_eq!(
            read_only_blocked_term("PRAGMA QUERY_ONLY = OFF"),
            Some("query_only")
        );
        assert_eq!(read_only_blocked_term("SELECT * FROM users"), None);
        assert_eq!(read_only_blocked_term("-- a\r\nSELECT 1"), None);
        assert!(read_only_blocked_term("--\rCOPY(SELECT 1) TO 'x' /*\nSELECT 1 */").is_some());
    }

    #[test]
    fn replication_and_failover_functions_are_blocked() {
        for query in [
            "SELECT pg_promote()",
            "select PG_WAL_REPLAY_PAUSE()",
            "SELECT pg_drop_replication_slot('s')",
            "SELECT * FROM pg_logical_slot_get_changes('s', NULL, NULL)",
            "SELECT pg_switch_wal()",
        ] {
            assert!(read_only_blocked_term(query).is_some(), "{query}");
        }
        assert_eq!(
            read_only_blocked_term("SELECT * FROM pg_replication_slots"),
            None
        );
    }

    #[test]
    fn schema_changes_are_classified() {
        assert_eq!(
            schema_change("create table t (id int)"),
            SchemaChange {
                objects: true,
                databases: false
            }
        );
        assert!(schema_change("CREATE OR REPLACE VIEW v AS SELECT 1").objects);
        assert!(schema_change("DROP SCHEMA s CASCADE").databases);
        assert!(schema_change("refresh materialized view m").objects);
        assert!(schema_change("CREATE UNIQUE INDEX i ON t (a)").objects);
        assert!(!schema_change("SELECT created, dropped FROM t").any());
        assert!(!schema_change("UPDATE t SET x = 'create table'").databases);
    }

    #[test]
    fn blocked_terms_are_found_through_comments_and_file_reads_are_blocked() {
        for query in [
            "SELECT 'x' INTO/**/OUTFILE '/tmp/x'",
            "SELECT 'x' INTO -- note\n OUTFILE '/tmp/x'",
            "SELECT * FROM users #'\nINTO #\nOUTFILE '/var/lib/mysql-files/x' -- '",
            "SELECT 1 --1 INTO #\nOUTFILE '/tmp/x'",
            "SELECT \"a\\\"#\" INTO #\nDUMPFILE '/tmp/x'",
            "SELECT pg_read_file('/etc/passwd')",
            "SELECT pg_ls_dir('.')",
            "SELECT db/**/link('a', 'b')",
            "SELECT query_to_xml('select pg_read'||'_file(''/etc/passwd'')', true, true, '')",
            "SELECT * FROM ts_stat('select to_tsvector(pg_read'||'_file(''x''))')",
            "SELECT cursor_to_xml('c', 1, true, true, '')",
        ] {
            assert!(read_only_blocked_term(query).is_some(), "{query}");
        }
        assert!(read_only_blocked_term("SELECT a - -1 FROM t /* ok */").is_none());
    }
}
