//! The Claude plugin in every account folder: what is installed, and installing or repairing it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::task::JoinError;

use async_trait::async_trait;
use uuid::Uuid;

use crate::{AppError, ChangeOp, ChangeRecorder, ChangeSignal, Clock, Entity, ErrorKind};

/// Entity id of the plugin state in the change feed; the feed takes only UUIDs.
pub const PLUGIN_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_706c_7567_696e);

/// Where the plugin of one account stands against what this program ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountState {
    NotInstalled,
    Outdated,
    Current,
    /// The account folder cannot be used; `problem` says why.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountPlugin {
    pub name: String,
    pub folder: String,
    pub installed_version: Option<String>,
    pub state: AccountState,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginStatus {
    /// Version of this program.
    pub daemon_version: String,
    /// Version of the plugin laid out for Claude; none before the first install.
    pub staged_version: Option<String>,
    pub accounts: Vec<AccountPlugin>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOutcome {
    Installed,
    Updated,
    UpToDate,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountInstall {
    pub name: String,
    pub folder: String,
    pub outcome: InstallOutcome,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginInstall {
    pub version: String,
    pub accounts: Vec<AccountInstall>,
}

/// Why the plugin could not be looked at or installed at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginError {
    /// There is no `claude` command.
    NoClaude(String),
    /// `claude` is there but did not answer a plain question.
    ClaudeFailed(String),
    Failed(String),
}

/// The plugin files and the Claude Code installs of this host.
#[async_trait]
pub trait PluginInstaller: Send + Sync {
    /// Reads what is installed; touches nothing.
    async fn status(&self) -> Result<PluginStatus, PluginError>;
    /// Stages the plugin and installs or updates it in every account folder.
    async fn install(&self) -> Result<PluginInstall, PluginError>;
}

/// For hosts without plugin files, such as tests of other features.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoPlugin;

#[async_trait]
impl PluginInstaller for NoPlugin {
    async fn status(&self) -> Result<PluginStatus, PluginError> {
        Err(PluginError::Failed(String::from("this host has no plugin")))
    }

    async fn install(&self) -> Result<PluginInstall, PluginError> {
        Err(PluginError::Failed(String::from("this host has no plugin")))
    }
}

pub struct PluginService {
    installer: Arc<dyn PluginInstaller>,
    recorder: Arc<dyn ChangeRecorder>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
    running: Arc<AtomicBool>,
}

impl std::fmt::Debug for PluginService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginService").finish_non_exhaustive()
    }
}

/// Lets the next install start when an install ends, however it ends.
struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn refused(error: PluginError, code: &'static str, what: &str) -> AppError {
    match error {
        PluginError::NoClaude(text) => AppError::unavailable(
            "claude-not-found",
            format!("Claude Code (the command `claude`) was not found: {text}"),
        ),
        PluginError::ClaudeFailed(text) => AppError::unavailable(
            "claude-failed",
            format!("Claude Code did not answer `claude --version`: {text}"),
        ),
        PluginError::Failed(text) => {
            AppError::new(ErrorKind::Internal, code, format!("cannot {what}: {text}"))
        }
    }
}

fn stopped(error: &JoinError) -> AppError {
    AppError::new(
        ErrorKind::Internal,
        "plugin-install-failed",
        format!("the install stopped unexpectedly: {error}"),
    )
}

impl PluginService {
    #[must_use]
    pub fn new(
        installer: Arc<dyn PluginInstaller>,
        recorder: Arc<dyn ChangeRecorder>,
        clock: Arc<dyn Clock>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            installer,
            recorder,
            clock,
            signal,
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub async fn status(&self) -> Result<PluginStatus, AppError> {
        self.installer
            .status()
            .await
            .map_err(|error| refused(error, "plugin-status-failed", "read the plugin state"))
    }

    /// One install at a time, in its own task so a dropped request leaves it intact.
    pub async fn install(&self) -> Result<PluginInstall, AppError> {
        if self
            .running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(AppError::conflict(
                "plugin-install-running",
                "the plugin is being installed right now",
            ));
        }
        let running = Running(self.running.clone());
        let installer = self.installer.clone();
        let recorder = self.recorder.clone();
        let clock = self.clock.clone();
        let signal = self.signal.clone();
        let job = tokio::spawn(async move {
            let _running = running;
            let done = installer
                .install()
                .await
                .map_err(|error| refused(error, "plugin-install-failed", "install the plugin"))?;
            let changed = done.accounts.iter().any(|account| {
                matches!(
                    account.outcome,
                    InstallOutcome::Installed | InstallOutcome::Updated
                )
            });
            if changed {
                let at = clock.now();
                match recorder
                    .record(Entity::Setting, PLUGIN_FEED_ID, ChangeOp::Update, at)
                    .await
                {
                    Ok(change) => signal.notify(&change),
                    Err(error) => tracing::warn!(%error, "cannot record the plugin change"),
                }
            }
            Ok(done)
        });
        job.await.map_err(|error| stopped(&error))?
    }
}

#[cfg(test)]
mod tests {
    use parking_lot::Mutex;
    use tokio::sync::Notify;

    use super::*;
    use crate::{Change, SystemClock};

    struct Fake {
        answer: Mutex<Result<PluginInstall, PluginError>>,
        entered: Notify,
        release: Notify,
        hold: Mutex<bool>,
    }

    fn install_of(outcome: InstallOutcome) -> PluginInstall {
        PluginInstall {
            version: String::from("0.1.0"),
            accounts: vec![AccountInstall {
                name: String::from("Main"),
                folder: String::from("/c"),
                outcome,
                problem: None,
            }],
        }
    }

