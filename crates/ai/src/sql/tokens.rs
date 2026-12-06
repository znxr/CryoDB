#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Token {
    Word(String),
    Quoted(String),
    Literal,
    Dot,
    Comma,
    LParen,
    RParen,
    Semicolon,
    Equals,
    Other,
}

impl Token {
    pub(crate) fn keyword(&self) -> Option<&str> {
        match self {
            Self::Word(word) => Some(word.as_str()),
            _ => None,
        }
    }

    pub(crate) fn is_keyword(&self, keyword: &str) -> bool {
        self.keyword()
            .is_some_and(|word| word.eq_ignore_ascii_case(keyword))
    }

    pub(crate) fn identifier(&self) -> Option<&str> {
        match self {
            Self::Word(word) | Self::Quoted(word) => Some(word.as_str()),
            _ => None,
        }
    }
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

pub(crate) fn tokenize(input: &str) -> Vec<Token> {
    scan(input, false)
}

pub(crate) fn tokenize_mysql(input: &str) -> Vec<Token> {
    scan(input, true)
}

fn starts_line_comment(chars: &[char], index: usize, mysql: bool) -> bool {
    match chars[index] {
        '#' => mysql,
        '-' if chars.get(index + 1) == Some(&'-') => {
            !mysql
                || chars
                    .get(index + 2)
                    .is_none_or(|after| after.is_whitespace() || after.is_control())
        }
        _ => false,
    }
}

fn scan(input: &str, mysql: bool) -> Vec<Token> {
    let chars = input.chars().collect::<Vec<_>>();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        let next = chars.get(index + 1).copied();
        if ch.is_whitespace() {
            index += 1;
        } else if starts_line_comment(&chars, index, mysql) {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
        } else if ch == '/' && next == Some('*') {
            index += 2;
            while index < chars.len()
                && !(chars[index] == '*' && chars.get(index + 1) == Some(&'/'))
            {
                index += 1;
            }
            index = (index + 2).min(chars.len());
        } else if ch == '\'' || (mysql && ch == '"') {
            index = skip_string(&chars, index + 1, ch);
            tokens.push(Token::Literal);
        } else if ch == '$'
            && let Some(end) = dollar_quote_end(&chars, index)
        {
            index = end;
            tokens.push(Token::Literal);
        } else if ch == '"' || ch == '`' || ch == '[' {
            let close = if ch == '[' { ']' } else { ch };
            let (value, end) = quoted_identifier(&chars, index + 1, close);
            index = end;
            tokens.push(Token::Quoted(value));
        } else if is_identifier_char(ch) {
            let start = index;
            while index < chars.len() && is_identifier_char(chars[index]) {
                index += 1;
            }
            tokens.push(Token::Word(chars[start..index].iter().collect()));
        } else {
            tokens.push(match ch {
                '.' => Token::Dot,
                ',' => Token::Comma,
                '(' => Token::LParen,
                ')' => Token::RParen,
                ';' => Token::Semicolon,
                '=' => Token::Equals,
                _ => Token::Other,
            });
            index += 1;
        }
    }
    tokens
}

fn skip_string(chars: &[char], mut index: usize, quote: char) -> usize {
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            ch if ch == quote && chars.get(index + 1) == Some(&quote) => index += 2,
            ch if ch == quote => return index + 1,
            _ => index += 1,
        }
    }
    chars.len()
}

fn dollar_quote_end(chars: &[char], start: usize) -> Option<usize> {
    let mut index = start + 1;
    while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_') {
        index += 1;
    }
    if chars.get(index) != Some(&'$') {
        return None;
    }
    if index > start + 1 && chars[start + 1].is_ascii_digit() {
        return None;
    }
    let tag = &chars[start..=index];
    let mut cursor = index + 1;
    while cursor + tag.len() <= chars.len() {
        if &chars[cursor..cursor + tag.len()] == tag {
            return Some(cursor + tag.len());
        }
        cursor += 1;
    }
    Some(chars.len())
}

fn quoted_identifier(chars: &[char], mut index: usize, close: char) -> (String, usize) {
    let mut value = String::new();
    while index < chars.len() {
        if chars[index] == close {
            if close != ']' && chars.get(index + 1) == Some(&close) {
                value.push(close);
                index += 2;
                continue;
            }
            return (value, index + 1);
        }
        value.push(chars[index]);
        index += 1;
    }
    (value, chars.len())
}

pub(crate) fn statements(tokens: &[Token]) -> impl Iterator<Item = &[Token]> {
    tokens
        .split(|token| *token == Token::Semicolon)
        .filter(|statement| !statement.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(input: &str) -> Vec<String> {
        tokenize(input)
            .iter()
            .filter_map(|token| token.identifier().map(str::to_string))
            .collect()
    }

    #[test]
    fn comments_and_literals_are_skipped() {
        assert_eq!(
            words("SELECT a -- DELETE\n, 'it''s DROP' /* UPDATE */ FROM t"),
            vec!["SELECT", "a", "FROM", "t"]
        );
    }

    #[test]
    fn quoted_identifiers_keep_unicode_and_escapes() {
        assert_eq!(
            tokenize("\"Año \"\"x\"\"\".`tbl`"),
            vec![
                Token::Quoted(String::from("Año \"x\"")),
                Token::Dot,
                Token::Quoted(String::from("tbl"))
            ]
        );
    }

    #[test]
    fn dollar_quoted_bodies_are_literals() {
        let tokens = tokenize("DO $body$ BEGIN DELETE FROM x; END $body$; SELECT $1");
        assert_eq!(tokens[0], Token::Word(String::from("DO")));
        assert_eq!(tokens[1], Token::Literal);
        assert_eq!(tokens[2], Token::Semicolon);
        assert_eq!(tokens[4], Token::Word(String::from("$1")));
        assert_eq!(statements(&tokens).count(), 2);
    }
}
