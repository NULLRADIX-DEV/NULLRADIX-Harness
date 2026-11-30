//! Runs the setup commands of a new worktree on this machine.

use std::path::Path;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::dispatch::setup::{SetupFailure, SetupOutcome, SetupRequest, WorktreeSetupPort};
use nullradix_domain::{NetworkShares, WorktreeSetupStep};
use tokio_util::sync::CancellationToken;

use crate::steps::{StepCommand, StepEnd, run_step};

/// Runs setup commands as child processes of the daemon.
#[derive(Debug, Clone, Default)]
pub struct LocalSetup {
    shares: NetworkShares,
}

impl LocalSetup {
    /// Lets worktrees on these hosts be used.
    #[must_use]
    pub fn with_network_shares(mut self, shares: NetworkShares) -> Self {
        self.shares = shares;
        self
    }
}

#[async_trait]
impl WorktreeSetupPort for LocalSetup {
    async fn run(
        &self,
        request: &SetupRequest,
        cancel: &CancellationToken,
    ) -> Result<SetupOutcome, AppError> {
        crate::git::refuse_networks(&self.shares, &[&request.root])?;
        let request = request.clone();
        let cancel = cancel.clone();
        let shares = self.shares.clone();
        tokio::task::spawn_blocking(move || run_steps(&request, &cancel, &shares))
            .await
            .map_err(AppError::internal)
    }
}

fn run_steps(
    request: &SetupRequest,
    cancel: &CancellationToken,
    shares: &NetworkShares,
) -> SetupOutcome {
    let root = Path::new(&request.root);
    for step in &request.steps {
        if cancel.is_cancelled() {
            return SetupOutcome::Cancelled;
        }
        let command = StepCommand {
            root,
            cwd: &step.cwd,
            run: &step.run,
            timeout: request.timeout,
            git_bash: request.git_bash.as_deref(),
        };
        match run_step(command, cancel, shares) {
            StepEnd::Done { .. } => {}
            StepEnd::Cancelled => return SetupOutcome::Cancelled,
            StepEnd::Failed {
                code,
                timed_out,
                output,
            } => return SetupOutcome::Failed(failure(step, code, timed_out, output)),
        }
    }
    SetupOutcome::Done
}

