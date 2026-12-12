//! Waits a limited time for store work that may finish late; never for git or a hung share.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;

/// How long late work may run before it is dropped and its slot freed.
const HARD_LIMIT: Duration = Duration::from_secs(30);

/// Why a piece of work gave no answer in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Late {
    /// All slots were taken by work still running, so nothing was started.
    Busy,
    /// The work is still running; it finishes on its own and its answer is dropped.
    Slow,
    /// The work ran into the hard limit and was dropped.
    Aborted,
    /// The work panicked.
    Failed,
}

/// Runs store work on its own task, so a late wait never drops a query and its connection.
#[derive(Debug, Clone)]
pub(crate) struct LateWork {
    slots: Arc<Semaphore>,
    size: usize,
    limit: Duration,
}

impl LateWork {
    /// At most `slots` pieces of work run at once, late ones included.
    pub(crate) fn new(slots: usize) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(slots)),
            size: slots,
            limit: HARD_LIMIT,
        }
    }

    #[cfg(test)]
    fn with_limit(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self
    }

    /// The answer of `work`, or why there is none within `wait`.
    pub(crate) async fn within<T, F>(&self, wait: Duration, work: F) -> Result<T, Late>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let slot = self.slots.clone().try_acquire_owned().map_err(|_| {
            tracing::warn!(
                slots = self.size,
                "all slots hold late work, so this is left out"
            );
            Late::Busy
        })?;
        let limit = self.limit;
        let task = tokio::spawn(async move {
            let answer = tokio::time::timeout(limit, work).await;
            drop(slot);
            if answer.is_err() {
                tracing::warn!(?limit, "late work hit its hard limit and was dropped");
            }
            answer
        });
        match tokio::time::timeout(wait, task).await {
            Ok(Ok(Ok(answer))) => Ok(answer),
            Ok(Ok(Err(_))) => Err(Late::Aborted),
            Ok(Err(_)) => Err(Late::Failed),
            Err(_) => Err(Late::Slow),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use tokio::sync::oneshot;

    use super::*;

    const NEVER: Duration = Duration::from_secs(3600);

    #[tokio::test]
    async fn work_that_is_in_time_gives_its_answer() {
        let late = LateWork::new(1);
        assert_eq!(late.within(NEVER, async { 7 }).await, Ok(7));
    }

    #[tokio::test]
    async fn work_that_is_late_runs_to_its_end_instead_of_being_dropped() {
        let late = LateWork::new(1);
        let (open, gate) = oneshot::channel::<()>();
        let (done, finished) = oneshot::channel::<()>();
        let reached = Arc::new(AtomicBool::new(false));
        let seen = reached.clone();
        let slow = late.within(Duration::ZERO, async move {
            gate.await.unwrap();
            seen.store(true, Ordering::SeqCst);
            done.send(()).unwrap();
        });
        assert_eq!(slow.await, Err(Late::Slow));
        assert!(!reached.load(Ordering::SeqCst));
        open.send(()).unwrap();
        finished.await.unwrap();
        assert!(reached.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn late_work_holds_its_slot_until_it_ends_and_no_further_work_piles_up() {
        let late = LateWork::new(1);
        let (open, gate) = oneshot::channel::<()>();
        let slow = late.within(Duration::ZERO, async move {
            gate.await.unwrap();
        });
        assert_eq!(slow.await, Err(Late::Slow));
        // the slot is taken, so this work is not even started
        let started = Arc::new(AtomicBool::new(false));
        let flag = started.clone();
        let refused = late
            .within(NEVER, async move { flag.store(true, Ordering::SeqCst) })
            .await;
        assert_eq!(refused, Err(Late::Busy));
        assert!(!started.load(Ordering::SeqCst));
        open.send(()).unwrap();
        // the slot is free again once the late work ended
        let mut answer = Err(Late::Busy);
        for _ in 0..1000 {
            answer = late.within(NEVER, async { 1 }).await;
            if answer.is_ok() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(answer, Ok(1));
    }

    /// Tells when it is dropped.
    struct Dropped(Option<oneshot::Sender<()>>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            if let Some(sender) = self.0.take() {
                let _ = sender.send(());
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_hard_limit_drops_work_that_never_ends_and_frees_its_slot() {
        let late = LateWork::new(1).with_limit(Duration::from_secs(30));
        let (dropped, gone) = oneshot::channel();
        let hung = late.within(Duration::ZERO, async move {
            let _guard = Dropped(Some(dropped));
            std::future::pending::<()>().await;
        });
        assert_eq!(hung.await, Err(Late::Slow));
        // the paused clock jumps to the limit once nothing else can run
        gone.await.unwrap();
        let mut answer = Err(Late::Busy);
        for _ in 0..1000 {
            answer = late.within(NEVER, async { 1 }).await;
            if answer.is_ok() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(answer, Ok(1));
    }

    #[tokio::test(start_paused = true)]
    async fn the_hard_limit_also_ends_the_wait_of_a_caller_that_waits_longer() {
        let late = LateWork::new(1).with_limit(Duration::from_secs(30));
        let hung = late.within(NEVER, std::future::pending::<()>()).await;
        assert_eq!(hung, Err(Late::Aborted));
    }

    #[tokio::test]
    async fn work_that_panics_is_reported_not_propagated() {
        let late = LateWork::new(1);
        let answer = late
            .within(NEVER, async { std::panic::panic_any("boom") })
            .await;
        assert_eq!(answer, Err::<(), _>(Late::Failed));
    }
}
