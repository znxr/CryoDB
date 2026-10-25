use futures::TryStreamExt;
use sqlx::{
    AssertSqlSafe, Column, Executor, Row, SqlSafeStr, Statement, TypeInfo,
    mysql::MySqlDatabaseError,
};

use super::collect::{Collected, SqliteLayout, collect};
use crate::{
    decode,
    outcome::{Notice, NoticeLevel},
    params::Backend,
    pool::Conn,
    result::ColumnInfo,
    sql::quote,
    types,
};

const MYSQL_UNSUPPORTED_IN_PREPARED: u16 = 1295;

fn owned(sql: &str) -> AssertSqlSafe<String> {
    AssertSqlSafe(sql.to_owned())
}

fn unsupported_in_prepared(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|error| error.try_downcast_ref::<MySqlDatabaseError>())
        .is_some_and(|error| error.number() == MYSQL_UNSUPPORTED_IN_PREPARED)
}

pub(crate) async fn run(
    conn: &mut Conn,
    sql: &str,
    limit: Option<usize>,
    allow_text_protocol: bool,
) -> Result<Collected, sqlx::Error> {
    match conn {
        Conn::Postgres(conn) => {
            let query = sqlx::query(owned(sql)).persistent(false);
            collect::<_, _, decode::postgres::Layout, _>(
                (&mut **conn).fetch_many(query),
                limit,
                |result| result.rows_affected(),
            )
            .await
        }
        Conn::MySql(conn) => {
            let query = sqlx::query(owned(sql)).persistent(false);
            let prepared = collect::<_, _, decode::mysql::Layout, _>(
                (&mut **conn).fetch_many(query),
                limit,
                |result| result.rows_affected(),
            )
            .await;
            match prepared {
                Err(error) if allow_text_protocol && unsupported_in_prepared(&error) => {
                    collect::<_, _, decode::mysql::Layout, _>(
                        (&mut **conn).fetch_many(sqlx::raw_sql(owned(sql))),
                        limit,
                        |result| result.rows_affected(),
                    )
                    .await
                }
                other => other,
            }
        }
        Conn::Sqlite(conn) => {
            let query = sqlx::query(owned(sql)).persistent(false);
            collect::<_, _, SqliteLayout, _>((&mut **conn).fetch_many(query), limit, |result| {
                result.rows_affected()
            })
            .await
        }
    }
}

fn infos<C: Column>(backend: Backend, columns: &[C]) -> Vec<ColumnInfo> {
    columns
        .iter()
        .map(|column| {
            let source = column.type_info().name();
            ColumnInfo {
                name: column.name().into(),
                ty: types::column_type(backend, source),
                source_type: source.into(),
            }
        })
        .collect()
}

pub(crate) async fn prepared_columns(conn: &mut Conn, sql: &str) -> Option<Vec<ColumnInfo>> {
    let sql = owned(sql).into_sql_str();
    match conn {
        Conn::Postgres(conn) => {
            let statement = (&mut **conn).prepare(sql).await.ok()?;
            Some(infos(Backend::Postgres, statement.columns()))
        }
        Conn::MySql(conn) => {
            let statement = (&mut **conn).prepare(sql).await.ok()?;
            Some(infos(Backend::MySql, statement.columns()))
        }
        Conn::Sqlite(conn) => {
            let statement = (&mut **conn).prepare(sql).await.ok()?;
            Some(infos(Backend::Sqlite, statement.columns()))
        }
    }
}

pub(crate) async fn simple(conn: &mut Conn, sql: &str) -> Result<(), sqlx::Error> {
    let sql = owned(sql);
    match conn {
        Conn::Postgres(conn) => (&mut **conn).execute(sql).await.map(drop),
        Conn::MySql(conn) => (&mut **conn).execute(sql).await.map(drop),
        Conn::Sqlite(conn) => (&mut **conn).execute(sql).await.map(drop),
    }
}

pub(crate) fn begin_read_only(backend: Backend) -> &'static str {
    match backend {
        Backend::Postgres => "BEGIN READ ONLY",
        Backend::MySql => "START TRANSACTION READ ONLY",
        Backend::Sqlite => "PRAGMA query_only = ON",
    }
}

pub(crate) fn end_read_only(backend: Backend) -> &'static str {
    match backend {
        Backend::Postgres | Backend::MySql => "ROLLBACK",
        Backend::Sqlite => "PRAGMA query_only = OFF",
    }
}

pub(crate) async fn use_database(conn: &mut Conn, database: &str) -> Result<(), sqlx::Error> {
    simple(
        conn,
        &format!("USE {}", quote::identifier(Backend::MySql, database)),
    )
    .await
}

pub(crate) async fn current_database(conn: &mut Conn) -> Result<Option<String>, sqlx::Error> {
    match conn {
        Conn::Postgres(conn) => sqlx::query_scalar("SELECT current_database()")
            .fetch_one(&mut **conn)
            .await
            .map(Some),
        Conn::MySql(conn) => {
            sqlx::query_scalar("SELECT DATABASE()")
                .fetch_one(&mut **conn)
                .await
        }
        Conn::Sqlite(_) => Ok(Some(String::from("main"))),
    }
}

pub(crate) async fn backend_id(conn: &mut Conn) -> Option<i64> {
    match conn {
        Conn::Postgres(conn) => sqlx::query_scalar::<_, i32>("SELECT pg_backend_pid()")
            .fetch_one(&mut **conn)
            .await
            .ok()
            .map(i64::from),
        Conn::MySql(conn) => sqlx::query_scalar::<_, u64>("SELECT CONNECTION_ID()")
            .fetch_one(&mut **conn)
            .await
            .ok()
            .and_then(|id| i64::try_from(id).ok()),
        Conn::Sqlite(_) => None,
    }
}

pub(crate) async fn mysql_warnings(conn: &mut Conn) -> Vec<Notice> {
    let Conn::MySql(conn) = conn else {
        return Vec::new();
    };
    let Ok(rows) = (&mut **conn)
        .fetch("SHOW WARNINGS")
        .try_collect::<Vec<_>>()
        .await
    else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let level: String = row.try_get(0).ok()?;
            let code: Option<u32> = row.try_get(1).ok();
            let message: String = row.try_get(2).ok()?;
            Some(Notice {
                level: NoticeLevel::parse(&level),
                code: code.map(|code| code.to_string().into()),
                message: message.into(),
            })
        })
        .collect()
}
