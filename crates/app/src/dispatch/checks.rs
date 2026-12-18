//! The project checks after a work run finished its ticket, run apart from the pass like a setup.

use std::sync::Arc;

use nullradix_domain::{CheckReport, DispatcherConfig, Id, Run, TicketRecord, Timestamp};

use super::check_port::CheckRequest;
use super::log::LogLevel;
use super::start::{TicketStarter, same_folder};
use crate::AppError;

/// The checks of one finished work run running in the background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checking {
    pub run: Id<Run>,
    pub started_at: Timestamp,
    pub steps: usize,
}

/// Work under way outside a run: a setup before it, or the checks after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launching {
    pub cwd: String,
    /// Set while checks run; none for a setup.
    pub checks: Option<Checking>,
}

impl Launching {
    #[must_use]
    pub fn setup(cwd: &str) -> Self {
        Self {
            cwd: cwd.to_owned(),
            checks: None,
        }
    }
}

/// A ticket whose checks run now, as the overview shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckingTicket {
    pub key: String,
    pub checking: Checking,
}

/// Where the checks of a finished work run stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checked {
    /// Nothing to check: no checks configured, or no branch to check.
    Skipped,
    /// They run, or wait for the folder; the run is settled on a later pass.
    Pending,
    Report(CheckReport),
}

/// Takes the launching entry of a ticket back when its checks end or panic.
struct CheckGuard {
    starter: Arc<TicketStarter>,
    key: String,
}

impl Drop for CheckGuard {
    fn drop(&mut self) {
        self.starter.launching.lock().remove(&self.key);
    }
}

impl TicketStarter {
    /// The tickets whose checks run now, by key.
    #[must_use]
    pub fn checking(&self) -> Vec<CheckingTicket> {
        let mut found: Vec<CheckingTicket> = self
            .launching
            .lock()
            .iter()
            .filter_map(|(key, launching)| {
                launching.checks.clone().map(|checking| CheckingTicket {
                    key: key.clone(),
                    checking,
                })
            })
            .collect();
        found.sort_by(|left, right| left.key.cmp(&right.key));
        found
    }

    /// The report of the checks filed under a run, if they ran.
    pub async fn checks_of(&self, anchor: Id<Run>) -> Result<Option<CheckReport>, AppError> {
        self.dispatch.checks(anchor).await
    }

    /// The checks of a run whose ticket is done; starts them when none ran yet.
    pub async fn checked(
        self: &Arc<Self>,
        run: &Run,
        ticket: &TicketRecord,
        config: &DispatcherConfig,
    ) -> Result<Checked, AppError> {
        // a ticket without a branch has no worktree to check
        let Some(dispatch) = run.dispatch().filter(|_| ticket.branch.is_some()) else {
            return Ok(Checked::Skipped);
        };
        self.checked_in(run.id(), &dispatch.cwd, ticket, config)
            .await
    }

    /// The checks of a folder filed under `anchor`; starts them when none ran yet.
    pub async fn checked_in(
        self: &Arc<Self>,
        anchor: Id<Run>,
        root: &str,
        ticket: &TicketRecord,
        config: &DispatcherConfig,
    ) -> Result<Checked, AppError> {
        if let Some(report) = self.dispatch.checks(anchor).await? {
            return Ok(Checked::Report(report));
        }
        if config.checks.is_empty() {
            return Ok(Checked::Skipped);
        }
        let key = ticket.key.to_string();
        let request = CheckRequest {
            root: root.to_owned(),
            steps: config.checks.clone(),
            git_bash: config.claude.git_bash_path.clone(),
        };
        {
            let mut launching = self.launching.lock();
            // a setup or checks in the same folder go first, a shutdown starts nothing
            let busy = launching
                .iter()
                .any(|(other, entry)| *other == key || same_folder(&entry.cwd, &request.root));
            if busy || self.cancel.is_cancelled() {
                return Ok(Checked::Pending);
            }
            let checking = Checking {
                run: anchor,
                started_at: self.clock.now(),
                steps: request.steps.len(),
            };
            launching.insert(
                key.clone(),
                Launching {
                    cwd: request.root.clone(),
                    checks: Some(checking),
                },
            );
        }
        // the folder is reserved first: a setup ending now starts its run before giving it back
        let guard = CheckGuard {
            starter: Arc::clone(self),
            key: key.clone(),
        };
        if self.busy(&request.root).await? {
            return Ok(Checked::Pending);
        }
        let this = Arc::clone(self);
        let run = anchor;
        tokio::spawn(async move {
            let _guard = guard;
            this.check_now(&key, run, &request).await;
        });
        Ok(Checked::Pending)
    }

    async fn check_now(&self, key: &str, run: Id<Run>, request: &CheckRequest) {
        let steps = request.steps.len();
        self.log
            .write(
                LogLevel::Info,
                &format!("checks of {key} started ({steps} steps)"),
                Some(key),
                Some(run),
            )
            .await;
        let report = match self.checks.run(request, &self.cancel).await {
            Ok(Some(report)) => report,
            // stopped at shutdown: the run stays unsettled and its checks run again
            Ok(None) => return,
            Err(error) => {
                let message = format!("cannot check {key}: {}", error.message());
                self.log.error(&message, Some(key)).await;
                return;
            }
        };
        if let Err(error) = self.dispatch.save_checks(run, &report).await {
            let message = format!("cannot keep the checks of {key}: {}", error.message());
            self.log.error(&message, Some(key)).await;
            return;
        }
        let level = if report.required_failure().is_some() {
            LogLevel::Warn
        } else {
            LogLevel::Info
        };
        self.log
            .write(
                level,
                &format!("checks of {key}: {}", report.summary()),
                Some(key),
                Some(run),
            )
            .await;
    }
}
