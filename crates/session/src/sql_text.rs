use std::sync::Arc;

use domain::{ConnectionId, DriverKind, ObjectKind, QueryLanguage, SchemaObject};

use crate::session::Session;

pub const PREVIEW_ROWS: usize = 500;

pub fn quote_ident(driver: DriverKind, name: &str) -> String {
    match driver {
        DriverKind::MySql | DriverKind::MariaDb => format!("`{}`", name.replace('`', "``")),
        DriverKind::ClickHouse => {
            format!("`{}`", name.replace('\\', "\\\\").replace('`', "``"))
        }
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

pub fn redis_quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            ch if ch.is_ascii_control() => quoted.push_str(&format!("\\x{:02x}", ch as u32)),
            ch => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

pub fn qualified_ident(driver: DriverKind, schema: &str, table: &str) -> String {
    if schema.is_empty() || driver == DriverKind::Elasticsearch {
        quote_ident(driver, table)
    } else {
        format!(
            "{}.{}",
            quote_ident(driver, schema),
            quote_ident(driver, table)
        )
    }
}

pub fn read_key(key: &str, kind: &str, limit: usize) -> String {
    let name = redis_quote(key);
    let last = limit.saturating_sub(1);
    match kind {
        "string" => format!("GET {name}"),
        "hash" => format!("HGETALL {name}"),
        "set" => format!("SMEMBERS {name}"),
        "list" => format!("LRANGE {name} 0 {last}"),
        "zset" => format!("ZRANGE {name} 0 {last} WITHSCORES"),
        "stream" => format!("XRANGE {name} - + COUNT {limit}"),
        _ => format!("SCAN 0 MATCH {name} COUNT {limit}"),
    }
}

fn key_kind<'a>(objects: &'a [SchemaObject], name: &str) -> Option<&'a str> {
    objects.iter().find_map(|object| {
        if object.kind == ObjectKind::Key && object.children.is_empty() && *object.name == *name {
            object.detail.as_deref()
        } else {
            key_kind(&object.children, name)
        }
    })
}

pub fn select_rows(driver: DriverKind, schema: &str, table: &str, limit: usize) -> String {
    let quoted = qualified_ident(driver, schema, table);
    match (driver.info().language, driver) {
        (QueryLanguage::MongoQuery, _) => {
            format!("db.getCollection({table:?}).find({{}}).limit({limit})")
        }
        (QueryLanguage::RedisCommands, _) => {
            format!("SCAN 0 MATCH {} COUNT {limit}", redis_quote(table))
        }
        (_, DriverKind::SqlServer) => format!("SELECT TOP {limit} *\nFROM {quoted};"),
        (_, DriverKind::Oracle) => {
            format!("SELECT *\nFROM {quoted}\nFETCH FIRST {limit} ROWS ONLY;")
        }
        _ => format!("SELECT *\nFROM {quoted}\nLIMIT {limit};"),
    }
}

struct Found {
    container: Option<Arc<str>>,
    database: Option<Arc<str>>,
}

fn collect_matches(
    objects: &[SchemaObject],
    name: &str,
    container: Option<&Arc<str>>,
    database: Option<&Arc<str>>,
    found: &mut Vec<Found>,
) {
    for object in objects {
        match object.kind {
            ObjectKind::Database => collect_matches(
                &object.children,
                name,
                Some(&object.name),
                Some(&object.name),
                found,
            ),
            ObjectKind::Schema => {
                collect_matches(&object.children, name, Some(&object.name), database, found)
            }
            ObjectKind::Group => {
                collect_matches(&object.children, name, container, database, found)
            }
            kind if kind.is_queryable() && object.name.as_ref() == name => found.push(Found {
                container: container.cloned(),
                database: database.cloned(),
            }),
            _ => {}
        }
    }
}

