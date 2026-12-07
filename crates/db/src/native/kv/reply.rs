use domain::{ColumnType, Value};
use redis::Value as Reply;

use super::parse::Command;
use crate::{
    error::DbError,
    format::bytes_display,
    native::common::{Table, column, text},
    outcome::{Notice, NoticeLevel},
};

pub(crate) fn bytes_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub(crate) fn reply_text(reply: &Reply) -> Option<String> {
    match reply {
        Reply::BulkString(bytes) => Some(bytes_text(bytes)),
        Reply::SimpleString(value) => Some(value.clone()),
        Reply::VerbatimString { text, .. } => Some(text.clone()),
        Reply::Okay => Some(String::from("OK")),
        Reply::Int(value) => Some(value.to_string()),
        Reply::Double(value) => Some(value.to_string()),
        Reply::Boolean(value) => Some(value.to_string()),
        Reply::BigNumber(value) => Some(bytes_text(value)),
        _ => None,
    }
}

pub(crate) fn to_json(reply: &Reply) -> serde_json::Value {
    match reply {
        Reply::Nil => serde_json::Value::Null,
        Reply::Int(value) => serde_json::Value::from(*value),
        Reply::Double(value) => serde_json::Value::from(*value),
        Reply::Boolean(value) => serde_json::Value::from(*value),
        Reply::BulkString(bytes) => serde_json::Value::from(bytes_display(bytes)),
        Reply::Array(items) | Reply::Set(items) => {
            serde_json::Value::Array(items.iter().map(to_json).collect())
        }
        Reply::Map(pairs) => serde_json::Value::Object(
            pairs
                .iter()
                .map(|(key, value)| {
                    (
                        reply_text(key).unwrap_or_else(|| to_json(key).to_string()),
                        to_json(value),
                    )
                })
                .collect(),
        ),
        Reply::Attribute { data, .. } => to_json(data),
        Reply::Push { data, .. } => serde_json::Value::Array(data.iter().map(to_json).collect()),
        Reply::ServerError(error) => serde_json::Value::from(format!("{error:?}")),
        other => serde_json::Value::from(reply_text(other).unwrap_or_default()),
    }
}

pub(crate) fn cell(reply: &Reply) -> Value {
    match reply {
        Reply::Nil => Value::Null,
        Reply::Int(value) => Value::Int(*value),
        Reply::Double(value) => Value::Float(*value),
        Reply::Boolean(value) => Value::Bool(*value),
        Reply::BulkString(bytes) => text(bytes_display(bytes)),
        Reply::Array(_) | Reply::Set(_) | Reply::Map(_) | Reply::Push { .. } => {
            text(to_json(reply).to_string())
        }
        Reply::Attribute { data, .. } => cell(data),
        other => text(reply_text(other).unwrap_or_default()),
    }
}

fn score(reply: &Reply) -> Value {
    match reply {
        Reply::Double(value) => Value::Float(*value),
        other => reply_text(other)
            .and_then(|raw| raw.parse::<f64>().ok())
            .map_or_else(|| cell(other), Value::Float),
    }
}

fn kind_of(values: &[&Value]) -> ColumnType {
    let mut seen = values.iter().filter(|value| !matches!(value, Value::Null));
    let Some(first) = seen.next() else {
        return ColumnType::Text;
    };
    let ty = match first {
        Value::Int(_) => ColumnType::BigInt,
        Value::Float(_) => ColumnType::Decimal,
        Value::Bool(_) => ColumnType::Boolean,
        _ => ColumnType::Text,
    };
    let uniform =
        seen.all(|value| std::mem::discriminant(*value) == std::mem::discriminant(*first));
    if uniform { ty } else { ColumnType::Text }
}

fn source(ty: ColumnType) -> &'static str {
    match ty {
        ColumnType::BigInt => "integer",
        ColumnType::Decimal => "double",
        ColumnType::Boolean => "boolean",
        _ => "string",
    }
}

fn build(names: &[&str], rows: Vec<Vec<Value>>, limit: Option<usize>) -> Table {
    let columns = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let values: Vec<&Value> = rows.iter().filter_map(|row| row.get(index)).collect();
            let ty = kind_of(&values);
            column(*name, source(ty), ty)
        })
        .collect();
    let mut table = Table::new(columns, limit);
    for row in rows {
        if !table.push(row) {
            break;
        }
    }
    table
}

