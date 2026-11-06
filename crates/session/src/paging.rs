use std::ops::Range;

use domain::DriverKind;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PagedQuery {
    pub base: String,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Clone, Debug)]
struct Word {
    text: String,
    span: Range<usize>,
}

fn top_level_words(driver: DriverKind, sql: &str) -> Vec<Word> {
    let backslash = matches!(driver, DriverKind::MySql | DriverKind::MariaDb);
    let bytes: Vec<(usize, char)> = sql.char_indices().collect();
    let mut words = Vec::new();
    let mut depth = 0i32;
    let mut ix = 0;
    while ix < bytes.len() {
        let (at, c) = bytes[ix];
        let next = bytes.get(ix + 1).map(|(_, c)| *c);
        match c {
            '-' if next == Some('-') => {
                while ix < bytes.len() && bytes[ix].1 != '\n' {
                    ix += 1;
                }
            }
            '#' if backslash => {
                while ix < bytes.len() && bytes[ix].1 != '\n' {
                    ix += 1;
                }
            }
            '/' if next == Some('*') => {
                ix += 2;
                while ix + 1 < bytes.len() && !(bytes[ix].1 == '*' && bytes[ix + 1].1 == '/') {
                    ix += 1;
                }
                ix += 1;
            }
            '\'' | '"' | '`' => {
                let close = c;
                ix += 1;
                while ix < bytes.len() {
                    let current = bytes[ix].1;
                    if current == '\\' && backslash && close == '\'' {
                        ix += 2;
                        continue;
                    }
                    if current == close {
                        if bytes.get(ix + 1).map(|(_, c)| *c) == Some(close) {
                            ix += 2;
                            continue;
                        }
                        break;
                    }
                    ix += 1;
                }
                if depth == 0 {
                    let end = bytes.get(ix).map_or(sql.len(), |(at, c)| at + c.len_utf8());
                    words.push(Word {
                        text: String::from("'"),
                        span: at..end,
                    });
                }
            }
            '[' if driver == DriverKind::SqlServer => {
                while ix < bytes.len() && bytes[ix].1 != ']' {
                    ix += 1;
                }
                if depth == 0 {
                    words.push(Word {
                        text: String::from("'"),
                        span: at..at + 1,
                    });
                }
            }
            '(' => {
                if depth == 0 {
                    words.push(Word {
                        text: String::from("("),
                        span: at..at + 1,
                    });
                }
                depth += 1;
            }
            ')' => depth -= 1,
            c if c.is_alphanumeric() || c == '_' || c == '$' => {
                let start = ix;
                while ix + 1 < bytes.len() {
                    let next = bytes[ix + 1].1;
                    if next.is_alphanumeric() || next == '_' || next == '$' {
                        ix += 1;
                    } else {
                        break;
                    }
                }
                let end = bytes.get(ix + 1).map_or(sql.len(), |(at, _)| *at);
                if depth == 0 {
                    words.push(Word {
                        text: sql[bytes[start].0..end].to_ascii_uppercase(),
                        span: bytes[start].0..end,
                    });
                }
            }
            c if depth == 0 && !c.is_whitespace() => words.push(Word {
                text: c.to_string(),
                span: at..at + c.len_utf8(),
            }),
            _ => {}
        }
        ix += 1;
    }
    words
}

fn number(word: Option<&Word>) -> Option<usize> {
    word?.text.parse().ok()
}

fn is_row(word: Option<&Word>) -> bool {
    word.is_some_and(|word| word.text == "ROW" || word.text == "ROWS")
}

fn limit_clause(words: &[Word]) -> Option<(usize, usize, usize)> {
    let start = words.iter().rposition(|word| word.text == "LIMIT")?;
    let tail = &words[start + 1..];
    let span = words[start].span.start;
    match tail {
        [count] => Some((number(Some(count))?, 0, span)),
        [count, offset_kw, offset] if offset_kw.text == "OFFSET" => {
            Some((number(Some(count))?, number(Some(offset))?, span))
        }
        [offset, comma, count] if comma.text == "," => {
            Some((number(Some(count))?, number(Some(offset))?, span))
        }
        _ => None,
    }
}

fn fetch_clause(words: &[Word]) -> Option<(usize, usize, usize)> {
    let fetch = words.iter().rposition(|word| word.text == "FETCH")?;
    let tail = &words[fetch + 1..];
    let count = match tail {
        [kind, count, rows, only]
            if (kind.text == "FIRST" || kind.text == "NEXT")
                && is_row(Some(rows))
                && only.text == "ONLY" =>
        {
            number(Some(count))?
        }
        _ => return None,
    };
    let before = &words[..fetch];
    match before {
        [.., offset_kw, offset, rows] if offset_kw.text == "OFFSET" && is_row(Some(rows)) => {
            Some((count, number(Some(offset))?, offset_kw.span.start))
        }
        _ => Some((count, 0, words[fetch].span.start)),
    }
}

fn starts_query(words: &[Word]) -> bool {
    words
        .first()
        .is_some_and(|word| word.text == "SELECT" || word.text == "WITH")
}