    fn fake(answer: Result<PluginInstall, PluginError>, hold: bool) -> Arc<Fake> {
        Arc::new(Fake {
            answer: Mutex::new(answer),
            entered: Notify::new(),
            release: Notify::new(),
            hold: Mutex::new(hold),
        })
    }

    #[async_trait]
    impl PluginInstaller for Fake {
        async fn status(&self) -> Result<PluginStatus, PluginError> {
            Err(PluginError::Failed(String::from("no status")))
        }

        async fn install(&self) -> Result<PluginInstall, PluginError> {
            if *self.hold.lock() {
                self.entered.notify_one();
                self.release.notified().await;
            }
            self.answer.lock().clone()
        }
    }

    #[derive(Default)]
    struct Recorder(Mutex<Vec<(Entity, Uuid, ChangeOp)>>);

    #[async_trait]
    impl ChangeRecorder for Recorder {
        async fn record(
            &self,
            entity: Entity,
            entity_id: Uuid,
            op: ChangeOp,
            at: nullradix_domain::Timestamp,
        ) -> Result<Change, AppError> {
            let mut seen = self.0.lock();
            seen.push((entity, entity_id, op));
            let seq = i64::try_from(seen.len()).unwrap_or(i64::MAX);
            Ok(Change {
                seq,
                entity,
                entity_id,
                op,
                at,
            })
        }
    }

    fn service_with(installer: Arc<Fake>) -> (Arc<PluginService>, Arc<Recorder>) {
        let recorder = Arc::new(Recorder::default());
        let service = PluginService::new(
            installer,
            recorder.clone(),
            Arc::new(SystemClock),
            ChangeSignal::new(),
        );
        (Arc::new(service), recorder)
    }

    #[tokio::test]
    async fn a_changed_install_is_recorded_for_the_event_stream() {
        let (service, recorder) =
            service_with(fake(Ok(install_of(InstallOutcome::Installed)), false));
        service.install().await.unwrap();
        assert_eq!(
            *recorder.0.lock(),
            vec![(Entity::Setting, PLUGIN_FEED_ID, ChangeOp::Update)]
        );
    }

    #[tokio::test]
    async fn an_install_that_changes_nothing_records_nothing() {
        for outcome in [InstallOutcome::UpToDate, InstallOutcome::Failed] {
            let (service, recorder) = service_with(fake(Ok(install_of(outcome)), false));
            service.install().await.unwrap();
            assert!(recorder.0.lock().is_empty());
        }
    }

    #[tokio::test]
    async fn a_missing_claude_is_unavailable_and_other_failures_are_internal() {
        let (service, _) = service_with(fake(
            Err(PluginError::NoClaude(String::from("none"))),
            false,
        ));
        let error = service.install().await.unwrap_err();
        assert_eq!(
            (error.kind(), error.code()),
            (ErrorKind::Unavailable, "claude-not-found")
        );
        let (service, _) =
            service_with(fake(Err(PluginError::Failed(String::from("boom"))), false));
        let error = service.install().await.unwrap_err();
        assert_eq!(
            (error.kind(), error.code()),
            (ErrorKind::Internal, "plugin-install-failed")
        );
    }

    #[tokio::test]
    async fn a_second_install_while_one_runs_conflicts_and_the_next_one_may_start() {
        let installer = fake(Ok(install_of(InstallOutcome::UpToDate)), true);
        let (service, _) = service_with(installer.clone());
        let first = tokio::spawn({
            let service = service.clone();
            async move { service.install().await }
        });
        installer.entered.notified().await;
        let error = service.install().await.unwrap_err();
        assert_eq!(error.code(), "plugin-install-running");
        installer.release.notify_one();
        first.await.unwrap().unwrap();
        let again = tokio::spawn({
            let service = service.clone();
            async move { service.install().await }
        });
        installer.entered.notified().await;
        installer.release.notify_one();
        again.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_dropped_request_leaves_the_install_its_guard_and_its_change() {
        let installer = fake(Ok(install_of(InstallOutcome::Installed)), true);
        let (service, recorder) = service_with(installer.clone());
        let first = tokio::spawn({
            let service = service.clone();
            async move { service.install().await }
        });
        installer.entered.notified().await;
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        let error = service.install().await.unwrap_err();
        assert_eq!(error.code(), "plugin-install-running");
        assert!(recorder.0.lock().is_empty());

        *installer.hold.lock() = false;
        installer.release.notify_one();
        while recorder.0.lock().is_empty() {
            tokio::task::yield_now().await;
        }
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert_eq!(recorder.0.lock().len(), 1);
        service.install().await.unwrap();
        assert_eq!(recorder.0.lock().len(), 2);
    }

    #[tokio::test]
    async fn a_claude_that_does_not_answer_is_not_reported_as_missing() {
        let (service, _) = service_with(fake(
            Err(PluginError::ClaudeFailed(String::from("timed out"))),
            false,
        ));
        let error = service.install().await.unwrap_err();
        assert_eq!(error.code(), "claude-failed");
        assert!(!error.message().contains("not found"));
    }

    #[tokio::test]
    async fn a_failed_status_read_has_its_own_code() {
        let (service, _) = service_with(fake(Ok(install_of(InstallOutcome::UpToDate)), false));
        let error = service.status().await.unwrap_err();
        assert_eq!(error.code(), "plugin-status-failed");
    }

    #[tokio::test]
    async fn a_failed_install_frees_the_slot() {
        let (service, _) =
            service_with(fake(Err(PluginError::Failed(String::from("boom"))), false));
        assert!(service.install().await.is_err());
        let error = service.install().await.unwrap_err();
        assert_eq!(error.code(), "plugin-install-failed");
    }
}
