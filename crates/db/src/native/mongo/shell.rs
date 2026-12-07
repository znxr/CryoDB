use std::ops::Range;

use mongodb::bson::{Bson, Document, doc};

use super::json::{Parsed, Parser};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FindSpec {
    pub(crate) filter: Document,
    pub(crate) projection: Option<Document>,
    pub(crate) sort: Option<Document>,
    pub(crate) skip: Option<u64>,
    pub(crate) limit: Option<i64>,
    pub(crate) one: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Op {
    Use(String),
    ShowDatabases,
    ShowCollections,
    Command {
        admin: bool,
        command: Document,
    },
    CollectionNames,
    DatabaseStats,
    CreateCollection(String),
    DropDatabase,
    Find {
        collection: String,
        spec: FindSpec,
    },
    Count {
        collection: String,
        filter: Document,
        spec: Option<FindSpec>,
    },
    EstimatedCount {
        collection: String,
    },
    Distinct {
        collection: String,
        field: String,
        filter: Document,
    },
    Aggregate {
        collection: String,
        pipeline: Vec<Document>,
    },
    InsertOne {
        collection: String,
        document: Document,
    },
    InsertMany {
        collection: String,
        documents: Vec<Document>,
    },
    Update {
        collection: String,
        filter: Document,
        update: Bson,
        many: bool,
        upsert: bool,
    },
    Replace {
        collection: String,
        filter: Document,
        replacement: Document,
        upsert: bool,
    },
    Delete {
        collection: String,
        filter: Document,
        many: bool,
    },
    CreateIndex {
        collection: String,
        keys: Document,
        options: Document,
    },
    DropIndex {
        collection: String,
        name: Bson,
    },
    Indexes {
        collection: String,
    },
    CollectionStats {
        collection: String,
    },
    DropCollection {
        collection: String,
    },
    Explain(Box<Op>),
}

impl Op {
    pub(crate) fn is_write(&self) -> bool {
        match self {
            Self::CreateCollection(_)
            | Self::DropDatabase
            | Self::InsertOne { .. }
            | Self::InsertMany { .. }
            | Self::Update { .. }
            | Self::Replace { .. }
            | Self::Delete { .. }
            | Self::CreateIndex { .. }
            | Self::DropIndex { .. }
            | Self::DropCollection { .. } => true,
            Self::Aggregate { pipeline, .. } => pipeline_writes(pipeline),
            Self::Command { command, .. } => !command_is_read_only(command),
            Self::Explain(inner) => inner.is_write() && !matches!(**inner, Self::Aggregate { .. }),
            _ => false,
        }
    }
}

pub(crate) fn pipeline_writes(pipeline: &[Document]) -> bool {
    pipeline
        .iter()
        .any(|stage| stage.contains_key("$out") || stage.contains_key("$merge"))
}

const READ_ONLY_COMMANDS: &[&str] = &[
    "find",
    "count",
    "distinct",
    "listCollections",
    "listDatabases",
    "listIndexes",
    "collStats",
    "dbStats",
    "dataSize",
    "serverStatus",
    "ping",
    "buildInfo",
    "buildinfo",
    "hello",
    "isMaster",
    "ismaster",
    "connectionStatus",
    "hostInfo",
    "getCmdLineOpts",
    "getParameter",
    "currentOp",
    "top",
    "validate",
    "explain",
    "usersInfo",
    "rolesInfo",
    "replSetGetStatus",
    "replSetGetConfig",
    "getLog",
    "listCommands",
    "whatsmyuri",
    "features",
];

pub(crate) fn command_is_read_only(command: &Document) -> bool {
    let Some(name) = command.keys().next() else {
        return true;
    };
    if name == "aggregate" {
        return command
            .get_array("pipeline")
            .map(|stages| {
                !stages.iter().any(|stage| {
                    stage.as_document().is_some_and(|stage| {
                        stage.contains_key("$out") || stage.contains_key("$merge")
                    })
                })
            })
            .unwrap_or(true);
    }
    READ_ONLY_COMMANDS.contains(&name.as_str())
}

fn depth_scan(script: &str) -> Vec<Range<usize>> {
    let bytes = script.as_bytes();
    let mut ranges = Vec::new();
    let mut depth: i32 = 0;
    let mut start: Option<usize> = None;
    let mut last_significant = 0u8;
    let mut index = 0;
    let push = |ranges: &mut Vec<Range<usize>>, start: &mut Option<usize>, end: usize| {
        if let Some(begin) = start.take() {
            let text = script[begin..end].trim_end();
            if !text.is_empty() {
                ranges.push(begin..begin + text.len());
            }
        }
    };
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'"' | b'\'' | b'`' => {
                start.get_or_insert(index);
                let quote = byte;
                index += 1;
                while index < bytes.len() && bytes[index] != quote {
                    if bytes[index] == b'\\' {
                        index += 1;
                    }
                    index += 1;
                }
                index += 1;
                last_significant = quote;
                continue;
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                continue;
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    index += 1;
                }
                index += 2;
                continue;
            }
            b'{' | b'[' | b'(' => {
                start.get_or_insert(index);
                depth += 1;
            }
            b'}' | b']' | b')' => {
                start.get_or_insert(index);
                depth -= 1;
            }
            b';' if depth <= 0 => {
                push(&mut ranges, &mut start, index);
                depth = 0;
                index += 1;
                last_significant = 0;
                continue;
            }
            b'\n' if depth <= 0 && start.is_some() => {
                let next = script[index..].trim_start().as_bytes().first().copied();
                let continues = matches!(next, Some(b'.'))
                    || matches!(last_significant, b'.' | b',' | b'(' | b'[' | b'{' | b':');
                if !continues {
                    push(&mut ranges, &mut start, index);
                    depth = 0;
                }
            }
            byte if byte.is_ascii_whitespace() => {}
            _ => {
                start.get_or_insert(index);
            }
        }
        if !byte.is_ascii_whitespace() {
            last_significant = byte;
        }
        index += 1;
    }
    push(&mut ranges, &mut start, bytes.len());
    ranges
}

