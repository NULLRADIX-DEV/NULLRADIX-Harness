//! Processes the daemon runs on a runner and watches until they finish.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{
    AgentKind, DeniedTool, DispatchOutcome, DispatchRun, Id, Run, RunEnd, RunError, RunKind,
    RunLabel, RunOutcome, RunResult, Screenshot, Timestamp, Version,
};
use strum::{EnumString, IntoStaticStr};
use uuid::Uuid;

use crate::commits::{CommitRequest, CommitsRead};
use crate::dispatch::stream::{ClaudeOutput, Ending, classify};

use crate::repositories::{BranchCreation, Located};
use crate::review::{BranchChanges, BranchFile, FilePatch, ReviewRequest};
use crate::session_detail::{
    ChangeRequest, DiffRequest, FileDiff, SessionChanges, TranscriptChunk, TranscriptRead,
    TranscriptSource, TranscriptSummary,
};
use crate::teams::{MemberStarted, Seating, TeamInsertError};
use crate::worktrees::{
    CreatedWorktree, EnsureWorktree, EnsuredWorktree, NewWorktree, RemoveWorktree, WorktreeRemoval,
};
use crate::{AppError, Change, ChangeSignal, Clock, IdGenerator};

/// Marks the error of a run whose process could not be started.
#[derive(Debug)]
pub struct StartFailure;

impl std::fmt::Display for StartFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the run could not be started")
    }
}

impl std::error::Error for StartFailure {}

/// Whether the error comes from a runner unable to start the process.
#[must_use]
pub fn is_start_failure(error: &AppError) -> bool {
    std::error::Error::source(error).is_some_and(<dyn std::error::Error>::is::<StartFailure>)
}

/// Changes to the environment a run inherits from the runner.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunEnv {
    pub set: BTreeMap<String, String>,
    pub remove: Vec<String>,
    /// Set only when the runner's environment has no value of its own.
    pub defaults: BTreeMap<String, String>,
}

/// What to execute; the runner owns how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub timeout: Option<Duration>,
    pub env: RunEnv,
    /// Written to the program's input, closed afterwards.
    pub stdin: Option<String>,
    /// The agent whose event stream the program speaks; the runner reads its output.
    pub agent: Option<AgentKind>,
}

impl RunSpec {
    /// Checks what holds on any runner; the runner checks its own machine.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.program.trim().is_empty() {
            return Err(AppError::invalid(
                "run-program-invalid",
                "the program is empty",
            ));
        }
        if !self.cwd.is_absolute() {
            return Err(AppError::invalid(
                "run-cwd-invalid",
                format!("{} is not an absolute path", self.cwd.display()),
            ));
        }
        if self.timeout.is_some_and(|timeout| timeout.is_zero()) {
            return Err(AppError::invalid(
                "run-timeout-invalid",
                "the timeout must be positive",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    pub seq: i64,
    pub stream: OutputStream,
    pub text: String,
    /// The line goes on in the next piece, as it was too long for one.
    pub continues: bool,
    /// When the runner read the piece; absent in runs written before.
    pub at: Option<Timestamp>,
}

/// What the runner read from the output of an agent run.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeReport {
    pub agent: AgentKind,
    pub output: ClaudeOutput,
    pub screenshots: Vec<Screenshot>,
}

/// The final word of the runner about a run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunReport {
    pub outcome: RunOutcome,
    pub end: RunEnd,
    /// Present when the spec named an agent.
    pub claude: Option<ClaudeReport>,
}

/// Bytes of output a runner returns per read at most; a read always holds one line.
pub const OUTPUT_READ_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct RunProgress {
    /// Output after the requested sequence number, oldest first.
    pub lines: Vec<OutputLine>,
    /// The read stopped at `OUTPUT_READ_BYTES` with output left, fewer lines than asked for.
    pub more: bool,
    pub report: Option<RunReport>,
    /// Whether the process supervising the run still exists.
    pub alive: bool,
}

