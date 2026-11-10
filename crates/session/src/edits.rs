use i18n::t;
use std::time::{Duration, Instant};

use db::{CancelToken, DbError, ExecuteOptions};
use domain::{Column, ColumnType, ConnectionId, ConsoleLevel, DriverKind, Value};
use gpui::{Context, Task};

use crate::{
    error::SessionError,
    ops::browses_by_database,
    session::Session,
    sql_text::{qualified_ident, quote_ident, redis_quote},
};

const REMOVED_ITEM: &str = "\0cryo:removed\0";

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SourceTable {
    pub schema: Option<String>,
    pub table: String,
    pub shape: Option<db::KeyShape>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotEditable {
    NotSelect,
    NotKeyRead,
    MultipleStatements,
    Distinct,
    Expressions,
    Joins,
    Grouped,
    Subquery,
}

impl NotEditable {
    pub fn message(self) -> &'static str {
        match self {
            Self::NotSelect => t("Only SELECT results from a single table can be edited."),
            Self::NotKeyRead => t(
                "Read one whole key to edit it: GET, HGETALL, SMEMBERS, LRANGE key 0 n or ZRANGE key 0 n WITHSCORES.",
            ),
            Self::MultipleStatements => t("Run a single SELECT to edit its rows."),
            Self::Distinct => "DISTINCT results cannot be edited.",
            Self::Expressions => {
                t("Select plain columns (no expressions or aliases) to edit the rows.")
            }
            Self::Joins => t("Results that join several tables cannot be edited."),
            Self::Grouped => t("Grouped or combined results cannot be edited."),
            Self::Subquery => t("Results from subqueries or functions cannot be edited."),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Token {
    Word(String),
    Quoted(String),
    Literal,
    Symbol(char),
}

impl Token {
    fn keyword(&self, keyword: &str) -> bool {
        matches!(self, Self::Word(word) if word.eq_ignore_ascii_case(keyword))
    }

    fn name(&self) -> Option<&str> {
        match self {
            Self::Word(word) | Self::Quoted(word) => Some(word),
            _ => None,
        }
    }
}

fn quoted(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, close: char) -> String {
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == close {
            if chars.peek() == Some(&close) && close != ']' {
                chars.next();
                out.push(close);
                continue;
            }
            return out;
        }
        out.push(c);
    }
    out
}

fn skip_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, backslash: bool) {
    while let Some(c) = chars.next() {
        match c {
            '\\' if backslash => {
                chars.next();
            }
            '\'' if chars.peek() == Some(&'\'') => {
                chars.next();
            }
            '\'' => return,
            _ => {}
        }
    }
}

fn tokenize(driver: DriverKind, sql: &str) -> Vec<Token> {
    let backslash = matches!(driver, DriverKind::MySql | DriverKind::MariaDb);
    let mut tokens = Vec::new();
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '-' if chars.peek() == Some(&'-') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '#' if backslash => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = ' ';
                for c in chars.by_ref() {
                    if previous == '*' && c == '/' {
                        break;
                    }
                    previous = c;
                }
            }
            '\'' => {
                skip_string(&mut chars, backslash);
                tokens.push(Token::Literal);
            }
            '"' => tokens.push(Token::Quoted(quoted(&mut chars, '"'))),
            '`' => tokens.push(Token::Quoted(quoted(&mut chars, '`'))),
            '[' if driver == DriverKind::SqlServer => {
                tokens.push(Token::Quoted(quoted(&mut chars, ']')))
            }
            c if c.is_alphanumeric() || c == '_' || c == '$' || c == '@' => {
                let mut word = String::from(c);
                while let Some(&next) = chars.peek() {
                    if next.is_alphanumeric() || next == '_' || next == '$' {
                        word.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if word.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                    tokens.push(Token::Literal);
                } else {
                    tokens.push(Token::Word(word));
                }
            }
            c => tokens.push(Token::Symbol(c)),
        }
    }
    tokens
}

const TAIL_CLAUSES: [&str; 6] = ["WHERE", "ORDER", "LIMIT", "OFFSET", "FETCH", "FOR"];
const BLOCKED: [&str; 9] = [
    "JOIN",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "GROUP",
    "HAVING",
    "INTO",
    "WINDOW",
    "QUALIFY",
];

