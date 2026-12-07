use std::ops::Range;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Command {
    pub(crate) span: Range<usize>,
    pub(crate) args: Vec<Vec<u8>>,
}

impl Command {
    pub(crate) fn name(&self) -> String {
        self.args
            .first()
            .map(|name| String::from_utf8_lossy(name).to_ascii_uppercase())
            .unwrap_or_default()
    }

    pub(crate) fn sub(&self) -> String {
        self.args
            .get(1)
            .map(|name| String::from_utf8_lossy(name).to_ascii_uppercase())
            .unwrap_or_default()
    }

    pub(crate) fn arg_text(&self, index: usize) -> Option<String> {
        self.args
            .get(index)
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
    }

    pub(crate) fn has_flag(&self, flag: &str) -> bool {
        self.args
            .iter()
            .skip(1)
            .any(|arg| arg.eq_ignore_ascii_case(flag.as_bytes()))
    }
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn parse_script(script: &str) -> Result<Vec<Command>, String> {
    let bytes = script.as_bytes();
    let mut commands = Vec::new();
    let mut index = 0;
    let mut args: Vec<Vec<u8>> = Vec::new();
    let mut start: Option<usize> = None;
    let mut end = 0;
    let flush = |args: &mut Vec<Vec<u8>>,
                 start: &mut Option<usize>,
                 end: usize,
                 commands: &mut Vec<Command>| {
        if let Some(begin) = start.take()
            && !args.is_empty()
        {
            commands.push(Command {
                span: begin..end,
                args: std::mem::take(args),
            });
        }
        args.clear();
    };
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\n' | b'\r' => {
                flush(&mut args, &mut start, end, &mut commands);
                index += 1;
            }
            b' ' | b'\t' => index += 1,
            b'#' if args.is_empty() => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if args.is_empty() && bytes.get(index + 1) == Some(&b'/') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            _ => {
                start.get_or_insert(index);
                let mut token = Vec::new();
                while index < bytes.len() {
                    match bytes[index] {
                        b' ' | b'\t' | b'\n' | b'\r' => break,
                        b'"' => {
                            let opened = index;
                            index += 1;
                            loop {
                                let Some(&current) = bytes.get(index) else {
                                    return Err(format!(
                                        "Unterminated double-quoted string starting at offset {opened}."
                                    ));
                                };
                                match current {
                                    b'"' => {
                                        index += 1;
                                        break;
                                    }
                                    b'\\' => {
                                        let escaped = bytes.get(index + 1).copied();
                                        match escaped {
                                            Some(b'n') => token.push(b'\n'),
                                            Some(b'r') => token.push(b'\r'),
                                            Some(b't') => token.push(b'\t'),
                                            Some(b'b') => token.push(8),
                                            Some(b'a') => token.push(7),
                                            Some(b'x') => {
                                                let high =
                                                    bytes.get(index + 2).copied().and_then(hex);
                                                let low =
                                                    bytes.get(index + 3).copied().and_then(hex);
                                                if let (Some(high), Some(low)) = (high, low) {
                                                    token.push(high * 16 + low);
                                                    index += 4;
                                                    continue;
                                                }
                                                token.push(b'x');
                                            }
                                            Some(other) => token.push(other),
                                            None => {
                                                return Err(String::from(
                                                    "A backslash ends the script inside a string.",
                                                ));
                                            }
                                        }
                                        index += 2;
                                    }
                                    other => {
                                        token.push(other);
                                        index += 1;
                                    }
                                }
                            }
                        }
                        b'\'' => {
                            let opened = index;
                            index += 1;
                            loop {
                                let Some(&current) = bytes.get(index) else {
                                    return Err(format!(
                                        "Unterminated single-quoted string starting at offset {opened}."
                                    ));
                                };
                                match current {
                                    b'\'' => {
                                        index += 1;
                                        break;
                                    }
                                    b'\\' if bytes.get(index + 1) == Some(&b'\'') => {
                                        token.push(b'\'');
                                        index += 2;
                                    }
                                    other => {
                                        token.push(other);
                                        index += 1;
                                    }
                                }
                            }
                        }
                        other => {
                            token.push(other);
                            index += 1;
                        }
                    }
                }
                end = index;
                args.push(token);
            }
        }
    }
    flush(&mut args, &mut start, end, &mut commands);
    Ok(commands)
}

