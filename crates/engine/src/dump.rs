use domain::DriverKind;

use crate::{
    db::sql::{backslash_escapes, split_statements_for},
    edits::string_literal,
};

const COPY_BATCH: usize = 200;

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DumpScript {
    pub statements: Vec<String>,
    pub skipped: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Batch {
    pub sql: String,
    pub single: bool,
    pub count: usize,
}

pub fn next_batch(statements: &[String], limit: usize) -> Option<Batch> {
    let first = statements.first()?;
    if first.contains(';') {
        return Some(Batch {
            sql: first.clone(),
            single: true,
            count: 1,
        });
    }
    let count = statements
        .iter()
        .take(limit.max(1))
        .take_while(|statement| !statement.contains(';'))
        .count();
    let sql = statements[..count]
        .iter()
        .map(|statement| format!("{statement};"))
        .collect::<Vec<_>>()
        .join("\n");
    Some(Batch {
        sql,
        single: false,
        count,
    })
}

fn copies_from_stdin(driver: DriverKind) -> bool {
    matches!(driver, DriverKind::Postgres | DriverKind::CockroachDb)
}

fn custom_delimiters(driver: DriverKind) -> bool {
    matches!(driver, DriverKind::MySql | DriverKind::MariaDb)
}

fn flush(driver: DriverKind, buffer: &mut String, out: &mut Vec<String>) {
    for statement in split_statements_for(driver, buffer) {
        let text = statement.executable().trim();
        if !text.is_empty() {
            out.push(text.to_string());
        }
    }
    buffer.clear();
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
enum Inside {
    #[default]
    Code,
    Quote(char),
    Comment,
    Dollar(String),
}

#[derive(Default)]
struct Scanner {
    inside: Inside,
    last: Option<char>,
    backslashes: bool,
    dollars: bool,
    hashes: bool,
}

impl Scanner {
    fn new(driver: DriverKind) -> Self {
        let mysql = custom_delimiters(driver);
        Self {
            backslashes: backslash_escapes(driver),
            hashes: mysql,
            dollars: copies_from_stdin(driver),
            ..Self::default()
        }
    }

    fn reset(&mut self) {
        self.inside = Inside::Code;
        self.last = None;
    }

    fn at_boundary(&self) -> bool {
        self.inside == Inside::Code && matches!(self.last, None | Some(';'))
    }

    fn feed(&mut self, line: &str) {
        let chars: Vec<char> = line.chars().collect();
        let mut at = 0;
        while at < chars.len() {
            let ch = chars[at];
            let next = chars.get(at + 1).copied();
            match &self.inside {
                Inside::Code => match ch {
                    '-' if next == Some('-') => return,
                    '#' if self.hashes => return,
                    '/' if next == Some('*') => {
                        self.inside = Inside::Comment;
                        at += 1;
                    }
                    '\'' | '"' | '`' => {
                        self.inside = Inside::Quote(ch);
                        self.last = Some(ch);
                    }
                    '$' if self.dollars => {
                        let tag: String = chars[at + 1..]
                            .iter()
                            .take_while(|ch| ch.is_alphanumeric() || **ch == '_')
                            .collect();
                        let end = at + 1 + tag.chars().count();
                        if chars.get(end) == Some(&'$')
                            && !tag.starts_with(|ch: char| ch.is_ascii_digit())
                        {
                            self.inside = Inside::Dollar(tag);
                            at = end;
                        }
                        self.last = Some('$');
                    }
                    ch if ch.is_whitespace() => {}
                    ch => self.last = Some(ch),
                },
                Inside::Quote(quote) => {
                    let quote = *quote;
                    if ch == '\\' && self.backslashes && quote != '`' {
                        at += 1;
                    } else if ch == quote {
                        if next == Some(quote) {
                            at += 1;
                        } else {
                            self.inside = Inside::Code;
                        }
                    }
                }
                Inside::Comment => {
                    if ch == '*' && next == Some('/') {
                        self.inside = Inside::Code;
                        at += 1;
                    }
                }
                Inside::Dollar(tag) => {
                    if ch == '$' {
                        let size = tag.chars().count();
                        let end = at + 1 + size;
                        if chars.get(end) == Some(&'$')
                            && chars[at + 1..end].iter().copied().eq(tag.chars())
                        {
                            self.inside = Inside::Code;
                            at = end;
                        }
                    }
                }
            }
            at += 1;
        }
    }
}

fn copy_header(line: &str) -> Option<(String, Option<String>)> {
    let trimmed = line.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("copy ") || !lower.ends_with("from stdin;") {
        return None;
    }
    let body = trimmed[5..trimmed.len() - "from stdin;".len()].trim();
    match body.rfind('(') {
        Some(open) if body.ends_with(')') => Some((
            body[..open].trim().to_string(),
            Some(body[open + 1..body.len() - 1].trim().to_string()),
        )),
        _ => Some((body.to_string(), None)),
    }
}

pub(crate) fn copy_field(raw: &str) -> Option<String> {
    if raw == "\\N" {
        return None;
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('v') => out.push('\u{b}'),
            Some('x') => {
                let mut value = 0u32;
                let mut digits = 0;
                while digits < 2 {
                    match chars.peek().and_then(|digit| digit.to_digit(16)) {
                        Some(digit) => {
                            value = value * 16 + digit;
                            chars.next();
                            digits += 1;
                        }
                        None => break,
                    }
                }
                match (digits, char::from_u32(value)) {
                    (0, _) | (_, None) => out.push('x'),
                    (_, Some(decoded)) => out.push(decoded),
                }
            }
            Some(first @ '0'..='7') => {
                let mut value = first.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    match chars.peek().and_then(|digit| digit.to_digit(8)) {
                        Some(digit) => {
                            value = value * 8 + digit;
                            chars.next();
                        }
                        None => break,
                    }
                }
                out.extend(char::from_u32(value));
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    Some(out)
}

fn copy_insert(
    driver: DriverKind,
    table: &str,
    columns: Option<&str>,
    rows: &[&str],
    out: &mut Vec<String>,
) {
    let target = match columns {
        Some(columns) => format!("{table} ({columns})"),
        None => table.to_string(),
    };
    for chunk in rows.chunks(COPY_BATCH) {
        let values = chunk
            .iter()
            .map(|row| {
                let cells = row
                    .split('\t')
                    .map(|cell| match copy_field(cell) {
                        Some(text) => string_literal(driver, &text),
                        None => String::from("NULL"),
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({cells})")
            })
            .collect::<Vec<_>>()
            .join(",\n");
        out.push(format!("INSERT INTO {target} VALUES\n{values}"));
    }
}

pub fn dump_statements(driver: DriverKind, text: &str) -> DumpScript {
    let mut script = DumpScript::default();
    let mut buffer = String::new();
    let mut delimiter: Option<String> = None;
    let mut scanner = Scanner::new(driver);
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if custom_delimiters(driver)
            && scanner.at_boundary()
            && let Some(rest) = trimmed
                .get(..10)
                .filter(|head| head.eq_ignore_ascii_case("delimiter "))
                .map(|_| trimmed[10..].trim())
        {
            flush(driver, &mut buffer, &mut script.statements);
            scanner.reset();
            delimiter = (!rest.is_empty() && rest != ";").then(|| rest.to_string());
            continue;
        }
        if let Some(mark) = delimiter.as_deref() {
            match line.trim_end().strip_suffix(mark) {
                Some(head) => {
                    buffer.push_str(head);
                    let statement = buffer.trim();
                    if !statement.is_empty() {
                        script.statements.push(statement.to_string());
                    }
                    buffer.clear();
                }
                None => {
                    buffer.push_str(line);
                    buffer.push('\n');
                }
            }
            continue;
        }
        if copies_from_stdin(driver) && scanner.at_boundary() {
            if let Some((table, columns)) = copy_header(line) {
                flush(driver, &mut buffer, &mut script.statements);
                scanner.reset();
                let mut rows = Vec::new();
                for data in lines.by_ref() {
                    if data == "\\." {
                        break;
                    }
                    rows.push(data);
                }
                copy_insert(
                    driver,
                    &table,
                    columns.as_deref(),
                    &rows,
                    &mut script.statements,
                );
                continue;
            }
            if trimmed.starts_with('\\') {
                let command = trimmed.split_whitespace().next().unwrap_or(trimmed);
                if !script.skipped.iter().any(|seen| seen == command) {
                    script.skipped.push(command.to_string());
                }
                continue;
            }
        }
        scanner.feed(line);
        buffer.push_str(line);
        buffer.push('\n');
    }
    flush(driver, &mut buffer, &mut script.statements);
    script
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_copy_blocks_become_inserts_and_meta_commands_are_skipped() {
        let dump = "\\restrict abc\nSET client_encoding = 'UTF8';\nCREATE TABLE public.t (\n    id integer,\n    note text\n);\n\nCOPY public.t (id, note) FROM stdin;\n1\tit's\n2\t\\N\n3\ttab\\there\\nnew \\\\ \\x41\\101\n\\.\n\n\\connect other\nALTER TABLE ONLY public.t ADD CONSTRAINT t_pkey PRIMARY KEY (id);\n\\unrestrict abc\n";
        let script = dump_statements(DriverKind::Postgres, dump);
        assert_eq!(script.skipped, ["\\restrict", "\\connect", "\\unrestrict"]);
        assert_eq!(script.statements.len(), 4);
        assert_eq!(script.statements[0], "SET client_encoding = 'UTF8'");
        assert!(script.statements[1].starts_with("CREATE TABLE public.t"));
        assert_eq!(
            script.statements[2],
            "INSERT INTO public.t (id, note) VALUES\n('1', 'it''s'),\n('2', NULL),\n('3', 'tab\there\nnew \\ AA')"
        );
        assert!(script.statements[3].starts_with("ALTER TABLE ONLY public.t"));
    }

    #[test]
    fn copy_data_is_never_read_as_sql_and_batches_are_split() {
        let mut dump = String::from("COPY t FROM stdin;\n");
        for row in 0..450 {
            dump.push_str(&format!("{row}\tDROP TABLE x; --\n"));
        }
        dump.push_str("\\.\nSELECT 1;\n");
        let script = dump_statements(DriverKind::Postgres, &dump);
        assert_eq!(script.statements.len(), 4);
        assert!(
            script.statements[0].starts_with("INSERT INTO t VALUES\n('0', 'DROP TABLE x; --')")
        );
        assert_eq!(script.statements[0].lines().count(), 201);
        assert_eq!(script.statements[3], "SELECT 1");
        let text = "SELECT '\nCOPY t FROM stdin;\n';\n";
        assert_eq!(
            dump_statements(DriverKind::Postgres, text).statements.len(),
            1
        );
        assert_eq!(copy_field("\\N"), None);
        assert_eq!(copy_field("a\\"), Some(String::from("a\\")));
    }

    #[test]
    fn mysql_delimiters_keep_routine_bodies_whole() {
        let dump = "CREATE TABLE t (id int);\nDELIMITER ;;\n/*!50003 CREATE*/ /*!50003 TRIGGER trg BEFORE INSERT ON t FOR EACH ROW BEGIN\n  SET NEW.id = 1;\n  SET @a = 2;\nEND */;;\nDELIMITER ;\nINSERT INTO t VALUES (1),(2);\ndelimiter $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\ndelimiter ;\n";
        let script = dump_statements(DriverKind::MySql, dump);
        assert_eq!(script.statements.len(), 4);
        assert!(script.statements[1].starts_with("/*!50003 CREATE*/"));
        assert!(script.statements[1].ends_with("END */"));
        assert!(script.statements[1].contains("SET @a = 2;"));
        assert_eq!(script.statements[2], "INSERT INTO t VALUES (1),(2)");
        assert_eq!(
            script.statements[3],
            "CREATE PROCEDURE p() BEGIN SELECT 1; END"
        );
        let other = dump_statements(DriverKind::Postgres, "DELIMITER ;;\nSELECT 1;\n");
        assert_eq!(other.statements.len(), 1);
        let copy = dump_statements(DriverKind::MySql, "COPY t FROM stdin;\n1\n\\.\n");
        assert!(copy.skipped.is_empty());
    }

    #[test]
    fn meta_commands_after_comments_are_skipped_but_not_inside_bodies() {
        let dump = "--\n-- PostgreSQL database dump\n--\n\n\\restrict abc\n\n-- Dumped\nSET statement_timeout = 0;\nCREATE FUNCTION f() RETURNS text LANGUAGE sql AS $_$\nSELECT 'a;\n\\keep\nCOPY x FROM stdin;\n';\n$_$;\nSELECT 'it''s;\n\\also kept';\n";
        let script = dump_statements(DriverKind::Postgres, dump);
        assert_eq!(script.skipped, vec!["\\restrict".to_string()]);
        assert_eq!(script.statements.len(), 3, "{:#?}", script.statements);
        assert!(script.statements[1].contains("\\keep\nCOPY x FROM stdin;"));
        assert!(script.statements[2].contains("\\also kept"));
    }

    #[test]
    fn mysql_delimiter_word_inside_a_string_is_data() {
        let dump = "INSERT INTO t VALUES ('a;\nDELIMITER ;;\nb\\'c');\nDELIMITER ;;\nCREATE PROCEDURE p() BEGIN SELECT 1; END ;;\nDELIMITER ;\nSELECT 2;\n";
        let script = dump_statements(DriverKind::MariaDb, dump);
        assert_eq!(script.statements.len(), 3, "{:#?}", script.statements);
        assert!(script.statements[0].contains("DELIMITER ;;\nb"));
        assert_eq!(
            script.statements[1],
            "CREATE PROCEDURE p() BEGIN SELECT 1; END"
        );
    }

    #[test]
    fn batches_keep_compound_statements_alone() {
        let statements = vec![
            "SET a = 1".to_string(),
            "SET b = 2".to_string(),
            "CREATE PROCEDURE p() BEGIN SELECT 1; END".to_string(),
            "SET c = 3".to_string(),
        ];
        let first = next_batch(&statements, 50).unwrap();
        assert_eq!((first.count, first.single), (2, false));
        assert_eq!(first.sql, "SET a = 1;\nSET b = 2;");
        let second = next_batch(&statements[2..], 50).unwrap();
        assert_eq!((second.count, second.single), (1, true));
        assert_eq!(next_batch(&statements[3..], 50).unwrap().count, 1);
        assert_eq!(next_batch(&[], 50), None);
    }
}