fn items(reply: &Reply) -> Option<&[Reply]> {
    match reply {
        Reply::Array(items) | Reply::Set(items) => Some(items),
        Reply::Push { data, .. } => Some(data),
        _ => None,
    }
}

fn pairs(reply: &Reply) -> Option<Vec<(&Reply, &Reply)>> {
    match reply {
        Reply::Map(pairs) => Some(pairs.iter().map(|(key, value)| (key, value)).collect()),
        other => {
            let items = items(other)?;
            if !items.is_empty() && items.iter().all(|item| items_of_two(item).is_some()) {
                return Some(items.iter().filter_map(items_of_two).collect());
            }
            if items.len() % 2 != 0 {
                return None;
            }
            Some(items.chunks(2).map(|pair| (&pair[0], &pair[1])).collect())
        }
    }
}

fn items_of_two(reply: &Reply) -> Option<(&Reply, &Reply)> {
    match items(reply)? {
        [first, second] => Some((first, second)),
        _ => None,
    }
}

fn wants_scores(command: &Command) -> bool {
    let name = command.name();
    matches!(
        name.as_str(),
        "ZPOPMIN"
            | "ZPOPMAX"
            | "ZRANDMEMBER"
            | "ZRANGE"
            | "ZREVRANGE"
            | "ZRANGEBYSCORE"
            | "ZREVRANGEBYSCORE"
            | "ZINTER"
            | "ZUNION"
            | "ZDIFF"
    ) && (command.has_flag("WITHSCORES") || matches!(name.as_str(), "ZPOPMIN" | "ZPOPMAX"))
}

fn wants_pairs(command: &Command) -> bool {
    match command.name().as_str() {
        "HGETALL" | "CONFIG" => true,
        "HRANDFIELD" => command.has_flag("WITHVALUES"),
        _ => false,
    }
}

fn pair_table(
    entries: Vec<(&Reply, &Reply)>,
    names: [&str; 2],
    scored: bool,
    limit: Option<usize>,
) -> Table {
    let rows = entries
        .into_iter()
        .map(|(key, value)| vec![cell(key), if scored { score(value) } else { cell(value) }])
        .collect();
    build(&names, rows, limit)
}

fn list_table(items: &[Reply], header: &str, limit: Option<usize>) -> Table {
    let rows = items
        .iter()
        .enumerate()
        .map(|(index, item)| vec![Value::Int(index as i64 + 1), cell(item)])
        .collect();
    build(&["#", header], rows, limit)
}

fn stream_entries(entries: &[Reply], stream: Option<&str>, limit: Option<usize>) -> Table {
    let mut fields: Vec<String> = Vec::new();
    let mut parsed: Vec<(Value, Vec<(String, Value)>)> = Vec::new();
    for entry in entries {
        let Some((id, body)) = items_of_two(entry) else {
            continue;
        };
        let values: Vec<(String, Value)> = items(body)
            .unwrap_or_default()
            .chunks(2)
            .filter(|pair| pair.len() == 2)
            .map(|pair| (reply_text(&pair[0]).unwrap_or_default(), cell(&pair[1])))
            .collect();
        for (name, _) in &values {
            if !fields.contains(name) && fields.len() < 256 {
                fields.push(name.clone());
            }
        }
        parsed.push((cell(id), values));
    }
    let mut names: Vec<&str> = Vec::new();
    if stream.is_some() {
        names.push("stream");
    }
    names.push("id");
    names.extend(fields.iter().map(String::as_str));
    let rows = parsed
        .into_iter()
        .map(|(id, values)| {
            let mut row = Vec::with_capacity(names.len());
            if let Some(stream) = stream {
                row.push(text(stream));
            }
            row.push(id);
            for field in &fields {
                row.push(
                    values
                        .iter()
                        .find(|(name, _)| name == field)
                        .map_or(Value::Null, |(_, value)| value.clone()),
                );
            }
            row
        })
        .collect();
    build(&names, rows, limit)
}

fn info_table(raw: &str, limit: Option<usize>) -> Table {
    let mut section = String::new();
    let mut rows = Vec::new();
    for line in raw.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('#') {
            section = name.trim().to_owned();
        } else if let Some((key, value)) = line.split_once(':') {
            let value = value
                .parse::<i64>()
                .map_or_else(|_| text(value), Value::Int);
            rows.push(vec![text(section.as_str()), text(key), value]);
        }
    }
    build(&["section", "key", "value"], rows, limit)
}