fn is_reserved(token: &Token) -> bool {
    TAIL_CLAUSES
        .iter()
        .chain(BLOCKED.iter())
        .chain(
            [
                "CROSS", "NATURAL", "INNER", "LEFT", "RIGHT", "FULL", "OUTER",
            ]
            .iter(),
        )
        .any(|keyword| token.keyword(keyword))
}

fn plain_item(item: &[Token]) -> bool {
    if item.is_empty() {
        return false;
    }
    let mut expect_name = true;
    for (ix, token) in item.iter().enumerate() {
        if expect_name {
            let star = matches!(token, Token::Symbol('*'));
            if star && ix + 1 != item.len() {
                return false;
            }
            if !star && token.name().is_none() {
                return false;
            }
        } else if !matches!(token, Token::Symbol('.')) {
            return false;
        }
        expect_name = !expect_name;
    }
    !expect_name
}

fn skip_top(tokens: &[Token], mut ix: usize) -> usize {
    if !tokens.get(ix).is_some_and(|token| token.keyword("TOP")) {
        return ix;
    }
    ix += 1;
    if matches!(tokens.get(ix), Some(Token::Symbol('('))) {
        while ix < tokens.len() && !matches!(tokens[ix], Token::Symbol(')')) {
            ix += 1;
        }
    }
    ix += 1;
    if tokens.get(ix).is_some_and(|token| token.keyword("PERCENT")) {
        ix += 1;
    }
    if tokens.get(ix).is_some_and(|token| token.keyword("WITH"))
        && tokens
            .get(ix + 1)
            .is_some_and(|token| token.keyword("TIES"))
    {
        ix += 2;
    }
    ix
}

pub fn edit_source(driver: DriverKind, statement: &str) -> Result<SourceTable, NotEditable> {
    if driver == DriverKind::Redis {
        return db::key_read(statement)
            .map(|read| SourceTable {
                schema: None,
                table: read.key,
                shape: Some(read.shape),
            })
            .ok_or(NotEditable::NotKeyRead);
    }
    let mut tokens = tokenize(driver, statement);
    while matches!(tokens.last(), Some(Token::Symbol(';'))) {
        tokens.pop();
    }
    let mut depth = 0i32;
    for token in &tokens {
        match token {
            Token::Symbol('(') => depth += 1,
            Token::Symbol(')') => depth -= 1,
            Token::Symbol(';') if depth == 0 => return Err(NotEditable::MultipleStatements),
            _ => {}
        }
    }
    if !tokens.first().is_some_and(|token| token.keyword("SELECT")) {
        return Err(NotEditable::NotSelect);
    }
    let mut ix = 1;
    if tokens
        .get(ix)
        .is_some_and(|token| token.keyword("DISTINCT"))
    {
        return Err(NotEditable::Distinct);
    }
    if tokens.get(ix).is_some_and(|token| token.keyword("ALL")) {
        ix += 1;
    }
    ix = skip_top(&tokens, ix);
    let from = tokens[ix..]
        .iter()
        .position(|token| token.keyword("FROM"))
        .map(|offset| ix + offset)
        .ok_or(NotEditable::NotSelect)?;
    let plain = tokens[ix..from]
        .split(|token| matches!(token, Token::Symbol(',')))
        .all(plain_item);
    let mut ix = from + 1;
    let mut parts = Vec::new();
    loop {
        match tokens.get(ix) {
            Some(Token::Symbol('(')) => return Err(NotEditable::Subquery),
            Some(token) if !is_reserved(token) => match token.name() {
                Some(name) => parts.push(name.to_string()),
                None => return Err(NotEditable::Subquery),
            },
            _ => return Err(NotEditable::NotSelect),
        }
        ix += 1;
        if matches!(tokens.get(ix), Some(Token::Symbol('.'))) {
            ix += 1;
        } else {
            break;
        }
    }
    if matches!(tokens.get(ix), Some(Token::Symbol('('))) {
        return Err(NotEditable::Subquery);
    }
    if parts.len() > 3 {
        return Err(NotEditable::NotSelect);
    }
    if tokens.get(ix).is_some_and(|token| token.keyword("AS")) {
        ix += 2;
    } else if tokens
        .get(ix)
        .is_some_and(|token| token.name().is_some() && !is_reserved(token))
    {
        ix += 1;
    }
    match tokens.get(ix) {
        None => {}
        Some(Token::Symbol(',')) => return Err(NotEditable::Joins),
        Some(token) if TAIL_CLAUSES.iter().any(|keyword| token.keyword(keyword)) => {}
        Some(token) if is_reserved(token) => {
            return Err(
                if ["GROUP", "HAVING", "UNION", "INTERSECT", "EXCEPT"]
                    .iter()
                    .any(|keyword| token.keyword(keyword))
                {
                    NotEditable::Grouped
                } else {
                    NotEditable::Joins
                },
            );
        }
        Some(_) => return Err(NotEditable::NotSelect),
    }
    let mut depth = 0i32;
    for token in &tokens[ix..] {
        match token {
            Token::Symbol('(') => depth += 1,
            Token::Symbol(')') => depth -= 1,
            token if depth == 0 && BLOCKED.iter().any(|keyword| token.keyword(keyword)) => {
                return Err(if token.keyword("JOIN") {
                    NotEditable::Joins
                } else {
                    NotEditable::Grouped
                });
            }
            _ => {}
        }
    }
    if !plain {
        return Err(NotEditable::Expressions);
    }
    let table = parts.pop().unwrap_or_default();
    let schema = parts.pop();
    Ok(SourceTable {
        schema,
        table,
        shape: None,
    })
}

