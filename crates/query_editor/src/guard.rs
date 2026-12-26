use std::ops::Range;

use ai::StatementKind;
use domain::{Connection, DriverKind, Environment, QueryLanguage};
use session::db;
use ui::prelude::*;

use crate::{QueryItem, execution::RunStage, target::RunScope};

type Check = fn(&str) -> Option<&'static str>;

const SHOWN: usize = 4;
const PREVIEW_CHARS: usize = 140;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Risk {
    pub kind: &'static str,
    pub statement: String,
}

pub(crate) struct ConfirmRun {
    pub scope: RunScope,
    pub range: Range<usize>,
    pub sql: String,
    pub risks: Vec<Risk>,
    pub production: bool,
}

fn words(sql: &str) -> Vec<String> {
    sql.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

fn sql_destructive(statement: &str) -> Option<&'static str> {
    let words = words(statement);
    let first = words.first()?.as_str();
    let has = |word: &str| words.iter().any(|w| w == word);
    match first {
        "drop" => Some("DROP"),
        "truncate" => Some("TRUNCATE"),
        "delete" if !has("where") => Some(t("DELETE without WHERE")),
        "update" if !has("where") => Some(t("UPDATE without WHERE")),
        "alter" if has("drop") => Some(t("ALTER … DROP")),
        "with" if has("delete") && !has("where") => Some(t("DELETE without WHERE")),
        "with" if has("update") && !has("where") => Some(t("UPDATE without WHERE")),
        _ => None,
    }
}

fn outside_parentheses(code: &str) -> String {
    let mut depth = 0usize;
    code.chars()
        .filter_map(|c| {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    return Some(' ');
                }
                _ => {}
            }
            (depth == 0).then_some(c)
        })
        .collect()
}

fn batch_destructive(batch: &str) -> Option<&'static str> {
    const STARTS: &[&str] = &[
        "select", "insert", "update", "delete", "merge", "drop", "truncate", "alter", "create",
        "exec", "execute", "declare", "begin", "if", "while", "print",
    ];
    let words = words(&outside_parentheses(batch));
    if words.first().is_some_and(|word| word == "create")
        && words
            .iter()
            .take(4)
            .any(|word| ["proc", "procedure", "function", "trigger", "view"].contains(&&**word))
    {
        return None;
    }
    let from = |start: usize| {
        let length = words[start + 1..]
            .iter()
            .position(|word| STARTS.contains(&&**word))
            .unwrap_or(words.len() - start - 1);
        words[start..=start + length].join(" ")
    };
    sql_destructive(batch).or_else(|| {
        (0..words.len())
            .filter(|index| {
                let before = index.checked_sub(1).map_or("", |before| &words[before]);
                matches!(
                    words[*index].as_str(),
                    "drop" | "truncate" | "delete" | "update"
                ) && !matches!(before, "on" | "then" | "grant" | "deny" | "revoke")
            })
            .find_map(|index| sql_destructive(&from(index)))
    })
}

fn batch_write(batch: &str) -> Option<&'static str> {
    const WRITES: &[&str] = &[
        "insert", "update", "delete", "merge", "drop", "truncate", "alter", "create", "exec",
        "execute", "into",
    ];
    sql_write(batch).or_else(|| {
        words(batch)
            .iter()
            .any(|word| WRITES.contains(&&**word))
            .then(|| t("Changes data"))
    })
}

fn open_version_comments(statement: &str) -> String {
    let mut out = String::with_capacity(statement.len());
    let mut rest = statement;
    while let Some(at) = rest.find("/*") {
        let inside = &rest[at + 2..];
        let Some(code) = ["!", "M!", "m!"]
            .iter()
            .find_map(|mark| inside.strip_prefix(mark))
        else {
            out.push_str(&rest[..at + 2]);
            rest = inside;
            continue;
        };
        out.push_str(&rest[..at]);
        out.push(' ');
        rest = code.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    out.push_str(rest);
    out
}

fn sql_write(statement: &str) -> Option<&'static str> {
    match ai::classify_sql(statement).kind {
        StatementKind::Write => Some(t("Changes data")),
        StatementKind::Schema => Some(t("Changes the schema")),
        _ => None,
    }
}

