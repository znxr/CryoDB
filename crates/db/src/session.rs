use std::{fmt, sync::Arc};

use tokio::sync::Mutex;

use crate::{
    cancel::CancelToken,
    client::{Client, Engine},
    error::DbError,
    execute, native,
    outcome::{ExecuteOptions, StatementOutcome},
    pool::{Conn, Lease},
};

enum Slot {
    Sql(Option<Conn>),
    Native(Option<native::Conn>),
}

struct Inner {
    client: Client,
    conn: Mutex<Slot>,
}

#[derive(Clone)]
pub struct Session(Arc<Inner>);

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("client", &self.0.client)
            .finish()
    }
}

impl Session {
    pub(crate) fn new(client: Client, conn: Conn) -> Self {
        Self(Arc::new(Inner {
            client,
            conn: Mutex::new(Slot::Sql(Some(conn))),
        }))
    }

    pub(crate) fn native(client: Client, conn: native::Conn) -> Self {
        Self(Arc::new(Inner {
            client,
            conn: Mutex::new(Slot::Native(Some(conn))),
        }))
    }

    pub fn client(&self) -> &Client {
        &self.0.client
    }

    pub async fn execute(
        &self,
        sql: &str,
        options: ExecuteOptions,
        cancel: CancelToken,
    ) -> Result<Vec<StatementOutcome>, DbError> {
        let mut slot = self.0.conn.lock().await;
        let engine = self.0.client.engine();
        match (&mut *slot, engine) {
            (Slot::Sql(stored), Engine::Sql(pool)) => {
                let conn = match stored.take() {
                    Some(conn) => conn,
                    None => pool.acquire().await?,
                };
                let mut lease = Lease::new(conn);
                let context = self.0.client.context(pool, false);
                let run = execute::run_script(lease.conn(), &context, sql, &options, &cancel).await;
                let broken = match &run {
                    Ok(run) => run.poisoned,
                    Err(error) => matches!(error, DbError::Closed),
                };
                if broken {
                    lease.finish(true);
                } else {
                    *stored = lease.keep();
                }
                run.map(|run| run.outcomes)
            }
            (Slot::Native(stored), Engine::Native(driver)) => {
                let mut conn = match stored.take() {
                    Some(conn) => conn,
                    None => driver.session().await?,
                };
                let run = self
                    .0
                    .client
                    .native_execute(Some(&mut conn), sql, options, &cancel)
                    .await;
                let broken = match &run {
                    Ok(run) => run.poisoned,
                    Err(error) => matches!(error, DbError::Closed),
                };
                if !broken {
                    *stored = Some(conn);
                }
                run.map(|run| run.outcomes)
            }
            _ => Err(DbError::Closed),
        }
    }

    pub async fn is_attached(&self) -> bool {
        match &*self.0.conn.lock().await {
            Slot::Sql(stored) => stored.is_some(),
            Slot::Native(stored) => stored.is_some(),
        }
    }

    pub async fn reset(&self) {
        match &mut *self.0.conn.lock().await {
            Slot::Sql(stored) => {
                if let Some(mut conn) = stored.take() {
                    conn.discard();
                }
            }
            Slot::Native(stored) => {
                stored.take();
            }
        }
    }
}