#[derive(Clone, PartialEq, Debug)]
pub enum CellInput {
    Null,
    Default,
    Expression(String),
    Text(String),
}

impl CellInput {
    pub fn parse(text: &str) -> Self {
        if let Some(literal) = text.strip_prefix("==") {
            return Self::Text(format!("={literal}"));
        }
        match text.strip_prefix('=').map(str::trim) {
            Some(expression) if !expression.is_empty() => Self::Expression(expression.to_string()),
            _ => Self::Text(text.to_string()),
        }
    }

    pub fn editor_text(&self) -> String {
        match self {
            Self::Null | Self::Default => String::new(),
            Self::Expression(expression) => format!("={expression}"),
            Self::Text(text) if text.starts_with('=') => format!("={text}"),
            Self::Text(text) => text.clone(),
        }
    }

    pub fn is_computed(&self) -> bool {
        matches!(self, Self::Default | Self::Expression(_))
    }

    pub fn value(&self, column: &Column) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Default => Value::Text("DEFAULT".into()),
            Self::Expression(expression) => Value::Text(expression.clone().into()),
            Self::Text(text) => typed_value(column.ty, text),
        }
    }
}

fn numeric_text(text: &str) -> Option<&str> {
    let text = text.trim();
    let digits = text
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'));
    (digits && text.chars().any(|c| c.is_ascii_digit()) && text.parse::<f64>().is_ok())
        .then_some(text)
}

fn bool_text(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "t" | "yes" | "y" | "1" => Some(true),
        "false" | "f" | "no" | "n" | "0" => Some(false),
        _ => None,
    }
}

fn typed_value(ty: ColumnType, text: &str) -> Value {
    if ty.is_numeric()
        && let Some(number) = numeric_text(text)
    {
        if let Ok(int) = number.parse::<i64>() {
            return Value::Int(int);
        }
        if ty != ColumnType::Decimal
            && let Ok(float) = number.parse::<f64>()
        {
            return Value::Float(float);
        }
    }
    if ty == ColumnType::Boolean
        && let Some(flag) = bool_text(text)
    {
        return Value::Bool(flag);
    }
    Value::Text(text.to_string().into())
}

pub fn string_literal(driver: DriverKind, text: &str) -> String {
    let mut escaped = text.replace('\'', "''");
    if matches!(
        driver,
        DriverKind::MySql | DriverKind::MariaDb | DriverKind::ClickHouse
    ) {
        escaped = escaped.replace('\\', "\\\\");
    }
    match driver {
        DriverKind::SqlServer => format!("N'{escaped}'"),
        _ => format!("'{escaped}'"),
    }
}

fn bool_literal(driver: DriverKind, flag: bool) -> &'static str {
    match (driver, flag) {
        (DriverKind::SqlServer, true) => "1",
        (DriverKind::SqlServer, false) => "0",
        (_, true) => "TRUE",
        (_, false) => "FALSE",
    }
}

