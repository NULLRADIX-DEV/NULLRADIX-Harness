//! Runs the project checks of a worktree on this machine after a work run.

use std::path::Path;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::dispatch::check_port::{CheckPort, CheckRequest};
use nullradix_domain::{CheckReport, CheckResult, CheckStatus, CheckStep, NetworkShares};
use tokio_util::sync::CancellationToken;

use crate::steps::{StepCommand, StepEnd, run_step};

/// Runs check commands as child processes of the daemon.
#[derive(Debug, Clone, Default)]
pub struct LocalChecks {
    shares: NetworkShares,
}

impl LocalChecks {
    /// Lets worktrees on these hosts be used.
    #[must_use]
    pub fn with_network_shares(mut self, shares: NetworkShares) -> Self {
        self.shares = shares;
        self
    }
}

#[async_trait]
impl CheckPort for LocalChecks {
    async fn run(
        &self,
        request: &CheckRequest,
        cancel: &CancellationToken,
    ) -> Result<Option<CheckReport>, AppError> {
        // a refused worktree fails each check, an error would check again on every pass
        let request = request.clone();
        let cancel = cancel.clone();
        let shares = self.shares.clone();
        tokio::task::spawn_blocking(move || run_checks(&request, &cancel, &shares))
            .await
            .map_err(AppError::internal)
    }
}

fn result(step: &CheckStep, status: CheckStatus, code: Option<i32>, output: String) -> CheckResult {
    CheckResult {
        cwd: step.cwd.clone(),
        run: step.run.clone(),
        required: step.required,
        status,
        code,
        output,
        duration_ms: 0,
    }
}

/// The result of a step as it ended; none when it was cancelled.
fn ended(step: &CheckStep, end: StepEnd) -> Option<CheckResult> {
    Some(match end {
        StepEnd::Cancelled => return None,
        StepEnd::Done { output } => result(step, CheckStatus::Passed, Some(0), output),
        StepEnd::Failed {
            timed_out: true,
            output,
            ..
        } => result(step, CheckStatus::TimedOut, None, output),
        StepEnd::Failed { code, output, .. } => result(step, CheckStatus::Failed, code, output),
    })
}

fn minutes(value: i64) -> Duration {
    Duration::from_secs(u64::try_from(value).unwrap_or(1).max(1) * 60)
}