pub fn relation_container(
    objects: &[SchemaObject],
    name: &str,
    preferred_database: Option<&str>,
) -> Option<Arc<str>> {
    let mut found = Vec::new();
    collect_matches(objects, name, None, None, &mut found);
    let preferred = found
        .iter()
        .position(|found| found.database.as_deref() == preferred_database)
        .unwrap_or(0);
    found.into_iter().nth(preferred)?.container
}

impl Session {
    pub fn relation_schema(&self, id: ConnectionId, name: &str) -> Option<String> {
        let connection = self.connection(id)?;
        relation_container(&connection.objects, name, connection.database.as_deref())
            .map(|container| container.to_string())
            .or_else(|| {
                matches!(connection.driver, DriverKind::MySql | DriverKind::MariaDb)
                    .then(|| connection.database.as_deref().map(str::to_string))
                    .flatten()
            })
            .filter(|schema| !schema.is_empty())
    }

    pub fn select_rows_sql(&self, id: ConnectionId, name: &str) -> String {
        let Some(connection) = self.connection(id) else {
            return select_rows(DriverKind::Postgres, "", name, PREVIEW_ROWS);
        };
        let driver = connection.driver;
        if driver == DriverKind::Redis
            && let Some(kind) = key_kind(&connection.objects, name)
        {
            return read_key(name, kind, PREVIEW_ROWS);
        }
        if driver.info().language != QueryLanguage::Sql {
            return select_rows(driver, "", name, PREVIEW_ROWS);
        }
        let container =
            relation_container(&connection.objects, name, connection.database.as_deref());
        match container {
            Some(container) => select_rows(driver, &container, name, PREVIEW_ROWS),
            None => {
                let (schema, table) = name.rsplit_once('.').unwrap_or(("", name));
                select_rows(driver, schema, table, PREVIEW_ROWS)
            }
        }
    }
}

fn find_column_type(objects: &[SchemaObject], column: &str) -> Option<Arc<str>> {
    objects.iter().find_map(|object| {
        if object.kind == ObjectKind::Column && object.name.eq_ignore_ascii_case(column) {
            object.detail.clone()
        } else {
            find_column_type(&object.children, column)
        }
    })
}

impl Session {
    pub fn catalog_column_type(&self, id: ConnectionId, column: &str) -> Option<Arc<str>> {
        let connection = self.connection(id)?;
        find_column_type(&connection.objects, column)
    }
}

fn outline_into(objects: &[SchemaObject], prefix: &str, out: &mut String, limit: usize) {
    for object in objects {
        if out.len() >= limit {
            return;
        }
        match object.kind {
            ObjectKind::Database | ObjectKind::Schema => {
                let prefix = if matches!(object.kind, ObjectKind::Schema) {
                    format!("{}.", object.name)
                } else {
                    String::new()
                };
                outline_into(&object.children, &prefix, out, limit);
            }
            ObjectKind::Group => outline_into(&object.children, prefix, out, limit),
            kind if kind.is_queryable() => {
                let columns: Vec<String> = object
                    .children
                    .iter()
                    .filter(|child| child.kind == ObjectKind::Column)
                    .map(|child| match &child.detail {
                        Some(detail) => format!("{} {detail}", child.name),
                        None => child.name.to_string(),
                    })
                    .collect();
                out.push_str(&format!(
                    "{prefix}{}({})\n",
                    object.name,
                    columns.join(", ")
                ));
            }
            _ => {}
        }
    }
}