#[async_trait]
pub trait RunnerPort: Send + Sync {
    /// Refuses what this runner cannot run, before anything is recorded.
    async fn check(&self, spec: &RunSpec) -> Result<(), AppError>;
    /// Starts the run detached and returns the id of its supervising process.
    async fn start(&self, run: Id<Run>, spec: &RunSpec) -> Result<u32, AppError>;
    /// Asks the run to stop; the report arrives later through `progress`.
    async fn cancel(&self, run: Id<Run>) -> Result<(), AppError>;
    /// At most `limit` lines of output after `after` and `OUTPUT_READ_BYTES` bytes of them.
    async fn progress(&self, run: Id<Run>, after: i64, limit: u32)
    -> Result<RunProgress, AppError>;
    /// Finds the repository an absolute folder on this runner belongs to.
    async fn locate(&self, path: &str) -> Result<Located, AppError>;
    /// Adds a worktree on a new branch, creating its target branch first when missing.
    async fn create_worktree(&self, request: &NewWorktree) -> Result<CreatedWorktree, AppError>;
    /// Whether each absolute folder exists, in the order given.
    async fn folders_exist(&self, paths: &[String]) -> Result<Vec<bool>, AppError>;
    /// Adds a ticket's worktree again on its existing branch, moving leftovers aside.
    async fn ensure_worktree(&self, request: &EnsureWorktree) -> Result<EnsuredWorktree, AppError>;
    /// Removes a clean worktree folder after its links; refusals are answers, not errors.
    async fn remove_worktree(&self, request: &RemoveWorktree) -> Result<WorktreeRemoval, AppError>;
    /// A page of a session transcript; `None` when the file is gone.
    async fn read_transcript(
        &self,
        request: &TranscriptRead,
    ) -> Result<Option<TranscriptChunk>, AppError>;
    /// Figures of a session transcript; `None` when the file is gone.
    async fn transcript_facts(
        &self,
        source: &TranscriptSource,
    ) -> Result<Option<TranscriptSummary>, AppError>;
    /// Changed files from git when the session has its own branch, else from the transcript.
    async fn session_changes(&self, request: &ChangeRequest) -> Result<SessionChanges, AppError>;
    /// Diff of one changed file from the same source as `session_changes`.
    async fn session_diff(&self, request: &DiffRequest) -> Result<FileDiff, AppError>;
    /// Files the branch changed against its target, from their merge base.
    async fn review_changes(&self, request: &ReviewRequest) -> Result<BranchChanges, AppError>;
    /// The patch of one file of [`Self::review_changes`]; a file outside the list is refused.
    async fn review_patch(
        &self,
        request: &ReviewRequest,
        path: &str,
    ) -> Result<FilePatch, AppError>;
    /// A file of the branch as it is at its head.
    async fn review_file(
        &self,
        root: &str,
        branch: &str,
        path: &str,
    ) -> Result<BranchFile, AppError>;
    /// The commits of a branch or merge, newest first; one that is gone is `Missing`.
    async fn branch_commits(&self, request: &CommitRequest) -> Result<CommitsRead, AppError>;
    /// Branches of the checkout at `root`, sorted, at most [`crate::repositories::MAX_BRANCHES`].
    async fn branches(&self, root: &str) -> Result<Vec<String>, AppError>;
    /// Makes the local branch `name` in the checkout at `root`; never fetches, pushes or switches.
    async fn create_branch(&self, root: &str, name: &str) -> Result<BranchCreation, AppError>;
    /// The `origin` URL of the checkout at `root` as git has it; none without one or when slow.
    async fn remote_url(&self, _root: &str) -> Result<Option<String>, AppError> {
        Ok(None)
    }
}

/// A file a run left on its runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunArtifact {
    pub id: Uuid,
    pub screenshot: Screenshot,
    pub created_at: Timestamp,
}

/// Rows belonging to a finished run, written with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunDetails {
    pub denied: Vec<DeniedTool>,
    pub artifacts: Vec<RunArtifact>,
}

/// What a run list is narrowed to; every set field must match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunFilter {
    /// Ticket or question key, upper case.
    pub subject_key: Option<String>,
    pub kind: Option<RunKind>,
    /// Leaves out the runs of team members; read with a ticket key only.
    pub without_team: bool,
    /// Runs of this Claude session or with this run id.
    pub link: Option<RunLink>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunLink {
    pub claude_session: String,
    pub run: Option<Id<Run>>,
}