pub(crate) fn split(script: &str) -> Vec<Range<usize>> {
    depth_scan(script)
}

fn document_arg(args: &[Bson], index: usize, what: &str) -> Parsed<Document> {
    match args.get(index) {
        None | Some(Bson::Null) => Ok(Document::new()),
        Some(Bson::Document(document)) => Ok(document.clone()),
        Some(_) => Err(format!("{what} must be an object")),
    }
}

fn required_document(args: &[Bson], index: usize, what: &str) -> Parsed<Document> {
    match args.get(index) {
        Some(Bson::Document(document)) => Ok(document.clone()),
        _ => Err(format!("{what} must be an object")),
    }
}

fn integer_arg(args: &[Bson], what: &str) -> Parsed<i64> {
    match args.first() {
        Some(Bson::Int32(value)) => Ok(i64::from(*value)),
        Some(Bson::Int64(value)) => Ok(*value),
        Some(Bson::Double(value)) if value.fract() == 0.0 => Ok(*value as i64),
        _ => Err(format!("{what} needs a number")),
    }
}

fn string_arg(args: &[Bson], what: &str) -> Parsed<String> {
    match args.first() {
        Some(Bson::String(value)) => Ok(value.clone()),
        _ => Err(format!("{what} needs a string")),
    }
}

fn documents(value: Option<&Bson>, what: &str) -> Parsed<Vec<Document>> {
    match value {
        Some(Bson::Array(items)) => items
            .iter()
            .map(|item| match item {
                Bson::Document(document) => Ok(document.clone()),
                _ => Err(format!("{what} must contain objects")),
            })
            .collect(),
        Some(Bson::Document(document)) => Ok(vec![document.clone()]),
        _ => Err(format!("{what} must be an array of objects")),
    }
}

fn option_flag(options: &Document, key: &str) -> bool {
    options.get_bool(key).unwrap_or(false)
}

