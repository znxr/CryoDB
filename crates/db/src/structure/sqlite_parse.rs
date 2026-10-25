use domain::TriggerTiming;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Token {
    Word(String),
    Quoted(String),
    Symbol(char),
}

pub(crate) fn tokens(sql: &str) -> Vec<(Token, usize)> {
    let chars: Vec<(usize, char)> = sql.char_indices().collect();
    let mut output = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let (offset, c) = chars[index];
        if c.is_whitespace() {
            index += 1;
        } else if c == '-' && chars.get(index + 1).is_some_and(|(_, n)| *n == '-') {
            while index < chars.len() && chars[index].1 != '\n' {
                index += 1;
            }
        } else if c == '/' && chars.get(index + 1).is_some_and(|(_, n)| *n == '*') {
            index += 2;
            while index + 1 < chars.len() && !(chars[index].1 == '*' && chars[index + 1].1 == '/') {
                index += 1;
            }
            index += 2;
        } else if matches!(c, '\'' | '"' | '`' | '[') {
            let close = if c == '[' { ']' } else { c };
            let mut value = String::new();
            index += 1;
            while index < chars.len() {
                let current = chars[index].1;
                if current == close {
                    if close != ']' && chars.get(index + 1).is_some_and(|(_, n)| *n == close) {
                        value.push(close);
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                value.push(current);
                index += 1;
            }
            let token = if c == '\'' {
                Token::Symbol('\'')
            } else {
                Token::Quoted(value)
            };
            output.push((token, offset));
        } else if c.is_alphanumeric() || c == '_' {
            let start = index;
            while index < chars.len() && (chars[index].1.is_alphanumeric() || chars[index].1 == '_')
            {
                index += 1;
            }
            let word: String = chars[start..index].iter().map(|(_, c)| *c).collect();
            output.push((Token::Word(word), offset));
        } else {
            output.push((Token::Symbol(c), offset));
            index += 1;
        }
    }
    output
}

fn is_word(token: &Token, expected: &str) -> bool {
    matches!(token, Token::Word(word) if word.eq_ignore_ascii_case(expected))
}

fn name_of(token: &Token) -> Option<String> {
    match token {
        Token::Word(word) | Token::Quoted(word) => Some(word.clone()),
        Token::Symbol(_) => None,
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ParsedTrigger {
    pub(crate) timing: TriggerTiming,
    pub(crate) events: Vec<String>,
    pub(crate) body: String,
}

pub(crate) fn parse_trigger(sql: &str) -> ParsedTrigger {
    let tokens = tokens(sql);
    let mut timing = TriggerTiming::Before;
    let mut events = Vec::new();
    let mut position = 0;
    while position < tokens.len() {
        let token = &tokens[position].0;
        if is_word(token, "BEFORE") {
            timing = TriggerTiming::Before;
        } else if is_word(token, "AFTER") {
            timing = TriggerTiming::After;
        } else if is_word(token, "INSTEAD") {
            timing = TriggerTiming::InsteadOf;
        } else if is_word(token, "INSERT") || is_word(token, "DELETE") {
            events.push(name_of(token).unwrap_or_default().to_ascii_uppercase());
            break;
        } else if is_word(token, "UPDATE") {
            let mut columns = Vec::new();
            if tokens
                .get(position + 1)
                .is_some_and(|(t, _)| is_word(t, "OF"))
            {
                let mut cursor = position + 2;
                while let Some((token, _)) = tokens.get(cursor) {
                    if is_word(token, "ON") {
                        break;
                    }
                    if let Some(name) = name_of(token) {
                        columns.push(name);
                    }
                    cursor += 1;
                }
            }
            events.push(if columns.is_empty() {
                String::from("UPDATE")
            } else {
                format!("UPDATE OF {}", columns.join(", "))
            });
            break;
        }
        position += 1;
    }
    let begin = tokens.iter().find(|(token, _)| is_word(token, "BEGIN"));
    let end = tokens.iter().rev().find(|(token, _)| is_word(token, "END"));
    let body = match (begin, end) {
        (Some((_, start)), Some((_, stop))) if stop > start => {
            super::common::collapse_whitespace(&sql[start + 5..*stop])
        }
        _ => String::new(),
    };
    ParsedTrigger {
        timing,
        events,
        body,
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ParsedCheck {
    pub(crate) name: Option<String>,
    pub(crate) expression: String,
}

pub(crate) fn parse_checks(sql: &str) -> Vec<ParsedCheck> {
    let tokens = tokens(sql);
    let mut checks = Vec::new();
    for (position, (token, _)) in tokens.iter().enumerate() {
        if !is_word(token, "CHECK") {
            continue;
        }
        let Some((Token::Symbol('('), open)) = tokens.get(position + 1) else {
            continue;
        };
        let mut depth = 0usize;
        let mut close = None;
        for (token, offset) in &tokens[position + 1..] {
            match token {
                Token::Symbol('(') => depth += 1,
                Token::Symbol(')') => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(*offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            continue;
        };
        let name = position
            .checked_sub(2)
            .and_then(|index| tokens.get(index))
            .filter(|(token, _)| is_word(token, "CONSTRAINT"))
            .and_then(|_| name_of(&tokens[position - 1].0));
        checks.push(ParsedCheck {
            name,
            expression: sql[open + 1..close].trim().to_owned(),
        });
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers_expose_timing_events_and_body() {
        let parsed = parse_trigger(
            "CREATE TRIGGER trg_touch AFTER UPDATE OF name, \"email\" ON users\nBEGIN\n  UPDATE users SET updated = 1 WHERE id = NEW.id;\nEND",
        );
        assert_eq!(parsed.timing, TriggerTiming::After);
        assert_eq!(parsed.events, ["UPDATE OF name, email"]);
        assert_eq!(
            parsed.body,
            "UPDATE users SET updated = 1 WHERE id = NEW.id;"
        );
        let default = parse_trigger("CREATE TRIGGER t DELETE ON a BEGIN SELECT 1; END");
        assert_eq!(default.timing, TriggerTiming::Before);
        assert_eq!(default.events, ["DELETE"]);
        let instead = parse_trigger("CREATE TRIGGER t INSTEAD OF INSERT ON v BEGIN SELECT 1; END");
        assert_eq!(instead.timing, TriggerTiming::InsteadOf);
        assert_eq!(instead.events, ["INSERT"]);
    }

    #[test]
    fn checks_are_extracted_with_optional_names() {
        let sql = "CREATE TABLE t (id INTEGER PRIMARY KEY, qty INT CHECK (qty > 0), note TEXT DEFAULT 'check (x)', CONSTRAINT price_positive CHECK ((price * 2) >= 0))";
        let checks = parse_checks(sql);
        assert_eq!(
            checks,
            [
                ParsedCheck {
                    name: None,
                    expression: String::from("qty > 0")
                },
                ParsedCheck {
                    name: Some(String::from("price_positive")),
                    expression: String::from("(price * 2) >= 0")
                }
            ]
        );
    }
}