impl Session {
    pub fn catalog_outline(&self, id: ConnectionId, limit: usize) -> String {
        let Some(connection) = self.connection(id) else {
            return String::new();
        };
        let mut out = String::new();
        outline_into(&connection.objects, "", &mut out, limit);
        if out.len() > limit {
            let mut cut = limit;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use domain::ObjectId;

    use super::*;

    #[test]
    fn redis_keys_open_with_the_command_of_their_type() {
        assert_eq!(read_key("user 1", "hash", 500), "HGETALL \"user 1\"");
        assert_eq!(read_key("q", "list", 500), "LRANGE \"q\" 0 499");
        assert_eq!(read_key("z", "zset", 500), "ZRANGE \"z\" 0 499 WITHSCORES");
        assert_eq!(read_key("s", "stream", 500), "XRANGE \"s\" - + COUNT 500");
        assert_eq!(read_key("k", "hash · 12", 5), "SCAN 0 MATCH \"k\" COUNT 5");
        for kind in ["string", "hash", "set", "list", "zset"] {
            assert!(
                crate::db::key_read(&read_key("a\"b c", kind, 500)).is_some(),
                "{kind}"
            );
        }
    }

    #[test]
    fn opening_keys_and_tables_cannot_inject_commands() {
        assert_eq!(
            select_rows(DriverKind::Redis, "", "x\nFLUSHALL\n#", 500),
            "SCAN 0 MATCH \"x\\nFLUSHALL\\n#\" COUNT 500"
        );
        assert_eq!(
            select_rows(DriverKind::Redis, "", "user:*", 10),
            "SCAN 0 MATCH \"user:*\" COUNT 10"
        );
        assert_eq!(
            quote_ident(DriverKind::ClickHouse, "t\\\" `x`"),
            "`t\\\\\" ``x```"
        );
    }

    fn node(kind: ObjectKind, name: &str, children: Vec<SchemaObject>) -> SchemaObject {
        SchemaObject {
            id: ObjectId(0),
            kind,
            name: name.into(),
            detail: None,
            children,
        }
    }

    #[test]
    fn mysql_identifiers_use_backticks() {
        assert_eq!(
            select_rows(DriverKind::MariaDb, "shop", "order`s", 10),
            "SELECT *\nFROM `shop`.`order``s`\nLIMIT 10;"
        );
    }

    #[test]
    fn postgres_and_sqlite_use_double_quotes() {
        assert_eq!(
            select_rows(DriverKind::Postgres, "public", "users", 5),
            "SELECT *\nFROM \"public\".\"users\"\nLIMIT 5;"
        );
        assert_eq!(
            select_rows(DriverKind::Sqlite, "", "a\"b", 5),
            "SELECT *\nFROM \"a\"\"b\"\nLIMIT 5;"
        );
    }

    #[test]
    fn sql_server_uses_top() {
        assert_eq!(
            select_rows(DriverKind::SqlServer, "dbo", "t", 3),
            "SELECT TOP 3 *\nFROM \"dbo\".\"t\";"
        );
    }

    #[test]
    fn containers_prefer_the_selected_database() {
        let table = || node(ObjectKind::Table, "users", Vec::new());
        let tables = || node(ObjectKind::Group, "Tables", vec![table()]);
        let objects = vec![
            node(ObjectKind::Database, "archive", vec![tables()]),
            node(ObjectKind::Database, "shop", vec![tables()]),
        ];
        assert_eq!(
            relation_container(&objects, "users", Some("shop")).as_deref(),
            Some("shop")
        );
        assert_eq!(
            relation_container(&objects, "users", None).as_deref(),
            Some("archive")
        );
    }

    #[test]
    fn schemas_win_over_databases() {
        let objects = vec![node(
            ObjectKind::Database,
            "app",
            vec![node(
                ObjectKind::Schema,
                "sales",
                vec![node(
                    ObjectKind::Group,
                    "Tables",
                    vec![node(ObjectKind::Table, "orders", Vec::new())],
                )],
            )],
        )];
        assert_eq!(
            relation_container(&objects, "orders", Some("app")).as_deref(),
            Some("sales")
        );
        assert_eq!(relation_container(&objects, "missing", None), None);
    }
}

const TYPE_WORDS: &[&str] = &[
    "int",
    "integer",
    "smallint",
    "bigint",
    "tinyint",
    "mediumint",
    "serial",
    "bigserial",
    "smallserial",
    "int2",
    "int4",
    "int8",
    "numeric",
    "decimal",
    "dec",
    "real",
    "float",
    "float4",
    "float8",
    "double",
    "precision",
    "money",
    "smallmoney",
    "bit",
    "varbit",
    "boolean",
    "bool",
    "char",
    "character",
    "varchar",
    "nvarchar",
    "nchar",
    "text",
    "ntext",
    "tinytext",
    "mediumtext",
    "longtext",
    "string",
    "clob",
    "nclob",
    "blob",
    "tinyblob",
    "mediumblob",
    "longblob",
    "bytea",
    "binary",
    "varbinary",
    "image",
    "date",
    "time",
    "timetz",
    "timestamp",
    "timestamptz",
    "datetime",
    "datetime2",
    "smalldatetime",
    "datetimeoffset",
    "interval",
    "year",
    "month",
    "day",
    "hour",
    "minute",
    "second",
    "to",
    "with",
    "without",
    "zone",
    "local",
    "varying",
    "unsigned",
    "signed",
    "zerofill",
    "json",
    "jsonb",
    "xml",
    "uuid",
    "uniqueidentifier",
    "inet",
    "cidr",
    "macaddr",
    "macaddr8",
    "point",
    "line",
    "lseg",
    "box",
    "path",
    "polygon",
    "circle",
    "geometry",
    "geography",
    "tsvector",
    "tsquery",
    "hstore",
    "citext",
    "oid",
    "enum",
    "set",
    "array",
    "vector",
    "number",
    "varchar2",
    "nvarchar2",
    "raw",
    "long",
    "rowid",
    "urowid",
    "binary_float",
    "binary_double",
    "int16",
    "int32",
    "int64",
    "int128",
    "int256",
    "uint8",
    "uint16",
    "uint32",
    "uint64",
    "uint128",
    "uint256",
    "float32",
    "float64",
    "decimal32",
    "decimal64",
    "decimal128",
    "decimal256",
    "fixedstring",
    "datetime64",
    "date32",
    "nullable",
    "lowcardinality",
    "map",
    "tuple",
    "ipv4",
    "ipv6",
    "hugeint",
    "uhugeint",
    "utinyint",
    "usmallint",
    "uinteger",
    "ubigint",
    "list",
    "struct",
    "national",
    "native",
    "hierarchyid",
    "rowversion",
    "sysname",
    "bpchar",
    "int4range",
    "int8range",
    "numrange",
    "tsrange",
    "tstzrange",
    "daterange",
    "max",
    "keyword",
    "half_float",
    "scaled_float",
    "byte",
    "short",
    "utc",
];

fn type_word(word: &str) -> bool {
    word.is_empty()
        || word.bytes().all(|byte| byte.is_ascii_digit())
        || TYPE_WORDS.contains(&word.to_ascii_lowercase().as_str())
}

pub fn safe_type_name(data_type: &str) -> bool {
    let text = data_type.trim();
    if text.is_empty() || text.len() > 255 {
        return false;
    }
    let mut depth = 0usize;
    let mut bare = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '(' if depth == 0 => {
                depth = 1;
                bare.push(' ');
            }
            ')' if depth == 1 => {
                depth = 0;
                bare.push(' ');
            }
            '(' | ')' => return false,
            '\'' if depth == 1 => loop {
                match chars.next() {
                    None | Some('\\') => return false,
                    Some(inner) if inner.is_control() => return false,
                    Some('\'') if chars.peek() == Some(&'\'') => {
                        chars.next();
                    }
                    Some('\'') => break,
                    Some(_) => {}
                }
            },
            ',' if depth == 1 => bare.push(' '),
            '[' if depth == 0 && chars.peek() == Some(&']') => {
                chars.next();
                bare.push(' ');
            }
            ch if ch.is_ascii_alphanumeric() || ch == '_' || ch == ' ' => bare.push(ch),
            _ => return false,
        }
    }
    depth == 0 && bare.split(' ').all(type_word)
}