pub fn value_literal(driver: DriverKind, value: &Value) -> String {
    if driver == DriverKind::Redis {
        return match value {
            Value::Null => redis_quote(""),
            Value::Bool(flag) => redis_quote(&flag.to_string()),
            Value::Int(int) => redis_quote(&int.to_string()),
            Value::Float(float) => redis_quote(&float.to_string()),
            Value::Text(text) => redis_quote(text),
        };
    }
    match value {
        Value::Null => String::from("NULL"),
        Value::Bool(flag) => bool_literal(driver, *flag).to_string(),
        Value::Int(int) => int.to_string(),
        Value::Float(float) if float.is_finite() => float.to_string(),
        Value::Float(float) => string_literal(driver, &float.to_string()),
        Value::Text(text) => string_literal(driver, text),
    }
}

pub fn input_literal(driver: DriverKind, column: &Column, input: &CellInput) -> String {
    if driver == DriverKind::Redis {
        return match input {
            CellInput::Null | CellInput::Default => redis_quote(""),
            CellInput::Expression(expression) => redis_quote(&format!("={expression}")),
            CellInput::Text(text) => redis_quote(text),
        };
    }
    match input {
        CellInput::Null => String::from("NULL"),
        CellInput::Default => String::from("DEFAULT"),
        CellInput::Expression(expression) => expression.clone(),
        CellInput::Text(text) => {
            if column.ty.is_numeric()
                && let Some(number) = numeric_text(text)
            {
                return number.to_string();
            }
            if column.ty == ColumnType::Boolean
                && let Some(flag) = bool_text(text)
            {
                return bool_literal(driver, flag).to_string();
            }
            string_literal(driver, text)
        }
    }
}

fn target(driver: DriverKind, source: &SourceTable) -> String {
    qualified_ident(
        driver,
        source.schema.as_deref().unwrap_or(""),
        &source.table,
    )
}

