use super::parse::parse_script;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyShape {
    Text,
    Hash,
    List,
    Set,
    SortedSet,
}

impl KeyShape {
    pub fn type_name(self) -> &'static str {
        match self {
            Self::Text => "string",
            Self::Hash => "hash",
            Self::List => "list",
            Self::Set => "set",
            Self::SortedSet => "zset",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct KeyRead {
    pub key: String,
    pub shape: KeyShape,
}

pub fn key_read(statement: &str) -> Option<KeyRead> {
    let mut commands = parse_script(statement).ok()?;
    if commands.len() != 1 {
        return None;
    }
    let command = commands.remove(0);
    let name = command.name();
    let args: Vec<String> = command
        .args
        .into_iter()
        .map(String::from_utf8)
        .collect::<Result<_, _>>()
        .ok()?;
    let shape = match (name.as_str(), args.len()) {
        ("GET", 2) => KeyShape::Text,
        ("HGETALL", 2) => KeyShape::Hash,
        ("SMEMBERS", 2) => KeyShape::Set,
        ("LRANGE", 4) if args[2] == "0" => KeyShape::List,
        ("ZRANGE", 5) if args[4].eq_ignore_ascii_case("WITHSCORES") => KeyShape::SortedSet,
        _ => return None,
    };
    Some(KeyRead {
        key: args[1].clone(),
        shape,
    })
}

pub(crate) struct Check {
    pub(crate) command: &'static str,
    pub(crate) arg: Vec<u8>,
    pub(crate) present: bool,
}

pub(crate) struct Write {
    pub(crate) kind: Option<&'static str>,
    pub(crate) check: Option<Check>,
    pub(crate) index: Option<i64>,
}

pub(crate) fn write_rule(name: &str, args: &[Vec<u8>]) -> Result<Write, String> {
    let incomplete = || String::from("Fill in every column of the new row before saving.");
    let need = |count: usize| {
        if args.len() == count {
            Ok(())
        } else {
            Err(incomplete())
        }
    };
    let check = |command: &'static str, arg: &[u8], present: bool| {
        Some(Check {
            command,
            arg: arg.to_vec(),
            present,
        })
    };
    let rule = |kind: &'static str, check: Option<Check>| Write {
        kind: Some(kind),
        check,
        index: None,
    };
    Ok(match name {
        "HSET" => {
            need(4)?;
            rule("hash", check("HEXISTS", &args[2], true))
        }
        "HSETNX" => {
            need(4)?;
            rule("hash", check("HEXISTS", &args[2], false))
        }
        "HDEL" => {
            need(3)?;
            rule("hash", check("HEXISTS", &args[2], true))
        }
        "SET" => {
            need(4)?;
            if !args[3].eq_ignore_ascii_case(b"KEEPTTL") {
                return Err(incomplete());
            }
            rule("string", None)
        }
        "DEL" => {
            need(2)?;
            Write {
                kind: None,
                check: None,
                index: None,
            }
        }
        "LSET" => {
            need(4)?;
            let index = std::str::from_utf8(&args[2])
                .ok()
                .and_then(|raw| raw.parse::<i64>().ok())
                .filter(|index| *index >= 0)
                .ok_or_else(incomplete)?;
            Write {
                kind: Some("list"),
                check: None,
                index: Some(index),
            }
        }
        "RPUSH" => {
            need(3)?;
            rule("list", None)
        }
        "LREM" => {
            need(4)?;
            rule("list", None)
        }
        "SADD" => {
            need(3)?;
            rule("set", None)
        }
        "SREM" => {
            need(3)?;
            rule("set", check("SISMEMBER", &args[2], true))
        }
        "ZADD" => {
            need(5)?;
            let present = if args[2].eq_ignore_ascii_case(b"XX") {
                true
            } else if args[2].eq_ignore_ascii_case(b"NX") {
                false
            } else {
                return Err(incomplete());
            };
            let score = std::str::from_utf8(&args[3])
                .ok()
                .and_then(|raw| raw.trim().parse::<f64>().ok());
            if score.is_none_or(f64::is_nan) {
                return Err(String::from("A score must be a number."));
            }
            rule("zset", check("ZSCORE", &args[4], present))
        }
        "ZREM" => {
            need(3)?;
            rule("zset", check("ZSCORE", &args[2], true))
        }
        other => return Err(format!("{other} can't be used to save grid changes.")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_key_reads_are_editable() {
        let read = |statement: &str| key_read(statement).map(|read| (read.key, read.shape));
        assert_eq!(read("GET a"), Some(("a".into(), KeyShape::Text)));
        assert_eq!(
            read("hgetall \"user 1\""),
            Some(("user 1".into(), KeyShape::Hash))
        );
        assert_eq!(read("LRANGE q 0 99"), Some(("q".into(), KeyShape::List)));
        assert_eq!(read("LRANGE q 5 99"), None);
        assert_eq!(read("SMEMBERS s"), Some(("s".into(), KeyShape::Set)));
        assert_eq!(
            read("ZRANGE z 0 -1 withscores"),
            Some(("z".into(), KeyShape::SortedSet))
        );
        assert_eq!(read("ZRANGE z 0 -1"), None);
        assert_eq!(read("GET a\nGET b"), None);
        assert_eq!(read("MGET a b"), None);
    }

    #[test]
    fn only_the_generated_commands_may_save() {
        let args = |line: &str| parse_script(line).expect("parses").remove(0).args;
        let rule = |line: &str| {
            let args = args(line);
            let name = String::from_utf8_lossy(&args[0]).to_ascii_uppercase();
            write_rule(&name, &args)
        };
        assert_eq!(rule("HSET h f v").unwrap().kind, Some("hash"));
        assert!(rule("HSET h f").is_err());
        assert!(rule("HSET h f v g w").is_err());
        assert!(rule("SET k v").is_err());
        assert_eq!(rule("SET k v KEEPTTL").unwrap().kind, Some("string"));
        assert_eq!(rule("LSET l 3 v").unwrap().index, Some(3));
        assert!(rule("LSET l -1 v").is_err());
        assert!(rule("ZADD z 1 m").is_err());
        assert!(rule("ZADD z XX nope m").is_err());
        assert!(rule("ZADD z NX 1.5 m").unwrap().check.is_some());
        assert!(rule("FLUSHALL").is_err());
        assert!(rule("EVAL x 0").is_err());
        assert!(rule("DEL a b").is_err());
    }
}
