use mongodb::bson::{
    Bson, DateTime, Document, Regex, Timestamp, oid::ObjectId, spec::BinarySubtype,
};

pub(crate) struct Parser<'a> {
    pub(crate) src: &'a str,
    pub(crate) pos: usize,
}

pub(crate) type Parsed<T> = Result<T, String>;

const EXTJSON_KEYS: &[&str] = &[
    "$oid",
    "$date",
    "$numberLong",
    "$numberInt",
    "$numberDouble",
    "$numberDecimal",
    "$binary",
    "$regularExpression",
    "$timestamp",
    "$uuid",
    "$minKey",
    "$maxKey",
    "$symbol",
    "$code",
    "$undefined",
];

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '$'
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

impl<'a> Parser<'a> {
    pub(crate) fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    pub(crate) fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    pub(crate) fn error<T>(&self, message: impl AsRef<str>) -> Parsed<T> {
        Err(format!("{} at offset {}", message.as_ref(), self.pos))
    }

    pub(crate) fn skip_ws(&mut self) {
        loop {
            let rest = self.rest();
            let trimmed = rest.trim_start();
            self.pos += rest.len() - trimmed.len();
            if let Some(after) = trimmed.strip_prefix("//") {
                let skip = after.find('\n').map_or(after.len(), |end| end + 1);
                self.pos += 2 + skip;
            } else if let Some(after) = trimmed.strip_prefix("/*") {
                let skip = after.find("*/").map_or(after.len(), |end| end + 2);
                self.pos += 2 + skip;
            } else {
                return;
            }
        }
    }

    pub(crate) fn eat(&mut self, expected: char) -> bool {
        self.skip_ws();
        if self.peek() == Some(expected) {
            self.pos += expected.len_utf8();
            true
        } else {
            false
        }
    }

    pub(crate) fn expect(&mut self, expected: char) -> Parsed<()> {
        if self.eat(expected) {
            Ok(())
        } else {
            self.error(format!("Expected `{expected}`"))
        }
    }

    pub(crate) fn at_end(&mut self) -> bool {
        self.skip_ws();
        self.eat(';');
        self.skip_ws();
        self.pos >= self.src.len()
    }

