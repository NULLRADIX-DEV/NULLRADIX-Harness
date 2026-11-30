//! Stop signals for the whole life of the daemon, across the rounds a restore starts.

use std::thread;

use anyhow::Context;
use nullradix_app::backups::BackupService;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// A stop asked by a signal; it outlives every round of serving and its runtime.
#[derive(Clone)]
pub(crate) struct Stop(watch::Receiver<bool>);

impl Stop {
    pub(crate) fn channel() -> (watch::Sender<bool>, Self) {
        let (asked, stop) = watch::channel(false);
        (asked, Self(stop))
    }

    pub(crate) fn asked(&self) -> bool {
        *self.0.borrow()
    }

    /// Resolves once a stop is asked.
    async fn wait(mut self) {
        // the listener sends for the whole process; without it no stop can come any more
        if self.0.wait_for(|asked| *asked).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Listens for stop signals on a thread of its own, before any round installs a handler.
pub(crate) fn listen() -> anyhow::Result<Stop> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the signal runtime")?;
    let (asked, stop) = Stop::channel();
    thread::Builder::new()
        .name(String::from("nullradix-signals"))
        .spawn(move || {
            runtime.block_on(async move {
                loop {
                    shutdown_signal().await;
                    asked.send_replace(true);
                }
            });
        })
        .context("cannot start the signal thread")?;
    Ok(stop)
}

/// Ends a round once a stop is asked: a waiting restore is dropped and recorded first.
pub(crate) async fn stop_round(stop: Stop, backups: &BackupService, shutdown: &CancellationToken) {
    stop.wait().await;
    if let Err(error) = backups.stop_restores().await {
        tracing::warn!(%error, "cannot record the restore the stop dropped");
    }
    shutdown.cancel();
}

async fn shutdown_signal() {
    let interrupt = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "cannot listen for ctrl-c");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(windows)]
    let terminate = async {
        use tokio::signal::windows::{ctrl_close, ctrl_logoff, ctrl_shutdown};
        // the daemon's hidden console gets logoff at sign-out and restart, not shutdown
        match (ctrl_close(), ctrl_shutdown(), ctrl_logoff()) {
            (Ok(mut close), Ok(mut shutdown), Ok(mut logoff)) => {
                tokio::select! {
                    _ = close.recv() => {},
                    _ = shutdown.recv() => {},
                    _ = logoff.recv() => {},
                }
            }
            (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
                tracing::error!(%error, "cannot listen for console close events");
                std::future::pending::<()>().await;
            }
        }
    };

    tokio::select! {
        () = interrupt => {},
        () = terminate => {},
    }
    tracing::info!("shutdown requested");
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_stop_asked_between_rounds_reaches_the_next_runtime() {
        let (asked, stop) = Stop::channel();
        assert!(!stop.asked());
        // the first round ends; the signal comes while no round runs
        thread::spawn(move || asked.send_replace(true))
            .join()
            .unwrap();
        assert!(stop.asked());
        let round = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        round.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), stop.wait())
                .await
                .unwrap();
        });
    }

    #[tokio::test]
    async fn a_waiting_round_wakes_when_the_signal_thread_asks() {
        let (asked, stop) = Stop::channel();
        let waiting = tokio::spawn(stop.clone().wait());
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        asked.send_replace(true);
        tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .unwrap()
            .unwrap();
        drop(asked);
    }
}