fn failure(
    step: &WorktreeSetupStep,
    code: Option<i32>,
    timed_out: bool,
    output: String,
) -> SetupFailure {
    SetupFailure {
        cwd: step.cwd.clone(),
        run: step.run.clone(),
        code,
        timed_out,
        output,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::steps::OUTPUT_KEPT;

    fn request(root: &Path, steps: &[(&str, &str)], timeout: Duration) -> SetupRequest {
        SetupRequest {
            root: root.to_string_lossy().into_owned(),
            steps: steps
                .iter()
                .map(|(cwd, run)| WorktreeSetupStep {
                    cwd: (*cwd).to_owned(),
                    run: (*run).to_owned(),
                })
                .collect(),
            timeout,
            git_bash: None,
        }
    }

    async fn run(request: &SetupRequest) -> SetupOutcome {
        LocalSetup::default()
            .run(request, &CancellationToken::new())
            .await
            .unwrap()
    }

    fn failing_command() -> &'static str {
        if cfg!(windows) {
            "echo broken & exit 3"
        } else {
            "echo broken; exit 3"
        }
    }

    fn sleep_command() -> &'static str {
        if cfg!(windows) {
            "ping -n 30 127.0.0.1 > nul"
        } else {
            "sleep 30"
        }
    }

    #[tokio::test]
    async fn steps_run_in_their_folder_one_after_the_other() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("web")).unwrap();
        let outcome = run(&request(
            temp.path(),
            &[
                ("web", "echo one> marker.txt"),
                (".", "echo two> second.txt"),
            ],
            Duration::from_secs(30),
        ))
        .await;
        assert_eq!(outcome, SetupOutcome::Done);
        assert!(temp.path().join("web/marker.txt").is_file());
        assert!(temp.path().join("second.txt").is_file());
    }

    #[tokio::test]
    async fn the_first_failing_step_stops_the_setup_with_its_output() {
        let temp = tempfile::tempdir().unwrap();
        let outcome = run(&request(
            temp.path(),
            &[(".", failing_command()), (".", "echo never> late.txt")],
            Duration::from_secs(30),
        ))
        .await;
        let SetupOutcome::Failed(found) = outcome else {
            panic!("the step must fail");
        };
        assert_eq!(found.code, Some(3));
        assert!(found.output.contains("broken"));
        assert!(!temp.path().join("late.txt").exists());
    }

    #[tokio::test]
    async fn a_folder_outside_the_worktree_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let outcome = run(&request(
            temp.path(),
            &[("..", "echo x")],
            Duration::from_secs(30),
        ))
        .await;
        let SetupOutcome::Failed(found) = outcome else {
            panic!("the step must fail");
        };
        assert_eq!(found.code, None);
        assert!(found.output.contains("does not exist"));
    }

    #[tokio::test]
    async fn a_step_that_takes_too_long_is_killed() {
        let temp = tempfile::tempdir().unwrap();
        let outcome = run(&request(
            temp.path(),
            &[(".", sleep_command())],
            Duration::from_millis(300),
        ))
        .await;
        let SetupOutcome::Failed(found) = outcome else {
            panic!("the step must time out");
        };
        assert!(found.timed_out);
        assert_eq!(found.cause(), "timed out");
    }

    #[tokio::test]
    async fn a_command_that_starts_with_a_quote_runs_whole() {
        let temp = tempfile::tempdir().unwrap();
        let line = if cfg!(windows) {
            "\"cmd\" /c echo hi>\"two words.txt\""
        } else {
            "\"echo\" hi>\"two words.txt\""
        };
        let outcome = run(&request(
            temp.path(),
            &[(".", line)],
            Duration::from_secs(30),
        ))
        .await;
        assert_eq!(outcome, SetupOutcome::Done);
        assert!(temp.path().join("two words.txt").is_file());
    }

    #[tokio::test]
    async fn only_the_end_of_a_long_output_is_kept() {
        let temp = tempfile::tempdir().unwrap();
        let line = if cfg!(windows) {
            "(for /L %i in (1,1,6000) do @echo line number %i padding padding padding) & exit 1"
        } else {
            "i=1; while [ $i -le 6000 ]; do echo line number $i padding padding padding; i=$((i+1)); done; exit 1"
        };
        let outcome = run(&request(
            temp.path(),
            &[(".", line)],
            Duration::from_secs(60),
        ))
        .await;
        let SetupOutcome::Failed(found) = outcome else {
            panic!("the step must fail");
        };
        assert!(found.output.len() <= OUTPUT_KEPT);
        assert!(found.output.contains("line number 6000"));
        assert!(!found.output.contains("line number 1 "));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_missing_git_bash_fails_the_step_instead_of_using_cmd() {
        let temp = tempfile::tempdir().unwrap();
        let mut asked = request(temp.path(), &[(".", "echo x")], Duration::from_secs(30));
        asked.git_bash = Some(
            temp.path()
                .join("no-bash.exe")
                .to_string_lossy()
                .into_owned(),
        );
        let SetupOutcome::Failed(found) = run(&asked).await else {
            panic!("the step must fail");
        };
        assert_eq!(found.code, None);
        assert!(found.output.contains("Git Bash"));
    }

    fn background_command() -> &'static str {
        if cfg!(windows) {
            "start /b ping -n 30 127.0.0.1 > nul"
        } else {
            "sleep 30 &"
        }
    }

    #[tokio::test]
    async fn a_background_child_does_not_hold_the_step_open() {
        let temp = tempfile::tempdir().unwrap();
        let asked = request(
            temp.path(),
            &[(".", background_command())],
            Duration::from_secs(120),
        );
        let outcome = tokio::time::timeout(Duration::from_secs(15), run(&asked))
            .await
            .expect("the step must end once its main process ended");
        assert_eq!(outcome, SetupOutcome::Done);
    }

    #[tokio::test]
    async fn cancelling_kills_the_running_step() {
        let temp = tempfile::tempdir().unwrap();
        let cancel = CancellationToken::new();
        let asked = request(
            temp.path(),
            &[(".", sleep_command())],
            Duration::from_secs(120),
        );
        let task = tokio::spawn({
            let cancel = cancel.clone();
            async move { LocalSetup::default().run(&asked, &cancel).await.unwrap() }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        cancel.cancel();
        assert_eq!(task.await.unwrap(), SetupOutcome::Cancelled);
    }

    #[tokio::test]
    async fn a_worktree_on_an_unlisted_share_gets_no_setup_command() {
        let dir = tempfile::tempdir().unwrap();
        let mut share = request(dir.path(), &[(".", "echo x")], Duration::from_secs(5));
        share.root = String::from("//srv/share/arches-worktrees/ARC-0001");
        let error = LocalSetup::default()
            .run(&share, &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(error.code(), "network-path-refused");
    }

    #[tokio::test]
    async fn a_step_folder_on_an_unlisted_share_is_refused_before_it_is_resolved() {
        let dir = tempfile::tempdir().unwrap();
        // a backslash separates folders on Windows only
        let other_spelling = if cfg!(windows) {
            "\\\\srv\\share\\tools"
        } else {
            "//srv/other/tools"
        };
        for folder in ["//srv/share/tools", other_spelling] {
            let asked = request(
                dir.path(),
                &[(".", "echo first> first.txt"), (folder, "echo x> late.txt")],
                Duration::from_secs(30),
            );
            let outcome = run(&asked).await;
            // a failed setup blocks the ticket once, an error would start the attempts over
            let SetupOutcome::Failed(found) = outcome else {
                panic!("{folder}: the setup must fail, not end in an error");
            };
            assert_eq!((found.cwd.as_str(), found.code), (folder, None), "{folder}");
            assert!(found.output.contains("srv"), "{}", found.output);
            assert!(found.output.contains("network_shares"), "{}", found.output);
        }
        assert!(!dir.path().join("late.txt").exists());
    }
}