    pub(crate) fn ident(&mut self) -> Option<&'a str> {
        self.skip_ws();
        let rest = self.rest();
        let mut chars = rest.char_indices();
        match chars.next() {
            Some((_, c)) if is_ident_start(c) => {}
            _ => return None,
        }
        let end = chars
            .find(|(_, c)| !is_ident_char(*c))
            .map_or(rest.len(), |(index, _)| index);
        self.pos += end;
        Some(&rest[..end])
    }

    fn key(&mut self) -> Parsed<String> {
        self.skip_ws();
        match self.peek() {
            Some('"' | '\'') => self.string(),
            Some(c) if is_ident_char(c) || c == '.' => {
                let rest = self.rest();
                let end = rest
                    .find(|c: char| !(is_ident_char(c) || c == '.'))
                    .unwrap_or(rest.len());
                self.pos += end;
                Ok(rest[..end].to_owned())
            }
            _ => self.error("Expected a field name"),
        }
    }

    pub(crate) fn string(&mut self) -> Parsed<String> {
        self.skip_ws();
        let Some(quote) = self.bump().filter(|c| *c == '"' || *c == '\'') else {
            return self.error("Expected a string");
        };
        let mut out = String::new();
        loop {
            match self.bump() {
                None => return self.error("Unterminated string"),
                Some(c) if c == quote => return Ok(out),
                Some('\\') => match self.bump() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('b') => out.push('\u{8}'),
                    Some('f') => out.push('\u{c}'),
                    Some('0') => out.push('\0'),
                    Some('u') => {
                        let hex = self.rest().get(..4).unwrap_or_default();
                        let code = u32::from_str_radix(hex, 16).ok();
                        match code.and_then(char::from_u32) {
                            Some(c) => {
                                out.push(c);
                                self.pos += 4;
                            }
                            None => return self.error("Invalid \\u escape"),
                        }
                    }
                    Some(other) => out.push(other),
                    None => return self.error("Unterminated string"),
                },
                Some(c) => out.push(c),
            }
        }
    }

    fn number(&mut self) -> Parsed<Bson> {
        self.skip_ws();
        let rest = self.rest();
        let end = rest
            .char_indices()
            .find(|(index, c)| {
                !(c.is_ascii_digit()
                    || matches!(c, '.' | 'e' | 'E' | '_')
                    || (matches!(c, '-' | '+')
                        && (*index == 0 || rest[..*index].ends_with(['e', 'E']))))
            })
            .map_or(rest.len(), |(index, _)| index);
        let raw: String = rest[..end].chars().filter(|c| *c != '_').collect();
        self.pos += end;
        if !raw.contains(['.', 'e', 'E']) {
            if let Ok(value) = raw.parse::<i32>() {
                return Ok(Bson::Int32(value));
            }
            if let Ok(value) = raw.parse::<i64>() {
                return Ok(Bson::Int64(value));
            }
        }
        match raw.parse::<f64>() {
            Ok(value) => Ok(Bson::Double(value)),
            Err(_) => self.error(format!("Invalid number `{raw}`")),
        }
    }

    fn regex(&mut self) -> Parsed<Bson> {
        self.pos += 1;
        let mut pattern = String::new();
        let mut in_class = false;
        loop {
            match self.bump() {
                None | Some('\n') => return self.error("Unterminated regular expression"),
                Some('\\') => {
                    pattern.push('\\');
                    if let Some(next) = self.bump() {
                        pattern.push(next);
                    }
                }
                Some('[') => {
                    in_class = true;
                    pattern.push('[');
                }
                Some(']') => {
                    in_class = false;
                    pattern.push(']');
                }
                Some('/') if !in_class => break,
                Some(c) => pattern.push(c),
            }
        }
        let rest = self.rest();
        let end = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let mut options: Vec<char> = rest[..end].chars().collect();
        options.sort_unstable();
        self.pos += end;
        Ok(Bson::RegularExpression(Regex {
            pattern,
            options: options.into_iter().collect(),
        }))
    }

    pub(crate) fn args(&mut self) -> Parsed<Vec<Bson>> {
        self.expect('(')?;
        let mut values = Vec::new();
        loop {
            if self.eat(')') {
                return Ok(values);
            }
            values.push(self.value()?);
            if !self.eat(',') {
                self.expect(')')?;
                return Ok(values);
            }
        }
    }

    fn call(&mut self, name: &str) -> Parsed<Bson> {
        let args = self.args()?;
        let text = |index: usize| match args.get(index) {
            Some(Bson::String(value)) => Some(value.clone()),
            Some(Bson::Int32(value)) => Some(value.to_string()),
            Some(Bson::Int64(value)) => Some(value.to_string()),
            Some(Bson::Double(value)) => Some(value.to_string()),
            _ => None,
        };
        let integer = |index: usize| match args.get(index) {
            Some(Bson::Int32(value)) => Some(i64::from(*value)),
            Some(Bson::Int64(value)) => Some(*value),
            Some(Bson::Double(value)) => Some(*value as i64),
            Some(Bson::String(value)) => value.trim().parse().ok(),
            _ => None,
        };
        match name {
            "ObjectId" | "ObjectID" => match text(0) {
                None => Ok(Bson::ObjectId(ObjectId::new())),
                Some(hex) => ObjectId::parse_str(&hex)
                    .map(Bson::ObjectId)
                    .or_else(|_| self.error(format!("Invalid ObjectId `{hex}`"))),
            },
            "ISODate" | "Date" => match args.first() {
                None => Ok(Bson::DateTime(DateTime::now())),
                Some(Bson::String(raw)) => parse_date(raw)
                    .map(Bson::DateTime)
                    .ok_or_else(|| format!("Invalid date `{raw}`")),
                Some(_) => integer(0)
                    .map(|millis| Bson::DateTime(DateTime::from_millis(millis)))
                    .ok_or_else(|| String::from("Invalid date")),
            },
            "NumberLong" | "Long" => integer(0)
                .map(Bson::Int64)
                .ok_or_else(|| String::from("NumberLong needs an integer")),
            "NumberInt" | "Int32" => integer(0)
                .and_then(|value| i32::try_from(value).ok())
                .map(Bson::Int32)
                .ok_or_else(|| String::from("NumberInt needs a 32-bit integer")),
            "Double" => text(0)
                .and_then(|raw| raw.parse::<f64>().ok())
                .map(Bson::Double)
                .ok_or_else(|| String::from("Double needs a number")),
            "NumberDecimal" | "Decimal128" => text(0)
                .and_then(|raw| raw.parse().ok())
                .map(Bson::Decimal128)
                .ok_or_else(|| String::from("NumberDecimal needs a decimal string")),
            "UUID" => {
                let raw = text(0).unwrap_or_default();
                Bson::try_from(serde_json::json!({ "$uuid": raw }))
                    .map_err(|_| format!("Invalid UUID `{raw}`"))
            }
            "BinData" => {
                let subtype = integer(0).unwrap_or(0);
                let data = text(1).unwrap_or_default();
                Bson::try_from(serde_json::json!({
                    "$binary": { "base64": data, "subType": format!("{subtype:02x}") }
                }))
                .map_err(|_| String::from("Invalid BinData"))
            }
            "Timestamp" => Ok(Bson::Timestamp(Timestamp {
                time: integer(0).and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
                increment: integer(1).and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
            })),
            "RegExp" => Ok(Bson::RegularExpression(Regex {
                pattern: text(0).unwrap_or_default(),
                options: text(1).unwrap_or_default(),
            })),
            "MinKey" => Ok(Bson::MinKey),
            "MaxKey" => Ok(Bson::MaxKey),
            other => self.error(format!("Unknown function `{other}`")),
        }
    }

    pub(crate) fn value(&mut self) -> Parsed<Bson> {
        self.skip_ws();
        match self.peek() {
            None => self.error("Expected a value"),
            Some('{') => self.object().map(finish_object),
            Some('[') => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    if self.eat(']') {
                        return Ok(Bson::Array(items));
                    }
                    items.push(self.value()?);
                    if !self.eat(',') {
                        self.expect(']')?;
                        return Ok(Bson::Array(items));
                    }
                }
            }
            Some('"' | '\'') => self.string().map(Bson::String),
            Some('/') => self.regex(),
            Some(c) if c.is_ascii_digit() || c == '-' || c == '+' || c == '.' => {
                if self.rest().starts_with("-Infinity") {
                    self.pos += "-Infinity".len();
                    return Ok(Bson::Double(f64::NEG_INFINITY));
                }
                self.number()
            }
            Some(c) if is_ident_start(c) => {
                let mut name = self.ident().unwrap_or_default();
                if name == "new" {
                    name = match self.ident() {
                        Some(name) => name,
                        None => return self.error("Expected a constructor after `new`"),
                    };
                }
                match name {
                    "true" => Ok(Bson::Boolean(true)),
                    "false" => Ok(Bson::Boolean(false)),
                    "null" | "undefined" => Ok(Bson::Null),
                    "Infinity" => Ok(Bson::Double(f64::INFINITY)),
                    "NaN" => Ok(Bson::Double(f64::NAN)),
                    "MinKey" if !self.rest().trim_start().starts_with('(') => Ok(Bson::MinKey),
                    "MaxKey" if !self.rest().trim_start().starts_with('(') => Ok(Bson::MaxKey),
                    other => {
                        self.skip_ws();
                        if self.peek() == Some('(') {
                            self.call(other)
                        } else {
                            self.error(format!("Unexpected `{other}`"))
                        }
                    }
                }
            }
            Some(c) => self.error(format!("Unexpected `{c}`")),
        }
    }

    pub(crate) fn object(&mut self) -> Parsed<Document> {
        self.expect('{')?;
        let mut document = Document::new();
        loop {
            if self.eat('}') {
                return Ok(document);
            }
            let key = self.key()?;
            self.expect(':')?;
            let value = self.value()?;
            document.insert(key, value);
            if !self.eat(',') {
                self.expect('}')?;
                return Ok(document);
            }
        }
    }
}