fn compact(statement: &str) -> String {
    statement.chars().filter(|c| !c.is_whitespace()).collect()
}

fn mongo_destructive(statement: &str) -> Option<&'static str> {
    let code = compact(statement);
    if code.contains(".dropDatabase(") || code.contains(".drop(") {
        return Some("DROP");
    }
    if ["deleteMany({})", "remove({})", "deleteMany()"]
        .iter()
        .any(|call| code.contains(call))
    {
        return Some(t("Deletes every document"));
    }
    if code.contains("updateMany({},") || code.contains("replaceMany({},") {
        return Some(t("Updates every document"));
    }
    None
}

const MONGO_WRITES: &[&str] = &[
    "insert",
    "update",
    "replace",
    "delete",
    "remove",
    "drop",
    "rename",
    "createIndex",
    "createCollection",
    "bulkWrite",
    "findOneAndUpdate",
    "findOneAndReplace",
    "findOneAndDelete",
    "findAndModify",
];

fn mongo_write(statement: &str) -> Option<&'static str> {
    let code = compact(statement);
    MONGO_WRITES
        .iter()
        .any(|method| code.contains(&format!(".{method}")))
        .then(|| t("Changes data"))
}

const REDIS_WRITES: &[&str] = &[
    "SET",
    "SETEX",
    "PSETEX",
    "SETNX",
    "MSET",
    "MSETNX",
    "APPEND",
    "INCR",
    "INCRBY",
    "INCRBYFLOAT",
    "DECR",
    "DECRBY",
    "GETSET",
    "GETDEL",
    "GETEX",
    "DEL",
    "UNLINK",
    "EXPIRE",
    "EXPIREAT",
    "PEXPIRE",
    "PEXPIREAT",
    "PERSIST",
    "RENAME",
    "RENAMENX",
    "MOVE",
    "COPY",
    "HSET",
    "HSETNX",
    "HMSET",
    "HDEL",
    "HINCRBY",
    "HINCRBYFLOAT",
    "LPUSH",
    "RPUSH",
    "LPUSHX",
    "RPUSHX",
    "LPOP",
    "RPOP",
    "LSET",
    "LREM",
    "LTRIM",
    "LINSERT",
    "LMOVE",
    "BLPOP",
    "BRPOP",
    "RPOPLPUSH",
    "SADD",
    "SREM",
    "SPOP",
    "SMOVE",
    "SINTERSTORE",
    "SUNIONSTORE",
    "SDIFFSTORE",
    "ZADD",
    "ZREM",
    "ZINCRBY",
    "ZPOPMIN",
    "ZPOPMAX",
    "ZREMRANGEBYRANK",
    "ZREMRANGEBYSCORE",
    "ZREMRANGEBYLEX",
    "XADD",
    "XDEL",
    "XTRIM",
    "PFADD",
    "PFMERGE",
    "SETBIT",
    "SETRANGE",
    "BITOP",
    "GEOADD",
    "RESTORE",
    "FLUSHDB",
    "FLUSHALL",
    "SWAPDB",
    "EVAL",
    "EVALSHA",
    "FCALL",
    "JSON.SET",
    "JSON.DEL",
];

fn redis_command(statement: &str) -> String {
    statement
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase()
}

fn redis_destructive(statement: &str) -> Option<&'static str> {
    match redis_command(statement).as_str() {
        "FLUSHDB" | "FLUSHALL" => Some(t("Deletes every key")),
        "DEL" | "UNLINK" => Some(t("Deletes keys")),
        _ => None,
    }
}

fn redis_write(statement: &str) -> Option<&'static str> {
    REDIS_WRITES
        .contains(&redis_command(statement).as_str())
        .then(|| t("Changes data"))
}