fn run_checks(
    request: &CheckRequest,
    cancel: &CancellationToken,
    shares: &NetworkShares,
) -> Option<CheckReport> {
    let root = Path::new(&request.root);
    let mut results = Vec::with_capacity(request.steps.len());
    for step in &request.steps {
        if results
            .iter()
            .any(|done: &CheckResult| done.required && done.failed())
        {
            results.push(result(step, CheckStatus::Skipped, None, String::new()));
            continue;
        }
        if cancel.is_cancelled() {
            return None;
        }
        let command = StepCommand {
            root,
            cwd: &step.cwd,
            run: &step.run,
            timeout: minutes(step.timeout_minutes),
            git_bash: request.git_bash.as_deref(),
        };
        let started = Instant::now();
        let mut found = ended(step, run_step(command, cancel, shares))?;
        found.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        results.push(found);
    }
    Some(CheckReport { results })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(cwd: &str, run: &str, required: bool) -> CheckStep {
        CheckStep {
            cwd: cwd.to_owned(),
            run: run.to_owned(),
            required,
            timeout_minutes: 1,
        }
    }

    fn request(root: &Path, steps: Vec<CheckStep>) -> CheckRequest {
        CheckRequest {
            root: root.to_string_lossy().into_owned(),
            steps,
            git_bash: None,
        }
    }

    async fn run(request: &CheckRequest) -> CheckReport {
        LocalChecks::default()
            .run(request, &CancellationToken::new())
            .await
            .unwrap()
            .expect("nothing cancelled the checks")
    }

    fn failing(code: u8) -> String {
        if cfg!(windows) {
            format!("echo broken & exit {code}")
        } else {
            format!("echo broken; exit {code}")
        }
    }

    fn statuses(report: &CheckReport) -> Vec<CheckStatus> {
        report.results.iter().map(|found| found.status).collect()
    }

    #[tokio::test]
    async fn an_advisory_failure_lets_the_later_checks_run() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("web")).unwrap();
        let report = run(&request(
            temp.path(),
            vec![
                step(".", &failing(4), false),
                step("web", "echo second> second.txt", true),
            ],
        ))
        .await;
        assert_eq!(
            statuses(&report),
            [CheckStatus::Failed, CheckStatus::Passed]
        );
        assert_eq!(report.results[0].code, Some(4));
        assert!(report.results[0].output.contains("broken"));
        assert!(!report.results[0].required);
        assert!(temp.path().join("web/second.txt").is_file());
        assert_eq!(report.required_failure(), None);
    }

    #[tokio::test]
    async fn a_failed_required_check_skips_the_rest() {
        let temp = tempfile::tempdir().unwrap();
        let report = run(&request(
            temp.path(),
            vec![
                step(".", &failing(2), true),
                step(".", "echo late> late.txt", false),
                step(".", "echo later> later.txt", true),
            ],
        ))
        .await;
        assert_eq!(
            statuses(&report),
            [
                CheckStatus::Failed,
                CheckStatus::Skipped,
                CheckStatus::Skipped
            ]
        );
        assert!(!temp.path().join("late.txt").exists());
        assert!(!temp.path().join("later.txt").exists());
        assert_eq!(
            report.required_failure().map(CheckResult::step),
            Some(format!(".$ {}", failing(2)))
        );
    }

    #[tokio::test]
    async fn a_folder_outside_the_worktree_fails_the_check_without_running_it() {
        let temp = tempfile::tempdir().unwrap();
        let report = run(&request(temp.path(), vec![step("..", "echo x", true)])).await;
        assert_eq!(statuses(&report), [CheckStatus::Failed]);
        assert_eq!(report.results[0].code, None);
        assert!(report.results[0].output.contains("does not exist"));
    }

    #[tokio::test]
    async fn a_passing_check_records_its_output_and_time() {
        let temp = tempfile::tempdir().unwrap();
        let report = run(&request(temp.path(), vec![step(".", "echo fine", true)])).await;
        assert_eq!(statuses(&report), [CheckStatus::Passed]);
        assert_eq!(report.results[0].code, Some(0));
        assert!(report.results[0].output.contains("fine"));
        assert!(report.results[0].duration_ms >= 0);
    }

    #[test]
    fn a_step_killed_at_its_limit_is_timed_out_and_the_limit_is_in_minutes() {
        let found = ended(
            &step(".", "slow", true),
            StepEnd::Failed {
                code: None,
                timed_out: true,
                output: String::from("half"),
            },
        )
        .unwrap();
        assert_eq!((found.status, found.code), (CheckStatus::TimedOut, None));
        assert_eq!(found.output, "half");
        let could_not_start = ended(
            &step(".", "x", false),
            StepEnd::Failed {
                code: None,
                timed_out: false,
                output: String::new(),
            },
        )
        .unwrap();
        assert_eq!(could_not_start.status, CheckStatus::Failed);
        assert_eq!(ended(&step(".", "x", true), StepEnd::Cancelled), None);
        assert_eq!(minutes(0), Duration::from_secs(60));
        assert_eq!(minutes(3), Duration::from_secs(180));
    }

    #[tokio::test]
    async fn cancelling_stops_the_checks_without_a_report() {
        let temp = tempfile::tempdir().unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let found = LocalChecks::default()
            .run(
                &request(temp.path(), vec![step(".", "echo x> x.txt", true)]),
                &cancel,
            )
            .await
            .unwrap();
        assert_eq!(found, None);
        assert!(!temp.path().join("x.txt").exists());
    }

    #[tokio::test]
    async fn a_worktree_on_an_unlisted_share_fails_its_checks_without_running_them() {
        let temp = tempfile::tempdir().unwrap();
        let mut share = request(
            temp.path(),
            vec![step(".", "echo x", false), step(".", "echo y", true)],
        );
        share.root = String::from("//srv/share/arches-worktrees/ARC-0001");
        let report = run(&share).await;
        assert_eq!(
            statuses(&report),
            [CheckStatus::Failed, CheckStatus::Failed]
        );
        for found in &report.results {
            assert_eq!(found.code, None);
            assert!(found.output.contains("network_shares"), "{}", found.output);
        }
    }
}
