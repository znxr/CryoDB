use std::{
    future::Future,
    ops::{Deref, DerefMut},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::sync::{Semaphore, SemaphorePermit};

use crate::error::DbError;

const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) struct Pool<C> {
    idle: Mutex<Vec<(C, Instant)>>,
    permits: Semaphore,
    closed: AtomicBool,
}

impl<C> Pool<C> {
    pub(crate) fn new(size: usize) -> Self {
        Self {
            idle: Mutex::new(Vec::new()),
            permits: Semaphore::new(size.max(1)),
            closed: AtomicBool::new(false),
        }
    }

    pub(crate) fn seed(&self, conn: C) {
        self.lock().push((conn, Instant::now()));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(C, Instant)>> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) async fn acquire<F, Fut>(&self, connect: F) -> Result<Lease<'_, C>, DbError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<C, DbError>>,
    {
        if self.is_closed() {
            return Err(DbError::Closed);
        }
        let permit = self.permits.acquire().await.map_err(|_| DbError::Closed)?;
        let reused = {
            let mut idle = self.lock();
            idle.retain(|(_, since)| since.elapsed() < IDLE_TIMEOUT);
            idle.pop().map(|(conn, _)| conn)
        };
        let conn = match reused {
            Some(conn) => conn,
            None => connect().await?,
        };
        Ok(Lease {
            pool: self,
            conn: Some(conn),
            _permit: permit,
        })
    }

    pub(crate) fn take_idle(&self) -> Vec<C> {
        self.lock().drain(..).map(|(conn, _)| conn).collect()
    }

    pub(crate) fn close(&self) -> Vec<C> {
        self.closed.store(true, Ordering::SeqCst);
        self.permits.close();
        self.take_idle()
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

pub(crate) struct Lease<'a, C> {
    pool: &'a Pool<C>,
    conn: Option<C>,
    _permit: SemaphorePermit<'a>,
}

impl<C> Lease<'_, C> {
    pub(crate) fn release(mut self) {
        if let Some(conn) = self.conn.take()
            && !self.pool.is_closed()
        {
            self.pool.lock().push((conn, Instant::now()));
        }
    }

    pub(crate) fn settle(self, discard: bool) {
        if discard {
            drop(self);
        } else {
            self.release();
        }
    }
}

impl<C> Deref for Lease<'_, C> {
    type Target = C;

    fn deref(&self) -> &C {
        self.conn
            .as_ref()
            .expect("a lease holds its connection until it is settled")
    }
}

impl<C> DerefMut for Lease<'_, C> {
    fn deref_mut(&mut self) -> &mut C {
        self.conn
            .as_mut()
            .expect("a lease holds its connection until it is settled")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_connections_are_reused_and_dropped_ones_are_not() {
        runtime::block_on(async {
            let pool: Pool<u32> = Pool::new(2);
            let lease = pool.acquire(async || Ok(1)).await.expect("first");
            lease.release();
            let lease = pool.acquire(async || Ok(2)).await.expect("reuse");
            assert_eq!(*lease, 1);
            drop(lease);
            let lease = pool.acquire(async || Ok(3)).await.expect("fresh");
            assert_eq!(*lease, 3);
            lease.release();
            assert_eq!(pool.close(), vec![3]);
            assert!(pool.acquire(async || Ok(4)).await.is_err());
        });
    }
}
