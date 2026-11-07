use std::{future::Future, pin::pin, sync::LazyLock};

use futures::{
    channel::oneshot,
    future::{Either, select},
};
use tokio::{
    runtime::{Builder, Handle, Runtime},
    task::JoinHandle,
};

const WORKER_THREADS: usize = 2;
const THREAD_NAME: &str = "cryo-io";

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .thread_name(THREAD_NAME)
        .enable_all()
        .build()
        .expect("the cryo-io tokio runtime must start")
});

pub fn handle() -> &'static Handle {
    RUNTIME.handle()
}

pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    handle().spawn(future)
}

pub fn spawn_result<T, F>(future: F) -> oneshot::Receiver<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let (mut sender, receiver) = oneshot::channel();
    handle().spawn(async move {
        let outcome = match select(pin!(future), sender.cancellation()).await {
            Either::Left((value, _)) => Some(value),
            Either::Right(_) => None,
        };
        if let Some(value) = outcome {
            let _ = sender.send(value);
        }
    });
    receiver
}

pub async fn sleep(duration: std::time::Duration) {
    tokio::time::sleep(duration).await;
}

pub fn block_on<F: Future>(future: F) -> F::Output {
    handle().block_on(future)
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    use super::*;

    #[test]
    fn workers_carry_the_cryo_io_name() {
        let name = block_on(spawn(async {
            std::thread::current().name().map(str::to_owned)
        }))
        .expect("task completes");
        assert_eq!(name.as_deref(), Some(THREAD_NAME));
    }

    #[test]
    fn spawn_result_delivers_the_value_to_a_foreign_executor() {
        let receiver = spawn_result(async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            40 + 2
        });
        assert_eq!(futures::executor::block_on(receiver), Ok(42));
    }

    #[test]
    fn dropping_the_receiver_stops_the_task() {
        let finished = Arc::new(AtomicBool::new(false));
        let flag = finished.clone();
        let receiver = spawn_result(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            flag.store(true, Ordering::SeqCst);
        });
        drop(receiver);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!finished.load(Ordering::SeqCst));
    }

    #[test]
    fn handle_is_shared() {
        assert!(std::ptr::eq(handle(), handle()));
    }
}