pub(crate) fn risks(
    driver: DriverKind,
    language: QueryLanguage,
    sql: &str,
    destructive: bool,
    writes: bool,
) -> Vec<Risk> {
    let (check_destructive, check_write): (Check, Check) = match language {
        QueryLanguage::Sql if driver == DriverKind::SqlServer => (batch_destructive, batch_write),
        QueryLanguage::Sql | QueryLanguage::Cql => (sql_destructive, sql_write),
        QueryLanguage::MongoQuery => (mongo_destructive, mongo_write),
        QueryLanguage::RedisCommands => (redis_destructive, redis_write),
    };
    let sql_like = matches!(language, QueryLanguage::Sql | QueryLanguage::Cql);
    let check = |text: &str| -> Vec<Risk> {
        let ranges = if sql_like {
            db::sql::split_statements_for(driver, text)
                .into_iter()
                .map(|statement| statement.span)
                .collect()
        } else {
            db::script_ranges(language, text)
        };
        ranges
            .into_iter()
            .filter_map(|range| {
                let statement = text.get(range)?.trim();
                if statement.is_empty() {
                    return None;
                }
                let mut readings = vec![if sql_like {
                    db::sql::keywords_only(driver, statement)
                } else {
                    statement.to_string()
                }];
                if matches!(driver, DriverKind::MySql | DriverKind::MariaDb) {
                    let opened = open_version_comments(statement);
                    readings.push(db::sql::keywords_only(driver, &opened));
                }
                let kind = readings.iter().find_map(|read| {
                    destructive
                        .then(|| check_destructive(read))
                        .flatten()
                        .or_else(|| writes.then(|| check_write(read)).flatten())
                })?;
                Some(Risk {
                    kind,
                    statement: statement.split_whitespace().collect::<Vec<_>>().join(" "),
                })
            })
            .collect()
    };
    let mut found = check(sql);
    if sql_like && sql.contains('\\') {
        let plain = check(&sql.replace('\\', " "));
        if plain
            .iter()
            .map(|risk| risk.kind)
            .ne(found.iter().map(|risk| risk.kind))
        {
            found.extend(plain);
        }
    }
    found
}

pub(crate) fn needs_confirmation(
    connection: &Connection,
    language: QueryLanguage,
    sql: &str,
) -> Option<(Vec<Risk>, bool)> {
    if connection.read_only {
        return None;
    }
    let production = connection.environment == Environment::Production;
    let destructive = connection.profile.options.confirm_destructive || production;
    let found = risks(connection.driver, language, sql, destructive, production);
    (!found.is_empty()).then_some((found, production))
}

pub fn confirmation_reason(connection: &Connection, sql: &str) -> Option<String> {
    let (found, production) =
        needs_confirmation(connection, connection.driver.info().language, sql)?;
    let first = found.first()?;
    let mut reason = format!("{}: {}", first.kind, preview(&first.statement));
    if found.len() > 1 {
        reason.push_str(&format!(" (+{})", found.len() - 1));
    }
    if production {
        reason.push_str(" · ");
        reason.push_str(t("Production"));
    }
    Some(reason)
}

fn preview(statement: &str) -> String {
    if statement.chars().count() <= PREVIEW_CHARS {
        return statement.to_string();
    }
    let cut: String = statement.chars().take(PREVIEW_CHARS).collect();
    format!("{cut}…")
}

