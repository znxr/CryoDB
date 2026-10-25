use std::time::Duration;

use sqlx::{MySql, MySqlPool, PgPool, Postgres, Sqlite, SqlitePool, pool::PoolConnection};

use crate::{error::DbError, params::Backend};

const CLOSE_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub(crate) enum Pool {
    MySql(MySqlPool),
    Postgres(PgPool),
    Sqlite(SqlitePool),
}

pub(crate) enum Conn {
    MySql(PoolConnection<MySql>),
    Postgres(PoolConnection<Postgres>),
    Sqlite(PoolConnection<Sqlite>),
}

impl Pool {
    pub(crate) fn backend(&self) -> Backend {
        match self {
            Self::MySql(_) => Backend::MySql,
            Self::Postgres(_) => Backend::Postgres,
            Self::Sqlite(_) => Backend::Sqlite,
        }
    }

    pub(crate) async fn acquire(&self) -> Result<Conn, DbError> {
        let acquired = match self {
            Self::MySql(pool) => pool.acquire().await.map(Conn::MySql),
            Self::Postgres(pool) => pool.acquire().await.map(Conn::Postgres),
            Self::Sqlite(pool) => pool.acquire().await.map(Conn::Sqlite),
        };
        acquired.map_err(DbError::metadata)
    }

    pub(crate) async fn close(&self) {
        let closing = async {
            match self {
                Self::MySql(pool) => pool.close().await,
                Self::Postgres(pool) => pool.close().await,
                Self::Sqlite(pool) => pool.close().await,
            }
        };
        let _ = tokio::time::timeout(CLOSE_GRACE, closing).await;
    }

    pub(crate) fn is_closed(&self) -> bool {
        match self {
            Self::MySql(pool) => pool.is_closed(),
            Self::Postgres(pool) => pool.is_closed(),
            Self::Sqlite(pool) => pool.is_closed(),
        }
    }
}

impl Conn {
    pub(crate) fn discard(&mut self) {
        match self {
            Self::MySql(conn) => conn.close_on_drop(),
            Self::Postgres(conn) => conn.close_on_drop(),
            Self::Sqlite(conn) => conn.close_on_drop(),
        }
    }
}

pub(crate) struct Lease {
    conn: Option<Conn>,
}

impl Lease {
    pub(crate) fn new(conn: Conn) -> Self {
        Self { conn: Some(conn) }
    }

    pub(crate) fn conn(&mut self) -> &mut Conn {
        self.conn
            .as_mut()
            .expect("a lease holds its connection until it is settled")
    }

    pub(crate) fn finish(mut self, discard: bool) {
        if let Some(mut conn) = self.conn.take()
            && discard
        {
            conn.discard();
        }
    }

    pub(crate) fn keep(mut self) -> Option<Conn> {
        self.conn.take()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.as_mut() {
            conn.discard();
        }
    }
}