fn client_list_table(raw: &str, limit: Option<usize>) -> Table {
    let lines: Vec<Vec<(&str, &str)>> = raw
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.split_whitespace()
                .filter_map(|pair| pair.split_once('='))
                .collect()
        })
        .collect();
    let names: Vec<&str> = lines
        .first()
        .map(|first| first.iter().map(|(key, _)| *key).collect())
        .unwrap_or_default();
    let rows = lines
        .iter()
        .map(|pairs| {
            names
                .iter()
                .map(|name| {
                    pairs
                        .iter()
                        .find(|(key, _)| key == name)
                        .map_or(Value::Null, |(_, value)| {
                            value
                                .parse::<i64>()
                                .map_or_else(|_| text(*value), Value::Int)
                        })
                })
                .collect()
        })
        .collect();
    build(&names, rows, limit)
}

pub(crate) fn tabulate(
    command: &Command,
    reply: Reply,
    limit: Option<usize>,
) -> Result<(Table, Vec<Notice>), DbError> {
    let name = command.name();
    let mut notices = Vec::new();
    if let Reply::ServerError(error) = &reply {
        return Err(DbError::Server {
            code: Some(error.code().to_owned()),
            message: error.details().unwrap_or(error.code()).to_owned(),
            detail: None,
            hint: None,
            position: None,
        });
    }
    let table = match name.as_str() {
        "SCAN" | "SSCAN" | "HSCAN" | "ZSCAN"
            if items(&reply).is_some_and(|items| items.len() == 2) =>
        {
            let parts = items(&reply).unwrap_or_default();
            let cursor = reply_text(&parts[0]).unwrap_or_default();
            if cursor != "0" {
                notices.push(Notice {
                    level: NoticeLevel::Note,
                    code: None,
                    message: format!("More results remain; continue with cursor {cursor}.").into(),
                });
            }
            let found = items(&parts[1]).unwrap_or_default();
            match name.as_str() {
                "HSCAN" => pair_table(
                    found
                        .chunks(2)
                        .filter(|p| p.len() == 2)
                        .map(|p| (&p[0], &p[1]))
                        .collect(),
                    ["field", "value"],
                    false,
                    limit,
                ),
                "ZSCAN" => pair_table(
                    found
                        .chunks(2)
                        .filter(|p| p.len() == 2)
                        .map(|p| (&p[0], &p[1]))
                        .collect(),
                    ["member", "score"],
                    true,
                    limit,
                ),
                "SCAN" => build(
                    &["key"],
                    found.iter().map(|item| vec![cell(item)]).collect(),
                    limit,
                ),
                _ => build(
                    &["member"],
                    found.iter().map(|item| vec![cell(item)]).collect(),
                    limit,
                ),
            }
        }
        "XRANGE" | "XREVRANGE" if items(&reply).is_some() => {
            stream_entries(items(&reply).unwrap_or_default(), None, limit)
        }
        "XREAD" | "XREADGROUP" if pairs(&reply).is_some() => {
            let streams = pairs(&reply).unwrap_or_default();
            let mut combined: Option<Table> = None;
            for (stream, entries) in streams {
                let stream = reply_text(stream).unwrap_or_default();
                let table =
                    stream_entries(items(entries).unwrap_or_default(), Some(&stream), limit);
                combined = Some(match combined {
                    None => table,
                    Some(previous) => {
                        notices.push(Notice {
                            level: NoticeLevel::Note,
                            code: None,
                            message: format!(
                                "Only the first stream is shown; {stream} was skipped."
                            )
                            .into(),
                        });
                        previous
                    }
                });
            }
            combined.unwrap_or_else(|| build(&["stream", "id"], Vec::new(), limit))
        }
        "INFO" => match reply_text(&reply) {
            Some(raw) => info_table(&raw, limit),
            None => build(&["value"], vec![vec![cell(&reply)]], limit),
        },
        "CLIENT" if command.sub() == "LIST" => match reply_text(&reply) {
            Some(raw) => client_list_table(&raw, limit),
            None => build(&["value"], vec![vec![cell(&reply)]], limit),
        },
        _ if wants_scores(command) && pairs(&reply).is_some() => pair_table(
            pairs(&reply).unwrap_or_default(),
            ["member", "score"],
            true,
            limit,
        ),
        _ if (wants_pairs(command) || matches!(reply, Reply::Map(_)))
            && pairs(&reply).is_some() =>
        {
            pair_table(
                pairs(&reply).unwrap_or_default(),
                ["field", "value"],
                false,
                limit,
            )
        }
        _ => match items(&reply) {
            Some(found) => {
                let header = match name.as_str() {
                    "KEYS" => "key",
                    "SMEMBERS" | "SINTER" | "SUNION" | "SDIFF" | "SRANDMEMBER" | "ZRANGE"
                    | "ZREVRANGE" => "member",
                    _ => "value",
                };
                list_table(found, header, limit)
            }
            None => build(&["value"], vec![vec![cell(&reply)]], limit),
        },
    };
    Ok((table, notices))
}