const READ_ONLY: &[&str] = &[
    "GET",
    "MGET",
    "STRLEN",
    "GETRANGE",
    "SUBSTR",
    "EXISTS",
    "TYPE",
    "TTL",
    "PTTL",
    "EXPIRETIME",
    "PEXPIRETIME",
    "KEYS",
    "SCAN",
    "RANDOMKEY",
    "DBSIZE",
    "OBJECT",
    "DUMP",
    "HGET",
    "HMGET",
    "HGETALL",
    "HKEYS",
    "HVALS",
    "HLEN",
    "HEXISTS",
    "HSTRLEN",
    "HSCAN",
    "HRANDFIELD",
    "HTTL",
    "HPTTL",
    "LRANGE",
    "LLEN",
    "LINDEX",
    "LPOS",
    "SMEMBERS",
    "SISMEMBER",
    "SMISMEMBER",
    "SCARD",
    "SSCAN",
    "SRANDMEMBER",
    "SINTER",
    "SUNION",
    "SDIFF",
    "SINTERCARD",
    "ZRANGE",
    "ZRANGEBYSCORE",
    "ZREVRANGE",
    "ZREVRANGEBYSCORE",
    "ZRANGEBYLEX",
    "ZREVRANGEBYLEX",
    "ZCARD",
    "ZSCORE",
    "ZMSCORE",
    "ZRANK",
    "ZREVRANK",
    "ZCOUNT",
    "ZLEXCOUNT",
    "ZSCAN",
    "ZRANDMEMBER",
    "ZINTER",
    "ZUNION",
    "ZDIFF",
    "ZINTERCARD",
    "XRANGE",
    "XREVRANGE",
    "XLEN",
    "XINFO",
    "XPENDING",
    "XREAD",
    "GEOPOS",
    "GEODIST",
    "GEOHASH",
    "GEOSEARCH",
    "GEORADIUS_RO",
    "GEORADIUSBYMEMBER_RO",
    "BITCOUNT",
    "BITPOS",
    "GETBIT",
    "BITFIELD_RO",
    "PFCOUNT",
    "LCS",
    "SORT_RO",
    "EVAL_RO",
    "EVALSHA_RO",
    "FCALL_RO",
    "INFO",
    "PING",
    "ECHO",
    "TIME",
    "LASTSAVE",
    "COMMAND",
    "ROLE",
    "LOLWUT",
    "SELECT",
    "TOUCH",
    "JSON.GET",
    "JSON.MGET",
    "JSON.TYPE",
    "JSON.OBJKEYS",
    "JSON.OBJLEN",
    "JSON.ARRLEN",
    "JSON.STRLEN",
    "JSON.RESP",
    "FT.SEARCH",
    "FT.AGGREGATE",
    "FT.INFO",
    "FT._LIST",
    "FT.EXPLAIN",
    "TS.GET",
    "TS.MGET",
    "TS.RANGE",
    "TS.REVRANGE",
    "TS.MRANGE",
    "TS.MREVRANGE",
    "TS.INFO",
    "TS.QUERYINDEX",
    "BF.EXISTS",
    "BF.MEXISTS",
    "BF.INFO",
    "CF.EXISTS",
    "CF.COUNT",
    "CF.INFO",
    "TOPK.QUERY",
    "TOPK.LIST",
    "TOPK.INFO",
];

