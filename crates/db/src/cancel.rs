use std::{
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use tokio::sync::Notify;

#[derive(Default, Debug)]
struct Inner {
    cancelled: AtomicBool,
    notify: Notify,
}

#[derive(Clone, Default, Debug)]
pub struct CancelToken(Arc<Inner>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        self.0.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        loop {
            let mut notified = pin!(self.0.notify.notified());
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn waiting_tasks_wake_up_on_cancel() {
        runtime::block_on(async {
            let token = CancelToken::new();
            let waiter = token.clone();
            let task = tokio::spawn(async move { waiter.cancelled().await });
            tokio::time::sleep(Duration::from_millis(10)).await;
            assert!(!task.is_finished());
            token.cancel();
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .expect("waiter wakes")
                .expect("task joins");
            assert!(token.is_cancelled());
        });
    }

    #[test]
    fn an_already_cancelled_token_resolves_immediately() {
        runtime::block_on(async {
            let token = CancelToken::new();
            token.cancel();
            tokio::time::timeout(Duration::from_millis(50), token.cancelled())
                .await
                .expect("resolves at once");
        });
    }
}