fn finish_object(document: Document) -> Bson {
    let wrapped = document.len() <= 2
        && document
            .keys()
            .next()
            .is_some_and(|key| EXTJSON_KEYS.contains(&key.as_str()));
    if wrapped {
        let json: serde_json::Value = Bson::Document(document.clone()).into_relaxed_extjson();
        if let Ok(converted) = Bson::try_from(json) {
            return converted;
        }
    }
    Bson::Document(document)
}

fn parse_date(raw: &str) -> Option<DateTime> {
    let raw = raw.trim();
    if let Ok(date) = DateTime::parse_rfc3339_str(raw) {
        return Some(date);
    }
    let candidates = [
        format!("{raw}Z"),
        format!("{raw}T00:00:00Z"),
        raw.replacen(' ', "T", 1) + "Z",
    ];
    candidates
        .iter()
        .find_map(|candidate| DateTime::parse_rfc3339_str(candidate).ok())
}

#[cfg(test)]
pub(crate) fn parse_document(src: &str) -> Parsed<Document> {
    let mut parser = Parser::new(src);
    let document = parser.object()?;
    if !parser.at_end() {
        return parser.error("Unexpected trailing input");
    }
    Ok(document)
}

fn push_json_string(out: &mut String, value: &str) {
    out.push_str(&serde_json::Value::from(value).to_string());
}

pub(crate) fn render(value: &Bson) -> String {
    let mut out = String::new();
    write_value(&mut out, value);
    out
}

pub(crate) fn render_document(document: &Document) -> String {
    let mut out = String::new();
    write_document(&mut out, document);
    out
}

fn write_document(out: &mut String, document: &Document) {
    out.push('{');
    for (index, (key, value)) in document.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        push_json_string(out, key);
        out.push_str(": ");
        write_value(out, value);
    }
    out.push('}');
}