const READ_ONLY_SUBCOMMANDS: &[(&str, &[&str])] = &[
    ("CONFIG", &["GET"]),
    ("CLIENT", &["LIST", "INFO", "GETNAME", "ID"]),
    ("MEMORY", &["USAGE", "STATS", "DOCTOR", "MALLOC-STATS"]),
    ("SCRIPT", &["EXISTS"]),
    (
        "CLUSTER",
        &[
            "INFO",
            "NODES",
            "SLOTS",
            "SHARDS",
            "MYID",
            "KEYSLOT",
            "COUNTKEYSINSLOT",
        ],
    ),
    ("FUNCTION", &["LIST", "STATS", "DUMP"]),
    ("SLOWLOG", &["GET", "LEN"]),
    ("LATENCY", &["LATEST", "HISTORY", "DOCTOR", "GRAPH"]),
    ("MODULE", &["LIST"]),
    ("ACL", &["WHOAMI", "CAT", "LIST", "USERS", "GETUSER"]),
    (
        "PUBSUB",
        &[
            "CHANNELS",
            "NUMSUB",
            "NUMPAT",
            "SHARDCHANNELS",
            "SHARDNUMSUB",
        ],
    ),
];

pub(crate) const NEVER: &[&str] = &[
    "SUBSCRIBE",
    "PSUBSCRIBE",
    "SSUBSCRIBE",
    "UNSUBSCRIBE",
    "PUNSUBSCRIBE",
    "SUNSUBSCRIBE",
    "MONITOR",
    "SYNC",
    "PSYNC",
    "QUIT",
    "RESET",
    "HELLO",
    "SHUTDOWN",
];

pub(crate) const SESSION_ONLY: &[&str] = &[
    "SELECT", "MULTI", "EXEC", "DISCARD", "WATCH", "UNWATCH", "SWAPDB",
];

pub(crate) fn is_read_only(command: &Command) -> bool {
    let name = command.name();
    if READ_ONLY.contains(&name.as_str()) {
        return true;
    }
    let sub = command.sub();
    READ_ONLY_SUBCOMMANDS
        .iter()
        .find(|(parent, _)| *parent == name)
        .is_some_and(|(_, allowed)| allowed.contains(&sub.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(script: &str) -> Vec<Vec<String>> {
        parse_script(script)
            .expect("parses")
            .into_iter()
            .map(|command| {
                command
                    .args
                    .iter()
                    .map(|arg| String::from_utf8_lossy(arg).into_owned())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn plain_and_quoted_arguments_split_like_redis_cli() {
        assert_eq!(
            args(r#"SET greeting "hello world""#),
            [["SET", "greeting", "hello world"]]
        );
        assert_eq!(
            args(r#"SET k 'it\'s' "tab\there" "\x41\x42""#),
            [vec!["SET", "k", "it's", "tab\there", "AB"]]
        );
        assert_eq!(args(r#"SET a"b c"d x"#), [["SET", "ab cd", "x"]]);
    }

    #[test]
    fn commands_are_separated_by_lines_and_comments_are_skipped() {
        let script = "# warm up\nPING\n\n  GET a\nSET b x;y\n// done\n";
        let parsed = parse_script(script).expect("parses");
        let names: Vec<String> = parsed.iter().map(Command::name).collect();
        assert_eq!(names, ["PING", "GET", "SET"]);
        assert_eq!(parsed[0].span, 10..14);
        assert_eq!(&script[parsed[1].span.clone()], "GET a");
        assert_eq!(parsed[2].arg_text(2).as_deref(), Some("x;y"));
    }

    #[test]
    fn quoted_newlines_stay_inside_the_argument() {
        assert_eq!(
            args("SET k \"a\nb\"\nGET k"),
            [vec!["SET", "k", "a\nb"], vec!["GET", "k"]]
        );
    }

    #[test]
    fn unterminated_strings_are_reported() {
        assert!(parse_script("SET k \"open").is_err());
        assert!(parse_script("SET k 'open").is_err());
    }

    #[test]
    fn read_only_commands_include_safe_subcommands() {
        let check = |line: &str| is_read_only(&parse_script(line).expect("parses")[0]);
        assert!(check("get a"));
        assert!(check("CONFIG GET maxmemory"));
        assert!(!check("CONFIG SET maxmemory 1"));
        assert!(!check("DEL a"));
        assert!(!check("FLUSHALL"));
        assert!(check("client list"));
    }
}