fn where_clause(driver: DriverKind, key: &[(&str, &Value)]) -> String {
    key.iter()
        .map(|(column, value)| match value {
            Value::Null => format!("{} IS NULL", quote_ident(driver, column)),
            value => format!(
                "{} = {}",
                quote_ident(driver, column),
                value_literal(driver, value)
            ),
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn key_literal(key: &[(&str, &Value)], column: &str) -> Option<String> {
    key.iter()
        .find(|(name, _)| *name == column)
        .map(|(_, value)| value_literal(DriverKind::Redis, value))
}

fn set_literal(set: &[(&str, String)], column: &str) -> Option<String> {
    set.iter()
        .find(|(name, _)| *name == column)
        .map(|(_, literal)| literal.clone())
}

fn list_index(key: &[(&str, &Value)]) -> String {
    match key.iter().find(|(name, _)| *name == "#") {
        Some((_, Value::Int(position))) => (position - 1).to_string(),
        _ => String::new(),
    }
}

fn command(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

fn key_update(
    shape: db::KeyShape,
    name: &str,
    set: &[(&str, String)],
    key: &[(&str, &Value)],
) -> String {
    let old = |column: &str| key_literal(key, column).unwrap_or_default();
    let new = |column: &str| set_literal(set, column);
    match shape {
        db::KeyShape::Text => command(&["SET", name, &new("value").unwrap_or_default(), "KEEPTTL"]),
        db::KeyShape::Hash => {
            let value = new("value").unwrap_or_else(|| old("value"));
            match new("field").filter(|field| *field != old("field")) {
                Some(field) => format!(
                    "{}\n{}",
                    command(&["HDEL", name, &old("field")]),
                    command(&["HSETNX", name, &field, &value])
                ),
                None => command(&["HSET", name, &old("field"), &value]),
            }
        }
        db::KeyShape::List => command(&[
            "LSET",
            name,
            &list_index(key),
            &new("value").unwrap_or_default(),
        ]),
        db::KeyShape::Set => format!(
            "{}\n{}",
            command(&["SREM", name, &old("member")]),
            command(&["SADD", name, &new("member").unwrap_or_default()])
        ),
        db::KeyShape::SortedSet => {
            let score = new("score").unwrap_or_else(|| old("score"));
            match new("member").filter(|member| *member != old("member")) {
                Some(member) => format!(
                    "{}\n{}",
                    command(&["ZREM", name, &old("member")]),
                    command(&["ZADD", name, "NX", &score, &member])
                ),
                None => command(&["ZADD", name, "XX", &score, &old("member")]),
            }
        }
    }
}

fn key_delete(shape: db::KeyShape, name: &str, key: &[(&str, &Value)]) -> String {
    let old = |column: &str| key_literal(key, column).unwrap_or_default();
    match shape {
        db::KeyShape::Text => command(&["DEL", name]),
        db::KeyShape::Hash => command(&["HDEL", name, &old("field")]),
        db::KeyShape::List => {
            command(&["LSET", name, &list_index(key), &redis_quote(REMOVED_ITEM)])
        }
        db::KeyShape::Set => command(&["SREM", name, &old("member")]),
        db::KeyShape::SortedSet => command(&["ZREM", name, &old("member")]),
    }
}

fn key_insert(shape: db::KeyShape, name: &str, values: &[(&str, String)]) -> String {
    let new = |column: &str| set_literal(values, column).unwrap_or_default();
    match shape {
        db::KeyShape::Text => command(&["SET", name, &new("value"), "KEEPTTL"]),
        db::KeyShape::Hash => command(&["HSETNX", name, &new("field"), &new("value")]),
        db::KeyShape::List => command(&["RPUSH", name, &new("value")]),
        db::KeyShape::Set => command(&["SADD", name, &new("member")]),
        db::KeyShape::SortedSet => command(&["ZADD", name, "NX", &new("score"), &new("member")]),
    }
}

pub fn finish_statements(driver: DriverKind, source: &SourceTable, statements: &mut Vec<String>) {
    if driver != DriverKind::Redis || source.shape != Some(db::KeyShape::List) {
        return;
    }
    let removed = redis_quote(REMOVED_ITEM);
    if statements
        .iter()
        .any(|statement| statement.ends_with(&removed))
    {
        statements.push(command(&[
            "LREM",
            &redis_quote(&source.table),
            "0",
            &removed,
        ]));
    }
}

pub fn update_statement(
    driver: DriverKind,
    source: &SourceTable,
    set: &[(&str, String)],
    key: &[(&str, &Value)],
) -> String {
    if let Some(shape) = source.shape {
        return key_update(shape, &redis_quote(&source.table), set, key);
    }
    let assignments = set
        .iter()
        .map(|(column, literal)| format!("{} = {literal}", quote_ident(driver, column)))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "UPDATE {} SET {assignments} WHERE {}",
        target(driver, source),
        where_clause(driver, key)
    )
}

pub fn delete_statement(
    driver: DriverKind,
    source: &SourceTable,
    key: &[(&str, &Value)],
) -> String {
    if let Some(shape) = source.shape {
        return key_delete(shape, &redis_quote(&source.table), key);
    }
    format!(
        "DELETE FROM {} WHERE {}",
        target(driver, source),
        where_clause(driver, key)
    )
}

pub fn insert_statement(
    driver: DriverKind,
    source: &SourceTable,
    values: &[(&str, String)],
) -> String {
    if let Some(shape) = source.shape {
        return key_insert(shape, &redis_quote(&source.table), values);
    }
    let table = target(driver, source);
    if values.is_empty() {
        return match driver {
            DriverKind::MySql | DriverKind::MariaDb => format!("INSERT INTO {table} () VALUES ()"),
            _ => format!("INSERT INTO {table} DEFAULT VALUES"),
        };
    }
    let columns = values
        .iter()
        .map(|(column, _)| quote_ident(driver, column))
        .collect::<Vec<_>>()
        .join(", ");
    let literals = values
        .iter()
        .map(|(_, literal)| literal.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    format!("INSERT INTO {table} ({columns}) VALUES ({literals})")
}

pub fn supports_editing(driver: DriverKind) -> bool {
    driver == DriverKind::Redis || db::supports_transactions(driver)
}

pub fn supports_default_values(driver: DriverKind) -> bool {
    matches!(
        driver,
        DriverKind::Postgres
            | DriverKind::CockroachDb
            | DriverKind::MySql
            | DriverKind::MariaDb
            | DriverKind::SqlServer
    )
}

#[derive(Clone, Debug)]
pub struct AppliedEdits {
    pub affected: Vec<u64>,
    pub elapsed: Duration,
}

fn edit_options(driver: DriverKind, database: Option<String>) -> ExecuteOptions {
    ExecuteOptions {
        row_limit: None,
        read_only: false,
        database: database.filter(|_| browses_by_database(driver)),
        continue_on_error: false,
        collect_warnings: false,
        single_statement: false,
    }
}

async fn run_statements(
    db_session: &db::Session,
    statements: &[String],
    options: &ExecuteOptions,
    strict: bool,
) -> Result<Vec<u64>, DbError> {
    let mut affected = Vec::with_capacity(statements.len());
    for (ix, statement) in statements.iter().enumerate() {
        let outcomes = db_session
            .execute(statement, options.clone(), CancelToken::new())
            .await?;
        if let Some(error) = outcomes.iter().find_map(|outcome| outcome.error()) {
            return Err(error.clone());
        }
        let count: u64 = outcomes
            .iter()
            .filter_map(|outcome| outcome.rows_affected())
            .sum();
        if strict && count > 1 {
            return Err(DbError::Other(format!(
                "Change {} matched {count} rows instead of one. Nothing was saved.",
                ix + 1
            )));
        }
        affected.push(count);
    }
    Ok(affected)
}

impl Session {
    pub fn apply_edits(
        &mut self,
        id: ConnectionId,
        statements: Vec<String>,
        existing: Option<db::Session>,
        cx: &mut Context<Self>,
    ) -> Task<Result<AppliedEdits, SessionError>> {
        let client = match self.client_for(id) {
            Ok(client) => client,
            Err(error) => return Task::ready(Err(error)),
        };
        let Some(connection) = self.connection(id) else {
            return Task::ready(Err(SessionError::UnknownConnection(id)));
        };
        if connection.read_only {
            return Task::ready(Err(SessionError::Unsupported(String::from(t(
                "This connection is read-only.",
            )))));
        }
        let options = edit_options(
            connection.driver,
            connection.database.as_deref().map(str::to_string),
        );
        let logged = statements.clone();
        let keyed = connection.driver == DriverKind::Redis;
        let receiver = runtime::spawn_result(async move {
            let started = Instant::now();
            let result = match existing {
                _ if keyed => client
                    .apply_key_edits(&statements, options.database.as_deref())
                    .await
                    .map(|()| vec![1; statements.len()]),
                Some(db_session) => run_statements(&db_session, &statements, &options, false).await,
                None => {
                    async {
                        let db_session = client.session().await?;
                        let result = match db_session.begin().await {
                            Ok(()) => {
                                match run_statements(&db_session, &statements, &options, true).await
                                {
                                    Ok(affected) => db_session.commit().await.map(|()| affected),
                                    Err(error) => {
                                        let _ = db_session.rollback().await;
                                        Err(error)
                                    }
                                }
                            }
                            Err(error) => Err(error),
                        };
                        db_session.release().await;
                        result
                    }
                    .await
                }
            };
            (result, started.elapsed())
        });
        cx.spawn(async move |this, cx| {
            let Ok((result, elapsed)) = receiver.await else {
                return Err(SessionError::Cancelled);
            };
            this.update(cx, |this, cx| {
                for statement in &logged {
                    this.log(Some(id), ConsoleLevel::Query, statement.clone(), None, cx);
                }
                match &result {
                    Ok(affected) => {
                        let total: u64 = affected.iter().sum();
                        this.log(
                            Some(id),
                            ConsoleLevel::Debug,
                            format!("{total} rows affected"),
                            Some(elapsed),
                            cx,
                        );
                    }
                    Err(error) => {
                        this.log(Some(id), ConsoleLevel::Error, error.to_string(), None, cx)
                    }
                }
            })
            .ok();
            result
                .map(|affected| AppliedEdits { affected, elapsed })
                .map_err(SessionError::from)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(driver: DriverKind, sql: &str) -> Result<SourceTable, NotEditable> {
        edit_source(driver, sql)
    }

    fn table(schema: Option<&str>, table: &str) -> SourceTable {
        SourceTable {
            schema: schema.map(str::to_string),
            table: table.to_string(),
            shape: None,
        }
    }

    #[test]
    fn preview_queries_are_editable() {
        assert_eq!(
            source(
                DriverKind::MariaDb,
                "SELECT *\nFROM `shop`.`order``s`\nLIMIT 500;"
            ),
            Ok(table(Some("shop"), "order`s"))
        );
        assert_eq!(
            source(
                DriverKind::SqlServer,
                "SELECT TOP 500 *\nFROM \"dbo\".\"t\";"
            ),
            Ok(table(Some("dbo"), "t"))
        );
        assert_eq!(
            source(
                DriverKind::SqlServer,
                "select top (10) id, [name] from [dbo].[Users] u"
            ),
            Ok(table(Some("dbo"), "Users"))
        );
        assert_eq!(
            source(
                DriverKind::Postgres,
                "-- recent\nselect u.id, u.email from users as u where u.id in (select id from x) order by 1"
            ),
            Ok(table(None, "users"))
        );
    }

    #[test]
    fn complex_queries_are_read_only() {
        let cases = [
            ("SELECT count(*) FROM users", NotEditable::Expressions),
            (
                "SELECT status, COUNT(*) AS n FROM orders GROUP BY status",
                NotEditable::Grouped,
            ),
            ("SELECT id AS key FROM users", NotEditable::Expressions),
            ("SELECT DISTINCT id FROM users", NotEditable::Distinct),
            ("SELECT * FROM a JOIN b ON a.id = b.id", NotEditable::Joins),
            ("SELECT * FROM a, b", NotEditable::Joins),
            (
                "SELECT * FROM a WHERE x = 1 UNION SELECT * FROM b",
                NotEditable::Grouped,
            ),
            ("SELECT * FROM (SELECT 1) t", NotEditable::Subquery),
            ("SELECT * FROM generate_series(1, 3)", NotEditable::Subquery),
            ("SELECT 1; SELECT 2", NotEditable::MultipleStatements),
            (
                "WITH t AS (SELECT 1) SELECT * FROM t",
                NotEditable::NotSelect,
            ),
            ("UPDATE t SET a = 1", NotEditable::NotSelect),
        ];
        for (sql, expected) in cases {
            assert_eq!(source(DriverKind::Postgres, sql), Err(expected), "{sql}");
        }
    }

    #[test]
    fn strings_do_not_confuse_the_parser() {
        assert_eq!(
            source(DriverKind::MySql, "SELECT * FROM t WHERE a = 'x\\' JOIN y'"),
            Ok(table(None, "t"))
        );
        assert_eq!(
            source(
                DriverKind::Postgres,
                "SELECT * FROM t WHERE a = 'it''s; JOIN'"
            ),
            Ok(table(None, "t"))
        );
    }

    #[test]
    fn statements_quote_values_per_driver() {
        let users = table(Some("shop"), "users");
        let id = Value::Int(7);
        let key = [("id", &id)];
        let set = [("name", string_literal(DriverKind::MariaDb, "O'Brien \\ co"))];
        assert_eq!(
            update_statement(DriverKind::MariaDb, &users, &set, &key),
            "UPDATE `shop`.`users` SET `name` = 'O''Brien \\\\ co' WHERE `id` = 7"
        );
        assert_eq!(
            delete_statement(DriverKind::Postgres, &users, &key),
            "DELETE FROM \"shop\".\"users\" WHERE \"id\" = 7"
        );
        let flag = Column::new("active", ColumnType::Boolean);
        assert_eq!(
            input_literal(
                DriverKind::SqlServer,
                &flag,
                &CellInput::Text("true".into())
            ),
            "1"
        );
        let amount = Column::new("amount", ColumnType::Decimal);
        assert_eq!(
            input_literal(
                DriverKind::Postgres,
                &amount,
                &CellInput::Text(" 12.50 ".into())
            ),
            "12.50"
        );
        assert_eq!(
            input_literal(
                DriverKind::Postgres,
                &amount,
                &CellInput::Text("nan".into())
            ),
            "'nan'"
        );
        assert_eq!(
            input_literal(DriverKind::SqlServer, &amount, &CellInput::Null),
            "NULL"
        );
    }

    #[test]
    fn inserts_list_only_the_given_columns() {
        let users = table(Some("shop"), "users");
        assert_eq!(
            insert_statement(
                DriverKind::Postgres,
                &users,
                &[
                    ("name", string_literal(DriverKind::Postgres, "Ann")),
                    ("vip", "TRUE".into())
                ]
            ),
            "INSERT INTO \"shop\".\"users\" (\"name\", \"vip\") VALUES ('Ann', TRUE)"
        );
        assert_eq!(
            insert_statement(DriverKind::MariaDb, &users, &[]),
            "INSERT INTO `shop`.`users` () VALUES ()"
        );
        assert_eq!(
            insert_statement(DriverKind::Sqlite, &table(None, "t"), &[]),
            "INSERT INTO \"t\" DEFAULT VALUES"
        );
    }

    #[test]
    fn leading_equals_marks_an_expression() {
        assert_eq!(
            CellInput::parse("=NOW()"),
            CellInput::Expression("NOW()".into())
        );
        assert_eq!(CellInput::parse("==1"), CellInput::Text("=1".into()));
        assert_eq!(CellInput::parse("="), CellInput::Text("=".into()));
        assert_eq!(CellInput::Text("=1".into()).editor_text(), "==1");
        let at = Column::new("at", ColumnType::Timestamp);
        assert_eq!(
            input_literal(DriverKind::Postgres, &at, &CellInput::parse("= now() ")),
            "now()"
        );
    }

    #[test]
    fn typed_values_follow_the_column() {
        let count = Column::new("count", ColumnType::Integer);
        assert_eq!(CellInput::Text("42".into()).value(&count), Value::Int(42));
        assert_eq!(
            CellInput::Text("4x".into()).value(&count),
            Value::Text("4x".into())
        );
    }

    fn key(statement: &str) -> SourceTable {
        edit_source(DriverKind::Redis, statement).expect("editable")
    }

    #[test]
    fn redis_keys_are_edited_with_commands() {
        let redis = DriverKind::Redis;
        assert_eq!(
            edit_source(redis, "SCAN 0 MATCH a*"),
            Err(NotEditable::NotKeyRead)
        );
        let hash = key("HGETALL \"user 1\"");
        let field = Value::Text("na me".into());
        let value = Value::Text("ada".into());
        let row = [("field", &field), ("value", &value)];
        assert_eq!(
            update_statement(
                redis,
                &hash,
                &[("value", "\"it's \\\"x\\\"\"".into())],
                &row
            ),
            "HSET \"user 1\" \"na me\" \"it's \\\"x\\\"\""
        );
        assert_eq!(
            update_statement(redis, &hash, &[("field", "\"nick\"".into())], &row),
            "HDEL \"user 1\" \"na me\"\nHSETNX \"user 1\" \"nick\" \"ada\""
        );
        assert_eq!(
            delete_statement(redis, &hash, &row),
            "HDEL \"user 1\" \"na me\""
        );
        assert_eq!(
            insert_statement(redis, &hash, &[("field", "\"a\"".into())]),
            "HSETNX \"user 1\" \"a\""
        );

        let text = key("GET k");
        assert_eq!(
            update_statement(redis, &text, &[("value", "\"v\"".into())], &[]),
            "SET \"k\" \"v\" KEEPTTL"
        );

        let scores = key("ZRANGE z 0 99 WITHSCORES");
        let member = Value::Text("m".into());
        let score = Value::Float(1.5);
        let row = [("member", &member), ("score", &score)];
        assert_eq!(
            update_statement(redis, &scores, &[("score", "\"2\"".into())], &row),
            "ZADD \"z\" XX \"2\" \"m\""
        );
        assert_eq!(
            update_statement(redis, &scores, &[("member", "\"n\"".into())], &row),
            "ZREM \"z\" \"m\"\nZADD \"z\" NX \"1.5\" \"n\""
        );
    }

    #[test]
    fn redis_list_rows_are_removed_after_the_other_changes() {
        let redis = DriverKind::Redis;
        let list = key("LRANGE q 0 499");
        let third = Value::Int(3);
        let mut statements = vec![
            delete_statement(redis, &list, &[("#", &third)]),
            update_statement(
                redis,
                &list,
                &[("value", "\"x\"".into())],
                &[("#", &Value::Int(5))],
            ),
            insert_statement(redis, &list, &[("value", "\"new\"".into())]),
        ];
        finish_statements(redis, &list, &mut statements);
        assert_eq!(
            statements,
            [
                "LSET \"q\" 2 \"\\x00cryo:removed\\x00\"",
                "LSET \"q\" 4 \"x\"",
                "RPUSH \"q\" \"new\"",
                "LREM \"q\" 0 \"\\x00cryo:removed\\x00\"",
            ]
        );
        let mut plain = vec![String::from("LSET \"q\" 4 \"x\"")];
        finish_statements(redis, &list, &mut plain);
        assert_eq!(plain.len(), 1);
    }
}