fn write_value(out: &mut String, value: &Bson) {
    match value {
        Bson::Document(document) => write_document(out, document),
        Bson::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_value(out, item);
            }
            out.push(']');
        }
        Bson::String(text) => push_json_string(out, text),
        Bson::ObjectId(id) => {
            out.push_str("ObjectId(\"");
            out.push_str(&id.to_hex());
            out.push_str("\")");
        }
        Bson::DateTime(date) => match date.try_to_rfc3339_string() {
            Ok(text) => {
                out.push_str("ISODate(\"");
                out.push_str(&text);
                out.push_str("\")");
            }
            Err(_) => out.push_str(&format!("new Date({})", date.timestamp_millis())),
        },
        Bson::Decimal128(decimal) => out.push_str(&format!("NumberDecimal(\"{decimal}\")")),
        Bson::Int64(number) => out.push_str(&number.to_string()),
        Bson::Int32(number) => out.push_str(&number.to_string()),
        Bson::Double(number) if number.is_finite() => out.push_str(&number.to_string()),
        Bson::Double(number) if number.is_nan() => out.push_str("NaN"),
        Bson::Double(number) if *number > 0.0 => out.push_str("Infinity"),
        Bson::Double(_) => out.push_str("-Infinity"),
        Bson::Boolean(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Bson::Null | Bson::Undefined => out.push_str("null"),
        Bson::RegularExpression(regex) => {
            out.push('/');
            out.push_str(&regex.pattern);
            out.push('/');
            out.push_str(&regex.options);
        }
        Bson::Binary(binary)
            if binary.subtype == BinarySubtype::Uuid && binary.bytes.len() == 16 =>
        {
            out.push_str(&format!("UUID(\"{}\")", uuid_text(&binary.bytes)));
        }
        other => out.push_str(&other.clone().into_relaxed_extjson().to_string()),
    }
}

pub(crate) fn uuid_text(bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    if hex.len() != 32 {
        return hex;
    }
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(src: &str) -> Bson {
        Parser::new(src).value().expect("parses")
    }

    #[test]
    fn relaxed_objects_accept_unquoted_keys_and_single_quotes() {
        let parsed = parse_document(
            "{ name: 'Ada', \"age\": 36, nested: { ok: true, }, tags: ['a', \"b\"] }",
        )
        .expect("parses");
        let keys: Vec<&str> = parsed.keys().map(String::as_str).collect();
        assert_eq!(keys, ["name", "age", "nested", "tags"]);
        assert_eq!(parsed.get_str("name").ok(), Some("Ada"));
        assert_eq!(parsed.get_i32("age").ok(), Some(36));
        assert_eq!(
            render_document(&parsed),
            "{\"name\": \"Ada\", \"age\": 36, \"nested\": {\"ok\": true}, \"tags\": [\"a\", \"b\"]}"
        );
    }

    #[test]
    fn shell_constructors_and_extended_json_become_bson_types() {
        let oid = "65a1b2c3d4e5f60718293a4b";
        assert_eq!(
            value(&format!("ObjectId('{oid}')")),
            Bson::ObjectId(ObjectId::parse_str(oid).expect("oid"))
        );
        assert_eq!(
            value(&format!("{{\"$oid\": \"{oid}\"}}")),
            Bson::ObjectId(ObjectId::parse_str(oid).expect("oid"))
        );
        assert!(matches!(
            value("ISODate('2024-03-01T10:00:00Z')"),
            Bson::DateTime(_)
        ));
        assert!(matches!(value("new Date('2024-03-01')"), Bson::DateTime(_)));
        assert!(matches!(
            value("{\"$date\": \"2024-03-01T10:00:00Z\"}"),
            Bson::DateTime(_)
        ));
        assert_eq!(value("NumberLong(5)"), Bson::Int64(5));
        assert_eq!(value("{\"$numberLong\": \"7\"}"), Bson::Int64(7));
        assert_eq!(value("4000000000"), Bson::Int64(4_000_000_000));
        assert_eq!(value("-1.5e2"), Bson::Double(-150.0));
        assert!(matches!(
            value("NumberDecimal('1.10')"),
            Bson::Decimal128(_)
        ));
        assert!(matches!(
            value("UUID('6f1c1b2e-3c4d-4e5f-8a9b-0c1d2e3f4a5b')"),
            Bson::Binary(_)
        ));
    }

    #[test]
    fn regex_literals_keep_their_flags() {
        assert_eq!(
            value("/^ad[a-z/]+$/im"),
            Bson::RegularExpression(Regex {
                pattern: String::from("^ad[a-z/]+$"),
                options: String::from("im"),
            })
        );
    }

    #[test]
    fn comments_are_ignored_and_errors_carry_offsets() {
        assert!(parse_document("{ a: 1, // why\n b: /* inline */ 2 }").is_ok());
        let error = parse_document("{ a: }").expect_err("fails");
        assert!(error.contains("offset"));
        assert!(parse_document("{ a: 1 } extra").is_err());
        assert!(parse_document("{ a: 'open }").is_err());
    }
}
