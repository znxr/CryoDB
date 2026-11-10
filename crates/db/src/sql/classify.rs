use super::split::strip_leading_comments;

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
    "pg_file_write",
    "set_config",
    "load_file",
    "query_only",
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

pub fn read_only_blocked_term(query: &str) -> Option<&'static str> {
    let normalized = normalized_words(query);
    BLOCKED_TERMS
        .iter()
        .copied()
        .find(|term| normalized.contains(term))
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
}