pub fn redact_secrets(statement: &str) -> String {
    let lower = statement.to_ascii_lowercase();
    let bytes = statement.as_bytes();
    let mut out = String::with_capacity(statement.len());
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = ["password", "identified by"]
        .iter()
        .filter_map(|keyword| {
            lower[search..]
                .find(keyword)
                .map(|at| search + at + keyword.len())
        })
        .min()
    {
        let mut at = found;
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || bytes[at] == b'=') {
            at += 1;
        }
        if at < bytes.len() && (bytes[at] == b'N' || bytes[at] == b'n' || bytes[at] == b'E') {
            at += 1;
        }
        search = found;
        if at >= bytes.len() || bytes[at] != b'\'' {
            continue;
        }
        let scan = |escapes: bool| {
            let mut end = at + 1;
            while end < bytes.len() {
                match bytes[end] {
                    b'\\' if escapes => end += 2,
                    b'\'' if bytes.get(end + 1) == Some(&b'\'') => end += 2,
                    b'\'' => break,
                    _ => end += 1,
                }
            }
            end
        };
        let end = scan(true).max(scan(false));
        let end = (end + 1).min(bytes.len());
        if !statement.is_char_boundary(end) {
            continue;
        }
        out.push_str(&statement[copied..at]);
        out.push_str("'••••••'");
        copied = end;
        search = end;
    }
    out.push_str(&statement[copied..]);
    out
}