#[async_trait]
pub trait RunRepository: Send + Sync {
    async fn insert(&self, run: &Run) -> Result<Change, AppError>;
    /// Inserts the run with its member row of a team in one write.
    async fn insert_member(
        &self,
        run: &Run,
        seating: &Seating,
    ) -> Result<MemberStarted, TeamInsertError>;
    async fn update(&self, run: &Run, expected: Version) -> Result<Change, AppError> {
        self.update_with(run, expected, &RunDetails::default())
            .await
    }
    /// Like `update`, also writing the denied tools and artifacts of the run in one step.
    async fn update_with(
        &self,
        run: &Run,
        expected: Version,
        details: &RunDetails,
    ) -> Result<Change, AppError>;
    async fn get(&self, id: Id<Run>) -> Result<Option<Run>, AppError>;
    /// Newest first.
    async fn list(&self, limit: u32) -> Result<Vec<Run>, AppError>;
    /// Newest first, narrowed by the filter.
    async fn find(&self, filter: &RunFilter, limit: u32) -> Result<Vec<Run>, AppError>;
    async fn active(&self) -> Result<Vec<Run>, AppError>;
    /// Finished dispatch runs the dispatcher has not settled, oldest first.
    async fn unevaluated(&self, limit: u32) -> Result<Vec<Run>, AppError>;
    async fn denied_tools(&self, id: Id<Run>) -> Result<Vec<DeniedTool>, AppError>;
    async fn artifacts(&self, id: Id<Run>) -> Result<Vec<RunArtifact>, AppError>;
}

#[must_use]
pub fn not_found(id: Id<Run>) -> AppError {
    AppError::not_found("run-not-found", format!("run {id} does not exist"))
}

fn transition(error: &RunError) -> AppError {
    match error {
        RunError::InvalidLabel => AppError::invalid("run-label-invalid", error.to_string()),
        RunError::InvalidTransition { .. } => AppError::conflict("run-finished", error.to_string()),
    }
}

/// Longest pause between checks of a run whose checks keep failing.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Prefix of the labels of ticket draft runs; only the draft service may start them.
pub const DRAFT_LABEL_PREFIX: &str = "ticket-draft ";

/// Prefix of the labels of document revision runs; only the revision service may start them.
pub const DOC_REVISION_LABEL_PREFIX: &str = "doc-revision ";

/// Prefix of the labels of question draft runs; only the question draft service may start them.
pub const QUESTION_DRAFT_LABEL_PREFIX: &str = "question-draft ";

pub struct RunService {
    repository: Arc<dyn RunRepository>,
    runner: Arc<dyn RunnerPort>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
    poll: Duration,
}

impl std::fmt::Debug for RunService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunService").finish_non_exhaustive()
    }
}

