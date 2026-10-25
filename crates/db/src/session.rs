use std::{fmt, sync::Arc};

use tokio::sync::Mutex;

use crate::{
    cancel::CancelToken,
    client::Client,
    error::DbError,
    execute,
    outcome::{ExecuteOptions, StatementOutcome},
    pool::{Conn, Lease},
};

struct Inner {
    client: Client,
    conn: Mutex<Option<Conn>>,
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
            conn: Mutex::new(Some(conn)),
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
        let conn = match slot.take() {
            Some(conn) => conn,
            None => self.0.client.pool().acquire().await?,
        };
        let mut lease = Lease::new(conn);
        let context = self.0.client.context(false);
        let run = execute::run_script(lease.conn(), &context, sql, &options, &cancel).await;
        let broken = match &run {
            Ok(run) => run.poisoned,
            Err(error) => matches!(error, DbError::Closed),
        };
        if broken {
            lease.finish(true);
        } else {
            *slot = lease.keep();
        }
        run.map(|run| run.outcomes)
    }

    pub async fn reset(&self) {
        if let Some(mut conn) = self.0.conn.lock().await.take() {
            conn.discard();
        }
    }
}
