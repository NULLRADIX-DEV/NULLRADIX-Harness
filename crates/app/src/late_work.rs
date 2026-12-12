//! Waits a limited time for work that is allowed to finish late instead of cancelling it.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;

/// Why a piece of work gave no answer in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Late {
    /// All slots were taken by work still running, so nothing was started.
    Busy,
    /// The work is still running; it finishes on its own and its answer is dropped.
    Slow,
    /// The work panicked.
    Failed,
}

/// Runs work on its own task: dropped mid-query, a store future takes its connection with it.
#[derive(Debug, Clone)]
pub(crate) struct LateWork {
    slots: Arc<Semaphore>,
}

impl LateWork {
    /// At most `slots` pieces of work run at once, late ones included.
    pub(crate) fn new(slots: usize) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(slots)),
        }
    }

    /// The answer of `work`, or why there is none within `wait`.
    pub(crate) async fn within<T, F>(&self, wait: Duration, work: F) -> Result<T, Late>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let slot = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Late::Busy)?;
        let task = tokio::spawn(async move {
            let answer = work.await;
            drop(slot);
            answer
        });
        match tokio::time::timeout(wait, task).await {
            Ok(Ok(answer)) => Ok(answer),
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

    #[tokio::test]
    async fn work_that_panics_is_reported_not_propagated() {
        let late = LateWork::new(1);
        let answer = late
            .within(NEVER, async { std::panic::panic_any("boom") })
            .await;
        assert_eq!(answer, Err::<(), _>(Late::Failed));
    }
}
