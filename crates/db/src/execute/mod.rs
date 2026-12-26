mod collect;
pub(crate) mod statement;

use std::{pin::pin, sync::Arc, time::Instant};

use domain::DriverKind;
use futures::future::{Either, select};

use crate::{
    cancel::CancelToken,
    error::DbError,
    outcome::{ExecuteOptions, Output, StatementOutcome},
    params::Backend,
    pool::{Conn, Pool},
    result::QueryResult,
    sql::{self, Statement},
};

pub(crate) struct Context<'a> {
    pub(crate) pool: &'a Pool,
    pub(crate) driver: DriverKind,
    pub(crate) connection_read_only: bool,
    pub(crate) pooled: bool,
}

pub(crate) struct ScriptRun {
    pub(crate) outcomes: Vec<StatementOutcome>,
    pub(crate) poisoned: bool,
}

fn supports_server_cancel(driver: DriverKind) -> bool {
    matches!(
        driver,
        DriverKind::Postgres | DriverKind::MySql | DriverKind::MariaDb
    )
}

fn interrupt(pool: &Pool, id: i64) {
    let pool = pool.clone();
    tokio::spawn(async move {
        match pool {
            Pool::Postgres(pool) => {
                let _ = sqlx::query("SELECT pg_cancel_backend($1)")
                    .bind(i32::try_from(id).unwrap_or_default())
                    .execute(&pool)
                    .await;
            }
            Pool::MySql(pool) => {
                let _ = sqlx::query(sqlx::AssertSqlSafe(format!("KILL QUERY {id}")))
                    .execute(&pool)
                    .await;
            }
            Pool::Sqlite(_) => {}
        }
    });
}

async fn prepare_database(
    conn: &mut Conn,
    backend: Backend,
    database: Option<&str>,
) -> Result<(), DbError> {
    let Some(requested) = database.map(str::trim).filter(|name| !name.is_empty()) else {
        return Ok(());
    };
    match backend {
        Backend::MySql => statement::use_database(conn, requested)
            .await
            .map_err(DbError::metadata),
        Backend::Postgres => {
            let connected = statement::current_database(conn)
                .await
                .map_err(DbError::metadata)?
                .unwrap_or_default();
            if connected == requested {
                Ok(())
            } else {
                Err(DbError::WrongDatabase {
                    connected,
                    requested: requested.to_owned(),
                })
            }
        }
        Backend::Sqlite => Ok(()),
    }
}

fn read_only_violation(text: &str) -> Option<DbError> {
    if let Some(term) = sql::read_only_blocked_term(text) {
        Some(DbError::ReadOnlyBlocked { term })
    } else if !sql::returns_rows(text) {
        Some(DbError::ReadOnlyStatement)
    } else {
        None
    }
}

fn failed(statement: &Statement<'_>, error: DbError) -> StatementOutcome {
    StatementOutcome {
        statement: statement.text.into(),
        span: statement.span.clone(),
        elapsed: Default::default(),
        output: Err(error),
        notices: Vec::new(),
    }
}

const SQLITE_SCHEMA_REFRESH: &str = "SELECT 1 FROM sqlite_master LIMIT 1";

fn starts_with_alter(text: &str) -> bool {
    text.trim_start()
        .get(..5)
        .is_some_and(|word| word.eq_ignore_ascii_case("alter"))
}

pub(crate) async fn run_script(
    conn: &mut Conn,
    context: &Context<'_>,
    script: &str,
    options: &ExecuteOptions,
    cancel: &CancelToken,
) -> Result<ScriptRun, DbError> {
    let statements = if options.single_statement {
        let text = script.trim();
        if text.is_empty() {
            Vec::new()
        } else {
            vec![sql::Statement {
                text: script,
                span: 0..script.len(),
            }]
        }
    } else {
        sql::split_statements_for(context.driver, script)
    };
    if statements.is_empty() {
        return Err(DbError::EmptyQuery);
    }
    let backend = context.pool.backend();
    let read_only = options.read_only || context.connection_read_only;
    prepare_database(conn, backend, options.database.as_deref()).await?;
    let server_id = if supports_server_cancel(context.driver) {
        statement::backend_id(conn).await
    } else {
        None
    };

    let mut run = ScriptRun {
        outcomes: Vec::with_capacity(statements.len()),
        poisoned: false,
    };
    let count = statements.len();
    for (index, current) in statements.iter().enumerate() {
        if cancel.is_cancelled() {
            run.outcomes.push(failed(current, DbError::Cancelled));
            break;
        }
        if read_only && let Some(error) = read_only_violation(current.text) {
            run.outcomes.push(failed(current, error));
            if options.continue_on_error {
                continue;
            }
            break;
        }
        let text = current.executable();
        if backend == Backend::Sqlite && starts_with_alter(text) {
            let _ = statement::simple(conn, SQLITE_SCHEMA_REFRESH).await;
        }
        if read_only
            && let Err(error) = statement::simple(conn, statement::begin_read_only(backend)).await
        {
            run.outcomes.push(failed(
                current,
                DbError::query(error, text, current.span.start),
            ));
            break;
        }
        let started = Instant::now();
        let finished = {
            let running = statement::run(conn, text, options.row_limit, !read_only);
            match select(pin!(running), pin!(cancel.cancelled())).await {
                Either::Left((result, _)) => Some(result),
                Either::Right(_) => None,
            }
        };
        let elapsed = started.elapsed();
        let Some(result) = finished else {
            if let Some(id) = server_id {
                interrupt(context.pool, id);
            }
            run.poisoned = true;
            run.outcomes.push(StatementOutcome {
                elapsed,
                ..failed(current, DbError::Cancelled)
            });
            break;
        };
        let collected = match result {
            Ok(collected) => collected,
            Err(error) => {
                if read_only {
                    let _ = statement::simple(conn, statement::end_read_only(backend)).await;
                }
                run.outcomes.push(StatementOutcome {
                    elapsed,
                    ..failed(current, DbError::query(error, text, current.span.start))
                });
                if options.continue_on_error {
                    continue;
                }
                break;
            }
        };

        let abandon = collected.truncated
            && context.pooled
            && backend != Backend::Sqlite
            && index + 1 == count;
        let returns_rows = sql::returns_rows(text);
        let columns = match collected.columns {
            Some(columns) => Some(columns),
            None if returns_rows => statement::prepared_columns(conn, text).await,
            None => None,
        };
        let notices = if options.collect_warnings && backend == Backend::MySql && !abandon {
            statement::mysql_warnings(conn).await
        } else {
            Vec::new()
        };
        if read_only && !abandon {
            let _ = statement::simple(conn, statement::end_read_only(backend)).await;
        }
        run.poisoned |= abandon;

        let statement_text: Arc<str> = current.text.into();
        let output = match columns {
            Some(columns) => Output::Rows(Arc::new(QueryResult::new(
                statement_text.clone(),
                columns,
                collected.rows,
                elapsed,
                collected.truncated,
            ))),
            None => Output::Affected(collected.affected),
        };
        run.outcomes.push(StatementOutcome {
            statement: statement_text,
            span: current.span.clone(),
            elapsed,
            output: Ok(output),
            notices,
        });
    }
    Ok(run)
}