#[cfg(test)]
mod tests {
    use domain::ResultSet;

    use super::*;
    use crate::native::kv::parse::parse_script;

    fn command(line: &str) -> Command {
        parse_script(line).expect("parses").remove(0)
    }

    fn bulk(value: &str) -> Reply {
        Reply::BulkString(value.as_bytes().to_vec())
    }

    fn render(line: &str, reply: Reply) -> std::sync::Arc<crate::result::QueryResult> {
        let (table, _) = tabulate(&command(line), reply, Some(100)).expect("tabulates");
        table.into_result(line, std::time::Duration::ZERO)
    }

    #[test]
    fn hashes_become_field_value_pairs() {
        let result = render(
            "HGETALL user:1",
            Reply::Array(vec![bulk("name"), bulk("ada"), bulk("age"), bulk("36")]),
        );
        assert_eq!(&*result.columns()[0].name, "field");
        assert_eq!(result.row_count(), 2);
        assert_eq!(result.value(1, 1), text("36"));
    }

    #[test]
    fn sorted_sets_with_scores_parse_the_score() {
        let result = render(
            "ZRANGE board 0 -1 WITHSCORES",
            Reply::Array(vec![bulk("a"), bulk("1.5"), bulk("b"), bulk("2")]),
        );
        assert_eq!(result.value(0, 1), Value::Float(1.5));
        assert_eq!(result.columns()[1].ty, ColumnType::Decimal);
        let resp3 = render(
            "ZRANGE board 0 -1 WITHSCORES",
            Reply::Array(vec![Reply::Array(vec![bulk("a"), Reply::Double(3.0)])]),
        );
        assert_eq!(resp3.value(0, 0), text("a"));
        assert_eq!(resp3.value(0, 1), Value::Float(3.0));
    }

    #[test]
    fn scans_report_the_next_cursor() {
        let (table, notices) = tabulate(
            &command("SCAN 0 MATCH user:*"),
            Reply::Array(vec![
                bulk("17"),
                Reply::Array(vec![bulk("user:1"), bulk("user:2")]),
            ]),
            None,
        )
        .expect("tabulates");
        assert_eq!(table.len(), 2);
        assert!(notices[0].message.contains("17"));
    }

    #[test]
    fn lists_are_numbered_and_scalars_are_single_cells() {
        let result = render("LRANGE q 0 -1", Reply::Array(vec![bulk("x"), bulk("y")]));
        assert_eq!(result.value(1, 0), Value::Int(2));
        let scalar = render("INCR n", Reply::Int(5));
        assert_eq!(scalar.columns()[0].ty, ColumnType::BigInt);
        assert_eq!(scalar.value(0, 0), Value::Int(5));
        assert_eq!(render("GET none", Reply::Nil).value(0, 0), Value::Null);
    }

    #[test]
    fn streams_and_info_get_their_own_layouts() {
        let entry = Reply::Array(vec![
            bulk("1-0"),
            Reply::Array(vec![bulk("kind"), bulk("click")]),
        ]);
        let result = render("XRANGE events - +", Reply::Array(vec![entry]));
        assert_eq!(&*result.columns()[1].name, "kind");
        let info = render(
            "INFO server",
            bulk("# Server\r\nredis_version:7.2.4\r\nprocess_id:12\r\n"),
        );
        assert_eq!(info.value(0, 0), text("Server"));
        assert_eq!(info.value(1, 2), Value::Int(12));
    }

    #[test]
    fn nested_values_render_as_json() {
        let result = render(
            "COMMAND DOCS get",
            Reply::Array(vec![Reply::Array(vec![Reply::Int(1), bulk("a")])]),
        );
        assert_eq!(result.value(0, 1), text("[1,\"a\"]"));
    }
}