#[cfg(test)]
mod safety_tests {
    use super::*;

    #[test]
    fn only_plain_type_names_are_safe() {
        for good in [
            "integer",
            "character varying(30)",
            "numeric(10,2)",
            "timestamp(3) with time zone",
            "double precision",
            "int unsigned",
            "text[]",
            "enum('a','it''s')",
            "nvarchar(max)",
            "Nullable(String)",
            "DateTime64(3, 'UTC')",
            "interval year to month",
        ] {
            assert!(safe_type_name(good), "{good}");
        }
        for bad in [
            "",
            "int); DROP TABLE users; --",
            "int) DROP TABLE dbo.users CREATE TABLE zz (a int",
            "int DROP TABLE users",
            "int DEFAULT volatile_fn()",
            "int default 5",
            "te\nxt",
            "int -- x",
            "int /* x */",
            "text $$x$$",
            "\"quoted\"",
            "enum('a\\')",
            "enum('a')) x (",
            "int((1))",
            "int REFERENCES other",
            "order_status",
            "int DENY CONTROL TO [public] PRINT",
            "int KILL 55",
            "int DBCC CHECKIDENT('t', RESEED, 0)",
            "integer USING 0",
            "text USING other_col",
            "public.my_type",
            "int[",
            "int COMMIT",
        ] {
            assert!(!safe_type_name(bad), "{bad}");
        }
    }

    #[test]
    fn passwords_are_hidden_in_logged_statements() {
        assert_eq!(
            redact_secrets("CREATE ROLE \"a\" WITH LOGIN PASSWORD 's3''cret' VALID UNTIL 'x';"),
            "CREATE ROLE \"a\" WITH LOGIN PASSWORD '••••••' VALID UNTIL 'x';"
        );
        assert_eq!(
            redact_secrets(
                "alter user bob identified by 'p\\'w' ; create user c IDENTIFIED BY 'z'"
            ),
            "alter user bob identified by '••••••' ; create user c IDENTIFIED BY '••••••'"
        );
        assert_eq!(
            redact_secrets("ALTER LOGIN x WITH PASSWORD = N'ñandú'"),
            "ALTER LOGIN x WITH PASSWORD = N'••••••'"
        );
        assert_eq!(
            redact_secrets("SELECT password FROM users WHERE password IS NULL"),
            "SELECT password FROM users WHERE password IS NULL"
        );
        assert_eq!(
            redact_secrets("SET PASSWORD 'open"),
            "SET PASSWORD '••••••'"
        );
    }

    #[test]
    fn a_backslash_before_a_quote_does_not_cut_the_mask_short() {
        assert_eq!(
            redact_secrets("ALTER ROLE \"a\" PASSWORD 'ab\\''cd';"),
            "ALTER ROLE \"a\" PASSWORD '••••••';"
        );
    }
}