impl QueryItem {
    pub(crate) fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        if self.confirm_run.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn accept_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirm_run.take() else {
            return;
        };
        let current = self.document.doc.text.get(confirm.range.clone());
        let target = self
            .run_target(confirm.scope, cx)
            .map(|target| target.range);
        if current != Some(confirm.sql.as_str()) || target != Some(confirm.range) {
            cx.notify();
            return;
        }
        self.start_run(confirm.scope, RunStage::Confirmed, cx);
    }

    pub(crate) fn render_confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let confirm = self.confirm_run.as_ref()?;
        let colors = cx.theme().colors;
        let accent = if confirm.production {
            colors.danger
        } else {
            colors.warning
        };
        let name = self
            .session
            .read(cx)
            .connection(self.document.doc.connection)
            .map(|connection| connection.name.to_string())
            .unwrap_or_default();
        let title = if confirm.production {
            format!("{} · {name}", t("Run on Production?"))
        } else {
            format!("{} · {name}", t("Run statements that can't be undone?"))
        };
        let detail = if confirm.production {
            t("This connection is marked Production. Check the statements before running them.")
        } else {
            t(
                "Esc cancels. Turn off \"Confirm destructive statements\" in the connection options to skip this.",
            )
        };
        let hidden = confirm.risks.len().saturating_sub(SHOWN);
        let rows = confirm.risks.iter().take(SHOWN).map(|risk| {
            h_flex()
                .w_full()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .bg(accent.opacity(0.14))
                        .text_size(rems_from_px(11.))
                        .text_color(accent)
                        .child(risk.kind),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(rems_from_px(12.))
                        .font_mono(cx)
                        .text_color(colors.text)
                        .child(preview(&risk.statement)),
                )
        });
        Some(
            v_flex()
                .id("query-confirm-run")
                .w_full()
                .flex_none()
                .px_3()
                .py_2()
                .gap_1p5()
                .bg(accent.opacity(0.06))
                .border_b_1()
                .border_color(accent.opacity(0.4))
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(
                            Icon::new(IconName::AlertTriangle)
                                .size(IconSize::Small)
                                .color(if confirm.production {
                                    Color::Danger
                                } else {
                                    Color::Warning
                                }),
                        )
                        .child(Label::new(title).size(LabelSize::Small))
                        .child(div().flex_1())
                        .child(
                            Button::new("confirm-run-cancel", t("Cancel"))
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_confirm(cx))),
                        )
                        .child(
                            Button::new("confirm-run-accept", t("Run anyway"))
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Filled)
                                .icon(IconName::Play)
                                .on_click(cx.listener(|this, _, _, cx| this.accept_confirm(cx))),
                        ),
                )
                .children(rows)
                .when(hidden > 0, |this| {
                    this.child(
                        Label::new(format!("+{hidden} {}", t("more")))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                })
                .child(
                    Label::new(detail)
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(language: QueryLanguage, sql: &str, writes: bool) -> Vec<&'static str> {
        risks(DriverKind::Postgres, language, sql, true, writes)
            .into_iter()
            .map(|risk| risk.kind)
            .collect()
    }

    #[test]
    fn flags_destructive_sql() {
        assert_eq!(
            kinds(QueryLanguage::Sql, "DELETE FROM users; SELECT 1;", false),
            vec!["DELETE without WHERE"]
        );
        assert!(kinds(QueryLanguage::Sql, "DELETE FROM users WHERE id = 1", false).is_empty());
        assert_eq!(
            kinds(QueryLanguage::Sql, "update t set note = 'where'", false),
            vec!["UPDATE without WHERE"]
        );
        assert_eq!(
            kinds(QueryLanguage::Sql, "-- cleanup\nDROP TABLE t", false),
            vec!["DROP"]
        );
        assert!(kinds(QueryLanguage::Sql, "INSERT INTO t VALUES (1)", false).is_empty());
    }

    #[test]
    fn a_backslash_before_the_closing_quote_hides_nothing() {
        assert_eq!(
            kinds(
                QueryLanguage::Sql,
                r"SELECT * FROM f WHERE dir = 'C:\tmp\'; DELETE FROM f",
                false
            ),
            vec!["DELETE without WHERE"]
        );
        assert_eq!(
            kinds(QueryLanguage::Sql, r"DELETE FROM f; SELECT 'a\\b'", false),
            vec!["DELETE without WHERE"]
        );
        assert!(kinds(QueryLanguage::Sql, r"SELECT 'C:\tmp\'; SELECT 1", true).is_empty());
        assert_eq!(
            kinds(
                QueryLanguage::Sql,
                r"SELECT E'a\'b', 'C:\'; DELETE FROM t",
                false
            ),
            vec!["DELETE without WHERE"]
        );
    }

    #[test]
    fn shows_the_statement_that_really_runs() {
        let shown = |driver, sql: &str| {
            risks(driver, QueryLanguage::Sql, sql, true, false)
                .into_iter()
                .map(|risk| risk.statement)
                .collect::<Vec<_>>()
        };
        for driver in [DriverKind::Postgres, DriverKind::Sqlite, DriverKind::DuckDb] {
            assert_eq!(
                shown(
                    driver,
                    r"SELECT 'C:\'; DELETE FROM users; --' ; DELETE FROM tmp;"
                ),
                ["DELETE FROM users;"]
            );
        }
        for sql in [
            "SELECT 1 /* /* */ ' */; DROP TABLE t; --'",
            "/* /* */ ' */ DROP TABLE t --'",
            "SELECT 1 AS é$$; DELETE FROM t; --$$",
        ] {
            assert_eq!(shown(DriverKind::DuckDb, sql).len(), 1, "{sql}");
        }
        assert_eq!(
            shown(DriverKind::MySql, r"UPDATE t SET a = 'it\'s where '").len(),
            1
        );
        assert_eq!(
            shown(
                DriverKind::MySql,
                "DELIMITER $$\nDROP TABLE t $$\nDELIMITER ;"
            ),
            ["DROP TABLE t"]
        );
        for sql in [
            "# don't run this\nDROP TABLE users;",
            "DELETE FROM t # where id = 1",
            r#"UPDATE t SET a = "\" where ""#,
            "/*!50000 DROP */ TABLE t",
            "UPDATE t SET a = 1 /*!99999 where id = 1 */",
        ] {
            assert_eq!(shown(DriverKind::MySql, sql).len(), 1, "{sql}");
        }
        assert!(shown(DriverKind::MySql, "/* DROP */ SELECT 1 # DROP").is_empty());
    }

    #[test]
    fn sql_server_batches_need_no_semicolons() {
        let found = |sql: &str, destructive: bool| {
            risks(
                DriverKind::SqlServer,
                QueryLanguage::Sql,
                sql,
                destructive,
                !destructive,
            )
            .len()
        };
        for sql in [
            "SELECT 1\nDROP TABLE t",
            "BEGIN DROP TABLE t END",
            "DELETE FROM t\nSELECT * FROM u WHERE id = 1",
            "/* /* */ -- */ DROP TABLE t",
        ] {
            assert_eq!(found(sql, true), 1, "{sql}");
        }
        for sql in [
            "UPDATE t SET a = (SELECT 1 FROM u) WHERE id = 1",
            "ALTER TABLE t ADD CONSTRAINT f FOREIGN KEY (a) REFERENCES u (b) ON DELETE CASCADE",
            "CREATE PROCEDURE p AS BEGIN DELETE FROM t END",
            "UPDATE t SET s = CASE WHEN a = 1 THEN 2 ELSE 3 END WHERE id = 1",
            "SELECT [drop], 'drop' FROM t",
        ] {
            assert_eq!(found(sql, true), 0, "{sql}");
        }
        assert_eq!(found("SELECT 1\nINSERT INTO t VALUES (1)", false), 1);
        assert_eq!(found("SELECT * FROM t WHERE a = 'insert'", false), 0);
    }

    #[test]
    fn flags_every_write_on_production() {
        assert_eq!(
            kinds(
                QueryLanguage::Sql,
                "INSERT INTO t VALUES (1); SELECT * FROM t; CREATE INDEX i ON t(a)",
                true
            ),
            vec!["Changes data", "Changes the schema"]
        );
    }

    #[test]
    fn flags_mongo_and_redis() {
        assert_eq!(
            kinds(QueryLanguage::MongoQuery, "db.users.deleteMany({ })", false),
            vec!["Deletes every document"]
        );
        assert!(
            kinds(
                QueryLanguage::MongoQuery,
                "db.users.deleteMany({ age: 3 })",
                false
            )
            .is_empty()
        );
        assert_eq!(
            kinds(QueryLanguage::RedisCommands, "GET a\nFLUSHDB", false),
            vec!["Deletes every key"]
        );
        assert_eq!(
            kinds(QueryLanguage::RedisCommands, "hset h a 1", true),
            vec!["Changes data"]
        );
    }
}