fn collection_call(collection: String, method: &str, args: &[Bson]) -> Parsed<Op> {
    let op = match method {
        "find" | "findOne" => Op::Find {
            collection,
            spec: FindSpec {
                filter: document_arg(args, 0, "The filter")?,
                projection: match args.get(1) {
                    Some(Bson::Document(projection)) => Some(projection.clone()),
                    _ => None,
                },
                sort: None,
                skip: None,
                limit: (method == "findOne").then_some(1),
                one: method == "findOne",
            },
        },
        "countDocuments" | "count" => Op::Count {
            collection,
            filter: document_arg(args, 0, "The filter")?,
            spec: None,
        },
        "estimatedDocumentCount" => Op::EstimatedCount { collection },
        "distinct" => Op::Distinct {
            collection,
            field: string_arg(args, "distinct")?,
            filter: document_arg(args, 1, "The filter")?,
        },
        "aggregate" => Op::Aggregate {
            collection,
            pipeline: match args.first() {
                None => Vec::new(),
                first => documents(first, "The pipeline")?,
            },
        },
        "insertOne" | "insert" if matches!(args.first(), Some(Bson::Document(_))) => {
            Op::InsertOne {
                collection,
                document: required_document(args, 0, "The document")?,
            }
        }
        "insertMany" | "insert" => Op::InsertMany {
            collection,
            documents: documents(args.first(), "insertMany")?,
        },
        "updateOne" | "updateMany" => {
            let options = document_arg(args, 2, "The options")?;
            Op::Update {
                collection,
                filter: required_document(args, 0, "The filter")?,
                update: match args.get(1) {
                    Some(update @ (Bson::Document(_) | Bson::Array(_))) => update.clone(),
                    _ => return Err(String::from("The update must be an object or a pipeline")),
                },
                many: method == "updateMany",
                upsert: option_flag(&options, "upsert"),
            }
        }
        "replaceOne" => {
            let options = document_arg(args, 2, "The options")?;
            Op::Replace {
                collection,
                filter: required_document(args, 0, "The filter")?,
                replacement: required_document(args, 1, "The replacement")?,
                upsert: option_flag(&options, "upsert"),
            }
        }
        "deleteOne" | "deleteMany" | "remove" => Op::Delete {
            collection,
            filter: required_document(args, 0, "The filter")?,
            many: method != "deleteOne",
        },
        "createIndex" | "ensureIndex" => Op::CreateIndex {
            collection,
            keys: required_document(args, 0, "The index keys")?,
            options: document_arg(args, 1, "The index options")?,
        },
        "dropIndex" => Op::DropIndex {
            collection,
            name: args
                .first()
                .cloned()
                .ok_or("dropIndex needs a name or key pattern")?,
        },
        "getIndexes" | "getIndexKeys" => Op::Indexes { collection },
        "stats" | "dataSize" | "storageSize" | "totalSize" => Op::CollectionStats { collection },
        "drop" => Op::DropCollection { collection },
        other => return Err(format!("Unsupported collection method `{other}`")),
    };
    Ok(op)
}

fn chain(op: Op, method: &str, args: &[Bson]) -> Parsed<Op> {
    match (op, method) {
        (
            op,
            "pretty" | "toArray" | "itcount" | "batchSize" | "maxTimeMS" | "hint" | "comment"
            | "allowDiskUse" | "readPref",
        ) => Ok(op),
        (
            Op::Find {
                collection,
                mut spec,
            },
            method,
        ) => {
            match method {
                "sort" => spec.sort = Some(required_document(args, 0, "sort")?),
                "limit" => spec.limit = Some(integer_arg(args, "limit")?),
                "skip" => {
                    spec.skip = Some(
                        u64::try_from(integer_arg(args, "skip")?)
                            .map_err(|_| "skip must be positive")?,
                    )
                }
                "projection" | "project" => {
                    spec.projection = Some(required_document(args, 0, "projection")?)
                }
                "count" | "size" => {
                    return Ok(Op::Count {
                        collection,
                        filter: spec.filter.clone(),
                        spec: (method == "size").then_some(spec),
                    });
                }
                "explain" => return Ok(Op::Explain(Box::new(Op::Find { collection, spec }))),
                other => return Err(format!("Unsupported cursor method `{other}`")),
            }
            Ok(Op::Find { collection, spec })
        }
        (op @ (Op::Aggregate { .. } | Op::Count { .. } | Op::Distinct { .. }), "explain") => {
            Ok(Op::Explain(Box::new(op)))
        }
        (_, other) => Err(format!("`{other}` cannot follow this call")),
    }
}

