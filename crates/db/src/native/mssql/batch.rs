use std::ops::Range;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Batch {
    pub(crate) span: Range<usize>,
    pub(crate) repeat: u32,
}

fn separator(line: &str) -> Option<u32> {
    let trimmed = line.trim();
    let trimmed = trimmed
        .split_once("--")
        .map_or(trimmed, |(head, _)| head)
        .trim();
    if !trimmed.get(..2)?.eq_ignore_ascii_case("go") {
        return None;
    }
    let count = trimmed[2..].trim();
    if count.is_empty() {
        return Some(1);
    }
    count.parse::<u32>().ok().filter(|count| *count > 0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Code,
    Block(u32),
    Quote(u8),
}

fn advance(line: &str, mut state: State) -> State {
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let next = bytes.get(index + 1).copied();
        state = match state {
            State::Code => match (byte, next) {
                (b'-', Some(b'-')) => return State::Code,
                (b'/', Some(b'*')) => {
                    index += 1;
                    State::Block(1)
                }
                (b'\'' | b'"' | b'[', _) => State::Quote(if byte == b'[' { b']' } else { byte }),
                _ => State::Code,
            },
            State::Block(depth) => match (byte, next) {
                (b'*', Some(b'/')) => {
                    index += 1;
                    if depth == 1 {
                        State::Code
                    } else {
                        State::Block(depth - 1)
                    }
                }
                (b'/', Some(b'*')) => {
                    index += 1;
                    State::Block(depth + 1)
                }
                _ => State::Block(depth),
            },
            State::Quote(close) if byte == close => {
                if next == Some(close) {
                    index += 1;
                    State::Quote(close)
                } else {
                    State::Code
                }
            }
            quoted => quoted,
        };
        index += 1;
    }
    state
}

pub(crate) fn split_batches(script: &str) -> Vec<Batch> {
    let mut batches = Vec::new();
    let mut state = State::Code;
    let mut start = 0;
    let mut offset = 0;
    let push = |begin: usize, end: usize, repeat: u32, batches: &mut Vec<Batch>| {
        let text = &script[begin..end];
        let leading = text.len() - text.trim_start().len();
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            batches.push(Batch {
                span: begin + leading..begin + leading + trimmed.len(),
                repeat,
            });
        }
    };
    for line in script.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        if state == State::Code
            && let Some(repeat) = separator(line)
        {
            push(start, line_start, repeat, &mut batches);
            start = offset;
            continue;
        }
        state = advance(line, state);
    }
    push(start, script.len(), 1, &mut batches);
    batches
}

pub(crate) fn line_offset(text: &str, one_based_line: u32) -> usize {
    if one_based_line <= 1 {
        return 0;
    }
    text.match_indices('\n')
        .nth(one_based_line as usize - 2)
        .map_or(0, |(index, _)| index + 1)
}

const WRITE_WORDS: &[&str] = &[
    "insert",
    "update",
    "delete",
    "merge",
    "drop",
    "alter",
    "create",
    "truncate",
    "exec",
    "execute",
    "commit",
    "grant",
    "revoke",
    "deny",
    "backup",
    "restore",
    "dbcc",
    "kill",
    "into",
    "shutdown",
    "reconfigure",
    "bulk",
    "openrowset",
    "opendatasource",
    "openquery",
    "xp_cmdshell",
    "sp_configure",
    "sp_executesql",
    "waitfor",
    "save",
    "rollback",
    "begin",
    "use",
    "set",
    "declare",
    "disable",
    "enable",
    "receive",
    "send",
    "move",
];