impl RunService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn RunRepository>,
        runner: Arc<dyn RunnerPort>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
        poll: Duration,
    ) -> Arc<Self> {
        Arc::new(Self {
            repository,
            runner,
            clock,
            ids,
            signal,
            poll,
        })
    }

    /// The id a run will get, for settings naming it before it starts.
    #[must_use]
    pub fn next_id(&self) -> Id<Run> {
        self.ids.as_ref().next()
    }

    /// Starts a run for a caller; labels of the daemon's own runs are refused.
    pub async fn start(self: &Arc<Self>, label: &str, spec: &RunSpec) -> Result<Run, AppError> {
        // RunLabel::parse trims, so the check reads the label as it is stored
        if label.trim_start().starts_with(DRAFT_LABEL_PREFIX) {
            return Err(AppError::invalid(
                "run-label-reserved",
                format!("labels starting with \"{DRAFT_LABEL_PREFIX}\" are kept for ticket drafts"),
            ));
        }
        if label.trim_start().starts_with(DOC_REVISION_LABEL_PREFIX) {
            return Err(AppError::invalid(
                "run-label-reserved",
                format!(
                    "labels starting with \"{DOC_REVISION_LABEL_PREFIX}\" are kept for document revisions"
                ),
            ));
        }
        if label.trim_start().starts_with(QUESTION_DRAFT_LABEL_PREFIX) {
            return Err(AppError::invalid(
                "run-label-reserved",
                format!(
                    "labels starting with \"{QUESTION_DRAFT_LABEL_PREFIX}\" are kept for question drafts"
                ),
            ));
        }
        self.start_planned(self.next_id(), label, spec, None).await
    }

    /// Records the run first; a crash during the start leaves a trace instead of an orphan.
    pub async fn start_planned(
        self: &Arc<Self>,
        id: Id<Run>,
        label: &str,
        spec: &RunSpec,
        dispatch: Option<DispatchRun>,
    ) -> Result<Run, AppError> {
        self.start_seated(id, label, spec, dispatch, None).await
    }

    /// Like `start_planned`; a seating records the run as a member of a team in the same write.
    pub async fn start_seated(
        self: &Arc<Self>,
        id: Id<Run>,
        label: &str,
        spec: &RunSpec,
        dispatch: Option<DispatchRun>,
        seating: Option<&Seating>,
    ) -> Result<Run, AppError> {
        let label = RunLabel::parse(label).map_err(|error| transition(&error))?;
        spec.validate()?;
        self.runner.check(spec).await?;
        let mut run = Run::new(id, label, self.clock.now());
        if let Some(dispatch) = dispatch {
            run = run.with_dispatch(dispatch);
        }
        self.save_new(&run, seating).await?;
        match self.runner.start(run.id(), spec).await {
            Ok(pid) => {
                let running = run
                    .started(pid, self.clock.now())
                    .map_err(|error| transition(&error))?;
                let saved = self.save(&running, run.version()).await;
                self.watch(run.id());
                if let Err(error) = saved {
                    // the caller hears of a failure; the run must not go on unseen
                    if let Err(cancel) = self.runner.cancel(run.id()).await {
                        tracing::warn!(run = %run.id(), error = %cancel, "cannot cancel run");
                    }
                    return Err(error);
                }
                Ok(running)
            }
            Err(error) => {
                let failed = run
                    .failed_to_start(error.message().to_owned(), self.clock.now())
                    .map_err(|error| transition(&error))?;
                self.save(&failed, run.version()).await?;
                Err(error.with_source(StartFailure))
            }
        }
    }

    pub async fn get(&self, id: Id<Run>) -> Result<Run, AppError> {
        self.repository.get(id).await?.ok_or_else(|| not_found(id))
    }

    pub async fn list(&self, limit: u32) -> Result<Vec<Run>, AppError> {
        self.repository.list(limit).await
    }

    pub async fn find(&self, filter: &RunFilter, limit: u32) -> Result<Vec<Run>, AppError> {
        self.repository.find(filter, limit).await
    }

    /// Runs not ended, oldest first.
    pub async fn active(&self) -> Result<Vec<Run>, AppError> {
        self.repository.active().await
    }

    /// Finished dispatch runs the dispatcher has not settled, oldest first.
    pub async fn unevaluated(&self, limit: u32) -> Result<Vec<Run>, AppError> {
        self.repository.unevaluated(limit).await
    }

    /// Records how the dispatcher settled a finished run; a run settled before is left alone.
    pub async fn settle_outcome(
        &self,
        id: Id<Run>,
        outcome: DispatchOutcome,
    ) -> Result<Run, AppError> {
        let run = self.get(id).await?;
        let next = run.settled(outcome).map_err(|error| transition(&error))?;
        let change = self.repository.update(&next, run.version()).await?;
        self.signal.notify(&change);
        Ok(next)
    }

    pub async fn denied_tools(&self, id: Id<Run>) -> Result<Vec<DeniedTool>, AppError> {
        self.repository.denied_tools(id).await
    }

    pub async fn artifacts(&self, id: Id<Run>) -> Result<Vec<RunArtifact>, AppError> {
        self.repository.artifacts(id).await
    }

    pub async fn cancel(&self, id: Id<Run>) -> Result<Run, AppError> {
        let run = self.get(id).await?;
        if !run.status().is_active() {
            return Err(AppError::conflict(
                "run-finished",
                format!("run {id} has already finished"),
            ));
        }
        self.runner.cancel(id).await?;
        Ok(run)
    }

    /// Output after `after` and the run as it was before, whose status says whether more follows.
    pub async fn output(
        &self,
        id: Id<Run>,
        after: i64,
        limit: u32,
    ) -> Result<(Run, RunProgress), AppError> {
        let run = self.get(id).await?;
        let progress = self.runner.progress(id, after, limit).await?;
        Ok((run, progress))
    }

    /// Watches runs active when the daemon stopped; the runner knows how they ended.
    pub async fn recover(self: &Arc<Self>) -> Result<usize, AppError> {
        let active = self.repository.active().await?;
        for run in &active {
            self.watch(run.id());
        }
        Ok(active.len())
    }

    fn watch(self: &Arc<Self>, id: Id<Run>) {
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let mut delay = service.poll;
            loop {
                tokio::time::sleep(delay).await;
                match service.settle(id).await {
                    Ok(true) => break,
                    Ok(false) => delay = service.poll,
                    Err(error) if error.code() == "run-not-found" => break,
                    Err(error) => {
                        tracing::warn!(run = %id, error = %error, "cannot check run");
                        delay = (delay * 2).min(MAX_BACKOFF);
                    }
                }
            }
        });
    }

    /// Records the end of a run once the runner reports it; true when nothing is left to watch.
    async fn settle(&self, id: Id<Run>) -> Result<bool, AppError> {
        let run = self.get(id).await?;
        if !run.status().is_active() {
            return Ok(true);
        }
        let progress = self.runner.progress(id, i64::MAX, 0).await?;
        let report = match (progress.report, progress.alive) {
            (Some(report), _) => Some(report),
            (None, true) => return Ok(false),
            // the supervisor writes the report just before it exits; look once more
            (None, false) => self.runner.progress(id, i64::MAX, 0).await?.report,
        };
        let (next, details) = match report {
            Some(report) => self.finish(&run, report),
            None => (run.lost(self.clock.now()), RunDetails::default()),
        };
        let next = next.map_err(|error| transition(&error))?;
        let change = self
            .repository
            .update_with(&next, run.version(), &details)
            .await?;
        self.signal.notify(&change);
        Ok(true)
    }

    /// The finished run with what the dispatcher learned from Claude's output.
    fn finish(&self, run: &Run, report: RunReport) -> (Result<Run, RunError>, RunDetails) {
        let now = self.clock.now();
        let (Some(dispatch), Some(claude)) = (run.dispatch(), report.claude) else {
            return (
                run.finished(report.outcome, report.end, now),
                RunDetails::default(),
            );
        };
        let mut output = claude.output;
        if output.error_text.is_empty()
            && let Some(error) = report.end.error.as_deref()
        {
            error.clone_into(&mut output.error_text);
        }
        let abort = (report.outcome != RunOutcome::Cancelled)
            .then(|| {
                classify(
                    claude.agent.as_str(),
                    &Ending {
                        timed_out: report.outcome == RunOutcome::TimedOut,
                        exit_code: report.end.exit_code,
                        max_turns: dispatch.profile.max_turns,
                        timeout_minutes: dispatch.profile.timeout_minutes,
                    },
                    &output,
                )
            })
            .flatten();
        let result = RunResult {
            session_id: output.session_id.clone(),
            denied_count: output.denied_count(),
            usage: output.usage.clone(),
            abort,
            outcome: None,
        };
        let details = RunDetails {
            denied: output.denied,
            artifacts: claude
                .screenshots
                .into_iter()
                .map(|screenshot| RunArtifact {
                    id: self.ids.next_uuid(),
                    screenshot,
                    created_at: now,
                })
                .collect(),
        };
        (
            run.finished_with(report.outcome, report.end, Some(result), now),
            details,
        )
    }

    async fn save_new(&self, run: &Run, seating: Option<&Seating>) -> Result<(), AppError> {
        let Some(seating) = seating else {
            let change = self.repository.insert(run).await?;
            self.signal.notify(&change);
            return Ok(());
        };
        let started = self.repository.insert_member(run, seating).await?;
        self.signal.notify(&started.run);
        if let Some(change) = &started.team {
            self.signal.notify(change);
        }
        Ok(())
    }

    async fn save(&self, run: &Run, expected: Version) -> Result<(), AppError> {
        let change = self.repository.update(run, expected).await?;
        self.signal.notify(&change);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_domain_errors_to_stable_codes() {
        assert_eq!(
            transition(&RunError::InvalidLabel).code(),
            "run-label-invalid"
        );
        let finished = RunError::InvalidTransition {
            from: "failed",
            to: "lost",
        };
        assert_eq!(transition(&finished).code(), "run-finished");
    }

    #[test]
    fn specs_need_a_program_an_absolute_cwd_and_a_positive_timeout() {
        let valid = RunSpec {
            program: String::from("echo"),
            args: Vec::new(),
            cwd: std::env::temp_dir(),
            timeout: Some(Duration::from_secs(1)),
            env: RunEnv::default(),
            stdin: None,
            agent: None,
        };
        assert!(valid.validate().is_ok());
        let cases = [
            (
                RunSpec {
                    program: String::from(" "),
                    ..valid.clone()
                },
                "run-program-invalid",
            ),
            (
                RunSpec {
                    cwd: PathBuf::from("relative"),
                    ..valid.clone()
                },
                "run-cwd-invalid",
            ),
            (
                RunSpec {
                    timeout: Some(Duration::ZERO),
                    ..valid.clone()
                },
                "run-timeout-invalid",
            ),
        ];
        for (spec, code) in cases {
            assert_eq!(spec.validate().unwrap_err().code(), code);
        }
    }

    #[test]
    fn output_streams_have_wire_names() {
        assert_eq!(<&str>::from(OutputStream::Stderr), "stderr");
        assert_eq!("stdout".parse::<OutputStream>(), Ok(OutputStream::Stdout));
    }
}