fn database_call(method: &str, args: &[Bson]) -> Parsed<Op> {
    Ok(match method {
        "runCommand" | "adminCommand" => {
            let command = match args.first() {
                Some(Bson::Document(command)) => command.clone(),
                Some(Bson::String(name)) => doc! { name.clone(): 1 },
                _ => return Err(format!("{method} needs a command document")),
            };
            Op::Command {
                admin: method == "adminCommand",
                command,
            }
        }
        "getCollectionNames" | "getCollectionInfos" => Op::CollectionNames,
        "stats" => Op::DatabaseStats,
        "createCollection" => Op::CreateCollection(string_arg(args, "createCollection")?),
        "dropDatabase" => Op::DropDatabase,
        "version" => Op::Command {
            admin: true,
            command: doc! { "buildInfo": 1 },
        },
        "serverStatus" => Op::Command {
            admin: true,
            command: doc! { "serverStatus": 1 },
        },
        "hello" | "isMaster" => Op::Command {
            admin: true,
            command: doc! { "hello": 1 },
        },
        other => return Err(format!("Unsupported database method `{other}`")),
    })
}

pub(crate) fn parse(statement: &str) -> Parsed<Op> {
    let mut parser = Parser::new(statement);
    parser.skip_ws();
    if parser.peek() == Some('{') {
        let command = parser.object()?;
        if !parser.at_end() {
            return parser.error("Unexpected input after the command");
        }
        return Ok(Op::Command {
            admin: false,
            command,
        });
    }
    let Some(first) = parser.ident() else {
        return parser
            .error("Expected `db.<collection>.<method>(...)`, `use <db>` or `show collections`");
    };
    match first {
        "use" => {
            parser.skip_ws();
            let rest = statement[parser.pos..].trim().trim_end_matches(';').trim();
            let name = rest.trim_matches(['"', '\'']);
            if name.is_empty() || name.contains(char::is_whitespace) {
                return parser.error("`use` needs a database name");
            }
            return Ok(Op::Use(name.to_owned()));
        }
        "show" => {
            let what = parser.ident().unwrap_or_default();
            let op = match what {
                "dbs" | "databases" => Op::ShowDatabases,
                "collections" | "tables" => Op::ShowCollections,
                other => return parser.error(format!("Unsupported `show {other}`")),
            };
            if !parser.at_end() {
                return parser.error("Unexpected input after `show`");
            }
            return Ok(op);
        }
        "db" => {}
        other => return parser.error(format!("Unexpected `{other}`; statements start with `db.`")),
    }
    let mut segments: Vec<(String, Option<Vec<Bson>>)> = Vec::new();
    while parser.eat('.') {
        let Some(name) = parser.ident() else {
            return parser.error("Expected a name after `.`");
        };
        parser.skip_ws();
        let args = if parser.peek() == Some('(') {
            Some(parser.args()?)
        } else {
            None
        };
        segments.push((name.to_owned(), args));
    }
    parser.skip_ws();
    if parser.peek() == Some('[') {
        parser.pos += 1;
        let name = parser.string()?;
        parser.expect(']')?;
        segments.insert(0, (name, None));
        while parser.eat('.') {
            let Some(method) = parser.ident() else {
                return parser.error("Expected a method name");
            };
            let args = parser.args()?;
            segments.push((method.to_owned(), Some(args)));
        }
    }
    if !parser.at_end() {
        return parser.error("Unexpected input");
    }
    let mut segments = segments.into_iter().peekable();
    let collection = match segments.peek() {
        None => {
            return Err(String::from(
                "Expected a collection or database method after `db`",
            ));
        }
        Some((name, Some(args))) if name == "getCollection" => {
            let name = string_arg(args, "getCollection")?;
            segments.next();
            name
        }
        Some((_, Some(_))) => {
            let (method, args) = segments.next().unwrap_or_default();
            if segments.peek().is_some() {
                return Err(format!("`{method}` cannot be chained"));
            }
            return database_call(&method, &args.unwrap_or_default());
        }
        Some((_, None)) => {
            let mut parts = Vec::new();
            while let Some((name, None)) = segments.peek() {
                parts.push(name.clone());
                segments.next();
            }
            parts.join(".")
        }
    };
    let Some((method, Some(args))) = segments.next() else {
        return Err(format!(
            "Call a method on `{collection}`, for example db.{collection}.find()"
        ));
    };
    let mut op = collection_call(collection, &method, &args)?;
    for (method, args) in segments {
        op = chain(op, &method, &args.unwrap_or_default())?;
    }
    Ok(op)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(src: &str) -> Op {
        parse(src).unwrap_or_else(|error| panic!("{src}: {error}"))
    }

    #[test]
    fn find_chains_collect_their_modifiers() {
        let Op::Find { collection, spec } = op(
            "db.users.find({ age: { $gt: 30 } }, { name: 1 }).sort({ age: -1 }).skip(5).limit(10).pretty()",
        ) else {
            panic!("expected find");
        };
        assert_eq!(collection, "users");
        assert_eq!(spec.filter, doc! { "age": { "$gt": 30 } });
        assert_eq!(spec.projection, Some(doc! { "name": 1 }));
        assert_eq!(spec.sort, Some(doc! { "age": -1 }));
        assert_eq!(spec.skip, Some(5));
        assert_eq!(spec.limit, Some(10));
    }

    #[test]
    fn collection_names_may_contain_dots_or_need_get_collection() {
        assert!(
            matches!(op("db.system.users.find()"), Op::Find { collection, .. } if collection == "system.users")
        );
        assert!(
            matches!(op("db.getCollection('my-data').countDocuments({})"), Op::Count { collection, .. } if collection == "my-data")
        );
        assert!(
            matches!(op("db['odd name'].find()"), Op::Find { collection, .. } if collection == "odd name")
        );
    }

    #[test]
    fn aggregates_writes_and_commands_parse() {
        let Op::Aggregate { pipeline, .. } = op(
            "db.orders.aggregate([{ $match: { status: 'paid' } }, { $group: { _id: '$user', n: { $sum: 1 } } }])",
        ) else {
            panic!("expected aggregate");
        };
        assert_eq!(pipeline.len(), 2);
        assert!(op("db.orders.aggregate([{ $out: 'x' }])").is_write());
        assert!(op("db.users.insertOne({ name: 'x' })").is_write());
        assert!(matches!(
            op("db.users.updateMany({}, { $set: { a: 1 } }, { upsert: true })"),
            Op::Update {
                many: true,
                upsert: true,
                ..
            }
        ));
        assert!(matches!(
            op("db.users.deleteOne({ _id: ObjectId('65a1b2c3d4e5f60718293a4b') })"),
            Op::Delete { many: false, .. }
        ));
        assert_eq!(
            op("db.runCommand({ ping: 1 })"),
            Op::Command {
                admin: false,
                command: doc! { "ping": 1 }
            }
        );
        assert!(!op("db.runCommand({ ping: 1 })").is_write());
        assert!(op("db.runCommand({ drop: 'users' })").is_write());
        assert_eq!(
            op("{ buildInfo: 1 }"),
            Op::Command {
                admin: false,
                command: doc! { "buildInfo": 1 }
            }
        );
        assert_eq!(op("use analytics"), Op::Use(String::from("analytics")));
        assert_eq!(op("show collections"), Op::ShowCollections);
        assert_eq!(op("db.getCollectionNames()"), Op::CollectionNames);
        assert!(matches!(op("db.users.find({}).explain()"), Op::Explain(_)));
        assert!(matches!(
            op("db.users.find({ a: 1 }).count()"),
            Op::Count { .. }
        ));
    }

    #[test]
    fn invalid_statements_explain_what_went_wrong() {
        assert!(parse("db.users").is_err());
        assert!(parse("db.users.find({ a: })").is_err());
        assert!(parse("db.users.frobnicate()").is_err());
        assert!(parse("select * from users").is_err());
        assert!(parse("db.users.find().limit('x')").is_err());
    }

    #[test]
    fn scripts_split_on_semicolons_and_complete_lines() {
        let script = "use shop\ndb.users.find({\n  a: 1\n})\n  .limit(2);\ndb.users.countDocuments({}) // trailing\n";
        let ranges = split(script);
        let parts: Vec<&str> = ranges.iter().map(|range| &script[range.clone()]).collect();
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert_eq!(parts[0], "use shop");
        assert!(parts[1].starts_with("db.users.find(") && parts[1].ends_with(".limit(2)"));
        assert!(parts[2].starts_with("db.users.countDocuments({})"));
        assert_eq!(split("db.a.find({ s: 'x;y' }); db.b.find()").len(), 2);
    }
}