pub(crate) fn code_only(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut state = State::Code;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let next = bytes.get(index + 1).copied();
        match state {
            State::Code => match (byte, next) {
                (b'-', Some(b'-')) => {
                    while index < bytes.len() && bytes[index] != b'\n' {
                        index += 1;
                    }
                    out.push(' ');
                    continue;
                }
                (b'/', Some(b'*')) => {
                    state = State::Block(1);
                    index += 2;
                    out.push(' ');
                    continue;
                }
                (b'\'' | b'"' | b'[', _) => {
                    state = State::Quote(if byte == b'[' { b']' } else { byte });
                    out.push(' ');
                }
                _ => out.push(if byte.is_ascii() { byte as char } else { ' ' }),
            },
            State::Block(depth) => match (byte, next) {
                (b'*', Some(b'/')) => {
                    state = if depth == 1 {
                        State::Code
                    } else {
                        State::Block(depth - 1)
                    };
                    index += 2;
                    continue;
                }
                (b'/', Some(b'*')) => {
                    state = State::Block(depth + 1);
                    index += 2;
                    continue;
                }
                _ => {}
            },
            State::Quote(close) if byte == close => {
                if next == Some(close) {
                    index += 2;
                    continue;
                }
                state = State::Code;
            }
            State::Quote(_) => {}
        }
        index += 1;
    }
    out
}

pub(crate) fn first_write_word(text: &str) -> Option<&'static str> {
    code_only(text)
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '@' || c == '#'))
        .filter(|word| !word.is_empty())
        .find_map(|word| {
            let lower = word.to_ascii_lowercase();
            WRITE_WORDS
                .iter()
                .copied()
                .find(|candidate| *candidate == lower)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(script: &str) -> Vec<(&str, u32)> {
        split_batches(script)
            .into_iter()
            .map(|batch| (&script[batch.span], batch.repeat))
            .collect()
    }

    #[test]
    fn go_lines_separate_batches() {
        let script = "CREATE TABLE t (id int)\nGO\nINSERT INTO t VALUES (1);\nINSERT INTO t VALUES (2)\ngo 3\nSELECT * FROM t\n";
        assert_eq!(
            texts(script),
            [
                ("CREATE TABLE t (id int)", 1),
                ("INSERT INTO t VALUES (1);\nINSERT INTO t VALUES (2)", 3),
                ("SELECT * FROM t", 1)
            ]
        );
    }

    #[test]
    fn go_inside_comments_and_strings_is_ignored() {
        let script = "SELECT 'a\nGO\nb' AS s\n/* \nGO\n */\nSELECT 2\n  GO  -- done\nSELECT 3";
        let batches = texts(script);
        assert_eq!(batches.len(), 2);
        assert!(batches[0].0.contains("GO\nb'"));
        assert_eq!(batches[1].0, "SELECT 3");
        assert_eq!(
            texts("SELECT GOOD FROM t\nGOTO x"),
            [("SELECT GOOD FROM t\nGOTO x", 1)]
        );
        assert!(texts("\nGO\n\nGO\n").is_empty());
    }

    #[test]
    fn error_lines_map_to_offsets() {
        let batch = "SELECT 1\nSELEC 2\nSELECT 3";
        assert_eq!(line_offset(batch, 1), 0);
        assert_eq!(line_offset(batch, 2), 9);
        assert_eq!(&batch[line_offset(batch, 3)..], "SELECT 3");
    }

    #[test]
    fn read_only_scan_ignores_strings_comments_and_brackets() {
        assert_eq!(
            first_write_word("SELECT * FROM t WHERE s = 'delete me' -- drop\n"),
            None
        );
        assert_eq!(
            first_write_word("SELECT [update] FROM t /* insert */"),
            None
        );
        assert_eq!(first_write_word("SELECT 1 DELETE FROM t"), Some("delete"));
        assert_eq!(first_write_word("SELECT * INTO copy FROM t"), Some("into"));
        assert_eq!(first_write_word("EXEC sp_who"), Some("exec"));
        assert_eq!(
            first_write_word("WITH x AS (SELECT 1 AS n) SELECT n FROM x"),
            None
        );
        assert_eq!(first_write_word("SELECT updated_at FROM t"), None);
    }
}