pub fn paged_query(
    driver: DriverKind,
    statement: &str,
    fetched: usize,
    truncated: bool,
) -> Option<PagedQuery> {
    let trimmed = statement.trim().trim_end_matches(';').trim_end();
    let words = top_level_words(driver, trimmed);
    if !starts_query(&words) || words.iter().any(|word| word.text == ";") {
        return None;
    }
    if driver == DriverKind::SqlServer
        && words.get(1).is_some_and(|word| word.text == "TOP")
        && let Some(count) = number(words.get(2))
    {
        let base = format!(
            "{}{}",
            &trimmed[..words[1].span.start],
            trimmed[words[2].span.end..].trim_start()
        );
        return Some(PagedQuery {
            base,
            limit: count.max(1),
            offset: 0,
        });
    }
    if let Some((limit, offset, cut)) = limit_clause(&words).or_else(|| fetch_clause(&words)) {
        return Some(PagedQuery {
            base: trimmed[..cut].trim_end().to_string(),
            limit: limit.max(1),
            offset,
        });
    }
    (truncated && fetched > 0).then(|| PagedQuery {
        base: trimmed.to_string(),
        limit: fetched,
        offset: 0,
    })
}

fn has_order_by(driver: DriverKind, base: &str) -> bool {
    let words = top_level_words(driver, base);
    words
        .windows(2)
        .any(|pair| pair[0].text == "ORDER" && pair[1].text == "BY")
}

pub fn page_statement(driver: DriverKind, base: &str, limit: usize, offset: usize) -> String {
    match driver {
        DriverKind::SqlServer => {
            let order = if has_order_by(driver, base) {
                ""
            } else {
                "ORDER BY (SELECT NULL) "
            };
            format!("{base}\n{order}OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY;")
        }
        DriverKind::Oracle => {
            format!("{base}\nOFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY")
        }
        _ if offset == 0 => format!("{base}\nLIMIT {limit};"),
        _ => format!("{base}\nLIMIT {limit} OFFSET {offset};"),
    }
}

pub fn count_statement(driver: DriverKind, base: &str) -> String {
    let inner = if driver == DriverKind::SqlServer && has_order_by(driver, base) {
        format!("{base} OFFSET 0 ROWS")
    } else {
        base.to_string()
    };
    format!("SELECT COUNT(*) FROM ({inner}) cryo_rows")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paged(driver: DriverKind, sql: &str) -> Option<PagedQuery> {
        paged_query(driver, sql, 500, false)
    }

    #[test]
    fn trailing_limits_become_pages() {
        let query = paged(DriverKind::MariaDb, "SELECT *\nFROM `db`.`t`\nLIMIT 500;").unwrap();
        assert_eq!(query.base, "SELECT *\nFROM `db`.`t`");
        assert_eq!((query.limit, query.offset), (500, 0));
        let query = paged(
            DriverKind::Postgres,
            "select * from t order by id limit 50 offset 100",
        )
        .unwrap();
        assert_eq!((query.limit, query.offset), (50, 100));
        let query = paged(DriverKind::MySql, "SELECT * FROM t LIMIT 20, 10").unwrap();
        assert_eq!((query.limit, query.offset), (10, 20));
    }

    #[test]
    fn fetch_and_top_are_understood() {
        let query = paged(
            DriverKind::Oracle,
            "SELECT *\nFROM \"T\"\nOFFSET 40 ROWS FETCH NEXT 20 ROWS ONLY",
        )
        .unwrap();
        assert_eq!(query.base, "SELECT *\nFROM \"T\"");
        assert_eq!((query.limit, query.offset), (20, 40));
        let query = paged(
            DriverKind::SqlServer,
            "SELECT TOP 500 *\nFROM \"dbo\".\"t\";",
        )
        .unwrap();
        assert_eq!(query.base, "SELECT *\nFROM \"dbo\".\"t\"");
        assert_eq!(query.limit, 500);
    }

    #[test]
    fn inner_limits_and_other_statements_are_ignored() {
        assert_eq!(
            paged(
                DriverKind::Postgres,
                "SELECT * FROM (SELECT * FROM t LIMIT 5) s"
            ),
            None
        );
        assert_eq!(paged(DriverKind::Postgres, "SELECT 'LIMIT 5' FROM t"), None);
        assert_eq!(
            paged(DriverKind::Postgres, "UPDATE t SET a = 1 LIMIT 5"),
            None
        );
        assert_eq!(
            paged(DriverKind::Postgres, "SELECT * FROM t LIMIT $1"),
            None
        );
        let query = paged_query(DriverKind::Postgres, "SELECT * FROM t", 500, true).unwrap();
        assert_eq!((query.base.as_str(), query.limit), ("SELECT * FROM t", 500));
    }

    #[test]
    fn pages_and_counts_per_driver() {
        assert_eq!(
            page_statement(DriverKind::MariaDb, "SELECT * FROM t", 500, 1000),
            "SELECT * FROM t\nLIMIT 500 OFFSET 1000;"
        );
        assert_eq!(
            page_statement(DriverKind::SqlServer, "SELECT * FROM t", 100, 200),
            "SELECT * FROM t\nORDER BY (SELECT NULL) OFFSET 200 ROWS FETCH NEXT 100 ROWS ONLY;"
        );
        assert_eq!(
            count_statement(DriverKind::SqlServer, "SELECT * FROM t ORDER BY id"),
            "SELECT COUNT(*) FROM (SELECT * FROM t ORDER BY id OFFSET 0 ROWS) cryo_rows"
        );
        assert_eq!(
            count_statement(DriverKind::Postgres, "SELECT * FROM t"),
            "SELECT COUNT(*) FROM (SELECT * FROM t) cryo_rows"
        );
    }
}
