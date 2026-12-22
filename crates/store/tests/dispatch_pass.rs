#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::panic,
    clippy::assert_is_empty,
    clippy::cloned_ref_to_slice_refs,
    reason = "integration tests fail loudly"
)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use nullradix_app::accounts::{AccountFolders, AccountService};
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::budgets::{BudgetPorts, BudgetService};
use nullradix_app::comments::{Author, CommentService};
use nullradix_app::commits::{
    CommitRange, CommitRequest, CommitsRead, CommitsStatus, KeptBranch, NO_BRANCH_NO_COMMIT,
};
use nullradix_app::dispatch::accounts::{
    AccountLimits, AccountPause, AccountPauseRepository, AccountPick, AccountRequest, PauseReason,
    PickMode, UsageSampleRepository,
};
use nullradix_app::dispatch::assemble::{Dispatcher, DispatcherDeps, assemble};
use nullradix_app::dispatch::check_port::{CheckPort, CheckRequest};
use nullradix_app::dispatch::detached::{
    DetachedCreate, DetachedCreated, DetachedPurpose, DetachedRemove, DetachedRemoved,
    DetachedWorktreePort, detached_path, detached_subject,
};
use nullradix_app::dispatch::estimate_store::{self as estimate_store, EstimateStart};
use nullradix_app::dispatch::estimates::{ConfirmInput, SplitInput};
use nullradix_app::dispatch::local_time::LocalTime;
use nullradix_app::dispatch::merge_git::{
    BranchDeletion, DeleteBranch, HalfMerge, MergeGit, MergeOutcome, MergeRequest, MergedEarlier,
    SessionCheck, SessionVerdict, TargetTip,
};
use nullradix_app::dispatch::pause::{NoPauseHook, PauseHook, PauseKind};
use nullradix_app::dispatch::runs::{DispatchRuns, RunFilesPort};
use nullradix_app::dispatch::setup::{SetupFailure, SetupOutcome, SetupRequest, WorktreeSetupPort};
use nullradix_app::dispatch::titles::SubjectTitles;
use nullradix_app::dispatcher_config::DispatcherConfigService;
use nullradix_app::dispatcher_prompts::DispatcherPromptService;
use nullradix_app::notifier::{Notice, NoticeKind, NoticeSubject, Notifier};
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::{NewQuestion, QuestionService};
use nullradix_app::repositories::{BranchCreation, Located, RunnerService, not_a_git_project};
use nullradix_app::review::{
    BranchChanges, BranchFile, ChangedFile, FilePatch, ReviewParts, ReviewRequest, ReviewService,
    review_file_unknown,
};
use nullradix_app::runs::{
    OutputLine, OutputStream, RunDetails, RunFilter, RunProgress, RunService, RunSpec, RunnerPort,
};
use nullradix_app::secrets::testing::memory_vault;
use nullradix_app::session_detail::{
    ChangeRequest, DiffRequest, FileDiff, SessionChanges, TranscriptChunk, TranscriptRead,
    TranscriptSource, TranscriptSummary, change_not_found,
};
use nullradix_app::tickets::{
    NewTicket, TicketPatch, TicketRead, TicketRepository, TicketScope, TicketService,
    TicketSnapshot, TicketWrite, WriteOptions,
};
use nullradix_app::usage::{
    AccountStatus, AccountUsage, CodexAccounts, CodexCatalogRead, CodexLoginRead, CodexUsage,
    UsageReason, UsageWindow,
};
use nullradix_app::worktrees::{
    CreatedWorktree, EnsureWorktree, EnsuredWorktree, NewWorktree, RemoveWorktree, StartMode,
    WorktreeRemoval, WorktreeService,
};
use nullradix_app::{AppError, Change, ChangeSignal, Clock, UuidV7Generator};
use nullradix_domain::ticket_draft::TicketDraft;
use nullradix_domain::{
    Abort, AbortCategory, Account, Actor, ActorKind, AgentKind, Board, CheckReport, CheckResult,
    CheckStatus, CheckStep, ConfigDir, DispatchOutcome, EstimateMode, EstimateSource,
    EstimateState, EstimateValues, Id, Level, Run, RunEnd, RunKind, RunOutcome, RunResult, Runner,
    SetupState, SystemMarker, TicketEstimate, TicketStatus, Timestamp, Version, WorktreeSetupStep,
};
use nullradix_store::Store;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const START: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;

#[cfg(windows)]
const DRIVE: &str = "C:";
#[cfg(not(windows))]
const DRIVE: &str = "";
const ROOT: &str = if cfg!(windows) {
    "C:/work/arches"
} else {
    "/work/arches"
};

/// What `codex --version` answers, as told.
struct ScriptedCli {
    reply: Mutex<nullradix_app::dispatch::codex_cli::ProbeReply>,
    calls: AtomicUsize,
}

#[async_trait]
impl nullradix_app::dispatch::codex_cli::CliProbe for ScriptedCli {
    async fn version(&self, _command: &str) -> nullradix_app::dispatch::codex_cli::ProbeReply {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.reply.lock().unwrap().clone()
    }
}

/// The estimates of the store; settles can wait for each other at a barrier.
struct GatedEstimates {
    inner: Arc<Store>,
    /// While set, every settle waits here before it writes.
    barrier: Mutex<Option<Arc<tokio::sync::Barrier>>>,
    /// Settles that wrote.
    written: AtomicUsize,
    /// While set, every over-budget mark waits here before it writes.
    mark_barrier: Mutex<Option<Arc<tokio::sync::Barrier>>>,
    /// Makes every read of an estimate fail while set.
    get_fails: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl estimate_store::EstimateRepository for GatedEstimates {
    async fn get(
        &self,
        ticket: Id<nullradix_domain::Ticket>,
    ) -> Result<Option<TicketEstimate>, AppError> {
        if self.get_fails.load(Ordering::SeqCst) {
            return Err(AppError::unavailable(
                "estimate-read",
                "the estimate is gone",
            ));
        }
        estimate_store::EstimateRepository::get(self.inner.as_ref(), ticket).await
    }

    async fn running(&self) -> Result<Vec<estimate_store::RunningEstimate>, AppError> {
        estimate_store::EstimateRepository::running(self.inner.as_ref()).await
    }

    async fn planned_states(&self) -> Result<Vec<estimate_store::PlannedState>, AppError> {
        estimate_store::EstimateRepository::planned_states(self.inner.as_ref()).await
    }

    async fn budget_watch(&self) -> Result<Vec<estimate_store::BudgetWatch>, AppError> {
        estimate_store::EstimateRepository::budget_watch(self.inner.as_ref()).await
    }

    async fn finished_of_planned(&self) -> Result<Vec<estimate_store::PlannedEstimate>, AppError> {
        estimate_store::EstimateRepository::finished_of_planned(self.inner.as_ref()).await
    }

    async fn fail_runless(
        &self,
        values: &EstimateValues,
        at: Timestamp,
    ) -> Result<Vec<Change>, AppError> {
        estimate_store::EstimateRepository::fail_runless(self.inner.as_ref(), values, at).await
    }

    async fn similar_minutes(
        &self,
        project: &str,
        level: Level,
        since: Timestamp,
        limit: i64,
    ) -> Result<Vec<i64>, AppError> {
        estimate_store::EstimateRepository::similar_minutes(
            self.inner.as_ref(),
            project,
            level,
            since,
            limit,
        )
        .await
    }

    async fn recent(
        &self,
        project: &str,
        since: Timestamp,
        limit: i64,
    ) -> Result<Vec<nullradix_domain::estimate::PastTicket>, AppError> {
        estimate_store::EstimateRepository::recent(self.inner.as_ref(), project, since, limit).await
    }

    async fn start(&self, start: &EstimateStart) -> Result<Option<Change>, AppError> {
        estimate_store::EstimateRepository::start(self.inner.as_ref(), start).await
    }

    async fn settle(
        &self,
        ticket: Id<nullradix_domain::Ticket>,
        run: Id<Run>,
        state: EstimateState,
        values: &EstimateValues,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let barrier = self.barrier.lock().unwrap().clone();
        if let Some(barrier) = barrier {
            barrier.wait().await;
        }
        let change = estimate_store::EstimateRepository::settle(
            self.inner.as_ref(),
            ticket,
            run,
            state,
            values,
            at,
        )
        .await?;
        if change.is_some() {
            self.written.fetch_add(1, Ordering::SeqCst);
        }
        Ok(change)
    }

    async fn confirm(
        &self,
        ticket: Id<nullradix_domain::Ticket>,
        expected: Version,
        values: &EstimateValues,
        at: Timestamp,
    ) -> Result<Change, AppError> {
        estimate_store::EstimateRepository::confirm(
            self.inner.as_ref(),
            ticket,
            expected,
            values,
            at,
        )
        .await
    }

    async fn mark_stale(
        &self,
        ticket: Id<nullradix_domain::Ticket>,
        plan_hash: &str,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        estimate_store::EstimateRepository::mark_stale(self.inner.as_ref(), ticket, plan_hash, at)
            .await
    }

    async fn mark_over_budget(
        &self,
        ticket: Id<nullradix_domain::Ticket>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let barrier = self.mark_barrier.lock().unwrap().clone();
        if let Some(barrier) = barrier {
            barrier.wait().await;
        }
        estimate_store::EstimateRepository::mark_over_budget(self.inner.as_ref(), ticket, at).await
    }

    async fn set_actual_minutes(
        &self,
        ticket: Id<nullradix_domain::Ticket>,
        minutes: i64,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        estimate_store::EstimateRepository::set_actual_minutes(
            self.inner.as_ref(),
            ticket,
            minutes,
            at,
        )
        .await
    }
}

/// The moment, the offset of the local time from UTC in minutes, and a switch of that offset.
struct FakeClock(AtomicI64, std::sync::atomic::AtomicI32, Switch);

/// From the moment on the offset is the second value; no switch while the moment is `MAX`.
struct Switch(AtomicI64, std::sync::atomic::AtomicI32);

impl Clock for FakeClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

#[async_trait]
impl LocalTime for FakeClock {
    async fn offset_minutes(&self, at: Timestamp) -> i32 {
        if at.as_millis() >= self.2.0.load(Ordering::SeqCst) {
            self.2.1.load(Ordering::SeqCst)
        } else {
            self.1.load(Ordering::SeqCst)
        }
    }
}

/// Git and Claude double: created worktrees exist, runs stay alive.
#[derive(Default)]
struct Machine {
    folders: Mutex<HashSet<String>>,
    specs: Mutex<Vec<RunSpec>>,
    /// The next worktree creation waits for `create_release` when set.
    hold_create: Mutex<Option<Arc<Notify>>>,
    create_entered: Notify,
    fail_create: std::sync::atomic::AtomicBool,
    fail_start: std::sync::atomic::AtomicBool,
    /// The next run start waits for this gate when set.
    hold_start: Mutex<Option<Arc<Notify>>>,
    start_entered: Notify,
    cancelled: Mutex<Vec<Id<Run>>>,
    /// Output lines each run printed, oldest first.
    outputs: Mutex<HashMap<Id<Run>, Vec<OutputLine>>>,
    /// What git says about the branch; fails when `None`.
    changes: Mutex<Option<BranchChanges>>,
    patches: Mutex<HashMap<String, FilePatch>>,
    files: Mutex<HashMap<String, BranchFile>>,
    /// Roots and branches the review asked about.
    asked: Mutex<Vec<ReviewRequest>>,
    /// The checks kept beside each run.
    checks: Mutex<HashMap<Id<Run>, CheckReport>>,
    /// What the runner answers to a commits request; a branch that is gone when unset.
    commits: Mutex<Option<CommitsRead>>,
    /// Fails the next commits request.
    commits_error: Mutex<Option<AppError>>,
    /// The commits requests the runner got.
    commits_asked: Mutex<Vec<CommitRequest>>,
    /// Runs whose process is gone without a report.
    gone: Mutex<HashSet<Id<Run>>>,
}

#[async_trait]
impl RunnerPort for Machine {
    async fn check(&self, _spec: &RunSpec) -> Result<(), AppError> {
        Ok(())
    }

    async fn start(&self, _run: Id<Run>, spec: &RunSpec) -> Result<u32, AppError> {
        self.specs.lock().unwrap().push(spec.clone());
        if self.fail_start.load(Ordering::SeqCst) {
            return Err(AppError::unavailable(
                "claude-missing",
                "claude is not installed",
            ));
        }
        let gate = self.hold_start.lock().unwrap().take();
        if let Some(gate) = gate {
            self.start_entered.notify_one();
            gate.notified().await;
        }
        Ok(4242)
    }

    async fn cancel(&self, run: Id<Run>) -> Result<(), AppError> {
        self.cancelled.lock().unwrap().push(run);
        Ok(())
    }

    async fn progress(
        &self,
        run: Id<Run>,
        after: i64,
        limit: u32,
    ) -> Result<RunProgress, AppError> {
        let outputs = self.outputs.lock().unwrap();
        let lines = outputs
            .get(&run)
            .into_iter()
            .flatten()
            .filter(|line| line.seq > after)
            .take(limit as usize)
            .cloned()
            .collect();
        Ok(RunProgress {
            lines,
            more: false,
            report: None,
            alive: !self.gone.lock().unwrap().contains(&run),
        })
    }

    async fn locate(&self, path: &str) -> Result<Located, AppError> {
        let mut parts = path
            .trim_start_matches(DRIVE)
            .trim_start_matches('/')
            .split('/');
        match (parts.next(), parts.next()) {
            (Some("work"), Some(name)) if !name.is_empty() => Ok(Located {
                root: format!("{DRIVE}/work/{name}"),
                key: format!("{DRIVE}/work/{name}"),
                name: name.to_owned(),
            }),
            _ => Err(not_a_git_project(path)),
        }
    }

    async fn create_worktree(&self, request: &NewWorktree) -> Result<CreatedWorktree, AppError> {
        let gate = self.hold_create.lock().unwrap().take();
        if let Some(gate) = gate {
            self.create_entered.notify_one();
            gate.notified().await;
        }
        if self.fail_create.load(Ordering::SeqCst) {
            return Err(AppError::invalid("git-failed", "git is broken"));
        }
        self.folders.lock().unwrap().insert(request.path.clone());
        Ok(CreatedWorktree::default())
    }

    async fn folders_exist(&self, paths: &[String]) -> Result<Vec<bool>, AppError> {
        let folders = self.folders.lock().unwrap();
        Ok(paths
            .iter()
            .map(|path| path == ROOT || folders.contains(path))
            .collect())
    }

    async fn ensure_worktree(&self, request: &EnsureWorktree) -> Result<EnsuredWorktree, AppError> {
        if self.folders.lock().unwrap().insert(request.path.clone()) {
            Ok(EnsuredWorktree::Restored { moved_aside: None })
        } else {
            Ok(EnsuredWorktree::Present)
        }
    }

    async fn remove_worktree(
        &self,
        _request: &RemoveWorktree,
    ) -> Result<WorktreeRemoval, AppError> {
        Ok(WorktreeRemoval::Removed)
    }

    async fn read_transcript(
        &self,
        _request: &TranscriptRead,
    ) -> Result<Option<TranscriptChunk>, AppError> {
        Ok(None)
    }

    async fn transcript_facts(
        &self,
        _source: &TranscriptSource,
    ) -> Result<Option<TranscriptSummary>, AppError> {
        Ok(None)
    }

    async fn session_changes(&self, _request: &ChangeRequest) -> Result<SessionChanges, AppError> {
        Ok(SessionChanges::none())
    }

    async fn session_diff(&self, request: &DiffRequest) -> Result<FileDiff, AppError> {
        Err(change_not_found(&request.path))
    }

    async fn review_changes(&self, request: &ReviewRequest) -> Result<BranchChanges, AppError> {
        self.asked.lock().unwrap().push(request.clone());
        self.changes
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| AppError::invalid("git-failed", "git is broken"))
    }

    async fn review_patch(
        &self,
        _request: &ReviewRequest,
        path: &str,
    ) -> Result<FilePatch, AppError> {
        self.patches
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .ok_or_else(|| review_file_unknown(path, "branch"))
    }

    async fn review_file(
        &self,
        _root: &str,
        _branch: &str,
        path: &str,
    ) -> Result<BranchFile, AppError> {
        self.files
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .ok_or_else(|| review_file_unknown(path, "branch"))
    }

    async fn branch_commits(&self, request: &CommitRequest) -> Result<CommitsRead, AppError> {
        self.commits_asked.lock().unwrap().push(request.clone());
        if let Some(error) = self.commits_error.lock().unwrap().take() {
            return Err(error);
        }
        Ok(self
            .commits
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(CommitsRead::Missing))
    }

    async fn branches(&self, _root: &str) -> Result<Vec<String>, AppError> {
        Ok(Vec::new())
    }

    async fn create_branch(&self, _root: &str, _name: &str) -> Result<BranchCreation, AppError> {
        Err(AppError::unavailable("runner-failed", "creates no branch"))
    }
}

#[async_trait]
impl RunFilesPort for Machine {
    async fn read_screenshot(
        &self,
        _run: Id<Run>,
        _file: &str,
    ) -> Result<Option<Vec<u8>>, AppError> {
        Ok(None)
    }

    async fn read_checks(&self, run: Id<Run>) -> Result<Option<CheckReport>, AppError> {
        Ok(self.checks.lock().unwrap().get(&run).cloned())
    }

    async fn write_checks(&self, run: Id<Run>, report: &CheckReport) -> Result<(), AppError> {
        self.checks.lock().unwrap().insert(run, report.clone());
        Ok(())
    }
}

/// Why a folder with unsaved work is kept.
const DIRTY_REASON: &str = "uncommitted or untracked changes are kept (branch team/ARC-1/1)";

/// Detached worktrees the test sees: created folders exist until removed.
#[derive(Default)]
struct Detached {
    folders: Mutex<HashSet<String>>,
    created: Mutex<Vec<DetachedCreate>>,
    removed: Mutex<Vec<String>>,
    busy: std::sync::atomic::AtomicBool,
    keep: std::sync::atomic::AtomicBool,
    fail_create: std::sync::atomic::AtomicBool,
    /// Entries git still lists whose folder was deleted by hand.
    missing: Mutex<HashSet<String>>,
    /// Folders with changes no commit holds: removing one is refused.
    dirty: Mutex<HashSet<String>>,
}

#[async_trait]
impl DetachedWorktreePort for Detached {
    async fn create(&self, request: &DetachedCreate) -> Result<DetachedCreated, AppError> {
        if self.fail_create.load(Ordering::SeqCst) {
            return Err(AppError::invalid("git-failed", "git is broken"));
        }
        let path = detached_path(&request.root, request.purpose, &request.subject);
        if self.busy.load(Ordering::SeqCst) {
            let reason = String::from("a file is locked");
            return Ok(DetachedCreated::Busy { path, reason });
        }
        if self.dirty.lock().unwrap().contains(&path) {
            let reason = String::from(DIRTY_REASON);
            return Ok(DetachedCreated::Busy { path, reason });
        }
        self.created.lock().unwrap().push(request.clone());
        self.folders.lock().unwrap().insert(path.clone());
        Ok(DetachedCreated::Created {
            path,
            long_paths_enabled: false,
        })
    }

    async fn remove(&self, request: &DetachedRemove) -> Result<DetachedRemoved, AppError> {
        if self.keep.load(Ordering::SeqCst) {
            return Ok(DetachedRemoved::Kept(String::from("a file is locked")));
        }
        if self.dirty.lock().unwrap().contains(&request.path) {
            return Ok(DetachedRemoved::Kept(String::from(DIRTY_REASON)));
        }
        self.folders.lock().unwrap().remove(&request.path);
        self.missing.lock().unwrap().remove(&request.path);
        self.removed.lock().unwrap().push(request.path.clone());
        Ok(DetachedRemoved::Removed)
    }

    async fn list(&self, _root: &str, purpose: DetachedPurpose) -> Result<Vec<String>, AppError> {
        let mut folders: Vec<String> = self
            .folders
            .lock()
            .unwrap()
            .iter()
            .filter(|path| detached_subject(purpose, path).is_some())
            .cloned()
            .collect();
        folders.sort();
        Ok(folders)
    }

    async fn list_missing(
        &self,
        _root: &str,
        purpose: DetachedPurpose,
    ) -> Result<Vec<String>, AppError> {
        let mut paths: Vec<String> = self
            .missing
            .lock()
            .unwrap()
            .iter()
            .filter(|path| detached_subject(purpose, path).is_some())
            .cloned()
            .collect();
        paths.sort();
        Ok(paths)
    }
}

struct NoFolders;

#[async_trait]
impl AccountFolders for NoFolders {
    fn root(&self) -> String {
        String::from("/accounts")
    }

    async fn create(&self, slug: &nullradix_domain::AccountSlug) -> Result<ConfigDir, AppError> {
        Ok(ConfigDir::from_stored(format!(
            "/accounts/{}",
            slug.as_str()
        )))
    }

    async fn check(&self, _dir: &ConfigDir) -> Result<(), AppError> {
        Ok(())
    }

    fn key(&self, dir: &ConfigDir) -> String {
        dir.as_str().to_owned()
    }

    fn slug_key(&self, slug: &nullradix_domain::AccountSlug) -> String {
        format!("/accounts/{}", slug.as_str())
    }

    fn owns(&self, _dir: &ConfigDir) -> bool {
        true
    }

    async fn remove(&self, _dir: &ConfigDir) -> Result<(), AppError> {
        Ok(())
    }
}

/// Usage readings the test sets; a reading can wait for a gate.
#[derive(Default)]
struct FakeLimits {
    usage: Mutex<HashMap<Id<Account>, AccountUsage>>,
    /// The next reading waits for this gate when set.
    hold: Mutex<Option<Arc<Notify>>>,
    entered: Notify,
    /// The `fresh` flag of every reading asked for.
    fresh: Mutex<Vec<bool>>,
    /// Accounts whose folder has no login.
    logged_out: Mutex<HashSet<Id<Account>>>,
    /// Every account a reading or a login check was asked for.
    asked: Mutex<Vec<Id<Account>>>,
}

impl FakeLimits {
    fn set(&self, account: Id<Account>, five: u32, week: u32, resets: Option<Timestamp>) {
        let window = |percent| {
            Some(UsageWindow {
                percent,
                resets_at: resets,
            })
        };
        self.usage.lock().unwrap().insert(
            account,
            AccountUsage {
                reason: None,
                plan: None,
                five_hour: window(five),
                seven_day: window(week),
                fetched_at: None,
            },
        );
    }
}

#[async_trait]
impl AccountLimits for FakeLimits {
    async fn logged_in(&self, accounts: &[Account]) -> HashMap<Id<Account>, bool> {
        self.asked
            .lock()
            .unwrap()
            .extend(accounts.iter().map(Account::id));
        let out = self.logged_out.lock().unwrap();
        accounts
            .iter()
            .map(|account| (account.id(), !out.contains(&account.id())))
            .collect()
    }

    async fn status(&self, accounts: &[Account], fresh: bool) -> Vec<AccountStatus> {
        self.fresh.lock().unwrap().push(fresh);
        self.asked
            .lock()
            .unwrap()
            .extend(accounts.iter().map(Account::id));
        let gate = self.hold.lock().unwrap().take();
        if let Some(gate) = gate {
            self.entered.notify_one();
            gate.notified().await;
        }
        let usage = self.usage.lock().unwrap();
        accounts
            .iter()
            .map(|account| AccountStatus {
                account: account.id(),
                logged_in: true,
                email: None,
                folder: String::new(),
                usage: usage
                    .get(&account.id())
                    .cloned()
                    .unwrap_or_else(|| AccountUsage::unavailable(UsageReason::RequestFailed, None)),
            })
            .collect()
    }
}

/// Title reads of the status, counted.
struct CountedTitles {
    inner: Arc<Store>,
    reads: AtomicUsize,
}

#[async_trait]
impl SubjectTitles for CountedTitles {
    async fn titles(
        &self,
        tickets: &[nullradix_domain::TicketKey],
        questions: &[nullradix_domain::QuestionKey],
    ) -> Result<HashMap<String, String>, nullradix_app::AppError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.inner.titles(tickets, questions).await
    }
}

/// Pause storage adding a pause right after the next read, as another writer would.
struct InjectingPauses {
    inner: Arc<Store>,
    inject: Mutex<Option<AccountPause>>,
}

#[async_trait]
impl AccountPauseRepository for InjectingPauses {
    async fn all(&self) -> Result<Vec<AccountPause>, AppError> {
        let rows = self.inner.all().await?;
        let pause = self.inject.lock().unwrap().take();
        if let Some(pause) = pause {
            self.inner.put(&pause).await?;
        }
        Ok(rows)
    }

    async fn put(&self, pause: &AccountPause) -> Result<Change, AppError> {
        self.inner.put(pause).await
    }

    async fn remove(
        &self,
        account: Id<Account>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner.remove(account, at).await
    }

    async fn clear(&self, at: Timestamp) -> Result<Vec<Change>, AppError> {
        self.inner.clear(at).await
    }
}

/// The team store of the store; the next `give_parts` finds the team moved on by another writer.
struct RacingTeams {
    inner: Arc<Store>,
    lose_next_give: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl nullradix_app::teams::TeamRepository for RacingTeams {
    async fn insert_team(
        &self,
        new: &nullradix_app::teams::writes::NewTeam,
    ) -> Result<
        nullradix_app::teams::writes::Recorded<nullradix_app::teams::records::TeamRecord>,
        nullradix_app::teams::writes::TeamInsertError,
    > {
        nullradix_app::teams::TeamRepository::insert_team(self.inner.as_ref(), new).await
    }

    async fn update_team(
        &self,
        team: &nullradix_app::teams::records::TeamRecord,
        at: Timestamp,
    ) -> Result<
        Option<nullradix_app::teams::writes::Recorded<nullradix_app::teams::records::TeamRecord>>,
        AppError,
    > {
        nullradix_app::teams::TeamRepository::update_team(self.inner.as_ref(), team, at).await
    }

    async fn team(
        &self,
        id: nullradix_domain::Id<nullradix_domain::Team>,
    ) -> Result<Option<nullradix_app::teams::records::TeamRecord>, AppError> {
        nullradix_app::teams::TeamRepository::team(self.inner.as_ref(), id).await
    }

    async fn active_team(
        &self,
        ticket: nullradix_domain::Id<nullradix_domain::Ticket>,
    ) -> Result<Option<nullradix_app::teams::records::TeamRecord>, AppError> {
        nullradix_app::teams::TeamRepository::active_team(self.inner.as_ref(), ticket).await
    }

    async fn latest_team(
        &self,
        ticket: nullradix_domain::Id<nullradix_domain::Ticket>,
    ) -> Result<Option<nullradix_app::teams::records::TeamRecord>, AppError> {
        nullradix_app::teams::TeamRepository::latest_team(self.inner.as_ref(), ticket).await
    }

    async fn spend(
        &self,
        team: nullradix_domain::Id<nullradix_domain::Team>,
    ) -> Result<nullradix_domain::Spend, AppError> {
        nullradix_app::teams::TeamRepository::spend(self.inner.as_ref(), team).await
    }

    async fn active_teams(
        &self,
    ) -> Result<Vec<nullradix_app::teams::records::TeamRecord>, AppError> {
        nullradix_app::teams::TeamRepository::active_teams(self.inner.as_ref()).await
    }

    async fn passed_teams(
        &self,
    ) -> Result<Vec<nullradix_app::teams::records::TeamRecord>, AppError> {
        nullradix_app::teams::TeamRepository::passed_teams(self.inner.as_ref()).await
    }

    async fn passed_teams_without_merge(
        &self,
    ) -> Result<Vec<nullradix_app::teams::records::TeamRecord>, AppError> {
        nullradix_app::teams::TeamRepository::passed_teams_without_merge(self.inner.as_ref()).await
    }

    async fn ticket_key(
        &self,
        ticket: nullradix_domain::Id<nullradix_domain::Ticket>,
    ) -> Result<Option<nullradix_domain::TicketKey>, AppError> {
        nullradix_app::teams::TeamRepository::ticket_key(self.inner.as_ref(), ticket).await
    }

    async fn active_ticket_keys(&self) -> Result<HashSet<String>, AppError> {
        nullradix_app::teams::TeamRepository::active_ticket_keys(self.inner.as_ref()).await
    }

    async fn passed_ticket_keys(&self) -> Result<HashSet<String>, AppError> {
        nullradix_app::teams::TeamRepository::passed_ticket_keys(self.inner.as_ref()).await
    }

    async fn parts(
        &self,
        team: nullradix_domain::Id<nullradix_domain::Team>,
        round: u32,
    ) -> Result<Vec<nullradix_app::teams::records::TeamPartRecord>, AppError> {
        nullradix_app::teams::TeamRepository::parts(self.inner.as_ref(), team, round).await
    }

    async fn members(
        &self,
        team: nullradix_domain::Id<nullradix_domain::Team>,
    ) -> Result<Vec<nullradix_app::teams::records::TeamMemberRecord>, AppError> {
        nullradix_app::teams::TeamRepository::members(self.inner.as_ref(), team).await
    }

    async fn open_mergers(
        &self,
    ) -> Result<Vec<nullradix_app::teams::records::TeamMemberRecord>, AppError> {
        nullradix_app::teams::TeamRepository::open_mergers(self.inner.as_ref()).await
    }

    async fn member(
        &self,
        run: nullradix_domain::Id<nullradix_domain::Run>,
    ) -> Result<Option<nullradix_app::teams::records::TeamMemberRecord>, AppError> {
        nullradix_app::teams::TeamRepository::member(self.inner.as_ref(), run).await
    }

    async fn settle_member(
        &self,
        run: nullradix_domain::Id<nullradix_domain::Run>,
        at: Timestamp,
    ) -> Result<nullradix_app::teams::writes::Recorded<bool>, AppError> {
        nullradix_app::teams::TeamRepository::settle_member(self.inner.as_ref(), run, at).await
    }

    async fn settle_member_with(
        &self,
        run: nullradix_domain::Id<nullradix_domain::Run>,
        at: Timestamp,
        part: Option<&nullradix_app::teams::records::TeamPartRecord>,
        team: Option<&nullradix_app::teams::records::TeamRecord>,
    ) -> Result<nullradix_app::teams::writes::Recorded<bool>, AppError> {
        nullradix_app::teams::TeamRepository::settle_member_with(
            self.inner.as_ref(),
            run,
            at,
            part,
            team,
        )
        .await
    }

    async fn update_part(
        &self,
        part: &nullradix_app::teams::records::TeamPartRecord,
        at: Timestamp,
    ) -> Result<
        Option<
            nullradix_app::teams::writes::Recorded<nullradix_app::teams::records::TeamPartRecord>,
        >,
        AppError,
    > {
        nullradix_app::teams::TeamRepository::update_part(self.inner.as_ref(), part, at).await
    }

    async fn give_parts(
        &self,
        team: &nullradix_app::teams::records::TeamRecord,
        resets: &[nullradix_app::teams::records::TeamPartRecord],
        parts: &[nullradix_app::teams::records::TeamPartRecord],
        next: &nullradix_app::teams::records::TeamRecord,
        at: Timestamp,
    ) -> Result<
        Option<nullradix_app::teams::writes::Recorded<nullradix_app::teams::records::TeamRecord>>,
        AppError,
    > {
        if self.lose_next_give.swap(false, Ordering::SeqCst) {
            // another resume wins the team write first
            let mut won = team.clone();
            won.state = nullradix_domain::TeamState::Building;
            won.hold_reason = None;
            nullradix_app::teams::TeamRepository::update_team(self.inner.as_ref(), &won, at)
                .await?;
        }
        nullradix_app::teams::TeamRepository::give_parts(
            self.inner.as_ref(),
            team,
            resets,
            parts,
            next,
            at,
        )
        .await
    }

    async fn merge_part(
        &self,
        merged: &nullradix_app::teams::writes::MergedPart<'_>,
    ) -> Result<Option<nullradix_app::teams::writes::PartMerged>, AppError> {
        nullradix_app::teams::TeamRepository::merge_part(self.inner.as_ref(), merged).await
    }

    async fn insert_round(
        &self,
        round: &nullradix_app::teams::records::TeamRoundRecord,
        at: Timestamp,
    ) -> Result<nullradix_app::teams::writes::Recorded<bool>, AppError> {
        nullradix_app::teams::TeamRepository::insert_round(self.inner.as_ref(), round, at).await
    }

    async fn update_round(
        &self,
        round: &nullradix_app::teams::records::TeamRoundRecord,
        at: Timestamp,
    ) -> Result<nullradix_app::teams::writes::Recorded<bool>, AppError> {
        nullradix_app::teams::TeamRepository::update_round(self.inner.as_ref(), round, at).await
    }

    async fn rounds(
        &self,
        team: nullradix_domain::Id<nullradix_domain::Team>,
    ) -> Result<Vec<nullradix_app::teams::records::TeamRoundRecord>, AppError> {
        nullradix_app::teams::TeamRepository::rounds(self.inner.as_ref(), team).await
    }
}

/// The run store of the store, failing single run reads while its flag is set.
struct FlakyRuns {
    inner: Arc<Store>,
    fail_get: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait]
impl nullradix_app::runs::RunRepository for FlakyRuns {
    async fn insert(&self, run: &nullradix_domain::Run) -> Result<nullradix_app::Change, AppError> {
        nullradix_app::runs::RunRepository::insert(self.inner.as_ref(), run).await
    }

    async fn insert_member(
        &self,
        run: &nullradix_domain::Run,
        seating: &nullradix_app::teams::Seating,
    ) -> Result<nullradix_app::teams::MemberStarted, nullradix_app::teams::TeamInsertError> {
        nullradix_app::runs::RunRepository::insert_member(self.inner.as_ref(), run, seating).await
    }

    async fn update_with(
        &self,
        run: &nullradix_domain::Run,
        expected: nullradix_domain::Version,
        details: &RunDetails,
    ) -> Result<nullradix_app::Change, AppError> {
        nullradix_app::runs::RunRepository::update_with(self.inner.as_ref(), run, expected, details)
            .await
    }

    async fn get(&self, id: Id<Run>) -> Result<Option<nullradix_domain::Run>, AppError> {
        if self.fail_get.load(Ordering::SeqCst) {
            return Err(AppError::unavailable("store-down", "the store is down"));
        }
        nullradix_app::runs::RunRepository::get(self.inner.as_ref(), id).await
    }

    async fn list(&self, limit: u32) -> Result<Vec<nullradix_domain::Run>, AppError> {
        nullradix_app::runs::RunRepository::list(self.inner.as_ref(), limit).await
    }

    async fn find(
        &self,
        filter: &RunFilter,
        limit: u32,
    ) -> Result<Vec<nullradix_domain::Run>, AppError> {
        nullradix_app::runs::RunRepository::find(self.inner.as_ref(), filter, limit).await
    }

    async fn active(&self) -> Result<Vec<nullradix_domain::Run>, AppError> {
        nullradix_app::runs::RunRepository::active(self.inner.as_ref()).await
    }

    async fn unevaluated(&self, limit: u32) -> Result<Vec<nullradix_domain::Run>, AppError> {
        nullradix_app::runs::RunRepository::unevaluated(self.inner.as_ref(), limit).await
    }

    async fn denied_tools(
        &self,
        id: Id<Run>,
    ) -> Result<Vec<nullradix_domain::DeniedTool>, AppError> {
        nullradix_app::runs::RunRepository::denied_tools(self.inner.as_ref(), id).await
    }

    async fn artifacts(
        &self,
        id: Id<Run>,
    ) -> Result<Vec<nullradix_app::runs::RunArtifact>, AppError> {
        nullradix_app::runs::RunRepository::artifacts(self.inner.as_ref(), id).await
    }
}

/// Git double for the merge: answers come from the test, requests are kept.
#[derive(Default)]
struct ScriptedGit {
    /// The branch is gone.
    gone: std::sync::atomic::AtomicBool,
    merges: Mutex<std::collections::VecDeque<MergeOutcome>>,
    earlier: Mutex<Option<MergedEarlier>>,
    integrated: std::sync::atomic::AtomicBool,
    created: Mutex<Option<String>>,
    /// The next `ensure_target` fails with this error.
    target_error: Mutex<Option<AppError>>,
    deletion: Mutex<Option<BranchDeletion>>,
    requests: Mutex<Vec<MergeRequest>>,
    deleted: Mutex<Vec<DeleteBranch>>,
    /// The next merge waits for this gate when set.
    hold_merge: Mutex<Option<Arc<Notify>>>,
    merge_entered: Notify,
    /// The next merge fails with this error.
    fail_merge: Mutex<Option<AppError>>,
    /// Every merge of this branch fails.
    fail_branch: Mutex<Option<String>>,
    /// Calls of `branch_tip` and `integrated`.
    probes: std::sync::atomic::AtomicUsize,
    /// Where the target stands; none reads as the first commit.
    tip: Mutex<Option<String>>,
    /// Whether a merge session left the branch resolved.
    resolved: std::sync::atomic::AtomicBool,
    /// The commit and the folder each resolved check was asked about.
    checked: Mutex<Vec<(String, String, Option<String>)>>,
    /// The flag the next target read sets, to fail the write after it.
    arm: Mutex<Option<Arc<std::sync::atomic::AtomicBool>>>,
    /// A verdict replacing the resolved flag.
    verdict: Mutex<Option<SessionVerdict>>,
    /// The target stands on another branch than the session solved for.
    switched: std::sync::atomic::AtomicBool,
    /// The `team/` branches that exist, each with whether the ticket branch holds it.
    team_branches: Mutex<std::collections::BTreeMap<String, bool>>,
    /// Where a `team/` branch stands; a missing one stands at `ptip-<branch>`.
    team_tips: Mutex<HashMap<String, String>>,
    /// The part tips the ticket branch holds; a merge of a part adds its tip.
    contained: Mutex<HashSet<String>>,
    /// The folders `abort_merge` was asked about, and whether it finds a merge to undo.
    aborts: Mutex<Vec<String>>,
    /// The heads `abort_merge` was told to undo, and a foreign merge head it finds instead.
    abort_heads: Mutex<Vec<String>>,
    foreign_merge: Mutex<Option<String>>,
    abort_finds: std::sync::atomic::AtomicBool,
    /// Makes `abort_merge` fail while set.
    abort_fails: std::sync::atomic::AtomicBool,
    /// Merges of parts so far; the ticket branch stands at `tip-after-<n>` after the n-th.
    part_merges: std::sync::atomic::AtomicUsize,
    /// Every folder holds changes no commit holds while set.
    unclean: std::sync::atomic::AtomicBool,
    /// The base branch cannot be read while set.
    no_base: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl MergeGit for ScriptedGit {
    async fn branches_under(&self, _root: &str, prefix: &str) -> Result<Vec<String>, AppError> {
        let found = self.team_branches.lock().unwrap();
        Ok(found
            .keys()
            .filter(|name| name.starts_with(prefix))
            .cloned()
            .collect())
    }

    async fn ensure_target(&self, _root: &str, _target: &str) -> Result<Option<String>, AppError> {
        if let Some(error) = self.target_error.lock().unwrap().take() {
            return Err(error);
        }
        Ok(self.created.lock().unwrap().take())
    }

    async fn branch_tip(&self, _root: &str, branch: &str) -> Result<Option<String>, AppError> {
        self.probes.fetch_add(1, Ordering::SeqCst);
        if branch.starts_with("team/") {
            let found = self.team_branches.lock().unwrap().contains_key(branch);
            let tip = self.team_tips.lock().unwrap().get(branch).cloned();
            return Ok(found.then(|| tip.unwrap_or_else(|| format!("ptip-{branch}"))));
        }
        let merged = self.part_merges.load(Ordering::SeqCst);
        let tip = match merged {
            0 => String::from("tip0001"),
            merged => format!("tip-after-{merged}"),
        };
        Ok((!self.gone.load(Ordering::SeqCst)).then_some(tip))
    }

    async fn integrated(
        &self,
        _root: &str,
        branch: &str,
        _target: Option<&str>,
    ) -> Result<bool, AppError> {
        self.probes.fetch_add(1, Ordering::SeqCst);
        if branch.starts_with("team/") {
            let found = self.team_branches.lock().unwrap().get(branch).copied();
            return Ok(found.unwrap_or(false));
        }
        Ok(self.integrated.load(Ordering::SeqCst))
    }

    async fn merged_earlier(
        &self,
        _root: &str,
        _branch: &str,
        _target: Option<&str>,
    ) -> Result<Option<MergedEarlier>, AppError> {
        Ok(self.earlier.lock().unwrap().clone())
    }

    async fn target_tip(
        &self,
        _root: &str,
        target: Option<&str>,
    ) -> Result<Option<TargetTip>, AppError> {
        if self.no_base.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let tip = self.tip.lock().unwrap().clone();
        if let Some(flag) = self.arm.lock().unwrap().take() {
            flag.store(true, Ordering::SeqCst);
        }
        Ok(Some(TargetTip {
            into: target.unwrap_or("main").to_owned(),
            tip: tip.unwrap_or_else(|| String::from("head0001")),
        }))
    }

    async fn session_resolved(&self, check: &SessionCheck<'_>) -> Result<SessionVerdict, AppError> {
        self.checked.lock().unwrap().push((
            check.target_head.to_owned(),
            check.folder.to_owned(),
            check.branch_tip.map(str::to_owned),
        ));
        if let Some(verdict) = self.verdict.lock().unwrap().clone() {
            return Ok(verdict);
        }
        Ok(if self.resolved.load(Ordering::SeqCst) {
            SessionVerdict::Resolved
        } else {
            SessionVerdict::TargetMissing
        })
    }

    async fn branch_contains(
        &self,
        _root: &str,
        _branch: &str,
        commit: &str,
    ) -> Result<bool, AppError> {
        // a part tip is in the ticket branch only when a merge or the test put it there
        if commit.starts_with("ptip-") {
            return Ok(self.contained.lock().unwrap().contains(commit));
        }
        Ok(!self.switched.load(Ordering::SeqCst))
    }

    async fn merge(&self, request: &MergeRequest) -> Result<MergeOutcome, AppError> {
        self.requests.lock().unwrap().push(request.clone());
        if self.fail_branch.lock().unwrap().as_deref() == Some(request.branch.as_str()) {
            return Err(AppError::conflict("git-failed", "branch locked"));
        }
        if let Some(error) = self.fail_merge.lock().unwrap().take() {
            return Err(error);
        }
        let gate = self.hold_merge.lock().unwrap().take();
        if let Some(gate) = gate {
            self.merge_entered.notify_one();
            gate.notified().await;
        }
        let scripted = self.merges.lock().unwrap().pop_front();
        let tip = if request.branch.starts_with("team/") {
            let known = self.team_tips.lock().unwrap().get(&request.branch).cloned();
            known.unwrap_or_else(|| format!("ptip-{}", request.branch))
        } else {
            String::from("tip0001")
        };
        let merged = scripted.unwrap_or_else(|| MergeOutcome::Merged {
            into: request
                .target
                .clone()
                .unwrap_or_else(|| String::from("main")),
            commit: String::from("abc1234"),
            tip,
            warning: None,
        });
        if let MergeOutcome::Merged { tip, .. } = &merged
            && request.branch.starts_with("team/")
        {
            self.contained.lock().unwrap().insert(tip.clone());
            self.part_merges.fetch_add(1, Ordering::SeqCst);
        }
        Ok(merged)
    }

    async fn abort_merge(&self, folder: &str, head: &str) -> Result<HalfMerge, AppError> {
        self.aborts.lock().unwrap().push(folder.to_owned());
        self.abort_heads.lock().unwrap().push(head.to_owned());
        if self.abort_fails.load(Ordering::SeqCst) {
            return Err(AppError::unavailable("abort-failed", "git is busy"));
        }
        if let Some(found) = self.foreign_merge.lock().unwrap().clone() {
            return Ok(HalfMerge::Foreign(found));
        }
        Ok(if self.abort_finds.load(Ordering::SeqCst) {
            HalfMerge::Undone
        } else {
            HalfMerge::Absent
        })
    }

    async fn clean(&self, _folder: &str) -> Result<bool, AppError> {
        Ok(!self.unclean.load(Ordering::SeqCst))
    }

    async fn delete_merged(&self, request: &DeleteBranch) -> Result<BranchDeletion, AppError> {
        self.deleted.lock().unwrap().push(request.clone());
        let deletion = self
            .deletion
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(BranchDeletion::Deleted);
        if deletion == BranchDeletion::Deleted {
            self.team_branches.lock().unwrap().remove(&request.branch);
        }
        Ok(deletion)
    }
}

/// Setup double holding every setup until the test lets it go.
#[derive(Default)]
struct ScriptedSetup {
    runs: Mutex<Vec<SetupRequest>>,
    failure: Mutex<Option<SetupFailure>>,
    panics: Mutex<bool>,
    entered: Notify,
    release: Mutex<Option<Arc<Notify>>>,
}

#[async_trait]
impl WorktreeSetupPort for ScriptedSetup {
    async fn run(
        &self,
        request: &SetupRequest,
        cancel: &CancellationToken,
    ) -> Result<SetupOutcome, AppError> {
        self.runs.lock().unwrap().push(request.clone());
        assert!(!*self.panics.lock().unwrap(), "the setup crashed");
        self.entered.notify_one();
        let gate = self.release.lock().unwrap().clone();
        if let Some(gate) = gate {
            tokio::select! {
                () = gate.notified() => {}
                () = cancel.cancelled() => return Ok(SetupOutcome::Cancelled),
            }
        }
        Ok(match self.failure.lock().unwrap().clone() {
            Some(failure) => SetupOutcome::Failed(failure),
            None => SetupOutcome::Done,
        })
    }
}

/// Status, exit code and output a scripted check ends with.
type CheckEnd = (CheckStatus, Option<i32>, String);

/// Check double: each step ends as scripted, after the test lets it go when gated.
#[derive(Default)]
struct ScriptedChecks {
    runs: Mutex<Vec<CheckRequest>>,
    /// Per command: status, exit code and output; a missing command passes.
    script: Mutex<HashMap<String, CheckEnd>>,
    entered: Notify,
    release: Mutex<Option<Arc<Notify>>>,
}

#[async_trait]
impl CheckPort for ScriptedChecks {
    async fn run(
        &self,
        request: &CheckRequest,
        cancel: &CancellationToken,
    ) -> Result<Option<CheckReport>, AppError> {
        self.runs.lock().unwrap().push(request.clone());
        self.entered.notify_one();
        let gate = self.release.lock().unwrap().clone();
        if let Some(gate) = gate {
            tokio::select! {
                () = gate.notified() => {}
                () = cancel.cancelled() => return Ok(None),
            }
        }
        let script = self.script.lock().unwrap().clone();
        let mut results: Vec<CheckResult> = Vec::new();
        for step in &request.steps {
            let skipped = results.iter().any(|done| done.required && done.failed());
            let (status, code, output) = if skipped {
                (CheckStatus::Skipped, None, String::new())
            } else {
                script.get(&step.run).cloned().unwrap_or((
                    CheckStatus::Passed,
                    Some(0),
                    String::from("ok"),
                ))
            };
            results.push(CheckResult {
                cwd: step.cwd.clone(),
                run: step.run.clone(),
                required: step.required,
                status,
                code,
                output,
                duration_ms: 1,
            });
        }
        Ok(Some(CheckReport { results }))
    }
}

/// Ticket reads changing one ticket right after the next list, as a person would.
struct Hooked {
    inner: Arc<Store>,
    bump: Mutex<Option<String>>,
    /// This run ends right after the next list, between the settling and the starts of a pass.
    finish_on_list: Mutex<Option<Id<Run>>>,
    /// A person renames this ticket right after its nth read from now; that read stays stale.
    rename_on_get: Mutex<Option<(String, usize)>>,
    /// Reads of a ticket blocked by a failed setup, comment included, fail while set.
    fail_setup_block_reads: std::sync::atomic::AtomicBool,
    /// The next write fails once.
    fail_next_begin: Arc<std::sync::atomic::AtomicBool>,
    plain: TicketService,
    actor: Actor,
}

#[async_trait]
impl TicketRepository for Hooked {
    async fn begin(&self) -> Result<Box<dyn TicketWrite>, AppError> {
        if self.fail_next_begin.swap(false, Ordering::SeqCst) {
            return Err(AppError::unavailable("write-failed", "the write failed"));
        }
        self.inner.begin().await
    }

    async fn cards(
        &self,
        scope: TicketScope,
    ) -> Result<nullradix_app::tickets::CardSnapshot, AppError> {
        self.inner.cards(scope).await
    }

    async fn list(&self, scope: TicketScope) -> Result<TicketSnapshot, AppError> {
        let snapshot = self.inner.list(scope).await?;
        let ending = self.finish_on_list.lock().unwrap().take();
        if let Some(id) = ending {
            let Some(run) =
                nullradix_app::runs::RunRepository::get(self.inner.as_ref(), id).await?
            else {
                return Err(AppError::unavailable("run-gone", "the run to end is gone"));
            };
            let end = RunEnd {
                exit_code: Some(0),
                error: None,
            };
            let next = run
                .finished(
                    RunOutcome::Succeeded,
                    end,
                    Timestamp::from_millis(START + 1),
                )
                .map_err(AppError::internal)?;
            nullradix_app::runs::RunRepository::update(self.inner.as_ref(), &next, run.version())
                .await?;
        }
        let key = self.bump.lock().unwrap().take();
        if let Some(key) = key {
            let version = self.plain.get(&key).await?.view.ticket.record().version;
            let patch = TicketPatch {
                title: Some(String::from("Renamed")),
                ..TicketPatch::default()
            };
            self.plain
                .update(&key, &patch, &self.actor, version, FORCE)
                .await?;
        }
        Ok(snapshot)
    }

    async fn get(&self, key: &nullradix_domain::TicketKey) -> Result<Option<TicketRead>, AppError> {
        let read = self.inner.get(key).await?;
        let blocked = read.as_ref().is_some_and(|read| {
            read.row.ticket.record().status == nullradix_domain::TicketStatus::Blocked
                && read.comments.iter().any(|line| {
                    line.comment.record().system_marker
                        == Some(nullradix_domain::SystemMarker::Setup)
                })
        });
        if blocked && self.fail_setup_block_reads.load(Ordering::SeqCst) {
            return Err(AppError::unavailable("read-failed", "the read failed"));
        }
        let rename = {
            let mut armed = self.rename_on_get.lock().unwrap();
            match armed.as_mut() {
                Some((armed_key, reads)) if *armed_key == key.to_string() => {
                    *reads -= 1;
                    (*reads == 0).then(|| armed_key.clone())
                }
                _ => None,
            }
        };
        if let Some(key) = rename {
            *self.rename_on_get.lock().unwrap() = None;
            let version = self.plain.get(&key).await?.view.ticket.record().version;
            let patch = TicketPatch {
                title: Some(String::from("Renamed")),
                ..TicketPatch::default()
            };
            self.plain
                .update(&key, &patch, &self.actor, version, FORCE)
                .await?;
        }
        Ok(read)
    }
}

/// Notices the dispatcher showed.
#[derive(Default)]
struct Notices(Mutex<Vec<Notice>>);

#[async_trait]
impl Notifier for Notices {
    async fn notify(&self, notice: &Notice) -> Result<(), AppError> {
        self.0.lock().unwrap().push(notice.clone());
        Ok(())
    }
}

/// The rules files Codex runs got, as the daemon would write them to the Codex home.
#[derive(Default)]
struct Rules {
    written: Mutex<Vec<String>>,
}

#[async_trait]
impl CodexAccounts for Rules {
    async fn login(&self, _dir: Option<&nullradix_domain::ConfigDir>) -> CodexLoginRead {
        CodexLoginRead::Missing
    }

    async fn limits(&self, _dir: Option<&nullradix_domain::ConfigDir>) -> Option<CodexUsage> {
        None
    }

    fn folder(&self, _dir: Option<&nullradix_domain::ConfigDir>) -> String {
        String::new()
    }

    async fn ensure_rules(
        &self,
        _dir: Option<&nullradix_domain::ConfigDir>,
        content: &str,
    ) -> Result<(), String> {
        self.written.lock().unwrap().push(content.to_owned());
        Ok(())
    }

    async fn models(&self, _dir: Option<&nullradix_domain::ConfigDir>) -> Option<CodexCatalogRead> {
        None
    }
}

/// The team templates of the tests: the built-in one until a test changes them.
struct Templates {
    list: Mutex<Vec<nullradix_domain::TeamTemplate>>,
    by_default: std::sync::atomic::AtomicBool,
    /// The store of the templates fails.
    broken: std::sync::atomic::AtomicBool,
}

impl Templates {
    fn new() -> Self {
        Self {
            list: Mutex::new(vec![nullradix_domain::team::default_template()]),
            by_default: std::sync::atomic::AtomicBool::new(false),
            broken: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn check(&self) -> Result<(), AppError> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(AppError::unavailable("store-broken", "the store is broken"));
        }
        Ok(())
    }
}

#[async_trait]
impl nullradix_app::teams::TeamTemplateSource for Templates {
    async fn templates(
        &self,
        _project: Id<nullradix_domain::Project>,
    ) -> Result<Vec<nullradix_domain::TeamTemplate>, AppError> {
        self.check()?;
        Ok(self.list.lock().unwrap().clone())
    }

    async fn by_default(&self, _project: Id<nullradix_domain::Project>) -> Result<bool, AppError> {
        self.check()?;
        Ok(self.by_default.load(Ordering::SeqCst))
    }
}

type Rebuild = Arc<dyn Fn() -> Dispatcher + Send + Sync>;

struct Fixture {
    /// Builds the dispatcher again on the same store, as a restart does.
    rebuild: Rebuild,
    racing: Arc<RacingTeams>,
    templates: Arc<Templates>,
    catalog: Arc<nullradix_app::teams::TeamCatalog>,
    rules: Arc<Rules>,
    notices: Arc<Notices>,
    hook: Arc<Hooked>,
    clock: Arc<FakeClock>,
    machine: Arc<Machine>,
    git: Arc<ScriptedGit>,
    setup: Arc<ScriptedSetup>,
    checks: Arc<ScriptedChecks>,
    detached: Arc<Detached>,
    dispatcher: Dispatcher,
    accounts: Arc<AccountService>,
    limits: Arc<FakeLimits>,
    pauses: Arc<InjectingPauses>,
    titles: Arc<CountedTitles>,
    config: Arc<DispatcherConfigService>,
    tickets: Arc<TicketService>,
    comments: Arc<CommentService>,
    questions: Arc<QuestionService>,
    worktrees: Arc<WorktreeService>,
    reviews: Arc<ReviewService>,
    runs: Arc<RunService>,
    /// Reads of one run fail with a store error while set.
    run_reads: Arc<std::sync::atomic::AtomicBool>,
    prompts: Arc<DispatcherPromptService>,
    budgets: Arc<BudgetService>,
    runners: Arc<RunnerService>,
    estimates: Arc<GatedEstimates>,
    cli: Arc<ScriptedCli>,
    /// The second project and its board, once a test asks for them.
    bridges: std::sync::Mutex<Option<(Id<nullradix_domain::Project>, Id<Board>)>>,
    local: Id<Runner>,
    person: Actor,
    board: Board,
    store: Arc<Store>,
}

async fn fixture() -> Fixture {
    fixture_with(true).await
}

/// A fixture whose estimates and by-default switch may start teams, or not.
async fn fixture_with(automatic: bool) -> Fixture {
    fixture_from(automatic, false).await
}

/// A fixture whose teams read the templates and the switch from the stored catalog.
async fn fixture_stored() -> Fixture {
    fixture_from(true, true).await
}

async fn fixture_from(automatic: bool, stored: bool) -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let clock = Arc::new(FakeClock(
        AtomicI64::new(START),
        std::sync::atomic::AtomicI32::new(0),
        Switch(
            AtomicI64::new(i64::MAX),
            std::sync::atomic::AtomicI32::new(0),
        ),
    ));
    let ids = Arc::new(UuidV7Generator);
    let machine = Arc::new(Machine::default());
    let setup = Arc::new(ScriptedSetup::default());
    let checks = Arc::new(ScriptedChecks::default());
    let detached = Arc::new(Detached::default());
    let git = Arc::new(ScriptedGit::default());
    let runners = Arc::new(
        RunnerService::start(
            store.clone(),
            store.clone(),
            machine.clone(),
            clock.clone(),
            ids.clone(),
            signal.clone(),
        )
        .await
        .unwrap(),
    );
    let local = runners.local().id();
    let person = local_person(store.as_ref(), "anna", ids.as_ref(), clock.as_ref())
        .await
        .unwrap();
    let projects = ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone());
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        runners.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let project = projects.create("ARC", "Arches").await.unwrap();
    let created = boards.create(project.id(), "Main", &person).await.unwrap();
    let board = boards
        .set_repository(
            project.id(),
            created.board.id(),
            local,
            ROOT,
            Version::INITIAL,
        )
        .await
        .unwrap()
        .board;
    let hook = Arc::new(Hooked {
        inner: store.clone(),
        bump: Mutex::new(None),
        finish_on_list: Mutex::new(None),
        rename_on_get: Mutex::new(None),
        fail_setup_block_reads: std::sync::atomic::AtomicBool::new(false),
        fail_next_begin: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        plain: TicketService::new(
            store.clone(),
            store.clone(),
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
        actor: person.clone(),
    });
    let tickets = Arc::new(TicketService::new(
        hook.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let comments = Arc::new(CommentService::new(
        hook.clone(),
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let questions = Arc::new(QuestionService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let worktrees = Arc::new(WorktreeService::new(
        tickets.clone(),
        store.clone(),
        store.clone(),
        runners.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let reviews = Arc::new(ReviewService::new(ReviewParts {
        tickets: tickets.clone(),
        worktrees: store.clone(),
        runners: runners.clone(),
        reviews: store.clone(),
        merge_jobs: store.clone(),
        clock: clock.clone(),
        ids: ids.clone(),
        signal: signal.clone(),
    }));
    let config = Arc::new(DispatcherConfigService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    // estimates have their own tests; the others count the runs they expect
    let view = config.get().await.unwrap();
    let mut settings = view.config;
    settings.estimator.enabled = false;
    config.update(settings, view.version, None).await.unwrap();
    let accounts = Arc::new(AccountService::new(
        store.clone(),
        memory_vault(store.clone()),
        Arc::new(NoFolders),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let run_reads = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let runs = RunService::new(
        Arc::new(FlakyRuns {
            inner: store.clone(),
            fail_get: run_reads.clone(),
        }),
        machine.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
        std::time::Duration::from_millis(20),
    );
    let rules = Arc::new(Rules::default());
    let dispatch = Arc::new(
        DispatchRuns::new(
            runs.clone(),
            config.clone(),
            accounts.clone(),
            store.clone(),
            store.clone(),
            machine.clone(),
            "nullradix",
        )
        .with_codex_accounts(rules.clone()),
    );
    let memory = Arc::new(nullradix_app::memory::MemoryService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let prompts = Arc::new(DispatcherPromptService::new(
        config.clone(),
        tickets.clone(),
        questions.clone(),
        memory,
        dispatch.files(),
    ));
    let limits = Arc::new(FakeLimits::default());
    let notices = Arc::new(Notices::default());
    let pauses = Arc::new(InjectingPauses {
        inner: store.clone(),
        inject: Mutex::new(None),
    });
    let titles = Arc::new(CountedTitles {
        inner: store.clone(),
        reads: AtomicUsize::new(0),
    });
    let budgets = Arc::new(BudgetService::new(
        BudgetPorts {
            repository: store.clone(),
            spend: store.clone(),
            projects: store.clone(),
            accounts: store.clone(),
            local: clock.clone(),
        },
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let estimates = Arc::new(GatedEstimates {
        inner: store.clone(),
        barrier: Mutex::new(None),
        written: AtomicUsize::new(0),
        mark_barrier: Mutex::new(None),
        get_fails: std::sync::atomic::AtomicBool::new(false),
    });
    let cli = Arc::new(ScriptedCli {
        reply: Mutex::new(nullradix_app::dispatch::codex_cli::ProbeReply::Output(
            String::from("codex-cli 0.162.1"),
        )),
        calls: AtomicUsize::new(0),
    });
    let templates = Arc::new(Templates::new());
    let catalog = Arc::new(nullradix_app::teams::TeamCatalog::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let source: Arc<dyn nullradix_app::teams::TeamTemplateSource> = if stored {
        catalog.clone()
    } else {
        templates.clone()
    };
    let racing = Arc::new(RacingTeams {
        inner: store.clone(),
        lose_next_give: std::sync::atomic::AtomicBool::new(false),
    });
    let rebuild: Rebuild = {
        let accounts = accounts.clone();
        let budgets = budgets.clone();
        let checks = checks.clone();
        let cli = cli.clone();
        let clock = clock.clone();
        let comments = comments.clone();
        let config = config.clone();
        let detached = detached.clone();
        let dispatch = dispatch.clone();
        let estimates = estimates.clone();
        let git = git.clone();
        let ids = ids.clone();
        let limits = limits.clone();
        let notices = notices.clone();
        let pauses = pauses.clone();
        let prompts = prompts.clone();
        let questions = questions.clone();
        let racing = racing.clone();
        let reviews = reviews.clone();
        let runners = runners.clone();
        let runs = runs.clone();
        let setup = setup.clone();
        let signal = signal.clone();
        let source = source.clone();
        let store = store.clone();
        let tickets = tickets.clone();
        let titles = titles.clone();
        let worktrees = worktrees.clone();
        Arc::new(move || {
            assemble(DispatcherDeps {
                config: config.clone(),
                states: store.clone(),
                log: store.clone(),
                accounts: accounts.clone(),
                limits: limits.clone(),
                pauses: pauses.clone(),
                samples: store.clone(),
                setup: setup.clone(),
                checks: checks.clone(),
                detached: detached.clone(),
                tracking: store.clone(),
                questions: questions.clone(),
                actors: store.clone(),
                boards: store.clone(),
                runners: runners.clone(),
                runs: runs.clone(),
                dispatch: dispatch.clone(),
                prompts: prompts.clone(),
                tickets: tickets.clone(),
                comments: comments.clone(),
                worktrees: worktrees.clone(),
                worktree_repository: store.clone(),
                merge_jobs: store.clone(),
                titles: titles.clone(),
                merge_git: git.clone(),
                reviews: reviews.clone(),
                budgets: budgets.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                signal: signal.clone(),
                local_time: clock.clone(),
                notifier: notices.clone(),
                interval: None,
                projects: store.clone(),
                estimates: estimates.clone(),
                drafts_dir: std::env::temp_dir(),
                cli_probe: cli.clone(),
                teams: racing.clone(),
                team_channel: Arc::new(nullradix_app::teams::TeamChannel::new(
                    store.clone(),
                    store.clone(),
                    clock.clone(),
                    Arc::new(UuidV7Generator),
                    signal.clone(),
                )),
                team_templates: source.clone(),
                team_policy: nullradix_app::teams::TeamStartPolicy { automatic },
            })
        })
    };
    let dispatcher = rebuild();
    Fixture {
        rebuild,
        racing,
        run_reads,
        templates,
        catalog,
        rules,
        notices,
        hook,
        clock,
        machine,
        git,
        setup,
        checks,
        detached,
        dispatcher,
        accounts,
        limits,
        pauses,
        titles,
        config,
        tickets,
        comments,
        questions,
        worktrees,
        reviews,
        runs,
        prompts,
        budgets,
        runners,
        estimates,
        cli,
        bridges: std::sync::Mutex::new(None),
        local,
        person,
        board,
        store,
    }
}

const FORCE: WriteOptions = WriteOptions {
    by_person: false,
    force: true,
    allow_duplicate: true,
    from_agent: false,
};

impl Fixture {
    /// A restart: new pass objects, same store; budget service and old tasks stay.
    fn restart(&mut self) {
        self.dispatcher = (self.rebuild)();
    }

    /// A planned ticket with plan, handbook and acceptance.
    async fn ready(&self, title: &str, labels: &[&str]) -> String {
        self.ready_in(title, labels, None).await
    }

    async fn ready_in(&self, title: &str, labels: &[&str], spec: Option<&str>) -> String {
        self.ready_on(self.board.project(), self.board.id(), title, labels, spec)
            .await
    }

    async fn ready_on(
        &self,
        project: Id<nullradix_domain::Project>,
        board: Id<Board>,
        title: &str,
        labels: &[&str],
        spec: Option<&str>,
    ) -> String {
        let input = NewTicket {
            title: title.to_owned(),
            acceptance: Some(String::from("It works")),
            labels: labels.iter().map(|label| (*label).to_owned()).collect(),
            spec: spec.map(str::to_owned),
            ..NewTicket::default()
        };
        let key = self
            .tickets
            .create(project, board, &input, &self.person, FORCE)
            .await
            .unwrap()
            .ticket
            .key()
            .to_string();
        let version = self
            .tickets
            .get(&key)
            .await
            .unwrap()
            .view
            .ticket
            .record()
            .version;
        let patch = TicketPatch {
            plan: Some(String::from("Do it.")),
            handbook: Some(String::from("cargo test")),
            status: Some(String::from("planned")),
            needs_planning: Some(false),
            ..TicketPatch::default()
        };
        self.tickets
            .update(&key, &patch, &self.person, version, FORCE)
            .await
            .unwrap();
        key
    }

    async fn configure(&self, change: impl FnOnce(&mut nullradix_domain::DispatcherConfig)) {
        let view = self.config.get().await.unwrap();
        let mut config = view.config;
        change(&mut config);
        self.config
            .update(config, view.version, None)
            .await
            .unwrap();
    }

    async fn enable(&self) {
        self.configure(|config| {
            config.enabled = true;
            config.review_before_merge = false;
        })
        .await;
    }

    fn advance(&self, minutes: i64) {
        self.clock.0.fetch_add(minutes * MINUTE, Ordering::SeqCst);
    }

    async fn record(&self, key: &str) -> nullradix_domain::TicketRecord {
        self.tickets
            .get(key)
            .await
            .unwrap()
            .view
            .ticket
            .record()
            .clone()
    }

    fn started_cwds(&self) -> Vec<String> {
        self.machine
            .specs
            .lock()
            .unwrap()
            .iter()
            .map(|spec| spec.cwd.to_string_lossy().replace('\\', "/"))
            .collect()
    }
}

#[tokio::test]
async fn a_ready_ticket_is_claimed_and_claude_starts_in_its_worktree() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Build the login", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let record = f.record(&key).await;
    assert_eq!(record.assignee.as_deref(), Some("worker-ARC-0001"));
    assert_eq!(record.status, nullradix_domain::TicketStatus::InProgress);
    let worktree = record.worktree.clone().unwrap();
    assert_eq!(f.started_cwds(), [worktree]);
    let spec = f.machine.specs.lock().unwrap()[0].clone();
    assert!(spec.stdin.unwrap().contains("ARC-0001"));
    let comments = f.comments.list(&key).await.unwrap();
    let marker = comments.last().unwrap().comment.record().system_marker;
    assert_eq!(marker, Some(nullradix_domain::SystemMarker::Start));
    assert_eq!(comments.last().unwrap().author_kind, ActorKind::Dispatcher);
    // the next pass leaves a ticket with a run alone
    let again = f.dispatcher.pass.run().await;
    assert!(again.started.is_empty());
    assert_eq!(f.started_cwds().len(), 1);
}

#[tokio::test]
async fn tickets_that_are_not_ready_stay_and_the_status_says_why() {
    let f = fixture().await;
    f.enable().await;
    f.ready("No label", &[]).await;
    f.ready("Opted out", &["auto", "manual"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty());
    let status = f.dispatcher.service.status(None).await.unwrap();
    let reasons: Vec<&str> = status
        .tickets
        .iter()
        .map(|row| row.reason.as_str())
        .collect();
    assert_eq!(reasons, ["label \"auto\" is missing", "label \"manual\""]);
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn the_limit_keeps_the_next_ticket_waiting() {
    let f = fixture().await;
    f.enable().await;
    let first = f.ready("First", &["auto"]).await;
    let second = f.ready("Second", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [first]);
    assert_eq!(report.queued, [second.clone()]);
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!((status.active, status.wip), (1, 1));
    let row = status.tickets.iter().find(|row| row.key == second).unwrap();
    assert_eq!(row.reason, "ready - waits for a free place");
    f.configure(|config| config.wip = 2).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [second]);
}

#[tokio::test]
async fn nothing_starts_while_off_paused_or_outside_the_window() {
    let f = fixture().await;
    f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.idle.as_deref(), Some("The dispatcher is off"));
    f.enable().await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(15))
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.idle.as_deref(), Some("Paused"));
    assert!(report.started.is_empty());
    f.dispatcher.service.resume().await.unwrap();
    // the fake clock reads 2027-01-15 08:00 UTC; a window of the afternoon is closed
    f.configure(|config| {
        config.window = Some(nullradix_domain::TimeWindow {
            from: String::from("13:00"),
            to: String::from("14:00"),
        });
    })
    .await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(
        report.idle.as_deref(),
        Some("Outside the time window 13:00-14:00")
    );
    assert!(f.started_cwds().is_empty());
    f.configure(|config| config.window = None).await;
    assert_eq!(f.dispatcher.pass.run().await.started.len(), 1);
}

#[tokio::test]
async fn the_switch_overrides_the_configuration() {
    let f = fixture().await;
    f.enable().await;
    f.dispatcher.service.set_enabled(false).await.unwrap();
    f.ready("Build", &["auto"]).await;
    assert!(f.dispatcher.pass.run().await.started.is_empty());
    let status = f.dispatcher.service.set_enabled(true).await.unwrap();
    assert!(status.enabled);
    assert_eq!(f.dispatcher.pass.run().await.started.len(), 1);
}

#[tokio::test]
async fn a_claim_without_a_run_is_given_back_after_five_minutes() {
    let f = fixture().await;
    let key = f.ready("Build", &["auto"]).await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        assignee: Some(Some(String::from("worker-ARC-0001"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.advance(4);
    assert!(f.dispatcher.pass.run().await.released.is_empty());
    f.advance(2);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.released, [key.clone()]);
    assert_eq!(f.record(&key).await.assignee, None);
}

#[tokio::test]
async fn a_started_ticket_without_news_is_given_back_after_the_stale_limit() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    f.dispatcher.service.set_enabled(false).await.unwrap();
    // the run is over and settled, yet the claim lingers
    let runs = f.store.clone();
    let active = nullradix_app::runs::RunRepository::active(runs.as_ref())
        .await
        .unwrap();
    for run in active {
        let ended = run.lost(f.clock.now()).unwrap();
        let settled = ended.settled(DispatchOutcome::Other).unwrap();
        nullradix_app::runs::RunRepository::update(runs.as_ref(), &settled, run.version())
            .await
            .unwrap();
    }
    f.advance(149);
    assert!(f.dispatcher.pass.run().await.released.is_empty());
    f.advance(2);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.released, [key.clone()]);
    let record = f.record(&key).await;
    assert_eq!(record.assignee, None);
    assert_eq!(record.status, nullradix_domain::TicketStatus::Planned);
    assert!(record.branch.is_some());
    // the idle claim counts as an aborted attempt
    let bodies = f.abort_bodies(&key).await;
    assert_eq!(bodies.len(), 1);
    assert!(
        bodies[0]
            .starts_with("[dispatch] abort: attempt 1/2: no sign of life for more than 150 min")
    );
}

#[tokio::test]
async fn setup_runs_before_claude_and_counts_for_the_limit_meanwhile() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.worktree_setup = vec![WorktreeSetupStep {
            cwd: String::from("."),
            run: String::from("npm ci"),
        }];
    })
    .await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let key = f.ready("Build", &["auto"]).await;
    f.ready("Other", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()]);
    f.setup.entered.notified().await;
    assert!(f.started_cwds().is_empty(), "claude waits for the setup");
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(status.active, 1);
    // the second ticket finds no free place while the first sets up
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty());
    assert_eq!(report.queued.len(), 1);
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    assert_eq!(f.started_cwds().len(), 1);
    let request = f.setup.runs.lock().unwrap()[0].clone();
    assert_eq!(request.steps[0].run, "npm ci");
    assert_eq!(request.root.replace('\\', "/"), f.started_cwds()[0]);
}

#[tokio::test]
async fn a_failed_setup_blocks_the_ticket_for_a_person_and_starts_no_run() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.worktree_setup = vec![WorktreeSetupStep {
            cwd: String::from("web"),
            run: String::from("npm ci"),
        }];
    })
    .await;
    *f.setup.failure.lock().unwrap() = Some(SetupFailure {
        cwd: String::from("web"),
        run: String::from("npm ci"),
        code: Some(1),
        timed_out: false,
        output: String::from("ERESOLVE"),
    });
    let key = f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    f.dispatcher.starter.wait_idle().await;
    assert!(f.started_cwds().is_empty());
    let record = f.record(&key).await;
    assert_eq!(record.status, nullradix_domain::TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Setup failed: web$ npm ci")
    );
    assert_eq!(record.assignee, None);
    let comments = f.comments.list(&key).await.unwrap();
    let last = comments.last().unwrap();
    assert_eq!(
        last.comment.record().system_marker,
        Some(nullradix_domain::SystemMarker::Setup)
    );
    assert!(last.comment.body().contains("ERESOLVE"));
    let notices = f.notices.0.lock().unwrap().clone();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].kind, NoticeKind::Blocked);
    assert_eq!(notices[0].text, "Setup failed: web$ npm ci");
}

#[tokio::test]
async fn a_pass_waits_for_exclusive_work_and_callers_share_one_pass() {
    let f = fixture().await;
    f.enable().await;
    f.ready("Build", &["auto"]).await;
    let gate = Arc::new(Notify::new());
    let entered = Arc::new(Notify::new());
    let pass = f.dispatcher.pass.clone();
    let holder = {
        let (pass, gate, entered) = (pass.clone(), gate.clone(), entered.clone());
        tokio::spawn(async move {
            pass.exclusive(|| async move {
                entered.notify_one();
                gate.notified().await;
            })
            .await;
        })
    };
    entered.notified().await;
    let first = tokio::spawn({
        let pass = pass.clone();
        async move { pass.run().await }
    });
    let second = tokio::spawn({
        let pass = pass.clone();
        async move { pass.run().await }
    });
    tokio::task::yield_now().await;
    assert!(f.started_cwds().is_empty(), "no pass beside exclusive work");
    gate.notify_one();
    holder.await.unwrap();
    let (first, second) = (first.await.unwrap(), second.await.unwrap());
    assert_eq!(first.at, second.at);
    assert_eq!(f.started_cwds().len(), 1, "one pass served both callers");
}

#[tokio::test]
async fn the_state_survives_in_the_database_and_the_log_is_written() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    let state = nullradix_app::dispatch::state::DispatcherStateRepository::load(f.store.as_ref())
        .await
        .unwrap();
    let kept = nullradix_app::dispatch::pass::PassReport::from_json(
        state.record().last_pass.as_deref().unwrap(),
    )
    .unwrap();
    assert_eq!(kept.started, [key.clone()]);
    let lines = nullradix_app::dispatch::log::DispatcherLogRepository::recent(f.store.as_ref(), 10)
        .await
        .unwrap();
    assert!(
        lines
            .iter()
            .any(|line| line.subject.as_deref() == Some(key.as_str()))
    );
}

#[tokio::test]
async fn a_state_write_on_a_stale_version_changes_nothing() {
    use nullradix_app::dispatch::state::DispatcherStateRepository;
    let store = Store::in_memory().await.unwrap();
    let state = store.load().await.unwrap();
    let next = state.with_enabled(Some(true));
    let at = Timestamp::from_millis(START);
    assert!(
        store
            .save(&next, Version::from_stored(7), at)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(store.load().await.unwrap(), state);
    assert!(
        store
            .save(&next, state.record().version, at)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        store.load().await.unwrap().record().enabled_override,
        Some(true)
    );
}

fn setup_config(config: &mut nullradix_domain::DispatcherConfig) {
    config.enabled = true;
    config.worktree_setup = vec![WorktreeSetupStep {
        cwd: String::from("."),
        run: String::from("npm ci"),
    }];
}

#[tokio::test]
async fn a_ticket_that_changed_during_setup_does_not_get_a_run() {
    let f = fixture().await;
    f.configure(setup_config).await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let key = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    f.setup.entered.notified().await;
    // a person takes the ticket back while the setup runs
    f.tickets
        .release(
            &key,
            Some("planned"),
            &f.person,
            None,
            WriteOptions::default(),
        )
        .await
        .unwrap();
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    assert!(f.started_cwds().is_empty(), "no run for a released ticket");
    let record = f.record(&key).await;
    assert_eq!(record.assignee, None);
    assert_eq!(record.status, nullradix_domain::TicketStatus::Planned);
    let (_, state) = f.worktrees.setup_state(&key).await.unwrap().unwrap();
    assert_eq!(state, SetupState::Done);
    let lines = nullradix_app::dispatch::log::DispatcherLogRepository::recent(f.store.as_ref(), 20)
        .await
        .unwrap();
    assert!(
        lines
            .iter()
            .any(|line| line.message.contains("changed during setup"))
    );
}

#[tokio::test]
async fn a_failed_start_never_undoes_a_manual_start_that_came_in_between() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Build", &["auto"]).await;
    let gate = Arc::new(Notify::new());
    *f.machine.hold_create.lock().unwrap() = Some(gate.clone());
    let pass = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.run().await }
    });
    f.machine.create_entered.notified().await;
    // a person starts the claimed ticket by hand while git works for the dispatcher
    f.worktrees
        .start(&key, f.local, ROOT, StartMode::New, false, false, &f.person)
        .await
        .unwrap();
    let before = f.record(&key).await;
    assert_eq!(before.status, nullradix_domain::TicketStatus::InProgress);
    gate.notify_one();
    let report = pass.await.unwrap();
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(f.record(&key).await, before, "the manual start stays");
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_second_ticket_waits_while_a_setup_runs_in_the_folder_it_would_join() {
    let f = fixture().await;
    f.configure(|config| {
        setup_config(config);
        config.wip = 2;
        config.join_worktrees = nullradix_domain::JoinWorktrees::SameSpec;
    })
    .await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let first = f.ready_in("Build", &["auto"], Some("001-login")).await;
    let second = f
        .ready_in("Same folder", &["auto"], Some("001-login"))
        .await;
    assert_eq!(f.dispatcher.pass.run().await.started, [first.clone()]);
    f.setup.entered.notified().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(
        f.setup.runs.lock().unwrap().len(),
        1,
        "one setup per folder"
    );
    let waiting = f.record(&second).await;
    assert_eq!(waiting.assignee, None);
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    assert_eq!(f.setup.runs.lock().unwrap().len(), 1);
    assert_eq!(f.started_cwds().len(), 1);
}

#[tokio::test]
async fn a_pass_that_loses_its_caller_still_runs_to_the_end_and_frees_the_place() {
    use nullradix_app::dispatch::pass::{PassContext, PassPhase, PassReport, PassStep};
    struct Slow {
        entered: Notify,
        gate: Notify,
        starts: std::sync::atomic::AtomicUsize,
        finished: std::sync::atomic::AtomicUsize,
    }
    #[async_trait]
    impl PassStep for Slow {
        async fn run(
            &self,
            _context: &PassContext,
            _report: &mut PassReport,
        ) -> Result<(), AppError> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            self.entered.notify_one();
            self.gate.notified().await;
            self.finished.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }
    let f = fixture().await;
    let step = Arc::new(Slow {
        entered: Notify::new(),
        gate: Notify::new(),
        starts: std::sync::atomic::AtomicUsize::new(0),
        finished: std::sync::atomic::AtomicUsize::new(0),
    });
    f.dispatcher
        .pass
        .set_step(PassPhase::RecorderFlush, step.clone());
    let caller = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.run().await }
    });
    step.entered.notified().await;
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    // the next caller joins the continuing pass
    let joined = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.run().await }
    });
    for _ in 0..5 {
        tokio::task::yield_now().await;
    }
    step.gate.notify_one();
    let report = joined.await.unwrap();
    assert!(report.errors.is_empty());
    assert_eq!(step.starts.load(Ordering::SeqCst), 1, "one pass for both");
    assert_eq!(step.finished.load(Ordering::SeqCst), 1, "not cut off");
    // the place is free again: the next call is a new pass
    step.gate.notify_one();
    f.dispatcher.pass.run().await;
    assert_eq!(step.starts.load(Ordering::SeqCst), 2);
    assert_eq!(step.finished.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn shutdown_cancels_running_setups_and_gives_their_tickets_back() {
    let f = fixture().await;
    f.configure(setup_config).await;
    *f.setup.release.lock().unwrap() = Some(Arc::new(Notify::new()));
    let key = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    f.setup.entered.notified().await;
    f.dispatcher
        .starter
        .shutdown(std::time::Duration::from_secs(30))
        .await;
    assert_eq!(f.dispatcher.starter.launching(), 0);
    assert!(f.started_cwds().is_empty());
    let record = f.record(&key).await;
    assert_eq!(record.assignee, None);
    assert_eq!(record.status, nullradix_domain::TicketStatus::Planned);
    let (_, state) = f.worktrees.setup_state(&key).await.unwrap().unwrap();
    assert_eq!(
        state,
        SetupState::Pending,
        "the next start runs the setup again"
    );
}

#[tokio::test]
async fn a_start_that_always_fails_counts_attempts_until_the_ticket_is_blocked() {
    let f = fixture().await;
    f.enable().await;
    f.machine.fail_create.store(true, Ordering::SeqCst);
    let key = f.ready("Build", &["auto"]).await;
    let first = f.dispatcher.pass.run().await;
    assert_eq!(first.errors.len(), 1, "{first:?}");
    let after_first = f.record(&key).await;
    assert_eq!(after_first.assignee, None, "the claim was given back");
    assert_eq!(after_first.status, TicketStatus::Planned);
    assert_eq!(
        f.abort_bodies(&key).await,
        [
            "[dispatch] abort: attempt 1/2: the worker could not be started: git is broken.\nThe ticket goes back to planned."
        ]
    );
    let second = f.dispatcher.pass.run().await;
    assert_eq!(second.errors.len(), 1, "{second:?}");
    let last = f.record(&key).await;
    assert_eq!(last.status, TicketStatus::Blocked);
    assert_eq!(last.assignee, None);
    assert_eq!(
        last.blocked_reason.as_deref(),
        Some("Automatic implementation aborted 2 times - please look at it")
    );
    let bodies = f.abort_bodies(&key).await;
    assert_eq!(bodies.len(), 2);
    assert!(bodies[1].contains("attempt 2/2"));
    assert!(bodies[1].contains("the ticket goes to blocked."));
    // a blocked ticket is left alone
    let third = f.dispatcher.pass.run().await;
    assert!(third.errors.is_empty(), "{third:?}");
    assert_eq!(f.record(&key).await, last);
}

#[tokio::test]
async fn a_failed_start_of_a_ticket_a_person_claimed_meanwhile_is_not_counted() {
    let f = fixture().await;
    f.enable().await;
    f.machine.fail_create.store(true, Ordering::SeqCst);
    let key = f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.abort_bodies(&key).await.len(), 1);
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        assignee: Some(Some(String::from("anna"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.dispatcher.pass.run().await;
    assert_eq!(f.abort_bodies(&key).await.len(), 1);
    assert_eq!(f.record(&key).await.assignee.as_deref(), Some("anna"));
}

#[tokio::test]
async fn switching_to_the_same_value_and_pausing_to_the_same_moment_write_nothing() {
    use nullradix_app::dispatch::control::PauseFor;
    let f = fixture().await;
    let on = f.dispatcher.service.set_enabled(true).await.unwrap();
    let again = f.dispatcher.service.set_enabled(true).await.unwrap();
    assert_eq!(on.version, again.version);
    let until = Timestamp::from_millis(START + 60 * MINUTE);
    let paused = f
        .dispatcher
        .service
        .pause(PauseFor::Until(until))
        .await
        .unwrap();
    let same = f
        .dispatcher
        .service
        .pause(PauseFor::Until(until))
        .await
        .unwrap();
    assert_eq!(paused.version, same.version);
}

#[tokio::test]
async fn a_pause_may_not_reach_beyond_a_day() {
    use nullradix_app::dispatch::control::PauseFor;
    let f = fixture().await;
    let day = 24 * 60 * MINUTE;
    let limit = Timestamp::from_millis(START + day);
    assert!(
        f.dispatcher
            .service
            .pause(PauseFor::Until(limit))
            .await
            .is_ok()
    );
    let beyond = Timestamp::from_millis(START + day + 1);
    let refused = f
        .dispatcher
        .service
        .pause(PauseFor::Until(beyond))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "dispatcher-pause-invalid");
}

#[tokio::test]
async fn a_pass_removes_log_lines_older_than_thirty_days() {
    use nullradix_app::IdGenerator;
    use nullradix_app::dispatch::log::{DispatcherLogRepository, LogLevel, LogLine};
    let f = fixture().await;
    let ids = UuidV7Generator;
    let old = LogLine {
        id: ids.next_uuid(),
        at: Timestamp::from_millis(START - 31 * 24 * 60 * MINUTE),
        level: LogLevel::Info,
        message: String::from("ancient"),
        run: None,
        subject: None,
    };
    f.store.append(&old).await.unwrap();
    assert_eq!(f.store.recent(10).await.unwrap().len(), 1);
    f.dispatcher.pass.run().await;
    assert!(f.store.recent(10).await.unwrap().is_empty());
}

/// A pass step waiting for its test, or panicking.
struct Gated {
    entered: Notify,
    gate: Notify,
    starts: std::sync::atomic::AtomicUsize,
    panics: bool,
}

#[async_trait]
impl nullradix_app::dispatch::pass::PassStep for Gated {
    async fn run(
        &self,
        _context: &nullradix_app::dispatch::pass::PassContext,
        _report: &mut nullradix_app::dispatch::pass::PassReport,
    ) -> Result<(), AppError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        assert!(!self.panics, "the step is broken");
        self.entered.notify_one();
        self.gate.notified().await;
        Ok(())
    }
}

fn gated(panics: bool) -> Arc<Gated> {
    Arc::new(Gated {
        entered: Notify::new(),
        gate: Notify::new(),
        starts: std::sync::atomic::AtomicUsize::new(0),
        panics,
    })
}

#[tokio::test]
async fn a_setup_that_fails_after_the_ticket_changed_does_not_block_it() {
    let f = fixture().await;
    f.configure(setup_config).await;
    *f.setup.failure.lock().unwrap() = Some(SetupFailure {
        cwd: String::from("."),
        run: String::from("npm ci"),
        code: Some(1),
        timed_out: false,
        output: String::from("ERESOLVE"),
    });
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let key = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    f.setup.entered.notified().await;
    f.tickets
        .release(
            &key,
            Some("planned"),
            &f.person,
            None,
            WriteOptions::default(),
        )
        .await
        .unwrap();
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    let record = f.record(&key).await;
    assert_eq!(record.status, nullradix_domain::TicketStatus::Planned);
    assert_eq!(record.blocked_reason, None);
    assert_eq!(record.assignee, None);
}

#[tokio::test]
async fn a_run_for_a_ticket_that_changed_while_it_started_is_stopped() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Build", &["auto"]).await;
    let gate = Arc::new(Notify::new());
    *f.machine.hold_start.lock().unwrap() = Some(gate.clone());
    let pass = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.run().await }
    });
    f.machine.start_entered.notified().await;
    f.tickets
        .release(
            &key,
            Some("planned"),
            &f.person,
            None,
            WriteOptions::default(),
        )
        .await
        .unwrap();
    gate.notify_one();
    let report = pass.await.unwrap();
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(f.machine.cancelled.lock().unwrap().len(), 1);
    let comments = f.comments.list(&key).await.unwrap();
    assert!(comments.iter().all(|line| {
        line.comment.record().system_marker != Some(nullradix_domain::SystemMarker::Start)
    }));
}

#[tokio::test]
async fn tickets_without_a_spec_get_their_own_worktrees_when_joining_is_on() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.wip = 2;
        config.join_worktrees = nullradix_domain::JoinWorktrees::SameSpec;
    })
    .await;
    f.ready("Build", &["auto"]).await;
    f.ready("Other", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started.len(), 2);
    f.dispatcher.starter.wait_idle().await;
    let mut cwds = f.started_cwds();
    cwds.sort();
    cwds.dedup();
    assert_eq!(cwds.len(), 2, "{cwds:?}");
}

#[tokio::test]
async fn a_ticket_whose_worktree_is_being_set_up_is_not_claimed() {
    let f = fixture().await;
    f.configure(|config| {
        setup_config(config);
        config.wip = 2;
        config.join_worktrees = nullradix_domain::JoinWorktrees::SameSpec;
    })
    .await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let first = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [first.clone()]);
    f.setup.entered.notified().await;
    // a person joined the second ticket to that worktree and gave it back
    let second = f.ready("Same folder", &["auto"]).await;
    f.worktrees
        .start(
            &second,
            f.local,
            ROOT,
            StartMode::AutoJoin,
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.tickets
        .release(
            &second,
            Some("planned"),
            &f.person,
            None,
            WriteOptions::default(),
        )
        .await
        .unwrap();
    let before = f.record(&second).await;
    assert!(before.worktree.is_some());
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(f.record(&second).await, before, "not even claimed");
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
}

#[tokio::test]
async fn a_conflict_while_giving_back_a_stale_claim_is_skipped_not_reported() {
    let f = fixture().await;
    let key = f.ready("Build", &["auto"]).await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        assignee: Some(Some(String::from("worker-ARC-0001"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.advance(6);
    *f.hook.bump.lock().unwrap() = Some(key.clone());
    let report = f.dispatcher.pass.run().await;
    assert!(report.released.is_empty(), "{report:?}");
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(f.record(&key).await.assignee.is_some());
}

#[tokio::test]
async fn a_pass_that_panics_gives_a_waiter_a_report_with_the_error() {
    use nullradix_app::dispatch::pass::PassPhase;
    let f = fixture().await;
    let step = gated(true);
    f.dispatcher
        .pass
        .set_step(PassPhase::RecorderFlush, step.clone());
    let report = f.dispatcher.pass.run().await;
    assert!(!report.errors.is_empty(), "{report:?}");
    assert_eq!(step.starts.load(Ordering::SeqCst), 2, "retried once");
}

#[tokio::test]
async fn settle_waits_for_a_pass_that_lost_its_caller() {
    use nullradix_app::dispatch::pass::PassPhase;
    let f = fixture().await;
    let step = gated(false);
    f.dispatcher
        .pass
        .set_step(PassPhase::RecorderFlush, step.clone());
    let caller = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.run().await }
    });
    step.entered.notified().await;
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    let settled = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.settle().await }
    });
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(!settled.is_finished(), "the pass is still running");
    step.gate.notify_one();
    settled.await.unwrap();
    // nothing runs any more; settling again returns at once
    f.dispatcher.pass.settle().await;
}

#[tokio::test]
async fn a_pass_that_was_under_way_cannot_add_a_setup_after_shutdown() {
    let f = fixture().await;
    f.configure(setup_config).await;
    let key = f.ready("Build", &["auto"]).await;
    let gate = Arc::new(Notify::new());
    *f.machine.hold_create.lock().unwrap() = Some(gate.clone());
    let pass = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.run().await }
    });
    f.machine.create_entered.notified().await;
    f.dispatcher
        .starter
        .shutdown(std::time::Duration::from_secs(30))
        .await;
    gate.notify_one();
    let report = pass.await.unwrap();
    assert!(report.started.is_empty(), "{report:?}");
    assert!(f.setup.runs.lock().unwrap().is_empty(), "no setup began");
    assert_eq!(f.dispatcher.starter.launching(), 0);
    let record = f.record(&key).await;
    assert_eq!(record.assignee, None);
    assert_eq!(record.status, nullradix_domain::TicketStatus::Planned);
}

impl Fixture {
    /// The runner reports the run of the ticket as ended cleanly.
    async fn finish_run(&self, key: &str) -> Id<Run> {
        let filter = RunFilter {
            subject_key: Some(key.to_owned()),
            ..RunFilter::default()
        };
        let runs = nullradix_app::runs::RunRepository::find(self.store.as_ref(), &filter, 1);
        let run = runs.await.unwrap().remove(0);
        let end = RunEnd {
            exit_code: Some(0),
            error: None,
        };
        let now = Timestamp::from_millis(START + 1);
        let next = run.finished(RunOutcome::Succeeded, end, now).unwrap();
        nullradix_app::runs::RunRepository::update(self.store.as_ref(), &next, run.version())
            .await
            .unwrap();
        run.id()
    }

    async fn run_of(&self, run: Id<Run>) -> Run {
        nullradix_app::runs::RunRepository::get(self.store.as_ref(), run)
            .await
            .unwrap()
            .unwrap()
    }

    async fn outcome(&self, run: Id<Run>) -> Option<DispatchOutcome> {
        self.run_of(run).await.outcome()
    }

    /// What the agent does with its ticket before it ends.
    async fn agent_changes(&self, key: &str, status: &str, reason: Option<&str>) {
        let version = self.record(key).await.version;
        let patch = TicketPatch {
            status: Some(status.to_owned()),
            blocked_reason: reason.map(|reason| Some(reason.to_owned())),
            ..TicketPatch::default()
        };
        self.tickets
            .update(key, &patch, &self.person, version, FORCE)
            .await
            .unwrap();
    }

    async fn start_tickets(&self, count: usize) -> Vec<String> {
        self.configure(|config| config.wip = i64::try_from(count.max(3)).unwrap())
            .await;
        let mut keys = Vec::new();
        for index in 0..count {
            keys.push(self.ready(&format!("Ticket {index}"), &["auto"]).await);
        }
        let report = self.dispatcher.pass.run().await;
        assert_eq!(report.started.len(), count, "{report:?}");
        keys
    }

    async fn comment_count(&self, key: &str) -> usize {
        self.comments.list(key).await.unwrap().len()
    }

    async fn markers(&self, key: &str, marker: SystemMarker) -> usize {
        self.comments
            .list(key)
            .await
            .unwrap()
            .iter()
            .filter(|line| line.comment.record().system_marker == Some(marker))
            .count()
    }

    async fn ask_as_agent(&self, key: &str) {
        let input = NewQuestion {
            title: String::from("Which database?"),
            tickets: vec![key.to_owned()],
            ..NewQuestion::default()
        };
        let author = Author {
            by_person: false,
            name: Some("worker-ARC-0001"),
            session: Some("s-1"),
        };
        self.questions
            .create(self.board.project(), &input, author, false, &self.person)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn finished_runs_are_settled_as_done_human_and_blocked() {
    let f = fixture().await;
    f.enable().await;
    let keys = f.start_tickets(3).await;
    f.agent_changes(&keys[0], "done", None).await;
    f.agent_changes(&keys[1], "blocked", Some("Human Interaction: look at it"))
        .await;
    f.agent_changes(&keys[2], "blocked", Some("no access"))
        .await;
    let mut runs = Vec::new();
    for key in &keys {
        runs.push(f.finish_run(key).await);
    }
    let mut before = Vec::new();
    for key in &keys {
        before.push(f.comment_count(key).await);
    }
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(runs[0]).await, Some(DispatchOutcome::Done));
    assert_eq!(f.outcome(runs[1]).await, Some(DispatchOutcome::Human));
    assert_eq!(f.outcome(runs[2]).await, Some(DispatchOutcome::Blocked));
    // the tickets stay as the agent left them; only the merge of the done one is noted
    assert_eq!(f.record(&keys[0]).await.status, TicketStatus::Done);
    before[0] += 1;
    let blocked = f.record(&keys[1]).await;
    assert_eq!(blocked.assignee.as_deref(), Some("worker-ARC-0002"));
    let mut after = Vec::new();
    for key in &keys {
        after.push(f.comment_count(key).await);
    }
    assert_eq!(after, before);
    // a second pass changes nothing
    let mut settled = Vec::new();
    for run in &runs {
        settled.push(f.run_of(*run).await.version());
    }
    f.dispatcher.pass.run().await;
    for (run, version) in runs.iter().zip(settled) {
        assert_eq!(f.run_of(*run).await.version(), version);
    }
}

#[tokio::test]
async fn a_run_that_ended_with_a_question_gives_the_ticket_back_with_one_comment() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.ask_as_agent(&key).await;
    let run = f.finish_run(&key).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Question));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert_eq!(record.assignee, None);
    assert!(record.worktree.is_some(), "branch and worktree stay");
    let comments = f.comments.list(&key).await.unwrap();
    let question = comments
        .iter()
        .find(|line| line.comment.record().system_marker == Some(SystemMarker::Question))
        .unwrap();
    assert!(
        question
            .comment
            .body()
            .starts_with("[dispatch] question: waiting on ARC-Q0001")
    );
    assert_eq!(question.comment.record().run, Some(run));
    assert_eq!(question.author_kind, ActorKind::Dispatcher);
    f.dispatcher.pass.run().await;
    assert_eq!(f.markers(&key, SystemMarker::Question).await, 1);
}

#[tokio::test]
async fn a_pass_that_stopped_after_the_question_comment_does_not_post_it_again() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.ask_as_agent(&key).await;
    let run = f.finish_run(&key).await;
    // the earlier pass wrote the comment and stopped before the ticket moved
    let actor = f.dispatcher.starter.actor().await.unwrap();
    let ticket_key = nullradix_domain::TicketKey::parse(&key).unwrap();
    f.comments
        .add_system(
            &ticket_key,
            "[dispatch] question: waiting on ARC-Q0001 - earlier pass",
            Some(SystemMarker::Question),
            Some(run),
            actor,
        )
        .await
        .unwrap();
    f.dispatcher.pass.run().await;
    assert_eq!(f.markers(&key, SystemMarker::Question).await, 1);
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Question));
}

#[tokio::test]
async fn a_person_editing_the_ticket_while_it_is_given_back_postpones_the_outcome() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.ask_as_agent(&key).await;
    let run = f.finish_run(&key).await;
    // the second read is the one the release is based on
    *f.hook.rename_on_get.lock().unwrap() = Some((key.clone(), 2));
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, None, "left for the next pass");
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Question));
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    assert_eq!(f.markers(&key, SystemMarker::Question).await, 1);
}

#[tokio::test]
async fn a_ticket_a_person_took_or_deleted_is_settled_as_taken_or_gone() {
    let f = fixture().await;
    f.enable().await;
    let keys = f.start_tickets(2).await;
    let version = f.record(&keys[0]).await.version;
    let patch = TicketPatch {
        status: Some(String::from("done")),
        assignee: Some(Some(String::from("anna"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&keys[0], &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    let version = f.record(&keys[1]).await.version;
    f.tickets
        .delete(&keys[1], &f.person, Some(version), false)
        .await
        .unwrap();
    let taken = f.finish_run(&keys[0]).await;
    let gone = f.finish_run(&keys[1]).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(taken).await, Some(DispatchOutcome::Taken));
    assert_eq!(f.outcome(gone).await, Some(DispatchOutcome::Gone));
}

#[tokio::test]
async fn autopilot_accepts_a_ticket_that_waits_for_a_person() {
    let f = fixture().await;
    f.enable().await;
    f.configure(|config| config.autopilot.enabled = true).await;
    let key = f.start_tickets(1).await.remove(0);
    f.agent_changes(&key, "blocked", Some("Human Interaction: check the layout"))
        .await;
    let run = f.finish_run(&key).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Done));
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    let accepted = "Autopilot: accepted automatically - Human Interaction: check the layout";
    let posted = f
        .comments
        .list(&key)
        .await
        .unwrap()
        .iter()
        .filter(|line| line.comment.body() == accepted)
        .count();
    assert_eq!(posted, 1);
    let marked = f
        .comments
        .list(&key)
        .await
        .unwrap()
        .iter()
        .filter(|line| {
            let record = line.comment.record();
            line.comment.body() == accepted
                && record.system_marker.is_none()
                && record.run == Some(run)
        })
        .count();
    assert_eq!(marked, 1);
    let comments = f.comment_count(&key).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.comment_count(&key).await, comments);
}

#[tokio::test]
async fn a_run_is_judged_by_the_agent_it_started_under() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.agent_changes(&key, "done", None).await;
    let run = f.finish_run(&key).await;
    assert_eq!(
        f.run_of(run).await.dispatch().unwrap().agent.as_deref(),
        Some("worker-ARC-0001")
    );
    f.configure(|config| config.agent_prefix = String::from("bot-"))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Done));
}

fn abort_of(category: AbortCategory, reason: &str) -> Abort {
    Abort {
        category,
        reason: reason.to_owned(),
    }
}

const TIMEOUT_REASON: &str = "time limit of 90 min reached, run stopped";

impl Fixture {
    async fn latest_run(&self, key: &str) -> Run {
        let filter = RunFilter {
            subject_key: Some(key.to_owned()),
            ..RunFilter::default()
        };
        nullradix_app::runs::RunRepository::find(self.store.as_ref(), &filter, 1)
            .await
            .unwrap()
            .remove(0)
    }

    /// The newest run of the ticket ends the way the runner reports it.
    async fn end_run(
        &self,
        key: &str,
        outcome: RunOutcome,
        exit_code: Option<i32>,
        abort: Option<Abort>,
    ) -> Id<Run> {
        let run = self.latest_run(key).await;
        let end = RunEnd {
            exit_code,
            error: None,
        };
        let result = RunResult {
            abort,
            ..RunResult::default()
        };
        let now = Timestamp::from_millis(self.clock.now().as_millis());
        let next = run.finished_with(outcome, end, Some(result), now).unwrap();
        nullradix_app::runs::RunRepository::update(self.store.as_ref(), &next, run.version())
            .await
            .unwrap();
        run.id()
    }

    async fn time_out(&self, key: &str) -> Id<Run> {
        let abort = abort_of(AbortCategory::Timeout, TIMEOUT_REASON);
        self.end_run(key, RunOutcome::TimedOut, None, Some(abort))
            .await
    }

    async fn marked(&self, key: &str, marker: SystemMarker) -> Vec<String> {
        self.comments
            .list(key)
            .await
            .unwrap()
            .iter()
            .filter(|line| line.comment.record().system_marker == Some(marker))
            .map(|line| line.comment.body().to_owned())
            .collect()
    }

    async fn abort_bodies(&self, key: &str) -> Vec<String> {
        self.marked(key, SystemMarker::Abort).await
    }

    async fn profile_of(&self, run: Id<Run>) -> nullradix_domain::RunProfile {
        self.run_of(run).await.dispatch().unwrap().profile.clone()
    }

    async fn stop_starting(&self) {
        self.dispatcher.service.set_enabled(false).await.unwrap();
    }
}

#[tokio::test]
async fn a_run_that_ran_out_of_time_is_an_aborted_attempt_and_the_ticket_goes_back() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let run = f.time_out(&key).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Abort));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert_eq!(record.assignee, None);
    assert_eq!(
        f.abort_bodies(&key).await,
        [format!(
            "[dispatch] abort: attempt 1/2: {TIMEOUT_REASON}.\nThe ticket goes back to planned.\nRun: {run}"
        )]
    );
    // a second pass counts nothing again
    let version = f.run_of(run).await.version();
    f.dispatcher.pass.run().await;
    assert_eq!(f.run_of(run).await.version(), version);
    assert_eq!(f.abort_bodies(&key).await.len(), 1);
}

#[tokio::test]
async fn every_way_a_run_can_end_without_an_outcome_counts_with_its_own_reason() {
    let f = fixture().await;
    f.enable().await;
    let keys = f.start_tickets(5).await;
    f.stop_starting().await;
    let max_turns = "maximum number of turns (80) reached";
    let exit = "claude exited with code 2";
    let error = "claude reported an error (error_during_execution)";
    let context = "context full: prompt is too long";
    let none = "run ended without a result - the ticket is neither done nor blocked and has no open question";
    let cases = [
        (
            RunOutcome::Failed,
            Some(1),
            Some(abort_of(AbortCategory::MaxTurns, max_turns)),
            max_turns,
        ),
        (
            RunOutcome::Failed,
            Some(2),
            Some(abort_of(AbortCategory::ExitCode, exit)),
            exit,
        ),
        (
            RunOutcome::Failed,
            Some(0),
            Some(abort_of(AbortCategory::ClaudeError, error)),
            error,
        ),
        (
            RunOutcome::Failed,
            Some(1),
            Some(abort_of(AbortCategory::Context, context)),
            context,
        ),
        (RunOutcome::Succeeded, Some(0), None, none),
    ];
    let mut runs = Vec::new();
    for (key, (outcome, code, abort, _)) in keys.iter().zip(cases.iter().cloned()) {
        runs.push(f.end_run(key, outcome, code, abort).await);
    }
    f.dispatcher.pass.run().await;
    for ((key, run), case) in keys.iter().zip(runs).zip(&cases) {
        assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Abort), "{key}");
        let bodies = f.abort_bodies(key).await;
        assert_eq!(bodies.len(), 1, "{key}");
        assert!(
            bodies[0].starts_with(&format!("[dispatch] abort: attempt 1/2: {}.", case.3)),
            "{}",
            bodies[0]
        );
        assert_eq!(f.record(key).await.status, TicketStatus::Planned);
    }
}

#[tokio::test]
async fn a_vanished_run_is_an_aborted_attempt() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let run = f.latest_run(&key).await;
    let lost = run.lost(f.clock.now()).unwrap();
    nullradix_app::runs::RunRepository::update(f.store.as_ref(), &lost, run.version())
        .await
        .unwrap();
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run.id()).await, Some(DispatchOutcome::Abort));
    assert!(
        f.abort_bodies(&key).await[0]
            .starts_with("[dispatch] abort: attempt 1/2: the run vanished without a result.")
    );
}

#[tokio::test]
async fn the_last_attempt_blocks_the_ticket_and_ends_as_a_final_abort() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    let first = f.time_out(&key).await;
    // the pass settles the first run and starts the second attempt
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    assert_eq!(f.outcome(first).await, Some(DispatchOutcome::Abort));
    let exit = abort_of(AbortCategory::ExitCode, "claude exited with code 2");
    let second = f
        .end_run(&key, RunOutcome::Failed, Some(2), Some(exit))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(second).await, Some(DispatchOutcome::AbortFinal));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(record.assignee, None);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Automatic implementation aborted 2 times - please look at it")
    );
    let bodies = f.abort_bodies(&key).await;
    assert_eq!(bodies.len(), 2);
    assert!(bodies[1].starts_with("[dispatch] abort: attempt 2/2: claude exited with code 2."));
    assert!(bodies[1].contains("That was the last automatic attempt"));
    assert_eq!(f.notice_kinds(), [NoticeKind::Blocked]);
    // nothing starts again
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(f.machine.specs.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn three_aborts_end_as_a_final_abort_and_each_start_climbs_the_ladder() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.max_attempts = 3;
    })
    .await;
    let key = f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()]);
    let first = f.latest_run(&key).await.id();
    assert_eq!(f.profile_of(first).await.name, "medium");
    f.time_out(&key).await;
    f.dispatcher.pass.run().await;
    let second = f.latest_run(&key).await.id();
    assert_ne!(second, first);
    let profile = f.profile_of(second).await;
    assert_eq!(
        (profile.name.as_str(), profile.effort.as_deref()),
        ("large", Some("max"))
    );
    let starts = f.marked(&key, SystemMarker::Start).await;
    assert_eq!(starts.len(), 2);
    assert!(starts[0].contains("profile medium"));
    assert!(starts[1].contains("profile large"));
    assert!(
        starts[1].contains("default profile medium, attempt 2: escalated to large"),
        "{}",
        starts[1]
    );
    f.time_out(&key).await;
    f.dispatcher.pass.run().await;
    // the top step repeats
    let third = f.latest_run(&key).await.id();
    assert_ne!(third, second);
    assert_eq!(f.profile_of(third).await.name, "large");
    f.time_out(&key).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(third).await, Some(DispatchOutcome::AbortFinal));
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    let bodies = f.abort_bodies(&key).await;
    assert_eq!(bodies.len(), 3);
    assert!(bodies[2].contains("attempt 3/3"));
}

#[tokio::test]
async fn escalation_can_be_switched_off() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.escalate = false;
        config.max_attempts = 3;
    })
    .await;
    let key = f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    f.time_out(&key).await;
    f.dispatcher.pass.run().await;
    let second = f.latest_run(&key).await.id();
    assert_eq!(f.profile_of(second).await.name, "medium");
}

#[tokio::test]
async fn model_and_effort_labels_override_the_profile_and_are_named_in_the_start_comment() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.wip = 3;
    })
    .await;
    let cheap = f
        .ready("Cheap", &["auto", "model:haiku", "effort:low"])
        .await;
    let other = f
        .ready("Other", &["auto", "model:opus", "effort:low"])
        .await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started.len(), 2, "{report:?}");
    let haiku = f.profile_of(f.latest_run(&cheap).await.id()).await;
    assert_eq!(haiku.model.as_deref(), Some("haiku"));
    assert_eq!(haiku.effort, None, "haiku knows no effort");
    let opus = f.profile_of(f.latest_run(&other).await.id()).await;
    assert_eq!(
        (
            opus.name.as_str(),
            opus.model.as_deref(),
            opus.effort.as_deref()
        ),
        ("medium", Some("opus"), Some("low"))
    );
    let args: Vec<Vec<String>> = f
        .machine
        .specs
        .lock()
        .unwrap()
        .iter()
        .map(|spec| spec.args.clone())
        .collect();
    let pair = |args: &[String], flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|at| args.get(at + 1).cloned())
    };
    // the specs come in the order the tickets started
    let started_cheap = pair(&args[0], "--model").as_deref() == Some("haiku");
    let (cheap_args, other_args) = if started_cheap {
        (&args[0], &args[1])
    } else {
        (&args[1], &args[0])
    };
    assert_eq!(pair(cheap_args, "--model").as_deref(), Some("haiku"));
    assert_eq!(pair(cheap_args, "--effort"), None);
    assert_eq!(pair(other_args, "--effort").as_deref(), Some("low"));
    let start = f.marked(&other, SystemMarker::Start).await.remove(0);
    assert!(
        start.contains("default profile medium, label model:opus, label effort:low"),
        "{start}"
    );
}

#[tokio::test]
async fn a_haiku_label_drops_the_effort_the_profile_names() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Cheap", &["auto", "model:haiku"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let profile = f.profile_of(f.latest_run(&key).await.id()).await;
    assert_eq!(profile.model.as_deref(), Some("haiku"));
    assert_eq!(profile.effort, None);
    let specs = f.machine.specs.lock().unwrap();
    assert!(specs[0].args.iter().any(|arg| arg == "haiku"));
    assert!(!specs[0].args.iter().any(|arg| arg == "--effort"));
}

#[tokio::test]
async fn an_invalid_model_label_keeps_the_ticket_from_starting() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Bad", &["auto", "model:gpt"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
}

/// Answers the pause hook and notes what it was asked.
struct Pauses {
    answer: Option<DispatchOutcome>,
    asked: Mutex<Vec<(PauseKind, String)>>,
}

#[async_trait]
impl PauseHook for Pauses {
    async fn paused(
        &self,
        _run: &Run,
        ticket: &nullradix_domain::TicketRecord,
        kind: PauseKind,
        _config: &nullradix_domain::DispatcherConfig,
    ) -> Result<Option<DispatchOutcome>, AppError> {
        self.asked
            .lock()
            .unwrap()
            .push((kind, ticket.key.to_string()));
        Ok(self.answer)
    }
}

#[tokio::test]
async fn usage_limit_and_missing_claude_go_to_the_pause_hook() {
    let f = fixture().await;
    f.enable().await;
    let keys = f.start_tickets(2).await;
    f.stop_starting().await;
    let hook = Arc::new(Pauses {
        answer: Some(DispatchOutcome::PauseLimit),
        asked: Mutex::new(Vec::new()),
    });
    f.dispatcher.evaluate.set_pause_hook(hook.clone());
    let limit = abort_of(AbortCategory::UsageLimit, "usage limit: limit reached");
    let limit = f
        .end_run(&keys[0], RunOutcome::Failed, Some(1), Some(limit))
        .await;
    let missing = abort_of(
        AbortCategory::StartFailed,
        "claude could not be started: not found",
    );
    let missing = f
        .end_run(&keys[1], RunOutcome::Failed, Some(127), Some(missing))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(limit).await, Some(DispatchOutcome::PauseLimit));
    assert_eq!(f.outcome(missing).await, Some(DispatchOutcome::PauseLimit));
    let asked = hook.asked.lock().unwrap().clone();
    assert_eq!(
        asked,
        [
            (PauseKind::UsageLimit, keys[0].clone()),
            (PauseKind::ClaudeMissing, keys[1].clone())
        ]
    );
    // the hook took the runs: no attempt is counted and the tickets are left to it
    for key in &keys {
        assert!(f.abort_bodies(key).await.is_empty());
        assert_eq!(f.record(key).await.status, TicketStatus::InProgress);
    }
}

#[tokio::test]
async fn without_a_pause_hook_a_usage_limit_counts_no_attempt_and_the_ticket_waits() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.dispatcher.evaluate.set_pause_hook(Arc::new(NoPauseHook));
    let limit = abort_of(AbortCategory::UsageLimit, "usage limit: limit reached");
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(1), Some(limit))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::PauseLimit));
    assert!(f.abort_bodies(&key).await.is_empty());
    let record = f.record(&key).await;
    assert_eq!(
        (record.status, record.assignee),
        (TicketStatus::Planned, None)
    );
    let starts = f.machine.specs.lock().unwrap().len();
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    // the default pause is 60 minutes
    f.advance(61);
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    assert_eq!(f.machine.specs.lock().unwrap().len(), starts + 1);
    assert!(f.abort_bodies(&key).await.is_empty());
}

#[tokio::test]
async fn a_runner_that_cannot_start_counts_no_attempt_and_the_ticket_waits() {
    let f = fixture().await;
    f.enable().await;
    f.machine.fail_start.store(true, Ordering::SeqCst);
    let key = f.ready("Build", &["auto"]).await;
    let first = f.dispatcher.pass.run().await;
    assert_eq!(first.errors.len(), 1, "{first:?}");
    let run = f.latest_run(&key).await;
    assert!(f.abort_bodies(&key).await.is_empty());
    assert_eq!(
        f.record(&key).await.assignee,
        None,
        "the claim was given back"
    );
    let second = f.dispatcher.pass.run().await;
    assert!(
        second.started.is_empty() && second.errors.is_empty(),
        "{second:?}"
    );
    assert_eq!(
        f.outcome(run.id()).await,
        Some(DispatchOutcome::StartFailed)
    );
    assert!(f.abort_bodies(&key).await.is_empty());
    // not Claude missing: the dispatcher keeps running and says nothing of it
    assert_eq!(f.paused_until().await, None);
    assert!(f.marked(&key, SystemMarker::Pause).await.is_empty());
    assert!(f.notice_kinds().is_empty());
    f.dispatcher.pass.run().await;
    assert_eq!(f.machine.specs.lock().unwrap().len(), 1, "not tried again");
    f.machine.fail_start.store(false, Ordering::SeqCst);
    f.advance(61);
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    assert!(f.abort_bodies(&key).await.is_empty());
}

#[tokio::test]
async fn a_changed_ticket_ends_the_wait_after_a_start_that_failed() {
    let f = fixture().await;
    f.enable().await;
    f.dispatcher.evaluate.set_pause_hook(Arc::new(NoPauseHook));
    f.machine.fail_start.store(true, Ordering::SeqCst);
    let key = f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.machine.specs.lock().unwrap().len(), 1);
    f.machine.fail_start.store(false, Ordering::SeqCst);
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        title: Some(String::from("Build it")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    assert_eq!(f.dispatcher.pass.run().await.started, [key]);
}

#[tokio::test]
async fn a_failed_runner_start_is_never_settled_as_an_aborted_attempt() {
    let f = fixture().await;
    f.enable().await;
    f.machine.fail_start.store(true, Ordering::SeqCst);
    let key = f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    let run = f.latest_run(&key).await;
    // a person claims the ticket before the pass settles the run
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        assignee: Some(Some(String::from("anna"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.dispatcher.pass.run().await;
    let outcome = f.outcome(run.id()).await;
    assert_ne!(outcome, Some(DispatchOutcome::Abort));
    assert_ne!(outcome, Some(DispatchOutcome::AbortFinal));
    assert!(f.abort_bodies(&key).await.is_empty());
    assert_eq!(f.record(&key).await.assignee.as_deref(), Some("anna"));
}

impl Fixture {
    /// An older run of a ticket ended already, as left by an earlier attempt.
    async fn old_run(
        &self,
        template: &Run,
        key: &str,
        id: u128,
        created: i64,
        abort: Option<Abort>,
        settled: Option<DispatchOutcome>,
    ) -> Id<Run> {
        let mut dispatch = template.dispatch().unwrap().clone();
        dispatch.subject_key = Some(key.to_owned());
        dispatch.agent = None;
        let label = nullradix_domain::RunLabel::parse("work").unwrap();
        let id = Id::from_uuid(uuid::Uuid::from_u128(id));
        let run = Run::new(id, label, Timestamp::from_millis(created)).with_dispatch(dispatch);
        let store = self.store.as_ref();
        nullradix_app::runs::RunRepository::insert(store, &run)
            .await
            .unwrap();
        let end = RunEnd {
            exit_code: None,
            error: None,
        };
        let result = RunResult {
            abort,
            ..RunResult::default()
        };
        let now = Timestamp::from_millis(created);
        let ended = run
            .finished_with(RunOutcome::TimedOut, end, Some(result), now)
            .unwrap();
        nullradix_app::runs::RunRepository::update(store, &ended, run.version())
            .await
            .unwrap();
        if let Some(outcome) = settled {
            let next = ended.settled(outcome).unwrap();
            nullradix_app::runs::RunRepository::update(store, &next, ended.version())
                .await
                .unwrap();
        }
        id
    }
}

#[tokio::test]
async fn an_old_run_whose_ticket_was_restarted_leaves_the_ticket_to_the_newer_run() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let template = f.latest_run(&key).await;
    let old = f.time_out(&key).await;
    // the comment is written, then a person's edit makes the give-back conflict
    *f.hook.rename_on_get.lock().unwrap() = Some((key.clone(), 3));
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(old).await, None, "left for the next pass");
    assert_eq!(f.abort_bodies(&key).await.len(), 1);
    // the ticket was started again meanwhile and its newer run ended and is settled
    f.advance(1);
    let created = f.clock.now().as_millis();
    f.old_run(
        &template,
        &key,
        500,
        created,
        None,
        Some(DispatchOutcome::Other),
    )
    .await;
    let before = f.record(&key).await;
    assert_eq!(before.status, TicketStatus::InProgress);
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(old).await, Some(DispatchOutcome::Abort));
    assert_eq!(f.record(&key).await, before, "the newer claim is untouched");
    assert_eq!(f.abort_bodies(&key).await.len(), 1);
}

#[tokio::test]
async fn an_old_run_does_not_touch_a_ticket_whose_new_run_is_still_being_set_up() {
    let f = fixture().await;
    f.configure(|config| {
        setup_config(config);
        config.wip = 3;
    })
    .await;
    let first = f.ready("First", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [first.clone()]);
    f.dispatcher.starter.wait_idle().await;
    let template = f.latest_run(&first).await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let key = f.ready("Second", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    assert!(f.dispatcher.starter.launching_keys().contains(&key));
    let timeout = abort_of(AbortCategory::Timeout, TIMEOUT_REASON);
    let old = f
        .old_run(&template, &key, 600, START - MINUTE, Some(timeout), None)
        .await;
    let before = f.record(&key).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(old).await, None, "left until the setup is over");
    assert!(f.abort_bodies(&key).await.is_empty());
    assert_eq!(f.record(&key).await, before);
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
}

#[tokio::test]
async fn a_pass_that_stopped_after_the_abort_comment_finishes_the_ticket_without_a_second_comment()
{
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let run = f.time_out(&key).await;
    // a person edits the ticket right after the comment: the give-back is based on a stale read
    *f.hook.rename_on_get.lock().unwrap() = Some((key.clone(), 3));
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, None, "left for the next pass");
    assert_eq!(f.abort_bodies(&key).await.len(), 1);
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Abort));
    assert_eq!(f.abort_bodies(&key).await.len(), 1, "counted once");
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    assert_eq!(f.record(&key).await.assignee, None);
}

#[tokio::test]
async fn a_pass_that_stopped_after_the_last_abort_comment_still_blocks_the_ticket() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    let first = f.time_out(&key).await;
    // the pass settles the first run and starts the second attempt
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(first).await, Some(DispatchOutcome::Abort));
    f.stop_starting().await;
    let second = f.time_out(&key).await;
    assert_ne!(second, first);
    *f.hook.rename_on_get.lock().unwrap() = Some((key.clone(), 3));
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(second).await, None);
    assert_eq!(f.abort_bodies(&key).await.len(), 2);
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(second).await, Some(DispatchOutcome::AbortFinal));
    assert_eq!(f.abort_bodies(&key).await.len(), 2);
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
}

#[tokio::test]
async fn a_person_who_took_the_ticket_is_not_counted_against_the_agent() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let run = f.time_out(&key).await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        assignee: Some(Some(String::from("anna"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Taken));
    assert!(f.abort_bodies(&key).await.is_empty());
}

#[tokio::test]
async fn a_run_that_never_spawned_is_settled_as_start_failed_and_counts_nothing() {
    let f = fixture().await;
    f.enable().await;
    f.dispatcher.evaluate.set_pause_hook(Arc::new(NoPauseHook));
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let started = f.latest_run(&key).await;
    let dispatch = started.dispatch().unwrap().clone();
    let label = nullradix_domain::RunLabel::parse("work").unwrap();
    let id = Id::from_uuid(uuid::Uuid::from_u128(77));
    let run = Run::new(id, label, Timestamp::from_millis(START - 10)).with_dispatch(dispatch);
    nullradix_app::runs::RunRepository::insert(f.store.as_ref(), &run)
        .await
        .unwrap();
    let failed = run
        .failed_to_start(String::from("no"), Timestamp::from_millis(START - 5))
        .unwrap();
    nullradix_app::runs::RunRepository::update(f.store.as_ref(), &failed, run.version())
        .await
        .unwrap();
    // its start counted no attempt; the pass only records the end
    let ended = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(id).await, Some(DispatchOutcome::StartFailed));
    assert_eq!(f.outcome(ended).await, Some(DispatchOutcome::Abort));
    assert_eq!(
        f.abort_bodies(&key).await.len(),
        1,
        "only the run that ended"
    );
}

#[tokio::test]
async fn many_settled_aborts_do_not_crowd_a_later_done_run_out_of_the_batch() {
    let f = fixture().await;
    f.enable().await;
    let keys = f.start_tickets(2).await;
    f.stop_starting().await;
    f.agent_changes(&keys[1], "done", None).await;
    let started = f.latest_run(&keys[0]).await;
    let dispatch = started.dispatch().unwrap().clone();
    let mut old = Vec::new();
    for index in 0..55 {
        let label = nullradix_domain::RunLabel::parse("work").unwrap();
        let id = Id::from_uuid(uuid::Uuid::from_u128(1_000 + index));
        let run =
            Run::new(id, label, Timestamp::from_millis(START - 10)).with_dispatch(dispatch.clone());
        nullradix_app::runs::RunRepository::insert(f.store.as_ref(), &run)
            .await
            .unwrap();
        let end = RunEnd {
            exit_code: Some(1),
            error: None,
        };
        let result = RunResult {
            abort: Some(abort_of(
                AbortCategory::ExitCode,
                "claude exited with code 1",
            )),
            ..RunResult::default()
        };
        let failed = run
            .finished_with(
                RunOutcome::Failed,
                end,
                Some(result),
                Timestamp::from_millis(START - 5),
            )
            .unwrap();
        nullradix_app::runs::RunRepository::update(f.store.as_ref(), &failed, run.version())
            .await
            .unwrap();
        old.push(id);
    }
    let last = f
        .end_run(&keys[0], RunOutcome::Succeeded, Some(0), None)
        .await;
    let done = f.finish_run(&keys[1]).await;
    f.dispatcher.pass.run().await;
    let mut open = 0;
    for run in &old {
        open += usize::from(f.outcome(*run).await.is_none());
    }
    assert_eq!(open, 5, "a pass settles fifty runs");
    assert_eq!(f.outcome(done).await, None);
    f.dispatcher.pass.run().await;
    for run in &old {
        assert!(f.outcome(*run).await.is_some());
    }
    assert_eq!(f.outcome(done).await, Some(DispatchOutcome::Done));
    assert!(f.outcome(last).await.is_some());
}

const HOUR: i64 = 60 * MINUTE;

impl Fixture {
    async fn account(&self, name: &str) -> Account {
        self.accounts.create(name, None, None).await.unwrap()
    }

    async fn disable(&self, slug: &str) {
        let account = self.accounts.find(slug).await.unwrap();
        let patch = nullradix_app::accounts::AccountPatch {
            enabled: Some(false),
            ..Default::default()
        };
        self.accounts
            .update(account.id(), patch, account.version())
            .await
            .unwrap();
    }

    /// The default account is off; the test accounts are the only choice.
    async fn with_accounts(&self, names: &[&str]) -> Vec<Account> {
        self.enable().await;
        self.disable("default").await;
        let mut accounts = Vec::new();
        for name in names {
            accounts.push(self.account(name).await);
        }
        accounts
    }

    async fn active_runs(&self) -> Vec<nullradix_domain::Run> {
        nullradix_app::runs::RunRepository::active(self.store.as_ref())
            .await
            .unwrap()
    }

    async fn run_accounts(&self) -> Vec<Option<uuid::Uuid>> {
        self.active_runs()
            .await
            .iter()
            .map(|run| run.dispatch().unwrap().account)
            .collect()
    }

    #[allow(
        clippy::unnecessary_wraps,
        reason = "the readings take an optional reset"
    )]
    fn resets_in(hours: i64) -> Option<Timestamp> {
        Some(Timestamp::from_millis(START + hours * HOUR))
    }

    async fn pause(&self, account: &Account, until: Timestamp) {
        self.dispatcher
            .pauses
            .pause_account(account.id(), until, PauseReason::UsageLimit, None)
            .await
            .unwrap();
    }

    async fn status_row(&self, key: &str) -> String {
        let status = self.dispatcher.service.status(None).await.unwrap();
        status
            .tickets
            .iter()
            .find(|row| row.key == key)
            .unwrap()
            .reason
            .clone()
    }
}

#[tokio::test]
async fn the_run_starts_with_the_freest_account_and_the_start_comment_says_why() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let (max, pro) = (&accounts[0], &accounts[1]);
    f.limits.set(max.id(), 80, 10, Fixture::resets_in(4));
    f.limits.set(pro.id(), 10, 5, Fixture::resets_in(4));
    let key = f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    assert_eq!(f.run_accounts().await, [Some(pro.id().as_uuid())]);
    let spec = f.machine.specs.lock().unwrap()[0].clone();
    assert_eq!(spec.env.set["CLAUDE_CONFIG_DIR"], "/accounts/pro");
    let comments = f.comments.list(&key).await.unwrap();
    let body = comments.last().unwrap().comment.body().to_owned();
    assert!(
        body.contains(
            "\nAccount: pro (all accounts -> pro, most free capacity: max (80 %), pro (10 %); \
             skipped default: disabled; reserve 5 h 10 %, week 2 % (buffer))."
        ),
        "{body}"
    );
    let run = f.active_runs().await[0].id();
    let starts = UsageSampleRepository::starts(f.store.as_ref(), &[run])
        .await
        .unwrap();
    assert_eq!(starts[&run].five_hour, Some(10));
    assert_eq!(starts[&run].seven_day, Some(5));
}

#[tokio::test]
async fn with_no_account_free_the_ticket_waits_unclaimed_and_the_status_says_why() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    f.limits
        .set(accounts[0].id(), 95, 10, Fixture::resets_in(3));
    f.limits
        .set(accounts[1].id(), 20, 91, Fixture::resets_in(5));
    let key = f.ready("Build", &["auto"]).await;
    let other = f.ready("Other", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert!(report.queued.is_empty(), "no place is taken");
    let idle = report.idle.unwrap();
    assert!(
        idle.starts_with(&format!(
            "{key} waits - no account free (default: disabled; max: full (5 h 95 %) until "
        )),
        "{idle}"
    );
    assert!(idle.contains("; pro: full (week 91 %) until "), "{idle}");
    assert!(
        !idle.contains("free again"),
        "a disabled account has no end: {idle}"
    );
    let record = f.record(&key).await;
    assert_eq!(record.assignee, None);
    assert_eq!(record.status, nullradix_domain::TicketStatus::Planned);
    assert!(f.record(&other).await.assignee.is_none());
    assert!(f.started_cwds().is_empty());
    let row = f.status_row(&key).await;
    assert!(
        row.starts_with("waits - no account free (default: disabled; max: full"),
        "{row}"
    );
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(status.message, idle);
    // the limit resets: the next pass starts the ticket
    f.limits
        .set(accounts[0].id(), 10, 10, Fixture::resets_in(3));
    assert_eq!(f.dispatcher.pass.run().await.started, [key]);
}

#[tokio::test]
async fn a_waiting_ticket_does_not_take_the_place_of_a_ready_one() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    f.limits
        .set(accounts[0].id(), 10, 10, Fixture::resets_in(3));
    f.limits
        .set(accounts[1].id(), 99, 10, Fixture::resets_in(3));
    let pinned = f.ready("Pinned", &["auto", "account:pro"]).await;
    let free = f.ready("Free", &["auto", "account:max"]).await;
    // the only place goes to the ticket having an account
    let status = f.dispatcher.service.status(None).await.unwrap();
    let rows: Vec<&str> = status
        .tickets
        .iter()
        .map(|row| row.reason.as_str())
        .collect();
    assert!(
        rows[0].starts_with("waits - no account free (pro: full"),
        "{rows:?}"
    );
    assert_eq!(rows[1], "ready");
    assert_eq!(f.dispatcher.pass.run().await.started, [free]);
    assert!(f.record(&pinned).await.assignee.is_none());
}

#[tokio::test]
async fn labels_and_profiles_limit_the_accounts_and_the_list_order_counts() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro", "Team"]).await;
    for account in &accounts {
        f.limits.set(account.id(), 10, 10, Fixture::resets_in(4));
    }
    f.limits
        .set(accounts[0].id(), 50, 10, Fixture::resets_in(4));
    f.configure(|config| {
        config.wip = 5;
        config.account_strategy = nullradix_domain::AccountStrategy::Order;
        let default = config.default_profile.clone();
        for profile in &mut config.profiles {
            if profile.name == default {
                profile.accounts = vec![String::from("team"), String::from("max")];
            }
        }
    })
    .await;
    let by_profile = f.ready("Profile", &["auto"]).await;
    let by_label = f.ready("Label", &["auto", "account:pro"]).await;
    let unknown = f.ready("Unknown", &["auto", "account:zed"]).await;
    let bad = f.ready("Bad", &["auto", "account:Max Private"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [by_profile, by_label], "{report:?}");
    let ids: Vec<_> = accounts.iter().map(|a| Some(a.id().as_uuid())).collect();
    let mut used = f.run_accounts().await;
    used.sort();
    let mut wanted = vec![ids[2], ids[1]];
    wanted.sort();
    assert_eq!(used, wanted, "the profile list puts team before max");
    assert!(
        f.status_row(&unknown)
            .await
            .contains("waits - no account free (zed: does not exist)")
    );
    assert_eq!(
        f.status_row(&bad).await,
        "label account:Max Private - not a valid account id"
    );
}

#[tokio::test]
async fn a_paused_account_is_skipped_until_it_resumes() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let (max, pro) = (&accounts[0], &accounts[1]);
    f.limits.set(max.id(), 10, 10, Fixture::resets_in(4));
    f.limits.set(pro.id(), 60, 10, Fixture::resets_in(4));
    f.configure(|config| config.wip = 3).await;
    f.ready("First", &["auto"]).await;
    f.pause(max, Timestamp::from_millis(START + 2 * HOUR)).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.run_accounts().await, [Some(pro.id().as_uuid())]);
    let active = f.dispatcher.pauses.active().await.unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].until.as_millis(), START + 2 * HOUR);
    // resuming ends the pause before its time
    assert!(f.dispatcher.pauses.resume_account(max.id()).await.unwrap());
    assert!(!f.dispatcher.pauses.resume_account(max.id()).await.unwrap());
    f.ready("Second", &["auto"]).await;
    f.dispatcher.pass.run().await;
    assert!(f.run_accounts().await.contains(&Some(max.id().as_uuid())));
    // a pause ends by time alone
    f.pause(pro, Timestamp::from_millis(START + HOUR)).await;
    assert_eq!(f.dispatcher.pauses.active().await.unwrap().len(), 1);
    f.advance(61);
    assert!(f.dispatcher.pauses.active().await.unwrap().is_empty());
}

#[tokio::test]
async fn pauses_are_checked_and_resuming_the_dispatcher_ends_them_all() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let pauses = &f.dispatcher.pauses;
    let past = Timestamp::from_millis(START - 1);
    let far = Timestamp::from_millis(START + 15 * 24 * HOUR);
    for until in [past, far] {
        let error = pauses
            .pause_account(accounts[0].id(), until, PauseReason::Manual, None)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "account-pause-invalid");
    }
    let unknown = Id::from_uuid(uuid::Uuid::from_u128(9));
    let until = Timestamp::from_millis(START + HOUR);
    let error = pauses
        .pause_account(unknown, until, PauseReason::Manual, None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "account-not-found");
    f.pause(&accounts[0], until).await;
    f.pause(&accounts[1], until).await;
    f.dispatcher.service.resume().await.unwrap();
    assert!(pauses.active().await.unwrap().is_empty());
}

#[tokio::test]
async fn resuming_an_account_ends_a_dispatcher_pause_only_when_it_had_a_pause() {
    use nullradix_app::dispatch::control::PauseFor;
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max"]).await;
    f.dispatcher
        .service
        .pause(PauseFor::Minutes(30))
        .await
        .unwrap();
    f.dispatcher
        .pauses
        .resume_account(accounts[0].id())
        .await
        .unwrap();
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert!(status.paused_until.is_some(), "no account pause, no resume");
    f.pause(&accounts[0], Timestamp::from_millis(START + HOUR))
        .await;
    f.dispatcher
        .pauses
        .resume_account(accounts[0].id())
        .await
        .unwrap();
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert!(status.paused_until.is_none());
}

#[tokio::test]
async fn a_pause_during_the_usage_reading_keeps_the_run_off_that_account() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let (max, pro) = (&accounts[0], &accounts[1]);
    f.limits.set(max.id(), 10, 10, Fixture::resets_in(4));
    f.limits.set(pro.id(), 50, 10, Fixture::resets_in(4));
    let gate = Arc::new(Notify::new());
    *f.limits.hold.lock().unwrap() = Some(gate.clone());
    f.ready("Build", &["auto"]).await;
    let pass = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.run().await }
    });
    f.limits.entered.notified().await;
    f.pause(max, Timestamp::from_millis(START + HOUR)).await;
    gate.notify_one();
    let report = pass.await.unwrap();
    assert_eq!(report.started.len(), 1, "{report:?}");
    assert_eq!(f.run_accounts().await, [Some(pro.id().as_uuid())]);
}

#[tokio::test]
async fn a_pause_that_lands_right_after_the_pauses_were_read_is_caught_by_the_check() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let (max, pro) = (&accounts[0], &accounts[1]);
    f.limits.set(max.id(), 10, 10, Fixture::resets_in(4));
    f.limits.set(pro.id(), 50, 10, Fixture::resets_in(4));
    *f.pauses.inject.lock().unwrap() = Some(AccountPause {
        account: max.id(),
        until: Timestamp::from_millis(START + HOUR),
        reason: PauseReason::UsageLimit,
        run: None,
        created_at: Timestamp::from_millis(START),
    });
    let config = f.config.get().await.unwrap().config;
    let pick = f
        .dispatcher
        .accounts
        .pick(&AccountRequest::default(), &config, PickMode::Start)
        .await
        .unwrap();
    let AccountPick::Picked(chosen) = pick else {
        panic!("no account picked: {pick:?}");
    };
    assert_eq!(chosen.account, pro.id());
}

#[tokio::test]
async fn a_pause_during_the_setup_moves_the_run_to_another_account() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let (max, pro) = (&accounts[0], &accounts[1]);
    f.configure(setup_config).await;
    f.limits.set(max.id(), 10, 10, Fixture::resets_in(4));
    f.limits.set(pro.id(), 50, 10, Fixture::resets_in(4));
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started.len(), 1);
    f.setup.entered.notified().await;
    f.pause(max, Timestamp::from_millis(START + HOUR)).await;
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    assert_eq!(f.run_accounts().await, [Some(pro.id().as_uuid())]);
}

#[tokio::test]
async fn a_pause_during_the_setup_that_leaves_no_account_gives_the_claim_back() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max"]).await;
    f.configure(setup_config).await;
    f.limits
        .set(accounts[0].id(), 10, 10, Fixture::resets_in(4));
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let key = f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    f.setup.entered.notified().await;
    f.pause(&accounts[0], Timestamp::from_millis(START + HOUR))
        .await;
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    assert!(f.run_accounts().await.is_empty());
    assert_eq!(f.record(&key).await.assignee, None);
}

#[tokio::test]
async fn only_a_disabled_default_account_leaves_nothing_to_start_with() {
    let f = fixture().await;
    f.enable().await;
    f.disable("default").await;
    let key = f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty());
    assert_eq!(
        report.idle.unwrap(),
        format!("{key} waits - no account free (default: disabled)")
    );
}

#[tokio::test]
async fn the_default_account_runs_with_the_servers_own_login() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key]);
    let default = f.accounts.find("default").await.unwrap();
    assert_eq!(f.run_accounts().await, [Some(default.id().as_uuid())]);
    let spec = f.machine.specs.lock().unwrap()[0].clone();
    assert!(!spec.env.set.contains_key("CLAUDE_CONFIG_DIR"));
}

/// Starts `count` tickets at once and ends them with the given use of the account.
async fn finished_runs(f: &Fixture, account: &Account, count: usize, used: u32) {
    f.configure(|config| config.wip = 20).await;
    for n in 0..count {
        f.ready(&format!("History {n}"), &["auto"]).await;
    }
    let picker = &f.dispatcher.accounts;
    assert_eq!(f.dispatcher.pass.run().await.started.len(), count);
    f.advance(10);
    f.limits
        .set(account.id(), 10 + used, 20 + used, Fixture::resets_in(4));
    for run in f.active_runs().await {
        picker.record_end(run.id(), account.id()).await;
        let ended = run.lost(f.clock.now()).unwrap();
        nullradix_app::runs::RunRepository::update(f.store.as_ref(), &ended, run.version())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn the_reserve_comes_from_the_history_of_finished_runs_instead_of_the_buffer() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max"]).await;
    let max = &accounts[0];
    f.limits.set(max.id(), 10, 20, Fixture::resets_in(4));
    // a limit of its own makes the usage get read although there is one account
    let patch = nullradix_app::accounts::AccountPatch {
        limit_five_hour: Some(Some(90)),
        ..Default::default()
    };
    f.accounts
        .update(max.id(), patch, max.version())
        .await
        .unwrap();
    finished_runs(&f, max, 5, 6).await;
    // 84 % used: the buffer of 10 would make the account tight, the measured 6 does not
    f.limits.set(max.id(), 84, 20, Fixture::resets_in(4));
    let key = f.ready("Next", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let comments = f.comments.list(&key).await.unwrap();
    let body = comments.last().unwrap().comment.body().to_owned();
    assert!(
        body.contains("reserve 5 h 6 %, week 6 % (from 5 runs profile:"),
        "{body}"
    );
    assert!(body.contains("); duration about 10 min)."), "{body}");
    // at 85 % the run under way still needs 5 of its 6 points; a new one does not fit
    f.limits.set(max.id(), 85, 20, Fixture::resets_in(4));
    f.configure(|config| config.wip = 21).await;
    let blocked = f.ready("Blocked", &["auto"]).await;
    let row = f.status_row(&blocked).await;
    assert!(row.contains("tight (5 h 85 % + 11 % expected"), "{row}");
}

#[tokio::test]
async fn starting_tickets_reads_the_cached_limits_and_never_asks_afresh() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    f.configure(|config| config.wip = 20).await;
    f.limits
        .set(accounts[0].id(), 10, 10, Fixture::resets_in(4));
    f.limits
        .set(accounts[1].id(), 20, 10, Fixture::resets_in(4));
    for n in 0..3 {
        f.ready(&format!("Build {n}"), &["auto"]).await;
    }
    assert_eq!(f.dispatcher.pass.run().await.started.len(), 3);
    let asked = f.limits.fresh.lock().unwrap().clone();
    assert!(!asked.is_empty());
    assert!(asked.iter().all(|fresh| !fresh), "{asked:?}");
}

#[tokio::test]
async fn two_starts_with_setup_in_one_pass_do_not_share_a_nearly_full_account() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let (max, pro) = (&accounts[0], &accounts[1]);
    f.configure(setup_config).await;
    f.configure(|config| config.wip = 20).await;
    // the buffer of 10 fits once on max, 75 + 10, but not twice: 75 + 10 + 10 > 90
    f.limits.set(max.id(), 75, 10, Fixture::resets_in(4));
    f.limits.set(pro.id(), 78, 10, Fixture::resets_in(4));
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    f.ready("First", &["auto"]).await;
    f.ready("Second", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started.len(), 2);
    // on the single-threaded runtime both setups wait at the gate once they are listed
    while f.setup.runs.lock().unwrap().len() < 2 {
        tokio::task::yield_now().await;
    }
    gate.notify_waiters();
    f.dispatcher.starter.wait_idle().await;
    let mut used = f.run_accounts().await;
    used.sort();
    let mut both = vec![Some(max.id().as_uuid()), Some(pro.id().as_uuid())];
    both.sort();
    assert_eq!(used, both);
}

#[tokio::test]
async fn a_single_account_folder_without_a_login_waits_for_one() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max"]).await;
    f.limits.logged_out.lock().unwrap().insert(accounts[0].id());
    let key = f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    let idle = report.idle.unwrap();
    assert!(idle.contains("max: not logged in"), "{idle}");
    assert!(f.status_row(&key).await.contains("not logged in"));
    // no reading of the limits was asked for with one account and no ceiling
    assert!(f.limits.fresh.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_status_reads_the_accounts_once_for_all_its_tickets() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    f.limits
        .set(accounts[0].id(), 10, 10, Fixture::resets_in(4));
    f.limits
        .set(accounts[1].id(), 20, 10, Fixture::resets_in(4));
    for n in 0..3 {
        f.ready(&format!("Build {n}"), &["auto"]).await;
    }
    f.limits.fresh.lock().unwrap().clear();
    f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(f.limits.fresh.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn start_and_end_rows_older_than_the_retention_go_with_the_next_poll() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max"]).await;
    let max = &accounts[0];
    f.limits.set(max.id(), 10, 20, Fixture::resets_in(4));
    let patch = nullradix_app::accounts::AccountPatch {
        limit_five_hour: Some(Some(90)),
        ..Default::default()
    };
    f.accounts
        .update(max.id(), patch, max.version())
        .await
        .unwrap();
    finished_runs(&f, max, 1, 6).await;
    let samples = f.store.as_ref();
    assert_eq!(
        UsageSampleRepository::history(samples, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    let later = f.clock.now().as_millis() + 91 * 24 * 60 * MINUTE;
    let poll = nullradix_app::dispatch::accounts::NewSample {
        id: uuid::Uuid::now_v7(),
        account: max.id(),
        run: None,
        phase: nullradix_app::dispatch::accounts::SamplePhase::Poll,
        usage: nullradix_domain::UsageSnapshot {
            five_hour: Some(1),
            ..Default::default()
        },
        at: Timestamp::from_millis(later),
    };
    assert!(
        UsageSampleRepository::record_poll(samples, &poll)
            .await
            .unwrap()
    );
    assert!(
        UsageSampleRepository::history(samples, 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_settled_run_writes_one_end_sample_even_when_the_pass_repeats() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max"]).await;
    let max = &accounts[0];
    f.limits.set(max.id(), 10, 20, Fixture::resets_in(4));
    let key = f.start_tickets(1).await.remove(0);
    f.agent_changes(&key, "done", None).await;
    let run = f.finish_run(&key).await;
    let samples = f.store.as_ref();
    assert!(
        UsageSampleRepository::history(samples, 10)
            .await
            .unwrap()
            .is_empty()
    );
    f.limits.set(max.id(), 16, 25, Fixture::resets_in(4));
    f.dispatcher.pass.run().await;
    assert!(f.outcome(run).await.is_some());
    let history = UsageSampleRepository::history(samples, 10).await.unwrap();
    assert_eq!(history.len(), 1, "{history:?}");
    f.dispatcher.pass.run().await;
    assert_eq!(
        UsageSampleRepository::history(samples, 10)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_setup_that_panics_still_frees_its_launch_entry() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.worktree_setup = vec![WorktreeSetupStep {
            cwd: String::from("web"),
            run: String::from("npm ci"),
        }];
    })
    .await;
    *f.setup.panics.lock().unwrap() = true;
    f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        f.dispatcher.starter.wait_idle(),
    )
    .await
    .expect("the launch entry is gone");
    assert_eq!(f.dispatcher.starter.launching(), 0);
}

fn limit_abort() -> Abort {
    abort_of(AbortCategory::UsageLimit, "usage limit: limit reached")
}

impl Fixture {
    async fn paused_until(&self) -> Option<Timestamp> {
        self.dispatcher
            .service
            .status(None)
            .await
            .unwrap()
            .paused_until
    }

    async fn resume_and_enable(&self) {
        self.dispatcher.service.resume().await.unwrap();
        self.enable().await;
    }

    fn notice_kinds(&self) -> Vec<NoticeKind> {
        self.notices
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|notice| notice.kind)
            .collect()
    }

    fn notice_texts(&self) -> Vec<String> {
        self.notices
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|notice| notice.text.clone())
            .collect()
    }

    async fn account_of(&self, key: &str) -> uuid::Uuid {
        self.latest_run(key)
            .await
            .dispatch()
            .unwrap()
            .account
            .unwrap()
    }
}

#[tokio::test]
async fn a_usage_limit_pauses_that_account_and_the_next_run_uses_the_other() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    f.limits.set(accounts[0].id(), 10, 10, None);
    f.limits.set(accounts[1].id(), 10, 10, None);
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let limited = f.account_of(&key).await;
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::PauseLimit));
    // no reading names a reset; the pause lasts the configured minutes
    let pauses = f.dispatcher.pauses.active().await.unwrap();
    assert_eq!(pauses.len(), 1);
    assert_eq!(pauses[0].account.as_uuid(), limited);
    assert_eq!(pauses[0].until.as_millis(), START + 60 * MINUTE);
    assert_eq!(pauses[0].run, Some(run));
    assert_eq!(f.paused_until().await, None, "the other account is free");
    assert!(f.abort_bodies(&key).await.is_empty());
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(
        body.starts_with("[dispatch] pause: usage limit of account "),
        "{body}"
    );
    assert!(body.contains("another free account"), "{body}");
    assert_eq!(f.notice_kinds(), [NoticeKind::Paused]);
    f.dispatcher.service.set_enabled(true).await.unwrap();
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started.len(), 1, "{report:?}");
    assert_ne!(f.account_of(&key).await, limited);
}

#[tokio::test]
async fn the_pause_lasts_until_the_reset_the_limits_name() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let limited = f.account_of(&key).await;
    for account in &accounts {
        f.limits.set(account.id(), 95, 10, Fixture::resets_in(3));
    }
    f.end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    let pauses = f.dispatcher.pauses.active().await.unwrap();
    let pause = pauses
        .iter()
        .find(|pause| pause.account.as_uuid() == limited)
        .unwrap();
    assert_eq!(pause.until.as_millis(), START + 3 * HOUR);
}

#[tokio::test]
async fn when_every_account_is_paused_the_dispatcher_pauses_until_the_first_returns() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let limited = f.account_of(&key).await;
    let other = accounts
        .iter()
        .find(|account| account.id().as_uuid() != limited)
        .unwrap();
    f.pause(other, Timestamp::from_millis(START + 20 * MINUTE))
        .await;
    f.end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.paused_until().await.map(Timestamp::as_millis),
        Some(START + 20 * MINUTE)
    );
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(body.contains("All accounts are paused"), "{body}");
    // the account's own time, 09:00, differs from the dispatcher's 08:20
    assert!(body.contains(" paused until 09:00. All"), "{body}");
    assert!(body.contains("nothing new until 08:20."), "{body}");
}

#[tokio::test]
async fn with_one_account_a_usage_limit_pauses_the_whole_dispatcher() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::PauseLimit));
    assert_eq!(
        f.paused_until().await.map(Timestamp::as_millis),
        Some(START + 60 * MINUTE)
    );
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(
        body.starts_with("[dispatch] pause: usage limit reached, ticket back to planned."),
        "{body}"
    );
    assert!(body.contains("Does not count as an attempt."), "{body}");
}

#[tokio::test]
async fn the_third_usage_limit_in_a_row_counts_as_an_attempt() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    for round in 0..3 {
        let run = f
            .end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
            .await;
        f.dispatcher.pass.run().await;
        let expected = if round < 2 {
            DispatchOutcome::PauseLimit
        } else {
            DispatchOutcome::Abort
        };
        assert_eq!(f.outcome(run).await, Some(expected), "round {round}");
        if round < 2 {
            f.resume_and_enable().await;
            f.dispatcher.pass.run().await;
        }
    }
    assert_eq!(f.abort_bodies(&key).await.len(), 1);
    assert_eq!(f.marked(&key, SystemMarker::Pause).await.len(), 2);
}

#[tokio::test]
async fn missing_claude_pauses_the_dispatcher_and_counts_no_attempt() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    let missing = abort_of(
        AbortCategory::StartFailed,
        "claude could not be started: not found",
    );
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(127), Some(missing))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.outcome(run).await,
        Some(DispatchOutcome::PauseClaudeMissing)
    );
    assert_eq!(
        f.paused_until().await.map(Timestamp::as_millis),
        Some(START + 60 * MINUTE)
    );
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    assert!(f.abort_bodies(&key).await.is_empty());
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(
        body.contains("Claude Code was not found (command \"claude\")"),
        "{body}"
    );
    assert_eq!(f.notice_kinds(), [NoticeKind::Paused]);
}

#[tokio::test]
async fn a_manual_resume_while_the_reset_is_read_is_not_undone() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(120))
        .await
        .unwrap();
    f.end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    let gate = Arc::new(Notify::new());
    *f.limits.hold.lock().unwrap() = Some(gate.clone());
    let pass = f.dispatcher.pass.clone();
    let running = tokio::spawn(async move { pass.run().await });
    f.limits.entered.notified().await;
    f.dispatcher.service.resume().await.unwrap();
    gate.notify_one();
    running.await.unwrap();
    assert_eq!(f.paused_until().await, None);
    let pauses = f.dispatcher.pauses.active().await.unwrap();
    assert_eq!(pauses.len(), 1, "the account stays paused");
    assert_eq!(pauses[0].until.as_millis(), START + 60 * MINUTE);
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(body.contains("changed by hand"), "{body}");
    assert_eq!(
        f.notice_texts(),
        ["usage limit default - pause stays as set by hand"]
    );
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
}

#[tokio::test]
async fn questions_and_blocked_tickets_are_noticed() {
    let f = fixture().await;
    f.enable().await;
    let keys = f.start_tickets(2).await;
    f.stop_starting().await;
    f.ask_as_agent(&keys[0]).await;
    f.agent_changes(&keys[1], "blocked", Some("no access"))
        .await;
    f.finish_run(&keys[0]).await;
    f.finish_run(&keys[1]).await;
    f.dispatcher.pass.run().await;
    let mut kinds = f.notice_kinds();
    kinds.sort_by_key(|kind| kind.as_str());
    assert_eq!(kinds, [NoticeKind::Blocked, NoticeKind::Question]);
}

#[tokio::test]
async fn a_pause_never_shortens_a_longer_pause_a_person_set() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(20 * 60))
        .await
        .unwrap();
    f.end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.paused_until().await.map(Timestamp::as_millis),
        Some(START + 20 * HOUR)
    );
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(!body.contains("changed by hand"), "{body}");
}

#[tokio::test]
async fn the_shown_pause_date_follows_the_real_utc_offset() {
    // offset in minutes, minutes to wait first, the pause as shown
    let cases = [
        (-600, 0, "2027-01-15 22:00"),
        (14 * 60, 0, "2027-01-16 22:00"),
        (-300, 0, "2027-01-16 03:00"),
        (600, 14 * 60, "2027-01-17 00:00"),
        (0, 0, "2027-01-16 08:00"),
    ];
    for (offset, wait, shown) in cases {
        let f = fixture().await;
        f.clock.1.store(offset, Ordering::SeqCst);
        f.advance(wait);
        f.enable().await;
        let key = f.start_tickets(1).await.remove(0);
        f.stop_starting().await;
        let account = f.accounts.find("default").await.unwrap();
        f.limits.set(account.id(), 95, 10, Fixture::resets_in(30));
        f.end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
            .await;
        f.dispatcher.pass.run().await;
        let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
        let expected = format!("nothing new until {shown}.");
        assert!(body.contains(&expected), "offset {offset}: {body}");
    }
}

#[tokio::test]
async fn the_shown_pause_time_uses_the_offset_at_its_own_moment() {
    let f = fixture().await;
    // daylight saving starts between now and the end of the pause
    f.clock.1.store(60, Ordering::SeqCst);
    f.clock.2.0.store(START + 12 * HOUR, Ordering::SeqCst);
    f.clock.2.1.store(120, Ordering::SeqCst);
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let account = f.accounts.find("default").await.unwrap();
    f.limits.set(account.id(), 95, 10, Fixture::resets_in(30));
    f.end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(
        body.contains("nothing new until 2027-01-16 10:00."),
        "{body}"
    );
}

#[tokio::test]
async fn a_limit_notice_names_the_longer_pause_that_holds() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(20 * 60))
        .await
        .unwrap();
    f.end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(
        body.contains("nothing new until 2027-01-16 04:00."),
        "{body}"
    );
    assert_eq!(
        f.notice_texts(),
        ["usage limit default - pause until 2027-01-16 04:00"]
    );
}

#[tokio::test]
async fn a_missing_claude_notice_names_the_longer_pause_that_holds() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(20 * 60))
        .await
        .unwrap();
    let missing = abort_of(
        AbortCategory::StartFailed,
        "claude could not be started: not found",
    );
    f.end_run(&key, RunOutcome::Failed, Some(127), Some(missing))
        .await;
    f.dispatcher.pass.run().await;
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(
        body.contains("nothing new until 2027-01-16 04:00, as paused by hand."),
        "{body}"
    );
    assert_eq!(
        f.notice_texts(),
        ["Claude Code not found - paused until 2027-01-16 04:00"]
    );
}

#[tokio::test]
async fn limit_pauses_of_another_account_do_not_count_in_the_streak() {
    let f = fixture().await;
    f.with_accounts(&["Max", "Pro"]).await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let mut runs = Vec::new();
    for round in 0..3 {
        runs.push(
            f.end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
                .await,
        );
        f.dispatcher.pass.run().await;
        assert_eq!(
            f.outcome(runs[round]).await,
            Some(DispatchOutcome::PauseLimit),
            "round {round}"
        );
        if round < 2 {
            if round == 1 {
                // both accounts are paused now; resuming ends the pauses of both
                f.dispatcher.service.resume().await.unwrap();
            }
            f.dispatcher.service.set_enabled(true).await.unwrap();
            let report = f.dispatcher.pass.run().await;
            assert_eq!(report.started.len(), 1, "{report:?}");
            f.stop_starting().await;
        }
    }
    let first = f.run_of(runs[0]).await.dispatch().unwrap().account;
    let second = f.run_of(runs[1]).await.dispatch().unwrap().account;
    assert_ne!(first, second, "the second run used the other account");
    assert!(f.abort_bodies(&key).await.is_empty());
}

#[tokio::test]
async fn a_reset_beyond_a_day_keeps_the_account_paused_past_the_dispatcher_pause() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.stop_starting().await;
    let account = f.accounts.find("default").await.unwrap();
    f.limits.set(account.id(), 95, 10, Fixture::resets_in(30));
    f.end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    let pauses = f.dispatcher.pauses.active().await.unwrap();
    assert_eq!(pauses.len(), 1);
    assert_eq!(pauses[0].until.as_millis(), START + 30 * HOUR);
    assert_eq!(
        f.paused_until().await.map(Timestamp::as_millis),
        Some(START + 24 * HOUR)
    );
    let body = f.marked(&key, SystemMarker::Pause).await.remove(0);
    assert!(
        body.contains("nothing new until 2027-01-16 08:00."),
        "{body}"
    );
    // the dispatcher is free again, the account is not
    f.advance(25 * 60);
    f.dispatcher.service.set_enabled(true).await.unwrap();
    let waiting = f.dispatcher.pass.run().await;
    assert!(waiting.started.is_empty(), "{waiting:?}");
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    f.limits.set(account.id(), 10, 10, None);
    f.advance(6 * 60);
    assert_eq!(f.dispatcher.pass.run().await.started, [key]);
}

#[tokio::test]
async fn a_read_that_fails_after_a_setup_block_still_shows_the_notice() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.worktree_setup = vec![WorktreeSetupStep {
            cwd: String::from("web"),
            run: String::from("npm ci"),
        }];
    })
    .await;
    *f.setup.failure.lock().unwrap() = Some(SetupFailure {
        cwd: String::from("web"),
        run: String::from("npm ci"),
        code: Some(1),
        timed_out: false,
        output: String::new(),
    });
    let key = f.ready("Build", &["auto"]).await;
    f.hook.fail_setup_block_reads.store(true, Ordering::SeqCst);
    f.dispatcher.pass.run().await;
    f.dispatcher.starter.wait_idle().await;
    f.hook.fail_setup_block_reads.store(false, Ordering::SeqCst);
    assert_eq!(
        f.record(&key).await.status,
        nullradix_domain::TicketStatus::Blocked
    );
    let notices = f.notices.0.lock().unwrap().clone();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].title, "Build");
}

fn tool_use(id: &str, command: &str) -> String {
    serde_json::json!({ "type": "assistant", "message": { "content": [
        { "type": "tool_use", "id": id, "name": "Bash", "input": { "command": command } },
    ] } })
    .to_string()
}

fn tool_result(id: &str, content: &str, is_error: bool) -> String {
    serde_json::json!({ "type": "user", "message": { "content": [
        { "type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error },
    ] } })
    .to_string()
}

fn changed(path: &str, status: &str, additions: u64, deletions: u64) -> ChangedFile {
    ChangedFile {
        path: path.to_owned(),
        old_path: None,
        status: status.to_owned(),
        additions,
        deletions,
        binary: false,
    }
}

impl Fixture {
    async fn run_id(&self, key: &str) -> Id<Run> {
        let filter = RunFilter {
            subject_key: Some(key.to_owned()),
            ..RunFilter::default()
        };
        nullradix_app::runs::RunRepository::find(self.store.as_ref(), &filter, 1)
            .await
            .unwrap()
            .remove(0)
            .id()
    }

    /// The run printed these lines on its standard output.
    fn print(&self, run: Id<Run>, lines: &[String]) {
        let lines = lines
            .iter()
            .enumerate()
            .map(|(index, text)| OutputLine {
                seq: i64::try_from(index).unwrap() + 1,
                stream: OutputStream::Stdout,
                text: text.clone(),
                continues: false,
                at: None,
            })
            .collect();
        self.machine.outputs.lock().unwrap().insert(run, lines);
    }

    fn git_says(&self, files: Vec<ChangedFile>) {
        *self.machine.changes.lock().unwrap() = Some(BranchChanges {
            target: String::from("main"),
            base: String::from("abc123"),
            files,
            truncated: false,
        });
    }

    async fn review_on(&self) {
        self.configure(|config| {
            config.enabled = true;
            config.review_before_merge = true;
        })
        .await;
    }

    /// A ticket the agent finished, with the run ended and these tests in its output.
    async fn finished_with_tests(&self) -> (String, Id<Run>) {
        let key = self.start_tickets(1).await.remove(0);
        let run = self.run_id(&key).await;
        self.print(
            run,
            &[
                tool_use("t1", "npx vitest run"),
                tool_result("t1", "7 passed", false),
                tool_use("t2", "npm run lint"),
                tool_result("t2", "1 error", true),
            ],
        );
        self.git_says(vec![
            changed("src/a.ts", "M", 3, 1),
            changed("src/b.ts", "A", 5, 0),
        ]);
        self.agent_changes(&key, "done", None).await;
        self.finish_run(&key).await;
        (key, run)
    }

    /// Writes the review of the ticket's worktree as an earlier pass would have.
    async fn earlier_review(&self, key: &str, run: Id<Run>, at: i64) {
        let ticket = self.record(key).await;
        let entry =
            nullradix_app::worktrees::WorktreeRepository::of_ticket(self.store.as_ref(), ticket.id)
                .await
                .unwrap()
                .unwrap();
        let earlier = nullradix_domain::Review::pending(
            Id::from_uuid(uuid::Uuid::now_v7()),
            entry.worktree.id(),
            Some(run),
            String::from("ticket/earlier"),
            Timestamp::from_millis(at),
        );
        nullradix_app::review::ReviewRepository::hold(self.store.as_ref(), &earlier, &[])
            .await
            .unwrap();
    }
}

// ---- research ----

const AGENT_Q1: &str = "research-ARC-Q0001";

impl Fixture {
    async fn open_question(&self, title: &str) -> String {
        let input = NewQuestion {
            title: title.to_owned(),
            ..NewQuestion::default()
        };
        self.questions
            .create(
                self.board.project(),
                &input,
                Author::default(),
                false,
                &self.person,
            )
            .await
            .unwrap()
            .view
            .row
            .question
            .record()
            .key
            .to_string()
    }

    async fn research_runs(&self, key: &str) -> Vec<Run> {
        let filter = RunFilter {
            subject_key: Some(key.to_owned()),
            kind: Some(nullradix_domain::RunKind::Research),
            ..RunFilter::default()
        };
        nullradix_app::runs::RunRepository::find(self.store.as_ref(), &filter, 20)
            .await
            .unwrap()
    }

    /// The research agent saves its result with `research submit`.
    async fn submit_research(&self, key: &str, agent: &str, recommended: bool) {
        let option = |title: &str, recommended| nullradix_domain::OptionDraft {
            title: title.to_owned(),
            text: String::from("Do this."),
            recommended,
            ..nullradix_domain::OptionDraft::default()
        };
        let input = nullradix_app::questions::NewResearch {
            context: Some(String::from("Today the code does X.")),
            options: vec![option("Keep", recommended), option("Change", false)],
        };
        let author = Author {
            by_person: false,
            name: Some(agent),
            session: Some("s-research"),
        };
        self.questions
            .add_research(key, &input, author, true, &self.person)
            .await
            .unwrap();
    }

    async fn tracked(&self, key: &str) -> Option<nullradix_app::dispatch::tracking::Tracked> {
        use nullradix_app::dispatch::tracking::{AutoRunRepository, TrackKind};
        let detail = self.questions.get(key).await.unwrap();
        let id = detail.view.row.question.record().id.as_uuid();
        AutoRunRepository::get(self.store.as_ref(), TrackKind::Research, id)
            .await
            .unwrap()
    }

    async fn error_code(&self, key: &str) -> &'static str {
        self.dispatcher
            .service
            .start_research(key)
            .await
            .unwrap_err()
            .code()
    }

    async fn other_project_question(&self) {
        let projects = nullradix_app::projects::ProjectService::new(
            self.store.clone(),
            self.clock.clone(),
            Arc::new(nullradix_app::UuidV7Generator),
            ChangeSignal::new(),
        );
        let other = projects.create("OTH", "Others").await.unwrap();
        let input = NewQuestion {
            title: String::from("Where?"),
            ..NewQuestion::default()
        };
        self.questions
            .create(other.id(), &input, Author::default(), false, &self.person)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_person_starts_the_research_of_an_open_question_in_a_detached_worktree() {
    let f = fixture().await;
    // by hand it runs whatever the switch says, and it takes no place of the ticket limit
    let key = f.open_question("Which database?").await;
    assert_eq!(key, "ARC-Q0001");
    let run = f.dispatcher.service.start_research("arc-q1").await.unwrap();
    let dispatch = run.dispatch().unwrap();
    assert_eq!(dispatch.kind, nullradix_domain::RunKind::Research);
    assert_eq!(dispatch.trigger, nullradix_domain::RunTrigger::Manual);
    assert_eq!(dispatch.subject_key.as_deref(), Some("ARC-Q0001"));
    assert_eq!(dispatch.agent.as_deref(), Some(AGENT_Q1));
    let folder = format!("{ROOT}-worktrees/research-ARC-Q0001");
    assert_eq!(dispatch.cwd.replace('\\', "/"), folder);
    let created = f.detached.created.lock().unwrap().clone();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].root, ROOT);
    assert_eq!(created[0].at, "HEAD");
    assert_eq!(created[0].purpose, DetachedPurpose::Research);
    let spec = f.machine.specs.lock().unwrap()[0].clone();
    let prompt = spec.stdin.unwrap();
    assert!(prompt.contains("ARC-Q0001") && prompt.contains("Which database?"));
    assert!(prompt.contains(AGENT_Q1));
    let at = |flag: &str| spec.args.iter().position(|arg| arg == flag).unwrap();
    assert!(at("--disallowedTools") < at("--allowedTools"));
    assert!(spec.args.iter().any(|arg| arg == "Write(./research.json)"));
    assert!(!spec.args.iter().any(|arg| arg == "Bash(*)"));
    assert!(spec.env.remove.contains(&String::from("NULLRADIX_TICKET")));
    let tracked = f.tracked(&key).await.unwrap();
    assert_eq!(tracked.count, 1);
    assert_eq!(tracked.auto_at, None);
    // it does not count for the limit of tickets
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(status.active, 0);
}

#[tokio::test]
async fn a_research_is_refused_for_the_reasons_legacy_gave() {
    let f = fixture().await;
    let key = f.open_question("Which database?").await;
    assert_eq!(f.error_code("ARC-Q0099").await, "question-not-found");
    assert_eq!(f.error_code("ARC-0001").await, "question-id-invalid");
    // a question of a project without a board with a repository
    f.other_project_question().await;
    assert_eq!(f.error_code("OTH-Q0001").await, "board-repo-missing");
    // a decided question
    let decided = f.open_question("Decided").await;
    let answer = nullradix_app::questions::Answer {
        text: Some(String::from("Yes")),
        ..nullradix_app::questions::Answer::default()
    };
    f.questions
        .answer(&decided, &answer, Author::default(), &f.person, None)
        .await
        .unwrap();
    assert_eq!(f.error_code(&decided).await, "question-not-open");
    // a folder in the way stays and the start fails
    f.detached.busy.store(true, Ordering::SeqCst);
    assert_eq!(f.error_code(&key).await, "research-worktree-busy");
    f.detached.busy.store(false, Ordering::SeqCst);
    assert!(f.machine.specs.lock().unwrap().is_empty());
    // a pause holds it back
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(30))
        .await
        .unwrap();
    assert_eq!(f.error_code(&key).await, "dispatch-paused");
    f.dispatcher.service.resume().await.unwrap();
    // a second start of a question being researched
    f.dispatcher.service.start_research(&key).await.unwrap();
    assert_eq!(f.error_code(&key).await, "research-running");
    assert_eq!(f.research_runs(&key).await.len(), 1);
}

#[tokio::test]
async fn a_failed_start_removes_its_worktree_again() {
    let f = fixture().await;
    let key = f.open_question("Which database?").await;
    f.machine.fail_start.store(true, Ordering::SeqCst);
    assert_eq!(f.error_code(&key).await, "claude-missing");
    let removed = f.detached.removed.lock().unwrap().clone();
    assert_eq!(removed, [format!("{ROOT}-worktrees/research-ARC-Q0001")]);
    assert!(f.detached.folders.lock().unwrap().is_empty());
    assert_eq!(f.tracked(&key).await, None);
}

#[tokio::test]
async fn two_starts_of_one_question_make_one_run() {
    let f = fixture().await;
    let key = f.open_question("Which database?").await;
    let gate = Arc::new(Notify::new());
    *f.machine.hold_start.lock().unwrap() = Some(gate.clone());
    let first = {
        let service = f.dispatcher.service.clone();
        let key = key.clone();
        tokio::spawn(async move { service.start_research(&key).await })
    };
    f.machine.start_entered.notified().await;
    let second = {
        let service = f.dispatcher.service.clone();
        let key = key.clone();
        tokio::spawn(async move { service.start_research(&key).await })
    };
    tokio::task::yield_now().await;
    gate.notify_one();
    let first = first.await.unwrap();
    let second = second.await.unwrap();
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(second.unwrap_err().code(), "research-running");
    assert_eq!(f.research_runs(&key).await.len(), 1);
    assert_eq!(f.detached.created.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_stored_research_settles_the_run_and_removes_the_worktree() {
    let f = fixture().await;
    let key = f.open_question("Which database?").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    f.submit_research(&key, AGENT_Q1, false).await;
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(
        f.outcome(run).await,
        Some(DispatchOutcome::Research),
        "{report:?}"
    );
    assert!(f.detached.folders.lock().unwrap().is_empty());
    let detail = f.questions.get(&key).await.unwrap();
    assert_eq!(detail.research.len(), 1);
    assert_eq!(detail.research[0].options.len(), 2);
    assert!(detail.comments.is_empty());
}

#[tokio::test]
async fn a_run_that_leaves_no_research_comments_the_question_once() {
    let f = fixture().await;
    let key = f.open_question("Which database?").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    // a research of someone else in the meantime is not the agent's
    f.submit_research(&key, "someone-else", false).await;
    let abort = abort_of(AbortCategory::Timeout, TIMEOUT_REASON);
    let run = f
        .end_run(&key, RunOutcome::TimedOut, None, Some(abort))
        .await;
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Other));
    let detail = f.questions.get(&key).await.unwrap();
    assert_eq!(detail.comments.len(), 1);
    let comment = detail.comments[0].comment.record();
    assert_eq!(comment.system_marker, Some(SystemMarker::ResearchEmpty));
    assert_eq!(comment.run, Some(run));
    assert_eq!(detail.comments[0].author_kind, ActorKind::Dispatcher);
    let body = comment.body.as_str();
    assert!(
        body.starts_with("[dispatch] research-empty: time limit of 90 min reached, run stopped."),
        "{body}"
    );
    let record = detail.view.row.question.record();
    assert_eq!(record.state, nullradix_domain::QuestionState::Open);
    assert!(f.detached.folders.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_usage_limit_in_a_research_pauses_the_dispatcher_and_leaves_the_question_to_start_again()
{
    let f = fixture().await;
    let key = f.open_question("Which database?").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::PauseLimit));
    assert_eq!(
        f.paused_until().await.map(Timestamp::as_millis),
        Some(START + 60 * MINUTE)
    );
    let detail = f.questions.get(&key).await.unwrap();
    assert_eq!(detail.comments.len(), 1);
    let comment = detail.comments[0].comment.record();
    assert_eq!(comment.system_marker, Some(SystemMarker::ResearchEmpty));
    let body = comment.body.as_str();
    assert!(
        body.starts_with("[dispatch] research-empty: usage limit reached, research not stored."),
        "{body}"
    );
    assert!(
        body.contains("Start the research again afterwards."),
        "{body}"
    );
    assert_eq!(f.notice_kinds(), [NoticeKind::Paused]);
    assert!(f.detached.folders.lock().unwrap().is_empty());
    // the pause starts nothing new
    assert_eq!(f.research_runs(&key).await.len(), 1);
}

#[tokio::test]
async fn missing_claude_in_a_research_pauses_the_dispatcher() {
    let f = fixture().await;
    let key = f.open_question("Which database?").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    let missing = abort_of(
        AbortCategory::StartFailed,
        "claude could not be started: not found",
    );
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(127), Some(missing))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.outcome(run).await,
        Some(DispatchOutcome::PauseClaudeMissing)
    );
    assert_eq!(
        f.paused_until().await.map(Timestamp::as_millis),
        Some(START + 60 * MINUTE)
    );
    let detail = f.questions.get(&key).await.unwrap();
    assert_eq!(detail.comments.len(), 1);
    let body = detail.comments[0].comment.record().body.as_str();
    assert!(
        body.contains("Claude Code was not found (command \"claude\")"),
        "{body}"
    );
    assert_eq!(f.notice_kinds(), [NoticeKind::Paused]);
}

#[tokio::test]
async fn a_research_run_that_never_spawned_pauses_nothing_and_leaves_no_comment() {
    let f = fixture().await;
    let key = f.open_question("Which database?").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    let failed = abort_of(AbortCategory::StartFailed, "no such directory");
    let run = f
        .end_run(&key, RunOutcome::Failed, None, Some(failed))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::StartFailed));
    assert_eq!(f.paused_until().await, None);
    assert!(f.questions.get(&key).await.unwrap().comments.is_empty());
    assert!(f.notice_kinds().is_empty());
}

#[tokio::test]
async fn a_worktree_that_stays_is_removed_by_a_later_pass_but_not_while_its_run_lives() {
    let f = fixture().await;
    let key = f.open_question("Which database?").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    let folder = format!("{ROOT}-worktrees/research-ARC-Q0001");
    // the run is alive: the folder is not an orphan
    f.dispatcher.pass.run().await;
    assert!(f.detached.folders.lock().unwrap().contains(&folder));
    f.detached.keep.store(true, Ordering::SeqCst);
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Other));
    assert!(f.detached.folders.lock().unwrap().contains(&folder));
    f.detached.keep.store(false, Ordering::SeqCst);
    f.dispatcher.pass.run().await;
    assert!(f.detached.folders.lock().unwrap().is_empty());
    // a new research of the question may start again
    assert!(f.dispatcher.service.start_research(&key).await.is_ok());
}

impl Fixture {
    async fn auto_research(&self, max_per_day: i64, wip: i64) {
        self.configure(|config| {
            config.research.auto = true;
            config.research.max_per_day = max_per_day;
            config.research.wip = wip;
        })
        .await;
    }
}

#[tokio::test]
async fn the_automation_takes_up_only_questions_that_came_after_it_was_switched_on() {
    let f = fixture().await;
    let old = f.open_question("Old").await;
    f.advance(1);
    f.auto_research(5, 5).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.research.is_empty(), "{report:?}");
    f.advance(1);
    let fresh = f.open_question("Fresh").await;
    // the dispatcher is off: the automation does not need the switch
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [fresh.clone()], "{report:?}");
    assert!(f.research_runs(&old).await.is_empty());
    let tracked = f.tracked(&fresh).await.unwrap();
    assert_eq!(tracked.count, 1);
    assert!(tracked.auto_at.is_some());
    // already under way or done: no second start
    assert!(f.dispatcher.pass.run().await.research.is_empty());
    f.end_run(&fresh, RunOutcome::Succeeded, Some(0), None)
        .await;
    f.dispatcher.pass.run().await;
    assert!(f.dispatcher.pass.run().await.research.is_empty());
    assert_eq!(f.research_runs(&fresh).await.len(), 1);
    // switched off and on again: the clock starts anew
    f.configure(|config| config.research.auto = false).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    f.auto_research(5, 5).await;
    f.dispatcher.pass.run().await;
    assert!(f.research_runs(&old).await.is_empty());
}

#[tokio::test]
async fn the_automation_keeps_to_its_places_and_to_the_starts_of_a_day() {
    let f = fixture().await;
    f.advance(1);
    f.auto_research(2, 1).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let first = f.open_question("First").await;
    f.advance(1);
    let second = f.open_question("Second").await;
    f.advance(1);
    let third = f.open_question("Third").await;
    // one place: the oldest goes first
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [first.clone()], "{report:?}");
    assert!(f.dispatcher.pass.run().await.research.is_empty());
    f.end_run(&first, RunOutcome::Succeeded, Some(0), None)
        .await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [second.clone()], "{report:?}");
    f.end_run(&second, RunOutcome::Succeeded, Some(0), None)
        .await;
    // two starts today are the cap
    assert!(f.dispatcher.pass.run().await.research.is_empty());
    assert!(f.research_runs(&third).await.is_empty());
    f.advance(24 * 60);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [third], "{report:?}");
}

#[tokio::test]
async fn a_change_of_the_clock_inside_a_day_does_not_reset_the_starts_of_the_day() {
    let f = fixture().await;
    f.advance(1);
    f.auto_research(2, 1).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let first = f.open_question("First").await;
    f.advance(1);
    let second = f.open_question("Second").await;
    f.advance(1);
    let third = f.open_question("Third").await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [first.clone()], "{report:?}");
    f.end_run(&first, RunOutcome::Succeeded, Some(0), None)
        .await;
    // daylight saving moves the local clock by an hour, still the same calendar day
    f.clock.1.store(60, Ordering::SeqCst);
    f.advance(1);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [second.clone()], "{report:?}");
    f.end_run(&second, RunOutcome::Succeeded, Some(0), None)
        .await;
    assert!(f.dispatcher.pass.run().await.research.is_empty());
    assert!(f.research_runs(&third).await.is_empty());
}

#[tokio::test]
async fn a_manual_research_keeps_a_question_out_of_the_automation() {
    let f = fixture().await;
    f.advance(1);
    f.auto_research(5, 5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let key = f.open_question("By hand").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert!(f.dispatcher.pass.run().await.research.is_empty());
    assert_eq!(f.research_runs(&key).await.len(), 1);
}

#[tokio::test]
async fn the_automation_stands_down_while_paused_or_outside_the_window() {
    let f = fixture().await;
    f.advance(1);
    f.auto_research(5, 5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let key = f.open_question("Later").await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(15))
        .await
        .unwrap();
    assert!(f.dispatcher.pass.run().await.research.is_empty());
    f.dispatcher.service.resume().await.unwrap();
    f.configure(|config| {
        config.window = Some(nullradix_domain::TimeWindow {
            from: String::from("13:00"),
            to: String::from("14:00"),
        });
    })
    .await;
    assert!(f.dispatcher.pass.run().await.research.is_empty());
    f.configure(|config| config.window = None).await;
    assert_eq!(f.dispatcher.pass.run().await.research, [key]);
}

#[tokio::test]
async fn a_repository_fault_pauses_the_automation_for_thirty_minutes() {
    let f = fixture().await;
    f.advance(1);
    f.auto_research(5, 5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let key = f.open_question("Broken").await;
    f.detached.fail_create.store(true, Ordering::SeqCst);
    let report = f.dispatcher.pass.run().await;
    assert!(report.research.is_empty());
    assert_eq!(report.errors.len(), 1, "{report:?}");
    assert!(report.errors[0].contains("git is broken"), "{report:?}");
    // within the pause nothing is tried; nothing is reported again
    f.detached.fail_create.store(false, Ordering::SeqCst);
    f.advance(29);
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.research.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    f.advance(2);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [key], "{report:?}");
}

#[tokio::test]
async fn the_overview_counts_the_automatic_researches_of_the_day_and_a_pause_until_it_ends() {
    let f = fixture().await;
    f.advance(1);
    f.auto_research(5, 5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let key = f.open_question("Broken").await;
    f.detached.fail_create.store(true, Ordering::SeqCst);
    f.dispatcher.pass.run().await;
    let research = f.dispatcher.service.overview(None).await.unwrap().research;
    let now = nullradix_app::Clock::now(f.clock.as_ref());
    assert!(
        research
            .automation
            .retry_at
            .is_some_and(|until| until > now),
        "{research:?}"
    );
    f.detached.fail_create.store(false, Ordering::SeqCst);
    f.advance(31);
    // the stored pause stays until the next pass; once over it is not shown
    let research = f.dispatcher.service.overview(None).await.unwrap().research;
    assert_eq!(research.automation.retry_at, None);
    assert_eq!(f.dispatcher.pass.run().await.research, [key]);
    let research = f.dispatcher.service.overview(None).await.unwrap().research;
    assert_eq!(
        (
            research.active,
            research.automation.today,
            research.max_per_day,
            research.auto
        ),
        (1, 1, 5, true)
    );
}

#[tokio::test]
async fn projects_without_a_repository_are_never_candidates() {
    let f = fixture().await;
    f.advance(1);
    f.auto_research(5, 5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    f.other_project_question().await;
    f.advance(1);
    let key = f.open_question("Fine").await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [key], "{report:?}");
    assert!(report.errors.is_empty(), "{report:?}");
}

impl Fixture {
    async fn autopilot_question(&self) -> (String, String) {
        self.configure(|config| config.autopilot.enabled = true)
            .await;
        let ticket = self.ready("Build", &["auto"]).await;
        self.ask_as_agent(&ticket).await;
        (ticket, String::from("ARC-Q0001"))
    }
}

#[tokio::test]
async fn a_finished_ticket_is_held_for_review_with_the_tests_of_its_run() {
    let f = fixture().await;
    f.review_on().await;
    let (key, run) = f.finished_with_tests().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Human Interaction: review before merge")
    );
    assert_eq!(record.assignee, None);
    let comments = f.comments.list(&key).await.unwrap();
    let held: Vec<_> = comments
        .iter()
        .filter(|line| line.comment.record().system_marker == Some(SystemMarker::Review))
        .collect();
    assert_eq!(held.len(), 1);
    assert_eq!(
        held[0].comment.body(),
        "[dispatch] review: waiting for approval - 2 files changed (+8/-1), tests: 1 green, 1 red.\nAccept it or return it to the agent in the review panel."
    );
    assert_eq!(held[0].comment.record().run, Some(run));
    assert_eq!(held[0].author_kind, ActorKind::Dispatcher);
    let notices = f.notices.0.lock().unwrap().clone();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].kind, NoticeKind::Review);
    assert_eq!(notices[0].ticket_key(), Some(key.as_str()));
    assert_eq!(
        notices[0].text,
        "waiting for approval - 2 files changed (+8/-1)"
    );
    let view = f.reviews.view(&key).await.unwrap();
    assert!(view.available, "{view:?}");
    assert_eq!(view.state, Some(nullradix_domain::ReviewState::Pending));
    assert_eq!(view.run, Some(run));
    assert_eq!(view.target.as_deref(), Some("main"));
    assert_eq!(view.files.len(), 2);
    assert_eq!(view.tests.len(), 2);
    assert_eq!(view.tests[0].command, "npx vitest run");
    assert_eq!(view.tests[0].ok, Some(true));
    assert_eq!(view.tests[1].ok, Some(false));
    assert_eq!(view.tests[1].output, "1 error");
    assert_eq!(view.tests_at, Some(Timestamp::from_millis(START)));
    // a second pass adds nothing
    let comments = f.comment_count(&key).await;
    let version = f.run_of(run).await.version();
    f.dispatcher.pass.run().await;
    assert_eq!(f.comment_count(&key).await, comments);
    assert_eq!(f.run_of(run).await.version(), version);
    assert_eq!(f.notices.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_review_reads_the_branch_in_the_checkout_of_the_ticket_repository() {
    let f = fixture().await;
    f.review_on().await;
    let (key, _) = f.finished_with_tests().await;
    f.dispatcher.pass.run().await;
    f.reviews.view(&key).await.unwrap();
    let asked = f.machine.asked.lock().unwrap().clone();
    assert!(!asked.is_empty());
    assert!(asked.iter().all(|request| request.root == ROOT));
    assert!(
        asked
            .iter()
            .all(|request| request.branch.starts_with("ticket/ARC-0001"))
    );
}

#[tokio::test]
async fn without_the_review_setting_or_under_autopilot_a_finished_ticket_stays_done() {
    let f = fixture().await;
    f.review_on().await;
    f.configure(|config| config.review_before_merge = false)
        .await;
    let (key, run) = f.finished_with_tests().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Done));
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 0);

    let g = fixture().await;
    g.review_on().await;
    g.configure(|config| config.autopilot.enabled = true).await;
    let (key, run) = g.finished_with_tests().await;
    g.dispatcher.pass.run().await;
    assert_eq!(g.outcome(run).await, Some(DispatchOutcome::Done));
    assert_eq!(g.record(&key).await.status, TicketStatus::Done);
    assert_eq!(g.markers(&key, SystemMarker::Review).await, 0);
}

#[tokio::test]
async fn a_pass_that_stopped_after_the_review_was_written_finishes_the_hold_once() {
    let f = fixture().await;
    f.review_on().await;
    let (key, run) = f.finished_with_tests().await;
    f.earlier_review(&key, run, START - 1).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 1);
    // the review the first pass wrote stays as it was
    let view = f.reviews.view(&key).await.unwrap();
    assert_eq!(view.tests_at, Some(Timestamp::from_millis(START - 1)));
    assert!(view.tests.is_empty());
}

#[tokio::test]
async fn a_held_run_with_its_comment_is_not_blocked_again_after_a_person_accepted() {
    let f = fixture().await;
    f.review_on().await;
    let (key, run) = f.finished_with_tests().await;
    f.earlier_review(&key, run, START - 1).await;
    let ticket = f.record(&key).await;
    f.comments
        .add_system(
            &ticket.key,
            "[dispatch] review: waiting for approval",
            Some(SystemMarker::Review),
            Some(run),
            &f.person,
        )
        .await
        .unwrap();
    // the ticket is done: a person accepted it before the pass settled the run
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 1);
}
impl Fixture {
    /// A ticket whose first pass was lost after blocking it, with the comment as given.
    async fn lost_after_blocking(&self, commented: bool) -> (String, Id<Run>) {
        let key = self.start_tickets(1).await.remove(0);
        let run = self.run_id(&key).await;
        self.agent_changes(
            &key,
            "blocked",
            Some("Human Interaction: review before merge"),
        )
        .await;
        let version = self.record(&key).await.version;
        let patch = TicketPatch {
            assignee: Some(None),
            ..TicketPatch::default()
        };
        self.tickets
            .update(&key, &patch, &self.person, version, FORCE)
            .await
            .unwrap();
        self.earlier_review(&key, run, START).await;
        if commented {
            let ticket = self.record(&key).await;
            self.comments
                .add_system(
                    &ticket.key,
                    "[dispatch] review: waiting for approval",
                    Some(SystemMarker::Review),
                    Some(run),
                    &self.person,
                )
                .await
                .unwrap();
        }
        self.finish_run(&key).await;
        (key, run)
    }
}

#[tokio::test]
async fn a_pass_that_stopped_after_commenting_the_hold_settles_the_run_as_held() {
    let f = fixture().await;
    f.review_on().await;
    let (key, run) = f.lost_after_blocking(true).await;
    let comments = f.comment_count(&key).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    assert_eq!(f.comment_count(&key).await, comments);
}

#[tokio::test]
async fn a_pass_that_stopped_after_blocking_the_ticket_posts_the_missing_comment() {
    let f = fixture().await;
    f.review_on().await;
    let (key, run) = f.lost_after_blocking(false).await;
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 0);
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 1);
    // a second pass adds nothing
    f.dispatcher.pass.run().await;
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 1);
}

#[tokio::test]
async fn a_ticket_a_person_accepted_after_a_lost_pass_is_never_blocked_again() {
    let f = fixture().await;
    f.review_on().await;
    let (key, run) = f.lost_after_blocking(false).await;
    // the lost pass blocked the ticket and noted it, but never commented
    nullradix_app::review::ReviewRepository::mark_blocked(
        f.store.as_ref(),
        run,
        Timestamp::from_millis(START),
    )
    .await
    .unwrap();
    // a person accepts the ticket meanwhile
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(TicketStatus::Done.as_str().to_owned()),
        blocked_reason: Some(None),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    // the history is complete, once
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 1);
    assert_eq!(f.notices.0.lock().unwrap().len(), 1);
    f.dispatcher.pass.run().await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 1);
    assert_eq!(f.notices.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_person_changing_the_ticket_while_it_is_held_does_not_stop_the_hold() {
    let f = fixture().await;
    f.review_on().await;
    let (key, run) = f.finished_with_tests().await;
    // reads: the settle, the check for the comment, then the first try to block the ticket
    *f.hook.rename_on_get.lock().unwrap() = Some((key.clone(), 3));
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(record.title.as_str(), "Renamed");
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 1);
}

#[tokio::test]
async fn a_later_run_of_the_worktree_replaces_the_review_that_still_waits() {
    let f = fixture().await;
    f.review_on().await;
    let (key, run) = f.finished_with_tests().await;
    f.dispatcher.pass.run().await;
    let ticket = f.record(&key).await;
    let entry =
        nullradix_app::worktrees::WorktreeRepository::of_ticket(f.store.as_ref(), ticket.id)
            .await
            .unwrap()
            .unwrap();
    let later = nullradix_domain::Review::pending(
        Id::from_uuid(uuid::Uuid::now_v7()),
        entry.worktree.id(),
        None,
        String::from("ticket/later"),
        Timestamp::from_millis(START + 5),
    );
    nullradix_app::review::ReviewRepository::hold(f.store.as_ref(), &later, &[])
        .await
        .unwrap();
    let latest =
        nullradix_app::review::ReviewRepository::latest(f.store.as_ref(), entry.worktree.id())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(latest.review.id(), later.id());
    assert!(latest.tests.is_empty());
    // the replaced review is gone; its run has none
    assert!(
        !nullradix_app::review::ReviewRepository::held(f.store.as_ref(), run)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn the_review_view_says_why_the_changes_cannot_be_shown() {
    let f = fixture().await;
    f.review_on().await;
    let idle = f.ready("Not started", &[]).await;
    let view = f.reviews.view(&idle).await.unwrap();
    assert!(!view.available);
    assert_eq!(view.reason.as_deref(), Some("the ticket has no branch"));
    let error = f.reviews.patch(&idle, "src/a.ts").await.unwrap_err();
    assert_eq!(error.code(), "review-not-available");
    let error = f.reviews.file(&idle, "src/a.ts").await.unwrap_err();
    assert_eq!(error.code(), "review-not-available");
    let missing = f.reviews.view("ARC-0099").await.unwrap_err();
    assert_eq!(missing.code(), "ticket-not-found");

    let (key, _) = f.finished_with_tests().await;
    f.dispatcher.pass.run().await;
    *f.machine.changes.lock().unwrap() = None;
    let view = f.reviews.view(&key).await.unwrap();
    assert!(!view.available);
    assert!(
        view.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("cannot be computed"))
    );
    // the tests stay visible while git cannot say what changed
    assert_eq!(view.tests.len(), 2);
    assert_eq!(
        f.reviews.patch(&key, "src/a.ts").await.unwrap_err().code(),
        "review-file-unknown"
    );
}

#[tokio::test]
async fn paths_that_leave_the_repository_never_reach_the_runner() {
    let f = fixture().await;
    f.review_on().await;
    let (key, _) = f.finished_with_tests().await;
    f.dispatcher.pass.run().await;
    f.machine.files.lock().unwrap().insert(
        String::from("../secret"),
        BranchFile {
            size: 1,
            binary: false,
            text: Some(String::from("x")),
            truncated: false,
        },
    );
    for path in ["../secret", "/etc/passwd", "a//b", ""] {
        assert_eq!(
            f.reviews.file(&key, path).await.unwrap_err().code(),
            "review-file-unknown",
            "{path:?}"
        );
        assert_eq!(
            f.reviews.patch(&key, path).await.unwrap_err().code(),
            "review-file-unknown",
            "{path:?}"
        );
    }
}

#[tokio::test]
async fn the_patch_and_the_file_of_a_held_ticket_come_from_the_runner() {
    let f = fixture().await;
    f.review_on().await;
    let (key, _) = f.finished_with_tests().await;
    f.dispatcher.pass.run().await;
    f.machine.patches.lock().unwrap().insert(
        String::from("src/a.ts"),
        FilePatch {
            patch: String::from("@@ -1 +1 @@\n-a\n+b\n"),
            truncated: false,
        },
    );
    f.machine.files.lock().unwrap().insert(
        String::from("src/a.ts"),
        BranchFile {
            size: 2,
            binary: false,
            text: Some(String::from("b\n")),
            truncated: false,
        },
    );
    let patch = f.reviews.patch(&key, "src/a.ts").await.unwrap();
    assert!(patch.patch.contains("+b"));
    let file = f.reviews.file(&key, "src/a.ts").await.unwrap();
    assert_eq!(file.text.as_deref(), Some("b\n"));
}

#[tokio::test]
async fn an_autopilot_question_is_researched_first_and_answered_with_the_recommendation() {
    let f = fixture().await;
    let (ticket, key) = f.autopilot_question().await;
    // neither the switch of the research automation nor the daily cap are needed
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [key.clone()], "{report:?}");
    f.submit_research(&key, AGENT_Q1, true).await;
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    let detail = f.questions.get(&key).await.unwrap();
    let record = detail.view.row.question.record();
    assert_eq!(record.state, nullradix_domain::QuestionState::Answered);
    let decision = record.decision.as_ref().unwrap();
    assert!(decision.by_autopilot());
    assert_eq!(
        decision.reason.as_deref(),
        Some("Autopilot: recommendation of the research adopted")
    );
    let notes = f
        .comments
        .list(&ticket)
        .await
        .unwrap()
        .iter()
        .filter(|line| line.comment.body().starts_with("Autopilot: question"))
        .count();
    assert_eq!(notes, 1);
}

#[tokio::test]
async fn without_a_recommendation_the_autopilot_tries_larger_and_then_blocks_the_ticket() {
    let f = fixture().await;
    let (ticket, key) = f.autopilot_question().await;
    f.advance(1);
    f.dispatcher.pass.run().await;
    let first = f.research_runs(&key).await.remove(0);
    f.submit_research(&key, AGENT_Q1, false).await;
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    // the pass settling the first research starts the second on a higher profile
    f.advance(1);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.research, [key.clone()], "{report:?}");
    let runs = f.research_runs(&key).await;
    assert_eq!(runs.len(), 2);
    let second = runs.iter().find(|run| run.id() != first.id()).unwrap();
    let low = f.profile_of(first.id()).await.name;
    let high = f.profile_of(second.id()).await.name;
    assert_ne!(low, high);
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    let record = f.record(&ticket).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Autopilot: no recommendation for ARC-Q0001")
    );
    // no third research
    f.advance(1);
    assert!(f.dispatcher.pass.run().await.research.is_empty());
    assert_eq!(f.research_runs(&key).await.len(), 2);
}

impl Fixture {
    async fn autopilot_tries(&self, key: &str) -> u32 {
        use nullradix_app::dispatch::tracking::{AutoRunRepository, TrackKind};
        let detail = self.questions.get(key).await.unwrap();
        let id = detail.view.row.question.record().id.as_uuid();
        AutoRunRepository::get(self.store.as_ref(), TrackKind::AutopilotResearch, id)
            .await
            .unwrap()
            .map_or(0, |row| row.count)
    }

    /// A ticket held for its review after one pass.
    async fn held_for_review(&self) -> String {
        self.review_on().await;
        let (key, _) = self.finished_with_tests().await;
        let report = self.dispatcher.pass.run().await;
        assert!(report.errors.is_empty(), "{report:?}");
        assert_eq!(self.record(&key).await.status, TicketStatus::Blocked);
        key
    }

    async fn review_state(&self, key: &str) -> Option<nullradix_domain::ReviewState> {
        nullradix_app::review::ReviewRepository::state_of(self.store.as_ref(), key)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_limit_in_an_autopilot_research_counts_no_try_and_blocks_nothing() {
    let f = fixture().await;
    let (ticket, key) = f.autopilot_question().await;
    f.advance(1);
    f.dispatcher.pass.run().await;
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::PauseLimit));
    assert_eq!(f.autopilot_tries(&key).await, 0);
    assert_ne!(f.record(&ticket).await.status, TicketStatus::Blocked);
}

#[tokio::test]
async fn an_autopilot_research_is_counted_once_however_often_it_is_settled() {
    let f = fixture().await;
    let (_, key) = f.autopilot_question().await;
    f.advance(1);
    f.dispatcher.pass.run().await;
    f.submit_research(&key, AGENT_Q1, false).await;
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.autopilot_tries(&key).await, 1);
    // a pass having lost its work after the count settles the same run again
    let run = f.research_runs(&key).await.remove(0);
    let config = f.config.get().await.unwrap().config;
    let pauses = nullradix_app::dispatch::pause::NoPauseHook;
    f.dispatcher
        .research
        .settle(&run, &config, &pauses)
        .await
        .unwrap();
    assert_eq!(f.autopilot_tries(&key).await, 1);
}

#[tokio::test]
async fn an_autopilot_that_gives_up_tells_the_person_it_is_stuck() {
    let f = fixture().await;
    let (ticket, key) = f.autopilot_question().await;
    for _ in 0..2 {
        f.advance(1);
        f.dispatcher.pass.run().await;
        f.submit_research(&key, AGENT_Q1, false).await;
        f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
        f.advance(1);
        f.dispatcher.pass.run().await;
    }
    assert_eq!(f.record(&ticket).await.status, TicketStatus::Blocked);
    assert!(f.notice_kinds().contains(&NoticeKind::Stuck));
}

#[tokio::test]
async fn questions_of_people_are_not_autopilot_questions() {
    let f = fixture().await;
    f.configure(|config| config.autopilot.enabled = true).await;
    let ticket = f.ready("Build", &["auto"]).await;
    let input = NewQuestion {
        title: String::from("Asked by a person"),
        tickets: vec![ticket],
        ..NewQuestion::default()
    };
    f.questions
        .create(
            f.board.project(),
            &input,
            Author::default(),
            false,
            &f.person,
        )
        .await
        .unwrap();
    assert!(f.dispatcher.pass.run().await.research.is_empty());
}

#[tokio::test]
async fn accepting_a_held_ticket_decides_its_review_and_a_repeat_changes_nothing() {
    use nullradix_domain::ReviewState;
    let f = fixture().await;
    let key = f.held_for_review().await;
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Pending));
    let view = f
        .dispatcher
        .decisions
        .accept(&key, &f.person, None, true)
        .await
        .unwrap();
    assert_eq!(view.ticket.record().status, TicketStatus::Done);
    assert_eq!(view.ticket.record().blocked_reason, None);
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Approved));
    // a stale version after the accept is no reason to fail: the review is decided
    let again = f
        .dispatcher
        .decisions
        .accept(&key, &f.person, Some(Version::INITIAL), true)
        .await
        .unwrap();
    assert_eq!(again.ticket.record().version, view.ticket.record().version);
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Approved));
    // a return after the accept finds nothing to return
    let error = f
        .dispatcher
        .decisions
        .return_to_agent(&key, "more", &f.person, None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "return-not-possible");
}

#[tokio::test]
async fn an_accept_of_a_done_ticket_with_a_lost_decision_decides_it_now() {
    use nullradix_domain::ReviewState;
    let f = fixture().await;
    let key = f.held_for_review().await;
    // the ticket was accepted but the decision never reached the review
    f.worktrees
        .accept(&key, &f.person, None, true)
        .await
        .unwrap();
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Pending));
    f.dispatcher
        .decisions
        .accept(&key, &f.person, None, true)
        .await
        .unwrap();
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Approved));
}

#[tokio::test]
async fn an_accept_of_a_ticket_that_waits_for_nothing_is_refused() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    let error = f
        .dispatcher
        .decisions
        .accept(&key, &f.person, None, true)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "accept-not-possible");
}

#[tokio::test]
async fn returning_a_held_ticket_notes_it_and_the_next_run_gets_the_feedback() {
    use nullradix_domain::ReviewState;
    let f = fixture().await;
    let key = f.held_for_review().await;
    let view = f
        .dispatcher
        .decisions
        .return_to_agent(&key, "  Please test\nthe error case.  ", &f.person, None)
        .await
        .unwrap();
    let record = view.ticket.record();
    assert_eq!(record.status, TicketStatus::Planned);
    assert_eq!(
        (record.blocked_reason.clone(), record.assignee.clone()),
        (None, None)
    );
    assert!(record.branch.is_some() && record.worktree.is_some());
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Returned));
    let comments = f.comments.list(&key).await.unwrap();
    let noted: Vec<_> = comments
        .iter()
        .filter(|line| line.comment.record().system_marker == Some(SystemMarker::ReviewReturned))
        .collect();
    assert_eq!(noted.len(), 1);
    assert_eq!(
        noted[0].comment.body(),
        "[dispatch] review-returned (by anna): Please test\nthe error case."
    );
    assert_eq!(noted[0].author_kind, ActorKind::Dispatcher);
    // a repeat with the same feedback changes nothing, other words are refused
    let again = f
        .dispatcher
        .decisions
        .return_to_agent(&key, "Please test\nthe error case.", &f.person, None)
        .await
        .unwrap();
    assert_eq!(again.ticket.record().version, record.version);
    let other = f
        .dispatcher
        .decisions
        .return_to_agent(&key, "other words", &f.person, None)
        .await
        .unwrap_err();
    assert_eq!(other.code(), "return-not-possible");
    let stale = f
        .dispatcher
        .decisions
        .return_to_agent(
            &key,
            "Please test\nthe error case.",
            &f.person,
            Some(Version::INITIAL),
        )
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    assert_eq!(f.markers(&key, SystemMarker::ReviewReturned).await, 1);
    // the next pass starts the agent again with the feedback in its instruction
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let spec = f.machine.specs.lock().unwrap().last().cloned().unwrap();
    let prompt = spec.stdin.unwrap();
    assert!(
        prompt.contains("- Please test\n  the error case."),
        "{prompt}"
    );
    assert!(!prompt.contains("other words"));
    // once the agent started, the feedback is spent
    let spent = f.prompts.work_prompt(&key, "ticket/x").await.unwrap();
    assert!(!spent.contains("Please test"), "{spent}");
}

impl Fixture {
    /// Ticket `guest` works in the worktree of ticket `host` from now on.
    async fn share_worktree(&self, host: &str, guest: &str) {
        use nullradix_app::worktrees::WorktreeRepository;
        let host = self.record(host).await;
        let guest = self.record(guest).await;
        let entry = WorktreeRepository::of_ticket(self.store.as_ref(), host.id)
            .await
            .unwrap()
            .unwrap();
        let mut write = nullradix_app::tickets::TicketRepository::begin(self.store.as_ref())
            .await
            .unwrap();
        let now = Timestamp::from_millis(START);
        write.release_link(guest.id, now).await.unwrap();
        write
            .join_worktree(entry.worktree.id(), guest.id, now)
            .await
            .unwrap();
        write.commit().await.unwrap();
    }

    /// The agent of the ticket finishes; the next pass holds it for review.
    async fn finish_for_review(&self, key: &str) {
        self.git_says(vec![changed("src/a.ts", "M", 1, 1)]);
        self.agent_changes(key, "done", None).await;
        self.finish_run(key).await;
        let report = self.dispatcher.pass.run().await;
        assert!(report.errors.is_empty(), "{report:?}");
    }
}

#[tokio::test]
async fn a_ticket_blocked_for_something_else_leaves_the_review_of_a_worktree_mate_alone() {
    use nullradix_domain::ReviewState;
    let f = fixture().await;
    f.review_on().await;
    let keys = f.start_tickets(2).await;
    f.share_worktree(&keys[0], &keys[1]).await;
    f.finish_for_review(&keys[1]).await;
    assert_eq!(f.review_state(&keys[1]).await, Some(ReviewState::Pending));
    f.agent_changes(&keys[0], "blocked", Some("Human Interaction: look at it"))
        .await;
    let view = f
        .dispatcher
        .decisions
        .accept(&keys[0], &f.person, None, true)
        .await
        .unwrap();
    assert_eq!(view.ticket.record().status, TicketStatus::Done);
    assert_eq!(f.review_state(&keys[0]).await, None);
    assert_eq!(f.review_state(&keys[1]).await, Some(ReviewState::Pending));
}

#[tokio::test]
async fn a_repeated_accept_leaves_the_new_review_of_a_worktree_mate_alone() {
    use nullradix_domain::ReviewState;
    let f = fixture().await;
    f.review_on().await;
    let keys = f.start_tickets(2).await;
    f.share_worktree(&keys[0], &keys[1]).await;
    f.finish_for_review(&keys[0]).await;
    f.dispatcher
        .decisions
        .accept(&keys[0], &f.person, None, true)
        .await
        .unwrap();
    assert_eq!(f.review_state(&keys[0]).await, Some(ReviewState::Approved));
    f.finish_for_review(&keys[1]).await;
    assert_eq!(f.review_state(&keys[1]).await, Some(ReviewState::Pending));
    f.dispatcher
        .decisions
        .accept(&keys[0], &f.person, None, true)
        .await
        .unwrap();
    assert_eq!(f.review_state(&keys[0]).await, Some(ReviewState::Approved));
    assert_eq!(f.review_state(&keys[1]).await, Some(ReviewState::Pending));
}

struct FlakyHook {
    calls: std::sync::atomic::AtomicUsize,
    fail: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl nullradix_app::dispatch::review_decide::AcceptHook for FlakyHook {
    async fn accepted(&self, _ticket: &nullradix_domain::TicketRecord) -> Result<(), AppError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.swap(false, Ordering::SeqCst) {
            return Err(AppError::conflict("hook-failed", "the merge failed"));
        }
        Ok(())
    }
}

#[tokio::test]
async fn an_accept_retries_the_hook_that_failed_after_the_decision() {
    use nullradix_app::dispatch::review_decide::{DecisionParts, ReviewDecisions};
    use nullradix_domain::ReviewState;
    let f = fixture().await;
    let key = f.held_for_review().await;
    let hook = Arc::new(FlakyHook {
        calls: std::sync::atomic::AtomicUsize::new(0),
        fail: std::sync::atomic::AtomicBool::new(true),
    });
    let decisions = ReviewDecisions::new(DecisionParts {
        pass: f.dispatcher.pass.clone(),
        tickets: f.tickets.clone(),
        comments: f.comments.clone(),
        worktrees: f.worktrees.clone(),
        reviews: f.reviews.clone(),
        runs: f.runs.clone(),
        starter: f.dispatcher.starter.clone(),
    })
    .with_hook(hook.clone());
    let error = decisions
        .accept(&key, &f.person, None, true)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "hook-failed");
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Approved));
    decisions.accept(&key, &f.person, None, true).await.unwrap();
    assert_eq!(hook.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_repeated_return_needs_the_same_feedback_since_the_last_start() {
    let f = fixture().await;
    let key = f.held_for_review().await;
    let decisions = &f.dispatcher.decisions;
    decisions
        .return_to_agent(&key, "Add a test", &f.person, None)
        .await
        .unwrap();
    // the agent starts and a person plans the ticket again
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    f.agent_changes(&key, "planned", None).await;
    let error = decisions
        .return_to_agent(&key, "Add a test", &f.person, None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "return-not-possible");
}

#[tokio::test]
async fn accepting_after_a_person_edited_the_blocked_reason_decides_its_own_review() {
    use nullradix_domain::ReviewState;
    let f = fixture().await;
    let key = f.held_for_review().await;
    f.agent_changes(
        &key,
        "blocked",
        Some("Human Interaction: look at this first"),
    )
    .await;
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Pending));
    let view = f
        .dispatcher
        .decisions
        .accept(&key, &f.person, None, true)
        .await
        .unwrap();
    assert_eq!(view.ticket.record().status, TicketStatus::Done);
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Approved));
}

#[tokio::test]
async fn a_repeated_return_decides_the_review_whose_decision_was_lost() {
    use nullradix_domain::ReviewState;
    let f = fixture().await;
    let key = f.held_for_review().await;
    let record = f.record(&key).await;
    let author = f.dispatcher.starter.actor().await.unwrap();
    // the ticket went back to planned with the comment, but the decision was lost
    f.comments
        .add_system(
            &record.key,
            &nullradix_domain::returned_comment("anna", "Add a test"),
            Some(SystemMarker::ReviewReturned),
            None,
            author,
        )
        .await
        .unwrap();
    f.agent_changes(&key, "planned", None).await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Pending));
    f.dispatcher
        .decisions
        .return_to_agent(&key, "Add a test", &f.person, None)
        .await
        .unwrap();
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Returned));
    assert_eq!(f.markers(&key, SystemMarker::ReviewReturned).await, 1);
}

#[tokio::test]
async fn a_return_that_failed_after_its_comment_notes_the_feedback_once() {
    let f = fixture().await;
    let key = f.held_for_review().await;
    let record = f.record(&key).await;
    let author = f.dispatcher.starter.actor().await.unwrap();
    // what a first try left behind before its move to planned failed
    f.comments
        .add_system(
            &record.key,
            &nullradix_domain::returned_comment("anna", "Add a test"),
            Some(SystemMarker::ReviewReturned),
            None,
            author,
        )
        .await
        .unwrap();
    let view = f
        .dispatcher
        .decisions
        .return_to_agent(&key, "Add a test", &f.person, None)
        .await
        .unwrap();
    assert_eq!(view.ticket.record().status, TicketStatus::Planned);
    assert_eq!(f.markers(&key, SystemMarker::ReviewReturned).await, 1);
}

#[tokio::test]
async fn a_return_is_refused_without_feedback_over_the_cap_or_when_nothing_waits() {
    let f = fixture().await;
    let key = f.held_for_review().await;
    let decisions = &f.dispatcher.decisions;
    for (text, code) in [
        (String::from("  \n "), "feedback-empty"),
        ("x".repeat(10_001), "value-too-long"),
    ] {
        let error = decisions
            .return_to_agent(&key, &text, &f.person, None)
            .await
            .unwrap_err();
        assert_eq!(error.code(), code);
    }
    let stale = decisions
        .return_to_agent(&key, "x", &f.person, Some(Version::INITIAL))
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    assert_eq!(f.markers(&key, SystemMarker::ReviewReturned).await, 0);
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    let other = f.ready("Not held", &[]).await;
    let error = decisions
        .return_to_agent(&other, "x", &f.person, None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "return-not-possible");
    // exactly at the cap goes through
    decisions
        .return_to_agent(&key, &"x".repeat(10_000), &f.person, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_decision_waits_for_the_pass_that_is_under_way() {
    use nullradix_domain::ReviewState;
    let f = fixture().await;
    let key = f.held_for_review().await;
    f.configure(|config| config.wip = 3).await;
    f.ready("Second", &["auto"]).await;
    // the pass stops while it starts the second ticket
    let gate = Arc::new(Notify::new());
    *f.machine.hold_start.lock().unwrap() = Some(gate.clone());
    let pass = {
        let pass = f.dispatcher.pass.clone();
        tokio::spawn(async move { pass.run().await })
    };
    f.machine.start_entered.notified().await;
    let decisions = f.dispatcher.decisions.clone();
    let person = f.person.clone();
    let name = key.clone();
    let accept = tokio::spawn(async move { decisions.accept(&name, &person, None, true).await });
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert!(!accept.is_finished(), "the accept ran inside the pass");
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Pending));
    gate.notify_one();
    pass.await.unwrap();
    accept.await.unwrap().unwrap();
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_eq!(f.review_state(&key).await, Some(ReviewState::Approved));
}

impl Fixture {
    /// A ticket the agent finished and whose run ended, with no review in the way.
    async fn finished_ticket(&self) -> String {
        self.enable().await;
        let key = self.start_tickets(1).await.remove(0);
        self.agent_changes(&key, "done", None).await;
        self.finish_run(&key).await;
        key
    }

    async fn jobs_of(&self, key: &str) -> Vec<nullradix_app::dispatch::merge_jobs::StoredMergeJob> {
        let id = self.tickets.get(key).await.unwrap().view.ticket.id();
        self.dispatcher.merges.of_ticket(id).await.unwrap()
    }

    async fn bodies(&self, key: &str) -> Vec<String> {
        self.comments
            .list(key)
            .await
            .unwrap()
            .iter()
            .map(|line| line.comment.body().to_owned())
            .collect()
    }
}

const AGENT_P1: &str = "planner-ARC-0001";

impl Fixture {
    /// An Auto backlog ticket needing planning.
    async fn unplanned(&self, title: &str, priority: Option<&str>) -> String {
        self.unplanned_with(title, priority, &["auto"]).await
    }

    /// A backlog ticket needing planning, with these labels.
    async fn unplanned_with(&self, title: &str, priority: Option<&str>, labels: &[&str]) -> String {
        let input = NewTicket {
            title: title.to_owned(),
            priority: priority.map(str::to_owned),
            labels: labels.iter().map(|label| (*label).to_owned()).collect(),
            ..NewTicket::default()
        };
        self.tickets
            .create(
                self.board.project(),
                self.board.id(),
                &input,
                &self.person,
                FORCE,
            )
            .await
            .unwrap()
            .ticket
            .key()
            .to_string()
    }

    async fn plan_runs(&self, key: &str) -> Vec<Run> {
        let filter = RunFilter {
            subject_key: Some(key.to_owned()),
            kind: Some(nullradix_domain::RunKind::Plan),
            ..RunFilter::default()
        };
        nullradix_app::runs::RunRepository::find(self.store.as_ref(), &filter, 20)
            .await
            .unwrap()
    }

    async fn plan_error(&self, key: &str) -> &'static str {
        self.dispatcher
            .service
            .start_planning(key)
            .await
            .unwrap_err()
            .code()
    }

    /// The planning agent saves its plan with `plan import`.
    async fn write_plan(&self, key: &str, agent: &str) {
        let author = Author {
            by_person: false,
            name: Some(agent),
            session: Some("s-plan"),
        };
        let actor = self.comments.author(author, &self.person).await.unwrap();
        let input = nullradix_app::tickets::PlanInput {
            plan: Some(String::from("Do it in two steps.")),
            handbook: Some(String::from("cargo test")),
            ..nullradix_app::tickets::PlanInput::default()
        };
        let options = WriteOptions {
            from_agent: true,
            ..WriteOptions::default()
        };
        self.tickets
            .plan(key, &input, &actor, options)
            .await
            .unwrap();
    }

    async fn plan_tracked(&self, key: &str) -> Option<nullradix_app::dispatch::tracking::Tracked> {
        use nullradix_app::dispatch::tracking::{AutoRunRepository, TrackKind};
        let id = self.record(key).await.id.as_uuid();
        AutoRunRepository::get(self.store.as_ref(), TrackKind::Planning, id)
            .await
            .unwrap()
    }

    async fn auto_planning(&self, wip: i64) {
        self.configure(|config| {
            config.planning.auto = true;
            config.planning.wip = wip;
        })
        .await;
    }
}

#[tokio::test]
async fn a_finished_ticket_without_review_is_merged_and_cleaned_up_in_the_same_pass() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    let before = f.record(&key).await;
    let branch = before.branch.clone().unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(report.merged, vec![key.clone()]);
    let requests = f.git.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].branch, branch);
    assert_eq!(requests[0].target, None);
    assert_eq!(
        requests[0].message,
        format!("Merge {key} \"Ticket 0\" ({branch})")
    );
    // the branch goes by compare-and-swap at the tip merged
    let deleted = f.git.deleted.lock().unwrap().clone();
    assert_eq!(deleted.len(), 1);
    assert_eq!(
        (deleted[0].tip.as_str(), deleted[0].into.as_str()),
        ("tip0001", "main")
    );
    let after = f.record(&key).await;
    assert_eq!((after.branch, after.status), (None, TicketStatus::Done));
    let jobs = f.jobs_of(&key).await;
    assert_eq!(jobs.len(), 1);
    let job = jobs[0].job.record();
    assert_eq!(job.phase, nullradix_domain::MergePhase::Merged);
    assert_eq!(job.merged_commit.as_deref(), Some("abc1234"));
    assert_eq!(jobs[0].branch, branch);
    let note = f.bodies(&key).await.pop().unwrap();
    assert!(
        note.starts_with("[dispatch] merged into main (abc1234). Branch ticket/"),
        "{note}"
    );
    assert_eq!(f.markers(&key, SystemMarker::Merged).await, 1);
    assert!(
        f.notices
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|notice| notice.kind == NoticeKind::Merged)
    );
    // nothing is left to do on the next pass
    let comments = f.comment_count(&key).await;
    let again = f.dispatcher.pass.run().await;
    assert!(
        again.merged.is_empty() && again.errors.is_empty(),
        "{again:?}"
    );
    assert_eq!(f.comment_count(&key).await, comments);
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_ticket_target_and_the_squash_strategy_reach_the_merge() {
    let f = fixture().await;
    f.configure(|config| config.merge_strategy = nullradix_domain::MergeStrategy::Squash)
        .await;
    f.enable().await;
    let key = f.ready("Targeted", &["auto"]).await;
    f.tickets
        .update(
            &key,
            &TicketPatch {
                target_branch: Some(Some(String::from("release/1"))),
                ..TicketPatch::default()
            },
            &f.person,
            f.record(&key).await.version,
            FORCE,
        )
        .await
        .unwrap();
    f.dispatcher.pass.run().await;
    f.agent_changes(&key, "done", None).await;
    f.finish_run(&key).await;
    *f.git.created.lock().unwrap() = Some(String::from("origin/release/1"));
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged, vec![key.clone()], "{report:?}");
    let request = f.git.requests.lock().unwrap().remove(0);
    assert_eq!(request.target.as_deref(), Some("release/1"));
    assert_eq!(request.strategy, nullradix_domain::MergeStrategy::Squash);
    assert!(
        request
            .message
            .ends_with("(squash of ticket/ARC-0001-targeted)"),
        "{}",
        request.message
    );
    let created = f.bodies(&key).await.into_iter().any(|body| {
        body == "[dispatch] merge: target branch release/1 created from origin/release/1."
    });
    assert!(created);
    assert_eq!(
        f.jobs_of(&key).await[0].job.record().strategy,
        nullradix_domain::MergeStrategy::Squash
    );
}

#[tokio::test]
async fn a_target_git_cannot_make_blocks_the_merge_and_nothing_is_merged() {
    let refusals = [
        (
            nullradix_app::boards::branch_case_clash("release/1"),
            "branch release/1 exists already in another case",
        ),
        (
            nullradix_app::worktrees::no_commit(),
            "create a first commit, a worktree cannot exist without one",
        ),
    ];
    for (error, text) in refusals {
        let f = fixture().await;
        f.enable().await;
        let key = f.ready("Targeted", &["auto"]).await;
        f.tickets
            .update(
                &key,
                &TicketPatch {
                    target_branch: Some(Some(String::from("Release/1"))),
                    ..TicketPatch::default()
                },
                &f.person,
                f.record(&key).await.version,
                FORCE,
            )
            .await
            .unwrap();
        f.dispatcher.pass.run().await;
        f.agent_changes(&key, "done", None).await;
        f.finish_run(&key).await;
        *f.git.target_error.lock().unwrap() = Some(error);
        let report = f.dispatcher.pass.run().await;
        assert!(report.merged.is_empty(), "{report:?}");
        assert!(report.errors.is_empty(), "{report:?}");
        let record = f.record(&key).await;
        assert_eq!(record.status, TicketStatus::Blocked);
        let reason = format!("Merge: target branch Release/1 is not usable: {text}");
        assert_eq!(record.blocked_reason.as_deref(), Some(reason.as_str()));
        assert!(f.git.requests.lock().unwrap().is_empty());
        let again = f.dispatcher.pass.run().await;
        assert!(
            again.merged.is_empty() && again.errors.is_empty(),
            "{again:?}"
        );
        assert!(f.git.requests.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_ticket_held_for_review_queues_its_merge_when_a_person_accepts() {
    let f = fixture().await;
    let key = f.held_for_review().await;
    assert!(f.jobs_of(&key).await.is_empty());
    let report = f.dispatcher.pass.run().await;
    assert!(report.merged.is_empty());
    f.dispatcher
        .decisions
        .accept(&key, &f.person, None, true)
        .await
        .unwrap();
    let queued = f.jobs_of(&key).await;
    assert_eq!(queued.len(), 1);
    assert_eq!(
        queued[0].job.record().phase,
        nullradix_domain::MergePhase::Pending
    );
    // a repeat of the accept queues nothing twice
    f.dispatcher
        .decisions
        .accept(&key, &f.person, None, true)
        .await
        .unwrap();
    assert_eq!(f.jobs_of(&key).await.len(), 1);
    let merged = f.dispatcher.pass.run().await;
    assert_eq!(merged.merged, vec![key.clone()], "{merged:?}");
    assert_eq!(f.record(&key).await.branch, None);
}

impl Fixture {
    /// The newest merge session run of the ticket.
    async fn session_of(&self, key: &str) -> Run {
        let filter = RunFilter {
            subject_key: Some(key.to_owned()),
            kind: Some(RunKind::Merge),
            ..RunFilter::default()
        };
        nullradix_app::runs::RunRepository::find(self.store.as_ref(), &filter, 1)
            .await
            .unwrap()
            .remove(0)
    }

    async fn sessions_of(&self, key: &str) -> usize {
        let filter = RunFilter {
            subject_key: Some(key.to_owned()),
            kind: Some(RunKind::Merge),
            ..RunFilter::default()
        };
        nullradix_app::runs::RunRepository::find(self.store.as_ref(), &filter, 50)
            .await
            .unwrap()
            .len()
    }

    /// The newest merge session ends with this exit code.
    async fn end_session(&self, key: &str, code: i32) -> Id<Run> {
        let run = self.session_of(key).await;
        self.end_given_run(run, code).await
    }

    async fn end_given_run(&self, run: Run, code: i32) -> Id<Run> {
        let end = RunEnd {
            exit_code: Some(code),
            error: None,
        };
        let outcome = if code == 0 {
            RunOutcome::Succeeded
        } else {
            RunOutcome::Failed
        };
        let next = run
            .finished(outcome, end, Timestamp::from_millis(START + 1))
            .unwrap();
        nullradix_app::runs::RunRepository::update(self.store.as_ref(), &next, run.version())
            .await
            .unwrap();
        run.id()
    }

    /// The next merge of the git double conflicts in these files.
    fn conflict_in(&self, files: &[&str]) {
        self.git
            .merges
            .lock()
            .unwrap()
            .push_back(MergeOutcome::Conflict {
                files: files.iter().map(|file| (*file).to_owned()).collect(),
            });
    }

    async fn job(&self, key: &str) -> nullradix_domain::MergeJobRecord {
        self.jobs_of(key).await[0].job.record().clone()
    }

    /// A finished ticket on the small profile whose merge conflicts, with autopilot sessions.
    async fn autopilot_conflict(&self, sessions: i64) -> String {
        self.enable().await;
        self.configure(|config| {
            config.autopilot.enabled = true;
            config.autopilot.max_merge_sessions = sessions;
            config.default_profile = String::from("small");
        })
        .await;
        let key = self.ready("Ladder", &["auto", "profile:small"]).await;
        self.dispatcher.pass.run().await;
        self.agent_changes(&key, "done", None).await;
        self.finish_run(&key).await;
        self.conflict_in(&["a.rs"]);
        key
    }
}

#[tokio::test]
async fn a_conflict_starts_a_merge_session_in_the_worktree_and_the_job_waits_for_it() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs", "b.rs"]);
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.merged.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    let record = f.record(&key).await;
    let run = f.session_of(&key).await;
    let dispatch = run.dispatch().unwrap();
    assert_eq!(dispatch.kind, RunKind::Merge);
    assert_eq!(dispatch.agent.as_deref(), Some("worker-ARC-0001"));
    assert_eq!(f.started_cwds().last(), record.worktree.as_ref());
    assert!(
        dispatch.prompt.contains("git merge main"),
        "{}",
        dispatch.prompt
    );
    assert!(dispatch.prompt.contains(record.branch.as_deref().unwrap()));
    assert!(!dispatch.prompt.contains("Earlier merge session"));
    let job = f.job(&key).await;
    assert_eq!(job.phase, nullradix_domain::MergePhase::ConflictSession);
    assert!(job.session_used && !job.conflict_seen);
    assert_eq!(job.conflict_sessions, 1);
    assert_eq!(job.target_head.as_deref(), Some("head0001"));
    assert_eq!(job.session_branch_head.as_deref(), Some("tip0001"));
    assert_eq!(job.problem.as_deref(), Some("merge conflict in a.rs, b.rs"));
    // the ticket stays done with its branch; the conflict is told once, with the profile
    assert_eq!(record.status, TicketStatus::Done);
    let note = f.bodies(&key).await.pop().unwrap();
    assert!(
        note.starts_with(
            "[dispatch] merge-conflict in a.rs, b.rs on merge into main - merge session started (profile "
        ),
        "{note}"
    );
    assert_eq!(f.markers(&key, SystemMarker::MergeConflict).await, 1);
    // while the session runs the job is left alone
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
    assert_eq!(f.sessions_of(&key).await, 1);
}

#[tokio::test]
async fn a_resolved_session_lets_the_job_merge_again_in_the_same_pass() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    let worktree = f.record(&key).await.worktree.unwrap();
    let run = f.end_session(&key, 0).await;
    f.git.resolved.store(true, Ordering::SeqCst);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged, vec![key.clone()], "{report:?}");
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::MergeSession));
    assert_eq!(f.git.requests.lock().unwrap().len(), 2);
    // the target at the start of the session is the yardstick, in the folder it ran in
    let checked = f.git.checked.lock().unwrap().clone();
    let wanted = (
        String::from("head0001"),
        worktree,
        Some(String::from("tip0001")),
    );
    assert_eq!(checked, [wanted]);
    let job = f.job(&key).await;
    assert_eq!(job.phase, nullradix_domain::MergePhase::Merged);
    assert_eq!(f.record(&key).await.branch, None);
}

#[tokio::test]
async fn a_session_that_leaves_the_conflict_blocks_the_ticket_without_autopilot() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    let run = f.end_session(&key, 3).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::MergeSession));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.unwrap(),
        format!(
            "Merge: the merge session could not resolve the conflict (exit code 3, run {run})."
        )
    );
    assert_eq!(
        f.job(&key).await.phase,
        nullradix_domain::MergePhase::Failed
    );
    // a failed job starts nothing again
    f.dispatcher.pass.run().await;
    assert_eq!(f.sessions_of(&key).await, 1);
}

#[tokio::test]
async fn a_conflict_that_stays_after_a_resolved_session_is_a_failed_session() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    f.end_session(&key, 0).await;
    f.git.resolved.store(true, Ordering::SeqCst);
    f.conflict_in(&["a.rs", "c.rs"]);
    let report = f.dispatcher.pass.run().await;
    assert!(report.merged.is_empty(), "{report:?}");
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Merge: merge conflict in a.rs, c.rs - the merge session did not resolve it")
    );
    assert_eq!(f.sessions_of(&key).await, 1);
}

#[tokio::test]
async fn autopilot_tries_the_next_session_one_ladder_step_higher_until_its_limit() {
    let f = fixture().await;
    let key = f.autopilot_conflict(2).await;
    f.dispatcher.pass.run().await;
    let first = f.session_of(&key).await;
    assert_eq!(first.dispatch().unwrap().profile.name, "small");
    let note = f.bodies(&key).await.pop().unwrap();
    assert!(
        note.contains("merge session 1/2 started (profile small)"),
        "{note}"
    );
    f.end_session(&key, 1).await;
    f.conflict_in(&["a.rs"]);
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    // the failure is told, and the next session starts in the same pass one step higher
    let bodies = f.bodies(&key).await;
    assert!(
        bodies.iter().any(|body| body.starts_with(
            "[dispatch] merge-conflict - merge session 1/2 without solution (exit code 1, run "
        ) && body.ends_with("), next attempt.")),
        "{bodies:?}"
    );
    let second = f.session_of(&key).await;
    assert_ne!(second.id(), first.id());
    let dispatch = second.dispatch().unwrap();
    assert_eq!(dispatch.profile.name, "medium");
    assert!(
        dispatch
            .prompt
            .contains("Earlier merge session(s) failed - merge session 1/2 without solution")
    );
    let note = f.bodies(&key).await.pop().unwrap();
    assert!(
        note.contains("merge session 2/2 started (profile medium)"),
        "{note}"
    );
    let job = f.job(&key).await;
    assert_eq!((job.conflict_sessions, job.session_used), (2, true));
    // the second failure reaches the limit: a person has to look
    f.end_session(&key, 1).await;
    f.dispatcher.pass.run().await;
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    let reason = record.blocked_reason.unwrap();
    assert!(
        reason
            .starts_with("Merge: autopilot - 2 merge sessions without solution (exit code 1, run "),
        "{reason}"
    );
    assert_eq!(f.sessions_of(&key).await, 2);
}

#[tokio::test]
async fn the_next_session_quotes_the_last_report_of_the_merge_agent() {
    let f = fixture().await;
    let key = f.autopilot_conflict(3).await;
    f.dispatcher.pass.run().await;
    let author = nullradix_app::comments::Author {
        name: Some("worker-ARC-0001"),
        session: Some("s1"),
        ..Default::default()
    };
    f.comments
        .add(&key, "tests fail in the config", author, &f.person)
        .await
        .unwrap();
    f.end_session(&key, 1).await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    let prompt = f.session_of(&key).await.dispatch().unwrap().prompt.clone();
    assert!(
        prompt.contains("Last report of the merge agent: \"tests fail in the config\""),
        "{prompt}"
    );
}

#[tokio::test]
async fn a_conflict_waits_for_a_session_while_the_dispatcher_may_not_start_one() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(15))
        .await
        .unwrap();
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    let job = f.job(&key).await;
    assert!(job.conflict_seen && !job.session_used);
    assert_eq!(job.problem.as_deref(), Some("merge conflict in a.rs"));
    assert_eq!(f.sessions_of(&key).await, 0);
    // nothing is said, and nothing is merged and undone again while it waits
    assert_eq!(f.markers(&key, SystemMarker::MergeConflict).await, 0);
    f.dispatcher.pass.run().await;
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
    // once sessions may start, the next pass merges again and starts one
    f.dispatcher.service.resume().await.unwrap();
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    assert_eq!(f.sessions_of(&key).await, 1);
    assert_eq!(
        f.job(&key).await.phase,
        nullradix_domain::MergePhase::ConflictSession
    );
}

#[tokio::test]
async fn a_merge_session_that_cannot_start_blocks_the_ticket_with_the_reason() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.machine.fail_start.store(true, Ordering::SeqCst);
    f.conflict_in(&["a.rs"]);
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    let reason = record.blocked_reason.unwrap();
    assert!(
        reason.starts_with("Merge: merge conflict in a.rs; the merge session did not start"),
        "{reason}"
    );
    assert_eq!(
        f.job(&key).await.phase,
        nullradix_domain::MergePhase::Failed
    );
}

#[tokio::test]
async fn a_job_in_the_session_phase_without_a_session_counts_as_a_failed_one() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    // the run is settled elsewhere, as when its evaluation was lost
    let run = f.end_session(&key, 0).await;
    f.runs
        .settle_outcome(run, DispatchOutcome::MergeSession)
        .await
        .unwrap();
    f.dispatcher.pass.run().await;
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Merge: the merge session ended without an evaluation")
    );
}

#[tokio::test]
async fn a_retry_waits_for_a_session_that_ended_but_is_not_settled() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    let running = f.dispatcher.retries.retry(&key, &f.person, None).await;
    assert_eq!(running.unwrap_err().code(), "merge-not-possible");
    // the run ended and its evaluation has not run yet: the job is still the session's
    f.end_session(&key, 1).await;
    let ended = f.dispatcher.retries.retry(&key, &f.person, None).await;
    assert_eq!(ended.unwrap_err().code(), "merge-not-possible");
    assert_eq!(f.job(&key).await.conflict_sessions, 1);
}

#[tokio::test]
async fn a_session_settled_before_a_retry_changes_nothing_afterwards() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    let run = f.end_session(&key, 1).await;
    f.runs
        .settle_outcome(run, DispatchOutcome::MergeSession)
        .await
        .unwrap();
    f.conflict_in(&["a.rs"]);
    f.dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    assert_eq!(f.sessions_of(&key).await, 2);
    let job = f.job(&key).await;
    assert_eq!(job.conflict_sessions, 1);
    assert_eq!(job.phase, nullradix_domain::MergePhase::ConflictSession);
}

#[tokio::test]
async fn a_target_that_moved_on_during_a_resolved_session_gives_a_new_conflict_a_session() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    f.end_session(&key, 0).await;
    f.git.resolved.store(true, Ordering::SeqCst);
    *f.git.tip.lock().unwrap() = Some(String::from("head0002"));
    f.conflict_in(&["z.rs"]);
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.sessions_of(&key).await, 2);
    let job = f.job(&key).await;
    assert_eq!(job.conflict_sessions, 1);
    assert_eq!(job.target_head.as_deref(), Some("head0002"));
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
}

#[tokio::test]
async fn a_job_that_changed_while_the_session_started_stops_that_session() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    let gate = Arc::new(Notify::new());
    *f.machine.hold_start.lock().unwrap() = Some(gate.clone());
    let pass = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.run().await }
    });
    f.machine.start_entered.notified().await;
    // another writer changes the job while the run starts
    let job = f.jobs_of(&key).await.remove(0).job;
    let version = job.record().version;
    nullradix_app::dispatch::merge_jobs::MergeJobRepository::save(
        f.store.as_ref(),
        &job.waiting(true),
        version,
        Timestamp::from_millis(START),
    )
    .await
    .unwrap();
    gate.notify_one();
    let report = pass.await.unwrap();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("changed while it was processed")),
        "{report:?}"
    );
    let run = f.session_of(&key).await;
    assert_eq!(*f.machine.cancelled.lock().unwrap(), [run.id()]);
    assert!(
        f.bodies(&key)
            .await
            .iter()
            .all(|body| !body.contains("session started"))
    );
}

#[tokio::test]
async fn a_session_whose_ticket_moved_on_is_not_evaluated() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    f.end_session(&key, 0).await;
    f.agent_changes(&key, "in_progress", None).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    assert!(f.git.checked.lock().unwrap().is_empty());
    assert_ne!(
        f.job(&key).await.phase,
        nullradix_domain::MergePhase::ConflictSession
    );
}

impl Fixture {
    /// A merge run of the ticket not started by the dispatcher just now.
    async fn merge_run(
        &self,
        key: &str,
        trigger: nullradix_domain::RunTrigger,
        created: i64,
        ended_with: Option<i32>,
    ) -> Id<Run> {
        // the profile and configuration of the running session, known to the store
        let mut dispatch = self.session_of(key).await.dispatch().unwrap().clone();
        dispatch.trigger = trigger;
        dispatch.agent = None;
        let label = nullradix_domain::RunLabel::parse("merge run").unwrap();
        let mut run = Run::new(self.runs.next_id(), label, Timestamp::from_millis(created))
            .with_dispatch(dispatch);
        nullradix_app::runs::RunRepository::insert(self.store.as_ref(), &run)
            .await
            .unwrap();
        if let Some(code) = ended_with {
            let end = RunEnd {
                exit_code: Some(code),
                error: None,
            };
            let next = run
                .finished(
                    RunOutcome::Succeeded,
                    end,
                    Timestamp::from_millis(created + 1),
                )
                .unwrap();
            nullradix_app::runs::RunRepository::update(self.store.as_ref(), &next, run.version())
                .await
                .unwrap();
            run = next;
        }
        run.id()
    }

    /// Writes the job with this change, as another writer would.
    async fn rewrite_job(
        &self,
        key: &str,
        change: impl FnOnce(nullradix_domain::MergeJob) -> nullradix_domain::MergeJob,
    ) {
        let job = self.jobs_of(key).await.remove(0).job;
        let version = job.record().version;
        nullradix_app::dispatch::merge_jobs::MergeJobRepository::save(
            self.store.as_ref(),
            &change(job),
            version,
            Timestamp::from_millis(START),
        )
        .await
        .unwrap();
    }

    /// A conflict whose session is running, ready to end.
    async fn running_session(&self) -> String {
        let key = self.finished_ticket().await;
        self.conflict_in(&["a.rs"]);
        self.dispatcher.pass.run().await;
        key
    }
}

#[tokio::test]
async fn a_live_merge_run_holds_a_job_that_is_not_in_the_session_phase() {
    let f = fixture().await;
    let key = f.running_session().await;
    // the daemon died between the start and the save: the run lives, the job does not know it
    f.rewrite_job(&key, nullradix_domain::MergeJob::pending_again)
        .await;
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.merged.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    assert_eq!(f.sessions_of(&key).await, 1);
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
    assert_eq!(
        f.job(&key).await.phase,
        nullradix_domain::MergePhase::Pending
    );
}

#[tokio::test]
async fn a_merge_run_a_person_started_is_not_judged_as_the_session_of_the_job() {
    let f = fixture().await;
    let key = f.running_session().await;
    let real = f.session_of(&key).await;
    f.git.resolved.store(true, Ordering::SeqCst);
    let manual = f
        .merge_run(
            &key,
            nullradix_domain::RunTrigger::Manual,
            START + MINUTE,
            Some(0),
        )
        .await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(manual).await, Some(DispatchOutcome::MergeSession));
    assert!(f.git.checked.lock().unwrap().is_empty());
    assert_eq!(
        f.job(&key).await.phase,
        nullradix_domain::MergePhase::ConflictSession
    );
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
    // the real session ends after the manual run: it is still the session of the job
    f.end_given_run(real, 0).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.git.checked.lock().unwrap().len(), 1);
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_ne!(
        f.job(&key).await.phase,
        nullradix_domain::MergePhase::ConflictSession
    );
}

#[tokio::test]
async fn a_session_that_ends_late_is_not_judged_against_the_newer_one() {
    let f = fixture().await;
    let key = f.running_session().await;
    f.git.resolved.store(true, Ordering::SeqCst);
    let late = f
        .merge_run(
            &key,
            nullradix_domain::RunTrigger::Dispatcher,
            START - 10 * MINUTE,
            Some(0),
        )
        .await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(late).await, Some(DispatchOutcome::MergeSession));
    assert!(f.git.checked.lock().unwrap().is_empty());
    assert_eq!(
        f.job(&key).await.phase,
        nullradix_domain::MergePhase::ConflictSession
    );
}

#[tokio::test]
async fn a_target_switched_during_the_session_blocks_instead_of_merging_into_the_other_branch() {
    let f = fixture().await;
    let key = f.running_session().await;
    f.end_session(&key, 0).await;
    f.git.resolved.store(true, Ordering::SeqCst);
    f.git.switched.store(true, Ordering::SeqCst);
    *f.git.tip.lock().unwrap() = Some(String::from("other001"));
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.merged.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Merge: target branch moved or switched - retry the merge")
    );
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
    let job = f.job(&key).await;
    assert_eq!(job.phase, nullradix_domain::MergePhase::Failed);
    assert!(job.session_used);
}

#[tokio::test]
async fn a_target_switched_after_the_session_blocks_the_merge() {
    let f = fixture().await;
    let key = f.running_session().await;
    // the session is resolved and settled; the next merge has not run yet
    f.rewrite_job(&key, |job| job.session_resolved(false)).await;
    f.end_session(&key, 0).await;
    f.git.switched.store(true, Ordering::SeqCst);
    f.dispatcher.pass.run().await;
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
    assert_eq!(
        f.record(&key).await.blocked_reason.as_deref(),
        Some("Merge: target branch moved or switched - retry the merge")
    );
}

#[tokio::test]
async fn a_failed_note_does_not_block_the_tickets_of_a_session_that_started() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.conflict_in(&["a.rs"]);
    // the first write after the job is saved is the note on the ticket
    *f.git.arm.lock().unwrap() = Some(f.hook.fail_next_begin.clone());
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.sessions_of(&key).await, 1);
    // the write failed once: the note is missing and the flag is used up
    assert!(!f.hook.fail_next_begin.load(Ordering::SeqCst));
    let comments = f.comments.list(&key).await.unwrap();
    assert!(
        comments
            .iter()
            .all(|line| line.comment.record().system_marker != Some(SystemMarker::MergeConflict)),
        "{comments:?}"
    );
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_eq!(
        f.job(&key).await.phase,
        nullradix_domain::MergePhase::ConflictSession
    );
}

#[tokio::test]
async fn the_log_of_a_started_session_names_a_bounded_number_of_files() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    let names: Vec<String> = (0..12).map(|number| format!("f{number:02}.rs")).collect();
    let files: Vec<&str> = names.iter().map(String::as_str).collect();
    f.conflict_in(&files);
    f.dispatcher.pass.run().await;
    let lines = nullradix_app::dispatch::log::DispatcherLogRepository::recent(f.store.as_ref(), 50)
        .await
        .unwrap();
    let line = lines
        .iter()
        .find(|line| line.message.ends_with("merge session started"))
        .unwrap();
    assert!(line.message.contains("f09.rs and 2 more"), "{line:?}");
    assert!(!line.message.contains("f10.rs"), "{line:?}");
    assert_eq!(f.sessions_of(&key).await, 1);
}

#[tokio::test]
async fn a_session_that_dropped_the_work_or_left_markers_is_a_failed_one() {
    for (verdict, what) in [
        (
            nullradix_app::dispatch::merge_git::SessionVerdict::WorkLost,
            "dropped the work of the branch",
        ),
        (
            nullradix_app::dispatch::merge_git::SessionVerdict::Markers(vec![
                String::from("a.rs"),
                String::from("b.rs"),
            ]),
            "left conflict markers in a.rs, b.rs",
        ),
    ] {
        let f = fixture().await;
        let key = f.running_session().await;
        let run = f.end_session(&key, 0).await;
        *f.git.verdict.lock().unwrap() = Some(verdict);
        f.dispatcher.pass.run().await;
        let record = f.record(&key).await;
        assert_eq!(record.status, TicketStatus::Blocked);
        assert_eq!(
            record.blocked_reason.unwrap(),
            format!("Merge: the merge session {what} (exit code 0, run {run}).")
        );
    }
}

#[tokio::test]
async fn a_commit_that_is_no_id_ends_the_evaluation_with_a_code_of_the_app() {
    let f = fixture().await;
    let key = f.running_session().await;
    f.end_session(&key, 0).await;
    *f.git.verdict.lock().unwrap() =
        Some(nullradix_app::dispatch::merge_git::SessionVerdict::BadCommit(String::from("zz")));
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.record(&key).await.blocked_reason.as_deref(),
        Some("Merge: the merge session could not be evaluated: \"zz\" is not a commit id")
    );
}

#[tokio::test]
async fn a_refused_merge_blocks_the_tickets_with_a_merge_reason() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.git
        .merges
        .lock()
        .unwrap()
        .push_back(MergeOutcome::Refused {
            reason: String::from("changes are staged\nin the checkout"),
        });
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.merged.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Merge: changes are staged in the checkout")
    );
    assert!(record.branch.is_some());
    let jobs = f.jobs_of(&key).await;
    assert_eq!(
        jobs[0].job.record().phase,
        nullradix_domain::MergePhase::Failed
    );
    assert_eq!(f.markers(&key, SystemMarker::Merge).await, 1);
    assert!(
        f.notices
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|notice| notice.kind == NoticeKind::Blocked)
    );
    // a failed job is not processed again
    f.dispatcher.pass.run().await;
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_branch_that_cannot_be_deleted_keeps_the_links_and_says_so() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    *f.git.deletion.lock().unwrap() = Some(BranchDeletion::Kept(String::from(
        "branch b stays: it has new commits since the merge",
    )));
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged, vec![key.clone()], "{report:?}");
    assert!(f.record(&key).await.branch.is_some());
    let note = f.bodies(&key).await.pop().unwrap();
    assert!(
        note.contains("Cleanup incomplete:\nbranch b stays"),
        "{note}"
    );
    assert_eq!(
        f.jobs_of(&key).await[0].job.record().phase,
        nullradix_domain::MergePhase::Merged
    );
}

#[tokio::test]
async fn a_branch_that_is_gone_but_merged_earlier_is_finished_without_merging() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.git.gone.store(true, Ordering::SeqCst);
    *f.git.earlier.lock().unwrap() = Some(nullradix_app::dispatch::merge_git::MergedEarlier {
        into: String::from("main"),
        commit: String::from("1234abc"),
    });
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged, vec![key.clone()], "{report:?}");
    assert!(f.git.requests.lock().unwrap().is_empty());
    assert!(f.git.deleted.lock().unwrap().is_empty());
    assert_eq!(f.record(&key).await.branch, None);
    assert_eq!(
        f.jobs_of(&key).await[0]
            .job
            .record()
            .merged_commit
            .as_deref(),
        Some("1234abc")
    );
}

#[tokio::test]
async fn a_merge_blocked_ticket_is_done_again_once_its_branch_merged() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.git
        .merges
        .lock()
        .unwrap()
        .push_back(MergeOutcome::Refused {
            reason: String::from("no"),
        });
    f.dispatcher.pass.run().await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    // a person fixes the checkout and moves the ticket back to done, then it is queued again
    f.agent_changes(&key, "done", None).await;
    let record = f.record(&key).await;
    assert!(f.dispatcher.merges.queue(&record).await.unwrap());
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged, vec![key.clone()], "{report:?}");
    let after = f.record(&key).await;
    assert_eq!(
        (after.status, after.blocked_reason),
        (TicketStatus::Done, None)
    );
    assert_eq!(f.jobs_of(&key).await.len(), 2);
}

#[tokio::test]
async fn a_ticket_that_is_open_holds_the_merge_back_and_says_so_once() {
    let f = fixture().await;
    f.enable().await;
    let first = f.ready("First", &["auto"]).await;
    let second = f.ready("Second", &["auto"]).await;
    f.worktrees
        .start(
            &first,
            f.local,
            ROOT,
            StartMode::New,
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.worktrees
        .start(
            &second,
            f.local,
            ROOT,
            StartMode::JoinTicket(first.clone()),
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.agent_changes(&first, "done", None).await;
    let record = f.record(&first).await;
    let branch = record.branch.clone().unwrap();
    assert!(f.dispatcher.merges.queue(&record).await.unwrap());
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.merged.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    let jobs = f.jobs_of(&first).await;
    assert_eq!(
        jobs[0].job.record().phase,
        nullradix_domain::MergePhase::Waiting
    );
    let waiting = f.bodies(&first).await.pop().unwrap();
    assert_eq!(
        waiting,
        format!("[dispatch] merge-waiting: waiting for {second} before {branch} is merged.")
    );
    f.dispatcher.pass.run().await;
    assert_eq!(f.markers(&first, SystemMarker::MergeWait).await, 1);
    assert!(f.git.requests.lock().unwrap().is_empty());
    // the second ticket finishes: one merge for the branch, named after both tickets
    f.agent_changes(&second, "done", None).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged.len(), 2, "{report:?}");
    let requests = f.git.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].message,
        format!("Merge {first}, {second} ({branch})")
    );
    assert_eq!(f.record(&second).await.branch, None);
}

#[tokio::test]
async fn a_pass_that_overlaps_an_accept_queues_one_job() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    let record = f.record(&key).await;
    let (first, second) = tokio::join!(
        f.dispatcher.merges.queue(&record),
        f.dispatcher.merges.queue(&record)
    );
    assert_eq!(u8::from(first.unwrap()) + u8::from(second.unwrap()), 1);
    assert_eq!(f.jobs_of(&key).await.len(), 1);
}

#[tokio::test]
async fn catch_up_queues_a_finished_autopilot_ticket_nobody_queued() {
    let f = fixture().await;
    f.configure(|config| config.autopilot.enabled = true).await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.agent_changes(&key, "done", None).await;
    let run = f.finish_run(&key).await;
    // the run is settled elsewhere; the done gate never saw it
    f.runs
        .settle_outcome(run, DispatchOutcome::Done)
        .await
        .unwrap();
    assert!(f.jobs_of(&key).await.is_empty());
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged, vec![key.clone()], "{report:?}");
    assert_eq!(f.jobs_of(&key).await.len(), 1);
    // a branch already in the target is left alone
    let second = f.ready("Second", &["auto"]).await;
    f.dispatcher.pass.run().await;
    f.agent_changes(&second, "done", None).await;
    let run = f.finish_run(&second).await;
    f.runs
        .settle_outcome(run, DispatchOutcome::Done)
        .await
        .unwrap();
    f.git.integrated.store(true, Ordering::SeqCst);
    let again = f.dispatcher.pass.run().await;
    assert!(again.merged.is_empty(), "{again:?}");
    assert!(f.jobs_of(&second).await.is_empty());
}

#[tokio::test]
async fn catch_up_asks_git_nothing_while_the_branch_has_an_open_job() {
    let f = fixture().await;
    f.configure(|config| config.autopilot.enabled = true).await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.agent_changes(&key, "done", None).await;
    let run = f.finish_run(&key).await;
    f.runs
        .settle_outcome(run, DispatchOutcome::Done)
        .await
        .unwrap();
    // the conflict leaves the job open and standing still
    f.git
        .merges
        .lock()
        .unwrap()
        .push_back(MergeOutcome::Conflict {
            files: vec![String::from("a.txt")],
        });
    f.dispatcher.pass.run().await;
    assert_eq!(f.jobs_of(&key).await.len(), 1);
    f.git.probes.store(0, Ordering::SeqCst);
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.git.probes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_ticket_reopened_during_the_merge_keeps_its_branch_and_status() {
    let f = fixture().await;
    f.enable().await;
    let first = f.ready("First", &["auto"]).await;
    let second = f.ready("Second", &["auto"]).await;
    f.worktrees
        .start(
            &first,
            f.local,
            ROOT,
            StartMode::New,
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.worktrees
        .start(
            &second,
            f.local,
            ROOT,
            StartMode::JoinTicket(first.clone()),
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.agent_changes(&second, "blocked", Some("Merge: an earlier problem"))
        .await;
    f.agent_changes(&first, "done", None).await;
    let record = f.record(&first).await;
    assert!(f.dispatcher.merges.queue(&record).await.unwrap());
    // a person moves the blocked ticket back to work while git merges
    let gate = Arc::new(Notify::new());
    *f.git.hold_merge.lock().unwrap() = Some(gate.clone());
    let pass = {
        let pass = f.dispatcher.pass.clone();
        tokio::spawn(async move { pass.run().await })
    };
    f.git.merge_entered.notified().await;
    f.agent_changes(&second, TicketStatus::InProgress.as_str(), None)
        .await;
    gate.notify_one();
    let report = pass.await.unwrap();
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.record(&first).await.branch, None);
    let reopened = f.record(&second).await;
    assert_eq!(reopened.status, TicketStatus::InProgress);
    assert!(reopened.branch.is_some());
}

#[tokio::test]
async fn catch_up_does_nothing_with_autopilot_off() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.agent_changes(&key, "done", None).await;
    let run = f.finish_run(&key).await;
    f.runs
        .settle_outcome(run, DispatchOutcome::Done)
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(report.merged.is_empty(), "{report:?}");
    assert!(f.jobs_of(&key).await.is_empty());
}

#[tokio::test]
async fn a_folder_that_cannot_be_cleaned_up_blocks_and_any_other_failure_is_tried_again() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    *f.git.fail_merge.lock().unwrap() = Some(AppError::unavailable("runner-failed", "boom"));
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.errors.len(), 1, "{report:?}");
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_eq!(
        f.jobs_of(&key).await[0].job.record().phase,
        nullradix_domain::MergePhase::Pending
    );
    *f.git.fail_merge.lock().unwrap() = Some(AppError::invalid(
        "merge-abort-failed",
        "the folder is still in the merge state",
    ));
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Merge: the folder is still in the merge state")
    );
}

#[tokio::test]
async fn a_stale_worktree_entry_blocks_the_merge_instead_of_retrying() {
    use nullradix_app::worktrees::{merge_worktree_stale, worktree_branch_held};
    for error in [
        merge_worktree_stale("/w/_merge/main"),
        worktree_branch_held("main", "/w/gone"),
    ] {
        let f = fixture().await;
        let key = f.finished_ticket().await;
        let message = error.message().to_owned();
        *f.git.fail_merge.lock().unwrap() = Some(error);
        let report = f.dispatcher.pass.run().await;
        assert!(report.errors.is_empty(), "{report:?}");
        let record = f.record(&key).await;
        assert_eq!(record.status, TicketStatus::Blocked, "{message}");
        assert_eq!(
            record.blocked_reason.as_deref(),
            Some(format!("Merge: {message}").as_str())
        );
    }
}

#[tokio::test]
async fn a_person_starts_the_planning_of_a_ticket_in_a_detached_worktree() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    assert_eq!(key, "ARC-0001");
    // by hand it runs whatever the switch says, and it takes no place of the ticket limit
    let run = f.dispatcher.service.start_planning("arc-1").await.unwrap();
    let dispatch = run.dispatch().unwrap();
    assert_eq!(dispatch.kind, nullradix_domain::RunKind::Plan);
    assert_eq!(dispatch.trigger, nullradix_domain::RunTrigger::Manual);
    assert_eq!(dispatch.subject_key.as_deref(), Some("ARC-0001"));
    assert_eq!(dispatch.agent.as_deref(), Some(AGENT_P1));
    let folder = format!("{ROOT}-worktrees/plan-ARC-0001");
    assert_eq!(dispatch.cwd.replace('\\', "/"), folder);
    let created = f.detached.created.lock().unwrap().clone();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].root, ROOT);
    assert_eq!(created[0].at, "HEAD");
    assert_eq!(created[0].purpose, DetachedPurpose::Plan);
    let spec = f.machine.specs.lock().unwrap()[0].clone();
    let prompt = spec.stdin.unwrap();
    assert!(prompt.contains("ARC-0001") && prompt.contains("Plan me"));
    assert!(prompt.contains(&format!(
        "plan import ARC-0001 --file plan.json --author {AGENT_P1}"
    )));
    let at = |flag: &str| spec.args.iter().position(|arg| arg == flag).unwrap();
    assert!(at("--disallowedTools") < at("--allowedTools"));
    for tool in [
        "Write(./plan.json)",
        "Bash(nullradix plan import:*)",
        "Bash(nullradix question list:*)",
    ] {
        assert!(spec.args.iter().any(|arg| arg == tool), "{tool}");
    }
    assert!(!spec.args.iter().any(|arg| arg == "Bash(*)"));
    // the ticket is claimed for the agent while the run goes
    let claim = f.record(&key).await.planning_claim.unwrap();
    assert_eq!(claim.0, AGENT_P1);
    let tracked = f.plan_tracked(&key).await.unwrap();
    assert_eq!(tracked.count, 1);
    assert_eq!(tracked.auto_at, None);
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(status.active, 0);
    assert_eq!(status.planning, 1);
}

#[tokio::test]
async fn a_planning_is_refused_for_the_reasons_legacy_gave() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    assert_eq!(f.plan_error("ARC-0099").await, "ticket-not-found");
    assert_eq!(f.plan_error("ARC-Q1").await, "ticket-id-invalid");
    // a ticket already done
    let done = f.unplanned("Done already", None).await;
    let version = f.record(&done).await.version;
    let patch = TicketPatch {
        status: Some(String::from("done")),
        acceptance: Some(String::from("Seen.")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&done, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    assert_eq!(f.plan_error(&done).await, "plan-not-possible");
    // a ticket waiting on a question
    let asked = f.unplanned("Asks", None).await;
    let input = NewQuestion {
        title: String::from("Which?"),
        tickets: vec![asked.clone()],
        ..NewQuestion::default()
    };
    f.questions
        .create(
            f.board.project(),
            &input,
            Author::default(),
            false,
            &f.person,
        )
        .await
        .unwrap();
    assert_eq!(f.plan_error(&asked).await, "plan-waiting-question");
    // another agent holds the planning claim
    let claimed = f.unplanned("Claimed", None).await;
    f.tickets
        .claim_planning(&claimed, "someone-else", &f.person, false)
        .await
        .unwrap();
    assert_eq!(f.plan_error(&claimed).await, "plan-claimed");
    assert!(f.plan_runs(&claimed).await.is_empty());
    // a folder in the way stays, the start fails and the claim goes back
    f.detached.busy.store(true, Ordering::SeqCst);
    assert_eq!(f.plan_error(&key).await, "plan-worktree-busy");
    f.detached.busy.store(false, Ordering::SeqCst);
    assert_eq!(f.record(&key).await.planning_claim, None);
    assert!(f.machine.specs.lock().unwrap().is_empty());
    // a pause holds it back
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(30))
        .await
        .unwrap();
    assert_eq!(f.plan_error(&key).await, "dispatch-paused");
    f.dispatcher.service.resume().await.unwrap();
    // a second start of a ticket being planned
    f.dispatcher.service.start_planning(&key).await.unwrap();
    assert_eq!(f.plan_error(&key).await, "plan-running");
    assert_eq!(f.plan_runs(&key).await.len(), 1);
}

#[tokio::test]
async fn a_ticket_that_is_worked_on_or_on_a_board_without_a_repository_is_refused() {
    let f = fixture().await;
    let key = f.unplanned("Worked on", None).await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in-progress")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    assert_eq!(f.plan_error(&key).await, "plan-not-possible");
    // a board of another project has no repository
    let bare = f.bare_board_ticket().await;
    assert_eq!(f.plan_error(&bare).await, "plan-no-repo");
    assert!(f.claim_of(&bare).await.is_none());
}

#[tokio::test]
async fn an_ended_unsettled_work_run_does_not_hold_back_planning() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    // a live work run of the ticket blocks planning
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("planned")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    assert_eq!(f.plan_error(&key).await, "plan-not-possible");
    // the same run ended but not yet settled does not
    f.finish_run(&key).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    assert_eq!(f.plan_runs(&key).await.len(), 1);
}

#[tokio::test]
async fn a_failed_planning_start_removes_its_worktree_and_claim_again() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    f.machine.fail_start.store(true, Ordering::SeqCst);
    assert_eq!(f.plan_error(&key).await, "claude-missing");
    let removed = f.detached.removed.lock().unwrap().clone();
    assert_eq!(removed, [format!("{ROOT}-worktrees/plan-ARC-0001")]);
    assert!(f.detached.folders.lock().unwrap().is_empty());
    assert!(f.claim_of(&key).await.is_none());
    assert_eq!(f.plan_tracked(&key).await, None);
}

#[tokio::test]
async fn two_starts_of_one_ticket_make_one_planning_run() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    let gate = Arc::new(Notify::new());
    *f.machine.hold_start.lock().unwrap() = Some(gate.clone());
    let first = {
        let service = f.dispatcher.service.clone();
        let key = key.clone();
        tokio::spawn(async move { service.start_planning(&key).await })
    };
    f.machine.start_entered.notified().await;
    let second = {
        let service = f.dispatcher.service.clone();
        let key = key.clone();
        tokio::spawn(async move { service.start_planning(&key).await })
    };
    tokio::task::yield_now().await;
    gate.notify_one();
    let first = first.await.unwrap();
    let second = second.await.unwrap();
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(second.unwrap_err().code(), "plan-running");
    assert_eq!(f.plan_runs(&key).await.len(), 1);
    assert_eq!(f.detached.created.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_saved_plan_settles_the_run_and_removes_the_worktree() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    f.write_plan(&key, AGENT_P1).await;
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(
        f.outcome(run).await,
        Some(DispatchOutcome::Planned),
        "{report:?}"
    );
    assert!(f.detached.folders.lock().unwrap().is_empty());
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert!(!record.needs_planning);
    assert_eq!(record.planning_claim, None);
    assert_eq!(record.plan, "Do it in two steps.");
    assert!(f.marked(&key, SystemMarker::PlanEmpty).await.is_empty());
}

#[tokio::test]
async fn a_run_that_leaves_no_plan_comments_the_ticket_once_and_gives_the_claim_back() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    // a plan of someone else in the meantime is not the agent's
    f.write_plan(&key, "someone-else").await;
    let abort = abort_of(AbortCategory::Timeout, TIMEOUT_REASON);
    let run = f
        .end_run(&key, RunOutcome::TimedOut, None, Some(abort))
        .await;
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Other));
    let bodies = f.marked(&key, SystemMarker::PlanEmpty).await;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0].starts_with("[dispatch] plan-empty: time limit of 90 min reached, run stopped."),
        "{bodies:?}"
    );
    assert!(bodies[0].contains("\"Plan\" on the ticket starts a new one"));
    let comments = f.comments.list(&key).await.unwrap();
    let line = comments
        .iter()
        .find(|line| line.comment.record().system_marker == Some(SystemMarker::PlanEmpty))
        .unwrap();
    assert_eq!(line.comment.record().run, Some(run));
    assert_eq!(line.author_kind, ActorKind::Dispatcher);
    assert!(f.claim_of(&key).await.is_none());
    assert!(f.detached.folders.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_planning_that_asks_a_question_settles_as_a_question_without_a_comment() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let input = NewQuestion {
        title: String::from("Which database?"),
        tickets: vec![key.clone()],
        ..NewQuestion::default()
    };
    f.questions
        .create(
            f.board.project(),
            &input,
            Author::default(),
            false,
            &f.person,
        )
        .await
        .unwrap();
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Question));
    assert!(f.marked(&key, SystemMarker::PlanEmpty).await.is_empty());
    assert!(f.claim_of(&key).await.is_none());
    assert!(f.detached.folders.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_usage_limit_in_a_planning_pauses_the_dispatcher_and_leaves_the_ticket_to_plan_again() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::PauseLimit));
    assert_eq!(
        f.paused_until().await.map(Timestamp::as_millis),
        Some(START + 60 * MINUTE)
    );
    let bodies = f.marked(&key, SystemMarker::PlanEmpty).await;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0].starts_with("[dispatch] plan-empty: usage limit reached, plan not saved."),
        "{bodies:?}"
    );
    assert!(bodies[0].contains("Start the planning again afterwards."));
    assert_eq!(f.notice_kinds(), [NoticeKind::Paused]);
    assert!(f.detached.folders.lock().unwrap().is_empty());
    assert_eq!(f.plan_runs(&key).await.len(), 1);
}

#[tokio::test]
async fn missing_claude_in_a_planning_pauses_the_dispatcher() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let missing = abort_of(
        AbortCategory::StartFailed,
        "claude could not be started: not found",
    );
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(127), Some(missing))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.outcome(run).await,
        Some(DispatchOutcome::PauseClaudeMissing)
    );
    let bodies = f.marked(&key, SystemMarker::PlanEmpty).await;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0].contains("Claude Code was not found (command \"claude\")"),
        "{bodies:?}"
    );
    assert_eq!(f.notice_kinds(), [NoticeKind::Paused]);
}

#[tokio::test]
async fn a_planning_run_that_never_spawned_pauses_nothing_and_leaves_no_comment() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let failed = abort_of(AbortCategory::StartFailed, "no such directory");
    let run = f
        .end_run(&key, RunOutcome::Failed, None, Some(failed))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::StartFailed));
    assert_eq!(f.paused_until().await, None);
    assert!(f.marked(&key, SystemMarker::PlanEmpty).await.is_empty());
    assert!(f.comments.list(&key).await.unwrap().is_empty());
    assert!(f.notice_kinds().is_empty());
    assert!(f.marked(&key, SystemMarker::Pause).await.is_empty());
}

#[tokio::test]
async fn a_plan_worktree_that_stays_is_removed_by_a_later_pass_but_not_while_its_run_lives() {
    let f = fixture().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let folder = format!("{ROOT}-worktrees/plan-ARC-0001");
    f.dispatcher.pass.run().await;
    assert!(f.detached.folders.lock().unwrap().contains(&folder));
    f.detached.keep.store(true, Ordering::SeqCst);
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Other));
    assert!(f.detached.folders.lock().unwrap().contains(&folder));
    f.detached.keep.store(false, Ordering::SeqCst);
    f.dispatcher.pass.run().await;
    assert!(f.detached.folders.lock().unwrap().is_empty());
    assert!(f.dispatcher.service.start_planning(&key).await.is_ok());
}

#[tokio::test]
async fn a_research_folder_is_no_plan_orphan_and_a_plan_folder_no_research_orphan() {
    let f = fixture().await;
    let research = format!("{ROOT}-worktrees/research-ARC-Q0001");
    let plan = format!("{ROOT}-worktrees/plan-ARC-0009");
    f.detached.folders.lock().unwrap().insert(research.clone());
    f.detached.folders.lock().unwrap().insert(plan.clone());
    f.dispatcher.pass.run().await;
    assert!(f.detached.folders.lock().unwrap().is_empty());
    let mut removed = f.detached.removed.lock().unwrap().clone();
    removed.sort();
    assert_eq!(removed, [plan, research]);
}

#[tokio::test]
async fn the_planning_automation_takes_up_only_tickets_newer_than_its_switch() {
    let f = fixture().await;
    let old = f.unplanned("Old", None).await;
    f.advance(1);
    f.auto_planning(5).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.planned.is_empty(), "{report:?}");
    f.advance(1);
    let fresh = f.unplanned("Fresh", None).await;
    // the dispatcher is off: the automation does not need the switch
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [fresh.clone()], "{report:?}");
    assert!(f.plan_runs(&old).await.is_empty());
    let tracked = f.plan_tracked(&fresh).await.unwrap();
    assert_eq!(tracked.count, 1);
    assert!(tracked.auto_at.is_some());
    // under way or tried: no second start, not even after a run without a plan
    assert!(f.dispatcher.pass.run().await.planned.is_empty());
    f.end_run(&fresh, RunOutcome::Succeeded, Some(0), None)
        .await;
    f.dispatcher.pass.run().await;
    assert!(f.dispatcher.pass.run().await.planned.is_empty());
    assert_eq!(f.plan_runs(&fresh).await.len(), 1);
    // a changed old ticket counts as new
    f.advance(1);
    let version = f.record(&old).await.version;
    let patch = TicketPatch {
        description: Some(String::from("Now with a description.")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&old, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    assert_eq!(f.dispatcher.pass.run().await.planned, [old.clone()]);
    // switched off and on again: the clock starts anew
    f.end_run(&old, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    f.configure(|config| config.planning.auto = false).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    f.auto_planning(5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let again = f.unplanned("Again", None).await;
    assert_eq!(f.dispatcher.pass.run().await.planned, [again]);
}

#[tokio::test]
async fn auto_planning_skips_manual_tickets() {
    let f = fixture().await;
    f.advance(1);
    f.auto_planning(5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let auto = f.unplanned_with("Auto", None, &["auto"]).await;
    let plain = f.unplanned_with("Plain", None, &[]).await;
    let manual = f.unplanned_with("Manual", None, &["auto", "manual"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [auto.clone()], "{report:?}");
    assert_eq!(f.plan_runs(&auto).await.len(), 1);
    assert!(f.plan_runs(&plain).await.is_empty());
    assert!(f.plan_runs(&manual).await.is_empty());
    // a person's start still plans a manual ticket
    f.dispatcher.service.start_planning(&manual).await.unwrap();
    assert_eq!(f.plan_runs(&manual).await.len(), 1);
}

#[tokio::test]
async fn a_ticket_that_waits_for_a_person_is_planned_only_after_the_person_decided() {
    let f = fixture().await;
    f.advance(1);
    f.auto_planning(5).await;
    f.advance(1);
    let key = f.unplanned("Plan me later", None).await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("blocked")),
        blocked_reason: Some(Some(String::from("Human Interaction: review"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    // neither the queue nor a person's start plans it: the plan would end the wait
    let report = f.dispatcher.pass.run().await;
    assert!(report.planned.is_empty(), "{report:?}");
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.plan_error(&key).await, "plan-waiting-person");
    assert!(f.plan_runs(&key).await.is_empty());
    assert!(f.claim_of(&key).await.is_none());
    // the person decides, and the ticket is still in the queue
    f.advance(1);
    f.tickets
        .move_to(&key, Some("backlog"), None, &f.person, None, FORCE)
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [key.clone()], "{report:?}");
    assert_eq!(f.plan_runs(&key).await.len(), 1);
}

#[tokio::test]
async fn the_planning_automation_goes_by_priority_then_number_within_its_places() {
    let f = fixture().await;
    f.advance(1);
    f.auto_planning(1).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let low = f.unplanned("Low", Some("low")).await;
    let normal = f.unplanned("Normal", None).await;
    let urgent = f.unplanned("Urgent", Some("urgent")).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [urgent.clone()], "{report:?}");
    // one place: nothing more while it runs
    assert!(f.dispatcher.pass.run().await.planned.is_empty());
    f.end_run(&urgent, RunOutcome::Succeeded, Some(0), None)
        .await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [normal.clone()], "{report:?}");
    f.end_run(&normal, RunOutcome::Succeeded, Some(0), None)
        .await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [low], "{report:?}");
}

#[tokio::test]
async fn the_planning_automation_plans_only_while_the_ticket_limit_has_room() {
    let f = fixture().await;
    f.advance(1);
    f.auto_planning(3).await;
    f.configure(|config| {
        config.enabled = true;
        config.review_before_merge = false;
        config.wip = 1;
    })
    .await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let work = f.ready("Work", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [work.clone()], "{report:?}");
    f.advance(1);
    let key = f.unplanned("Plan me", None).await;
    // the only place of the limit is taken by the work run
    let report = f.dispatcher.pass.run().await;
    assert!(report.planned.is_empty(), "{report:?}");
    f.end_run(&work, RunOutcome::Succeeded, Some(0), None).await;
    f.agent_changes(&work, "done", None).await;
    // the pass settles the work run and plans in the place it freed
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [key], "{report:?}");
    // the plan run takes no place of the limit
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(status.active, 0);
    assert_eq!(status.planning, 1);
}

#[tokio::test]
async fn the_planning_automation_marks_ticket_faults_and_waits_after_machine_faults() {
    let f = fixture().await;
    f.advance(1);
    f.auto_planning(5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    // a live claim of another agent keeps a ticket out of the candidates
    let claimed = f.unplanned("Claimed", None).await;
    f.tickets
        .claim_planning(&claimed, "someone-else", &f.person, false)
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.planned.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    let key = f.unplanned("Broken", None).await;
    f.detached.fail_create.store(true, Ordering::SeqCst);
    let report = f.dispatcher.pass.run().await;
    assert!(report.planned.is_empty());
    assert_eq!(report.errors.len(), 1, "{report:?}");
    assert!(report.errors[0].contains("git is broken"), "{report:?}");
    // within the pause nothing is tried; nothing is reported again
    f.detached.fail_create.store(false, Ordering::SeqCst);
    f.advance(29);
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.planned.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    // the claim of the other agent has run out by now, and its ticket is a candidate again
    f.advance(2);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [claimed, key], "{report:?}");
}

#[tokio::test]
async fn the_planning_automation_stands_down_while_paused_or_outside_the_window() {
    let f = fixture().await;
    f.advance(1);
    f.auto_planning(5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let key = f.unplanned("Later", None).await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(15))
        .await
        .unwrap();
    assert!(f.dispatcher.pass.run().await.planned.is_empty());
    f.dispatcher.service.resume().await.unwrap();
    f.configure(|config| {
        config.window = Some(nullradix_domain::TimeWindow {
            from: String::from("13:00"),
            to: String::from("14:00"),
        });
    })
    .await;
    assert!(f.dispatcher.pass.run().await.planned.is_empty());
    f.configure(|config| config.window = None).await;
    assert_eq!(f.dispatcher.pass.run().await.planned, [key]);
}

#[tokio::test]
async fn a_ticket_being_planned_is_not_started_for_work() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Replan me", &["auto"]).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(f.plan_runs(&key).await.len(), 1);
}

impl Fixture {
    async fn claim_of(&self, key: &str) -> Option<(String, Timestamp)> {
        self.record(key).await.planning_claim
    }
}

impl Fixture {
    /// A ticket on a board without a repository.
    async fn bare_board_ticket(&self) -> String {
        let clock = self.clock.clone();
        let ids = Arc::new(UuidV7Generator);
        let signal = ChangeSignal::new();
        let runners = Arc::new(
            RunnerService::start(
                self.store.clone(),
                self.store.clone(),
                self.machine.clone(),
                clock.clone(),
                ids.clone(),
                signal.clone(),
            )
            .await
            .unwrap(),
        );
        let projects = ProjectService::new(
            self.store.clone(),
            clock.clone(),
            ids.clone(),
            signal.clone(),
        );
        let boards = BoardService::new(
            self.store.clone(),
            self.store.clone(),
            self.store.clone(),
            runners,
            clock,
            ids,
            signal,
        );
        let project = projects.create("OTH", "Others").await.unwrap();
        let board = boards
            .create(project.id(), "Bare", &self.person)
            .await
            .unwrap()
            .board;
        let input = NewTicket {
            title: String::from("No repository"),
            ..NewTicket::default()
        };
        self.tickets
            .create(project.id(), board.id(), &input, &self.person, FORCE)
            .await
            .unwrap()
            .ticket
            .key()
            .to_string()
    }
}

impl Fixture {
    /// A finished ticket whose first merge the checkout refused.
    async fn refused_ticket(&self) -> String {
        let key = self.finished_ticket().await;
        self.git
            .merges
            .lock()
            .unwrap()
            .push_back(MergeOutcome::Refused {
                reason: String::from("changes are staged"),
            });
        let report = self.dispatcher.pass.run().await;
        assert!(report.errors.is_empty(), "{report:?}");
        assert_eq!(self.record(&key).await.status, TicketStatus::Blocked);
        key
    }
}

#[tokio::test]
async fn a_retry_unblocks_the_ticket_and_merges_the_branch() {
    use nullradix_app::dispatch::merge_retry::RetryOutcome;
    let f = fixture().await;
    let key = f.refused_ticket().await;
    assert!(
        f.notices.0.lock().unwrap().iter().any(|notice| {
            notice.kind == NoticeKind::Blocked && notice.text.contains("Merge: changes are staged")
        }),
        "the refusal is announced with its problem"
    );
    let retried = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    assert_eq!(retried.outcome, RetryOutcome::Merged, "{}", retried.text);
    assert_eq!(retried.text, format!("{key} merged into main (abc1234)."));
    let after = f.record(&key).await;
    assert_eq!(
        (after.status, after.blocked_reason, after.branch),
        (TicketStatus::Done, None, None)
    );
    let jobs = f.jobs_of(&key).await;
    let phases: Vec<_> = jobs.iter().map(|job| job.job.record().phase).collect();
    assert_eq!(
        phases,
        [
            nullradix_domain::MergePhase::Merged,
            nullradix_domain::MergePhase::Failed
        ]
    );
    let bodies = f.bodies(&key).await;
    assert!(
        bodies
            .iter()
            .any(|body| body.starts_with("[dispatch] merge: retry started by "))
    );
    assert_eq!(f.git.requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_retry_forgets_the_conflict_and_merges_again() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    // no session may start while paused; the job keeps the conflict
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(15))
        .await
        .unwrap();
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    assert!(f.jobs_of(&key).await[0].job.record().conflict_seen);
    f.dispatcher.service.resume().await.unwrap();
    let retried = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    assert_eq!(retried.text, format!("{key} merged into main (abc1234)."));
    // the conflicted job itself was reset, not replaced
    let jobs = f.jobs_of(&key).await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(
        jobs[0].job.record().phase,
        nullradix_domain::MergePhase::Merged
    );
    assert!(!jobs[0].job.record().conflict_seen);
}

#[tokio::test]
async fn a_retry_of_a_branch_the_target_holds_finishes_without_merging() {
    let f = fixture().await;
    let key = f.refused_ticket().await;
    f.git.gone.store(true, Ordering::SeqCst);
    *f.git.earlier.lock().unwrap() = Some(nullradix_app::dispatch::merge_git::MergedEarlier {
        into: String::from("main"),
        commit: String::from("1234abc"),
    });
    let retried = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    assert_eq!(retried.text, format!("{key} merged into main (1234abc)."));
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
    let after = f.record(&key).await;
    assert_eq!((after.status, after.branch), (TicketStatus::Done, None));
}

#[tokio::test]
async fn a_retry_that_is_repeated_queues_nothing_twice_but_tries_the_step() {
    use nullradix_app::dispatch::merge_retry::RetryOutcome;
    let f = fixture().await;
    let key = f.refused_ticket().await;
    *f.git.fail_merge.lock().unwrap() = Some(AppError::conflict("git-failed", "locked"));
    let first = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    assert_eq!(first.outcome, RetryOutcome::Pending);
    assert!(first.text.contains("merge not run"), "{}", first.text);
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    let comments = f.comment_count(&key).await;
    let versions: Vec<_> = f
        .jobs_of(&key)
        .await
        .iter()
        .map(|job| job.job.record().version)
        .collect();
    // the version the caller saw is stale by now, a repeat still answers with the last error
    *f.git.fail_merge.lock().unwrap() = Some(AppError::conflict("git-failed", "locked"));
    let again = f
        .dispatcher
        .retries
        .retry(&key, &f.person, Some(Version::INITIAL))
        .await
        .unwrap();
    assert_eq!(again.outcome, RetryOutcome::Pending);
    assert!(again.text.contains("locked"), "{}", again.text);
    assert_eq!(f.comment_count(&key).await, comments);
    let after: Vec<_> = f
        .jobs_of(&key)
        .await
        .iter()
        .map(|job| job.job.record().version)
        .collect();
    assert_eq!(after, versions);
    assert_eq!(f.git.requests.lock().unwrap().len(), 3);
    // with nothing in the way the repeat merges it
    let merged = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    assert_eq!(merged.outcome, RetryOutcome::Merged, "{}", merged.text);
    assert_eq!(f.jobs_of(&key).await.len(), 2);
}

#[tokio::test]
async fn a_retry_is_refused_for_a_stale_version_and_for_a_ticket_that_waits_for_no_merge() {
    let f = fixture().await;
    let key = f.refused_ticket().await;
    let stale = f
        .dispatcher
        .retries
        .retry(&key, &f.person, Some(Version::INITIAL))
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    assert_eq!(f.jobs_of(&key).await.len(), 1);
    let other = f.ready("Not started", &[]).await;
    let error = f
        .dispatcher
        .retries
        .retry(&other, &f.person, None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "merge-not-possible");
    // blocked for something else is no merge problem
    f.agent_changes(&key, "blocked", Some("no database access"))
        .await;
    let error = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "merge-not-possible");
}

#[tokio::test]
async fn a_person_who_sets_the_ticket_done_again_queues_no_merge() {
    let f = fixture().await;
    let key = f.refused_ticket().await;
    f.agent_changes(&key, "done", None).await;
    let after = f.record(&key).await;
    assert_eq!(
        (after.status, after.blocked_reason.clone()),
        (TicketStatus::Done, None)
    );
    assert!(after.branch.is_some());
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
    assert_eq!(f.jobs_of(&key).await.len(), 1);
    // the way back into the merge is the retry
    let retried = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    assert_eq!(retried.text, format!("{key} merged into main (abc1234)."));
}

#[tokio::test]
async fn a_retry_waits_for_the_pass_that_is_under_way() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.git
        .merges
        .lock()
        .unwrap()
        .push_back(MergeOutcome::Refused {
            reason: String::from("changes are staged"),
        });
    // the pass stops inside the merge of the first job
    let gate = Arc::new(Notify::new());
    *f.git.hold_merge.lock().unwrap() = Some(gate.clone());
    let pass = {
        let pass = f.dispatcher.pass.clone();
        tokio::spawn(async move { pass.run().await })
    };
    f.git.merge_entered.notified().await;
    let service = f.dispatcher.retries.clone();
    let person = f.person.clone();
    let name = key.clone();
    let retry = tokio::spawn(async move { service.retry(&name, &person, None).await });
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert!(!retry.is_finished(), "the retry ran inside the pass");
    gate.notify_one();
    pass.await.unwrap();
    // the pass blocked the ticket first, then the retry saw it blocked and merged it
    let retried = retry.await.unwrap().unwrap();
    assert_eq!(retried.text, format!("{key} merged into main (abc1234)."));
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_eq!(f.git.requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_caller_that_goes_away_does_not_cancel_the_merge() {
    let f = fixture().await;
    let key = f.refused_ticket().await;
    let gate = Arc::new(Notify::new());
    *f.git.hold_merge.lock().unwrap() = Some(gate.clone());
    let service = f.dispatcher.retries.clone();
    let person = f.person.clone();
    let name = key.clone();
    let retry = tokio::spawn(async move { service.retry(&name, &person, None).await });
    f.git.merge_entered.notified().await;
    // the caller gives up while git is merging
    retry.abort();
    let _ = retry.await;
    gate.notify_one();
    f.dispatcher.pass.exclusive(|| async {}).await;
    let after = f.record(&key).await;
    assert_eq!((after.status, after.branch), (TicketStatus::Done, None));
    let phases: Vec<_> = f
        .jobs_of(&key)
        .await
        .iter()
        .map(|job| job.job.record().phase)
        .collect();
    assert_eq!(
        phases,
        [
            nullradix_domain::MergePhase::Merged,
            nullradix_domain::MergePhase::Failed
        ]
    );
}

#[tokio::test]
async fn a_retry_reports_no_error_of_an_unrelated_job() {
    use nullradix_app::dispatch::merge_retry::RetryOutcome;
    let f = fixture().await;
    let key = f.refused_ticket().await;
    let other = f.finished_ticket().await;
    let branch = f.record(&other).await.branch.unwrap();
    *f.git.fail_branch.lock().unwrap() = Some(branch);
    let report = f.dispatcher.pass.run().await;
    assert!(!report.errors.is_empty(), "{report:?}");
    f.git
        .merges
        .lock()
        .unwrap()
        .push_back(MergeOutcome::Conflict {
            files: vec![String::from("a.rs")],
        });
    let retried = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    assert_eq!(retried.outcome, RetryOutcome::Session);
    assert!(!retried.text.contains("merge not run"), "{}", retried.text);
    assert!(!retried.text.contains("locked"), "{}", retried.text);
}

#[tokio::test]
async fn a_retry_is_refused_while_a_merge_session_runs_for_a_sibling() {
    let f = fixture().await;
    f.configure(|config| {
        config.wip = 3;
        config.join_worktrees = nullradix_domain::JoinWorktrees::SameSpec;
    })
    .await;
    let key = f.refused_ticket().await;
    let sibling = f.ready("Same folder", &["auto"]).await;
    f.worktrees
        .start(
            &sibling,
            f.local,
            ROOT,
            StartMode::AutoJoin,
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.config.sync_hash().await.unwrap();
    let hash = f.config.get().await.unwrap().hash;
    let dispatch = nullradix_domain::DispatchRun {
        kind: nullradix_domain::RunKind::Merge,
        trigger: nullradix_domain::RunTrigger::Dispatcher,
        subject_key: Some(sibling.clone()),
        profile: nullradix_domain::RunProfile {
            id: None,
            name: String::from("medium"),
            agent: nullradix_domain::AgentKind::Claude,
            fallback_from: None,
            model: None,
            effort: None,
            max_turns: 10,
            timeout_minutes: 10,
        },
        account: None,
        config_hash: hash,
        agent: None,
        cwd: String::new(),
        args: Vec::new(),
        prompt: String::new(),
    };
    let spec = nullradix_app::runs::RunSpec {
        program: String::from("claude"),
        args: Vec::new(),
        cwd: std::path::PathBuf::from(ROOT),
        timeout: None,
        env: nullradix_app::runs::RunEnv::default(),
        stdin: None,
        agent: Some(AgentKind::Claude),
    };
    f.runs
        .start_planned(f.runs.next_id(), "merge session", &spec, Some(dispatch))
        .await
        .unwrap();
    let error = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "merge-not-possible");
    assert!(error.message().contains("session"), "{}", error.message());
}

#[tokio::test]
async fn a_failed_step_of_a_retry_reaches_the_dispatcher_log() {
    let f = fixture().await;
    let key = f.refused_ticket().await;
    *f.git.fail_merge.lock().unwrap() = Some(AppError::conflict("git-failed", "index held"));
    f.dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    let lines = nullradix_app::dispatch::log::DispatcherLogRepository::recent(f.store.as_ref(), 20)
        .await
        .unwrap();
    assert!(
        lines.iter().any(|line| line.message.contains("index held")),
        "{lines:?}"
    );
}

fn held_outcome(kind: nullradix_domain::HoldKind, text: &str) -> MergeOutcome {
    MergeOutcome::Held {
        kind,
        place: String::from("the main checkout"),
        text: text.to_owned(),
    }
}

impl Fixture {
    fn script_holds(&self, holds: Vec<MergeOutcome>) {
        self.git.merges.lock().unwrap().extend(holds);
    }

    fn merge_waiting_notices(&self) -> usize {
        self.notices
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|notice| notice.kind == NoticeKind::MergeWaiting)
            .count()
    }
}

#[tokio::test]
async fn a_held_merge_comments_once_tells_the_person_after_a_quarter_hour_and_goes_on_when_clean() {
    use nullradix_domain::{HoldKind, MergePhase};
    let f = fixture().await;
    let key = f.finished_ticket().await;
    let overlap = "local changes in a.txt that the branch changes too";
    f.script_holds(vec![
        held_outcome(HoldKind::Overlap, overlap),
        held_outcome(HoldKind::Overlap, overlap),
        held_outcome(
            HoldKind::Overlap,
            "local changes in a.txt, b.txt that the branch changes too",
        ),
        held_outcome(HoldKind::Overlap, overlap),
        held_outcome(HoldKind::Overlap, overlap),
        held_outcome(HoldKind::Staged, "staged changes (git add) in c.txt"),
    ]);
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.merged.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    let job = f.jobs_of(&key).await.remove(0).job;
    assert_eq!(job.record().phase, MergePhase::Waiting);
    assert_eq!(job.record().held_by.as_deref(), Some("overlap"));
    assert_eq!(
        job.held_text(),
        Some("the main checkout: local changes in a.txt that the branch changes too")
    );
    // nothing is blocked and the branch stays
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Done);
    assert!(record.branch.is_some());
    let comment = f.bodies(&key).await.pop().unwrap();
    assert_eq!(
        comment,
        "[dispatch] merge-waiting: waiting for the main checkout: local changes in a.txt that \
         the branch changes too - merged automatically once that is done."
    );
    // the same reason and a different file list say nothing new
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.markers(&key, SystemMarker::MergeWait).await, 1);
    assert_eq!(
        f.jobs_of(&key).await[0].job.held_text(),
        Some("the main checkout: local changes in a.txt, b.txt that the branch changes too")
    );
    // the person is told once, after fifteen minutes
    f.advance(14);
    f.dispatcher.pass.run().await;
    assert_eq!(f.merge_waiting_notices(), 0);
    f.advance(1);
    f.dispatcher.pass.run().await;
    assert_eq!(f.merge_waiting_notices(), 1);
    let notice = f
        .notices
        .0
        .lock()
        .unwrap()
        .iter()
        .find(|notice| notice.kind == NoticeKind::MergeWaiting)
        .cloned()
        .unwrap();
    assert_eq!(notice.ticket_key(), Some(key.as_str()));
    assert_eq!(
        notice.text,
        "merge has waited 15 minutes for the main checkout: local changes in a.txt that the \
         branch changes too"
    );
    f.advance(60);
    f.dispatcher.pass.run().await;
    assert_eq!(f.merge_waiting_notices(), 1);
    // another reason is another comment
    assert_eq!(f.markers(&key, SystemMarker::MergeWait).await, 2);
    assert_eq!(
        f.jobs_of(&key).await[0].job.record().held_by.as_deref(),
        Some("staged")
    );
    // once the folder is clean the merge goes through without a person
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged, vec![key.clone()], "{report:?}");
    let job = f.jobs_of(&key).await.remove(0).job;
    assert_eq!(job.record().phase, MergePhase::Merged);
    assert_eq!(job.record().problem, None);
    assert_eq!(f.record(&key).await.branch, None);
    assert_eq!(f.git.requests.lock().unwrap().len(), 7);
}

#[tokio::test]
async fn a_retry_of_a_held_merge_names_the_hold() {
    use nullradix_app::dispatch::merge_retry::RetryOutcome;
    use nullradix_domain::{HoldKind, MergePhase};
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.script_holds(vec![
        held_outcome(HoldKind::Busy, "a merge is under way"),
        held_outcome(HoldKind::Busy, "a merge is under way"),
    ]);
    f.dispatcher.pass.run().await;
    let job = f.jobs_of(&key).await.remove(0).job;
    assert_eq!(
        job.held_text(),
        Some("the main checkout: a merge is under way")
    );
    // a person retries while the checkout is still busy
    let retried = f
        .dispatcher
        .retries
        .retry(&key, &f.person, None)
        .await
        .unwrap();
    assert_eq!(retried.outcome, RetryOutcome::Waiting, "{}", retried.text);
    assert_eq!(
        retried.text,
        format!(
            "{key}: the merge waits for the main checkout: a merge is under way - it is merged \
             automatically once that is done."
        )
    );
    let jobs = f.jobs_of(&key).await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].job.record().phase, MergePhase::Waiting);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged, vec![key.clone()], "{report:?}");
}

#[tokio::test]
async fn a_hold_is_forgotten_while_a_ticket_of_the_branch_is_open_again() {
    use nullradix_domain::HoldKind;
    let f = fixture().await;
    f.enable().await;
    let first = f.ready("First", &["auto"]).await;
    let second = f.ready("Second", &["auto"]).await;
    f.worktrees
        .start(
            &first,
            f.local,
            ROOT,
            StartMode::New,
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.worktrees
        .start(
            &second,
            f.local,
            ROOT,
            StartMode::JoinTicket(first.clone()),
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    let merge_blocked = "Merge: an earlier problem";
    f.agent_changes(&second, "blocked", Some(merge_blocked))
        .await;
    f.agent_changes(&first, "done", None).await;
    let record = f.record(&first).await;
    assert!(f.dispatcher.merges.queue(&record).await.unwrap());
    f.script_holds(vec![held_outcome(
        HoldKind::Overlap,
        "local changes in a.txt",
    )]);
    f.dispatcher.pass.run().await;
    assert!(f.jobs_of(&first).await[0].job.held_text().is_some());
    // the second ticket is open again: the job waits for it and the hold text goes away
    f.agent_changes(&second, "planned", None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.jobs_of(&first).await[0].job.held_text(), None);
    assert_eq!(f.markers(&first, SystemMarker::MergeWait).await, 2);
    // it finishes, the checkout is busy, and the ticket opens once more
    f.agent_changes(&second, "blocked", Some(merge_blocked))
        .await;
    f.script_holds(vec![held_outcome(HoldKind::Busy, "a merge is under way")]);
    f.dispatcher.pass.run().await;
    assert!(f.jobs_of(&first).await[0].job.held_text().is_some());
    f.agent_changes(&second, "planned", None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.jobs_of(&first).await[0].job.held_text(), None);
    f.agent_changes(&second, "blocked", Some(merge_blocked))
        .await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.merged.len(), 2, "{report:?}");
}

impl Fixture {
    /// A ready ticket waiting for others.
    async fn ready_after(&self, title: &str, depends_on: &[&str]) -> String {
        let input = NewTicket {
            title: title.to_owned(),
            acceptance: Some(String::from("It works")),
            labels: vec![String::from("auto")],
            depends_on: depends_on.iter().map(|key| (*key).to_owned()).collect(),
            ..NewTicket::default()
        };
        let created = self
            .tickets
            .create(
                self.board.project(),
                self.board.id(),
                &input,
                &self.person,
                FORCE,
            )
            .await
            .unwrap();
        let key = created.ticket.key().to_string();
        let patch = TicketPatch {
            plan: Some(String::from("Do it.")),
            handbook: Some(String::from("cargo test")),
            status: Some(String::from("planned")),
            needs_planning: Some(false),
            ..TicketPatch::default()
        };
        let version = created.ticket.record().version;
        self.tickets
            .update(&key, &patch, &self.person, version, FORCE)
            .await
            .unwrap();
        key
    }
}

#[tokio::test]
async fn the_overview_reads_the_titles_of_all_runs_at_once_and_none_for_a_bad_key() {
    let f = fixture().await;
    f.with_accounts(&["Max", "Pro"]).await;
    f.enable().await;
    let keys = f.start_tickets(2).await;
    let mut dispatch = f.latest_run(&keys[0]).await.dispatch().unwrap().clone();
    dispatch.subject_key = Some(String::from("not a key"));
    let label = nullradix_domain::RunLabel::parse("work").unwrap();
    let id = Id::from_uuid(uuid::Uuid::from_u128(88));
    let odd = Run::new(id, label, Timestamp::from_millis(START)).with_dispatch(dispatch);
    nullradix_app::runs::RunRepository::insert(f.store.as_ref(), &odd)
        .await
        .unwrap();
    let reads = || f.titles.reads.load(Ordering::SeqCst);
    let before = reads();
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(status.runs.len(), 3);
    assert_eq!(reads(), before, "the status reads no titles");
    let overview = f.dispatcher.service.overview(None).await.unwrap();
    assert_eq!(reads() - before, 1, "one read for all runs");
    let mut titles: Vec<(Option<String>, Option<String>)> = overview
        .runs
        .iter()
        .map(|active| {
            let key = active.run.dispatch().and_then(|d| d.subject_key.clone());
            (key, active.title.clone())
        })
        .collect();
    titles.sort();
    let mut expected = vec![(Some(String::from("not a key")), None)];
    for key in &keys {
        let title = f.record(key).await.title.as_str().to_owned();
        expected.push((Some(key.clone()), Some(title)));
    }
    expected.sort();
    assert_eq!(titles, expected);
}

#[tokio::test]
async fn titles_are_read_by_ticket_and_question_key_and_gone_ones_are_left_out() {
    let f = fixture().await;
    let ticket = f.ready("Build it", &[]).await;
    let question = f.open_question("Which way?").await;
    let ticket_key = nullradix_domain::TicketKey::parse(&ticket).unwrap();
    let question_key = nullradix_domain::QuestionKey::parse(&question).unwrap();
    let gone = nullradix_domain::TicketKey::parse("ARC-0999").unwrap();
    let found = f
        .store
        .titles(&[ticket_key, gone], &[question_key])
        .await
        .unwrap();
    let expected: HashMap<String, String> = [
        (ticket, String::from("Build it")),
        (question, String::from("Which way?")),
    ]
    .into_iter()
    .collect();
    assert_eq!(found, expected);
}

#[tokio::test]
async fn the_overview_groups_planned_tickets_into_steps_and_counts_what_a_run_unlocks() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    f.enable().await;
    let first = f.ready("First", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [first.clone()]);
    let second = f.ready_after("Second", &[&first]).await;
    let third = f.ready_after("Third", &[&second]).await;
    let fourth = f.ready("Fourth", &["auto"]).await;
    let status = f.dispatcher.service.overview(None).await.unwrap();
    let run = &status.runs[0];
    assert_eq!(run.unlocks, 2);
    assert_eq!(run.title.as_deref(), Some("First"));
    assert_eq!(status.board_dispatches, None);
    assert_eq!(
        (status.research.active, status.research.automation.today),
        (0, 0)
    );
    assert_eq!(status.research.automation.retry_at, None);
    let scoped = f
        .dispatcher
        .service
        .overview(Some(f.board.id()))
        .await
        .unwrap();
    assert_eq!(scoped.board_dispatches, Some(true));
    let slugs: Vec<String> = accounts
        .iter()
        .map(|a| a.slug().as_str().to_owned())
        .collect();
    assert!(
        run.account
            .as_ref()
            .is_some_and(|slug| slugs.contains(slug)),
        "{run:?}"
    );
    let row = status
        .status
        .tickets
        .iter()
        .find(|row| row.key == second)
        .unwrap();
    assert_eq!(
        (row.waits_on.clone(), row.ready),
        (vec![first.clone()], false)
    );
    let row = status
        .status
        .tickets
        .iter()
        .find(|row| row.key == fourth)
        .unwrap();
    assert!(row.ready, "{row:?}");
    let steps: Vec<(u32, bool, Vec<String>)> = status
        .steps
        .iter()
        .map(|step| (step.number, step.next, step.keys.clone()))
        .collect();
    assert_eq!(
        steps,
        [(1, true, vec![second, fourth]), (2, false, vec![third])]
    );
    assert!(status.account_pauses.is_empty());
    let until = Timestamp::from_millis(START + HOUR);
    f.pause(&accounts[1], until).await;
    let status = f.dispatcher.service.overview(None).await.unwrap();
    assert_eq!(status.account_pauses.len(), 1);
    let pause = &status.account_pauses[0];
    assert_eq!(
        (pause.slug.as_str(), pause.until, pause.reason),
        (accounts[1].slug().as_str(), until, PauseReason::UsageLimit)
    );
}

#[tokio::test]
async fn the_overview_lists_open_merge_jobs_with_their_branch() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    assert!(
        f.dispatcher
            .service
            .overview(None)
            .await
            .unwrap()
            .merges
            .is_empty()
    );
    let record = f.record(&key).await;
    assert!(f.dispatcher.merges.queue(&record).await.unwrap());
    let status = f.dispatcher.service.overview(None).await.unwrap();
    assert_eq!(status.merges.len(), 1);
    let merge = &status.merges[0];
    assert_eq!(merge.ticket.as_deref(), Some(key.as_str()));
    assert_eq!(merge.phase, nullradix_domain::MergePhase::Pending);
    assert_eq!(Some(merge.branch.as_str()), record.branch.as_deref());
}

#[tokio::test]
async fn log_pages_follow_their_cursor_and_filter_by_level_subject_and_run() {
    use nullradix_app::dispatch::log::{DispatcherLogRepository, LogLevel, LogLine, LogRequest};
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    let filter = RunFilter {
        subject_key: Some(key.clone()),
        ..RunFilter::default()
    };
    let found = nullradix_app::runs::RunRepository::find(f.store.as_ref(), &filter, 1);
    let run = found.await.unwrap().remove(0).id();
    let ids = UuidV7Generator;
    for (at, level, subject, with_run) in [
        (1, LogLevel::Info, Some(key.as_str()), true),
        (2, LogLevel::Warn, None, false),
        (2, LogLevel::Error, Some(key.as_str()), false),
        (3, LogLevel::Debug, Some("ARC-0099"), false),
    ] {
        let line = LogLine {
            id: nullradix_app::IdGenerator::next_uuid(&ids),
            at: Timestamp::from_millis(START + 10 * HOUR + at),
            level,
            message: format!("line {at}"),
            run: with_run.then_some(run),
            subject: subject.map(str::to_owned),
        };
        f.store.append(&line).await.unwrap();
    }
    let log = &f.dispatcher.log;
    let mut seen = Vec::new();
    let mut before = None;
    loop {
        let page = log
            .page(&LogRequest {
                before: before.clone(),
                limit: Some(2),
                ..LogRequest::default()
            })
            .await
            .unwrap();
        assert!(page.lines.len() <= 2);
        seen.extend(page.lines.iter().map(|line| line.id));
        match page.next {
            Some(next) => before = Some(next.text()),
            None => break,
        }
    }
    let all = f.store.recent(100).await.unwrap();
    assert_eq!(seen, all.iter().map(|line| line.id).collect::<Vec<_>>());
    let warn = log
        .page(&LogRequest {
            level: Some(String::from("warn")),
            ..LogRequest::default()
        })
        .await
        .unwrap();
    assert!(warn.lines.iter().all(|line| line.level >= LogLevel::Warn));
    assert!(warn.lines.iter().any(|line| line.message == "line 2"));
    let about = log
        .page(&LogRequest {
            subject: Some(key.clone()),
            ..LogRequest::default()
        })
        .await
        .unwrap();
    assert!(
        about
            .lines
            .iter()
            .all(|line| line.subject.as_deref() == Some(key.as_str()))
    );
    assert!(about.lines.len() >= 2);
    let of_run = log
        .page(&LogRequest {
            run: Some(run.as_uuid()),
            ..LogRequest::default()
        })
        .await
        .unwrap();
    assert!(of_run.lines.iter().all(|line| line.run == Some(run)));
    assert!(of_run.lines.iter().any(|line| line.message == "line 1"));
    assert_eq!(
        f.store.prune_beyond(2).await.unwrap(),
        (all.len() - 2) as u64
    );
    let kept = f.store.recent(100).await.unwrap();
    assert_eq!(kept.iter().map(|l| l.id).collect::<Vec<_>>(), seen[..2]);
    // at or below the cap nothing goes; a negative LIMIT would delete every line
    assert_eq!(f.store.prune_beyond(2).await.unwrap(), 0);
    assert_eq!(f.store.prune_beyond(5).await.unwrap(), 0);
    assert_eq!(f.store.recent(100).await.unwrap(), kept);
}

fn check_step(run: &str, required: bool) -> CheckStep {
    CheckStep {
        cwd: String::from("."),
        run: run.to_owned(),
        required,
        timeout_minutes: 10,
    }
}

impl Fixture {
    async fn checks_on(&self, steps: Vec<CheckStep>) {
        self.configure(|config| config.checks = steps).await;
    }

    fn check_ends(&self, run: &str, status: CheckStatus, code: Option<i32>, output: &str) {
        self.checks
            .script
            .lock()
            .unwrap()
            .insert(run.to_owned(), (status, code, output.to_owned()));
    }

    /// A pass starting the checks, then the pass after they ended.
    async fn pass_through_checks(&self) -> nullradix_app::dispatch::pass::PassReport {
        let first = self.dispatcher.pass.run().await;
        assert!(first.errors.is_empty(), "{first:?}");
        self.dispatcher.starter.wait_idle().await;
        self.dispatcher.pass.run().await
    }

    async fn abort_comments(&self, key: &str) -> Vec<String> {
        self.comments
            .list(key)
            .await
            .unwrap()
            .iter()
            .filter(|line| line.comment.record().system_marker == Some(SystemMarker::Abort))
            .map(|line| line.comment.body().to_owned())
            .collect()
    }
}

#[tokio::test]
async fn a_failed_required_check_sends_the_finished_ticket_back_with_its_output() {
    let f = fixture().await;
    f.review_on().await;
    f.checks_on(vec![
        check_step("cargo build", true),
        check_step("cargo test", true),
        check_step("cargo clippy", false),
    ])
    .await;
    f.check_ends(
        "cargo test",
        CheckStatus::Failed,
        Some(101),
        "running 2 tests\ntest a ... FAILED",
    );
    let (key, run) = f.finished_with_tests().await;
    let first = f.dispatcher.pass.run().await;
    assert!(first.errors.is_empty(), "{first:?}");
    // the run waits for its checks, the ticket stays done meanwhile
    assert_eq!(f.outcome(run).await, None);
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    f.dispatcher.starter.wait_idle().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Abort));
    // back to planned, then taken again by the same pass
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let requests = f.checks.runs.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    let cwd = f.run_of(run).await.dispatch().unwrap().cwd.clone();
    assert_eq!(requests[0].root, cwd);
    let aborts = f.abort_comments(&key).await;
    assert_eq!(aborts.len(), 1, "{aborts:?}");
    assert!(
        aborts[0].starts_with(
            "[dispatch] abort: attempt 1/2: required check .$ cargo test failed (exit code 101).\nThe ticket goes back to planned."
        ),
        "{}",
        aborts[0]
    );
    assert!(
        aborts[0].ends_with("The end of the output:\nrunning 2 tests\ntest a ... FAILED"),
        "{}",
        aborts[0]
    );
    // no review is held for work failing its checks
    assert_eq!(f.markers(&key, SystemMarker::Review).await, 0);
    let kept = f.machine.checks.lock().unwrap().get(&run).cloned().unwrap();
    let statuses: Vec<CheckStatus> = kept.results.iter().map(|found| found.status).collect();
    assert_eq!(
        statuses,
        [
            CheckStatus::Passed,
            CheckStatus::Failed,
            CheckStatus::Skipped
        ]
    );
    // the next run escalates like any abort and hears the end of the output
    let next = f.run_id(&key).await;
    assert_ne!(next, run);
    assert_eq!(
        f.run_of(next).await.dispatch().unwrap().profile.name,
        "large"
    );
    let prompt = f
        .machine
        .specs
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .stdin
        .clone()
        .unwrap();
    assert!(
        prompt.contains(
            "- The required check `.$ cargo test` failed (exit code 101). The end of its output:\n  running 2 tests\n  test a ... FAILED"
        ),
        "{prompt}"
    );
}

#[tokio::test]
async fn an_advisory_failure_is_shown_with_the_review() {
    let f = fixture().await;
    f.review_on().await;
    f.checks_on(vec![
        check_step("cargo test", true),
        check_step("npm run lint", false),
    ])
    .await;
    f.check_ends("npm run lint", CheckStatus::Failed, Some(1), "2 problems");
    let (key, run) = f.finished_with_tests().await;
    let report = f.pass_through_checks().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
    assert!(f.abort_comments(&key).await.is_empty());
    let held: Vec<String> = f
        .comments
        .list(&key)
        .await
        .unwrap()
        .iter()
        .filter(|line| line.comment.record().system_marker == Some(SystemMarker::Review))
        .map(|line| line.comment.body().to_owned())
        .collect();
    assert_eq!(
        held,
        [
            "[dispatch] review: waiting for approval - 2 files changed (+8/-1), tests: 1 green, 1 red, checks: 1/2 passed, advisory failed: .$ npm run lint (exit code 1).\nAccept it or return it to the agent in the review panel."
        ]
    );
}

#[tokio::test]
async fn a_failed_check_on_the_last_attempt_blocks_the_ticket() {
    let f = fixture().await;
    f.review_on().await;
    f.configure(|config| config.max_attempts = 1).await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    f.check_ends("cargo test", CheckStatus::TimedOut, None, "");
    let (key, run) = f.finished_with_tests().await;
    f.pass_through_checks().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::AbortFinal));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some("Automatic implementation aborted 1 times - please look at it")
    );
    let aborts = f.abort_comments(&key).await;
    assert!(
        aborts[0].starts_with(
            "[dispatch] abort: attempt 1/1: required check .$ cargo test failed (timed out).\nThat was the last automatic attempt"
        ),
        "{aborts:?}"
    );
}

#[tokio::test]
async fn a_ticket_under_check_holds_its_place_and_shows_in_the_overview() {
    let f = fixture().await;
    f.enable().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    let gate = Arc::new(Notify::new());
    *f.checks.release.lock().unwrap() = Some(gate.clone());
    let (key, run) = f.finished_with_tests().await;
    f.configure(|config| config.wip = 1).await;
    let waiting = f.ready("Next", &["auto"]).await;
    let first = f.dispatcher.pass.run().await;
    assert!(first.started.is_empty(), "{first:?}");
    f.checks.entered.notified().await;
    let overview = f.dispatcher.service.overview(None).await.unwrap();
    assert_eq!(overview.status.active, 1);
    assert_eq!(overview.checks.len(), 1);
    assert_eq!(overview.checks[0].key, key);
    assert_eq!(overview.checks[0].checking.run, run);
    assert_eq!(overview.checks[0].checking.steps, 1);
    // a pass while the checks run neither settles the run nor starts in its place
    let during = f.dispatcher.pass.run().await;
    assert!(during.started.is_empty(), "{during:?}");
    assert_eq!(f.outcome(run).await, None);
    assert_eq!(f.checks.runs.lock().unwrap().len(), 1);
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    let after = f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Done));
    assert_eq!(after.started, [waiting], "{after:?}");
    assert!(
        f.dispatcher
            .service
            .overview(None)
            .await
            .unwrap()
            .checks
            .is_empty()
    );
}

#[tokio::test]
async fn checks_stopped_at_shutdown_leave_the_run_to_be_checked_again() {
    let f = fixture().await;
    f.enable().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    let gate = Arc::new(Notify::new());
    *f.checks.release.lock().unwrap() = Some(gate);
    let (key, run) = f.finished_with_tests().await;
    f.dispatcher.pass.run().await;
    f.checks.entered.notified().await;
    f.dispatcher
        .starter
        .shutdown(std::time::Duration::from_secs(5))
        .await;
    assert!(f.dispatcher.starter.checking().is_empty());
    assert_eq!(f.machine.checks.lock().unwrap().get(&run), None);
    assert_eq!(f.outcome(run).await, None);
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    // a stopping dispatcher starts no new checks
    f.dispatcher.pass.run().await;
    assert_eq!(f.checks.runs.lock().unwrap().len(), 1);
    assert_eq!(f.outcome(run).await, None);
}

#[tokio::test]
async fn an_abort_counted_before_a_crash_still_reopens_the_done_ticket() {
    let f = fixture().await;
    f.enable().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    f.check_ends("cargo test", CheckStatus::Failed, Some(1), "boom");
    let (key, run) = f.finished_with_tests().await;
    f.dispatcher.pass.run().await;
    f.dispatcher.starter.wait_idle().await;
    // the comment of the attempt was written, the move to planned was lost
    let actor = f.dispatcher.starter.actor().await.unwrap().clone();
    let ticket = f.record(&key).await.key;
    f.comments
        .add_system(
            &ticket,
            "[dispatch] abort: attempt 1/2: required check .$ cargo test failed (exit code 1).\nThe ticket goes back to planned.",
            Some(SystemMarker::Abort),
            Some(run),
            &actor,
        )
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Abort));
    // planned again and taken by the same pass, without a second comment
    assert_eq!(report.started, [key.clone()], "{report:?}");
    assert_eq!(f.abort_comments(&key).await.len(), 1);
}

#[tokio::test]
async fn a_person_taking_the_ticket_during_its_checks_keeps_it() {
    let f = fixture().await;
    f.enable().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    f.check_ends("cargo test", CheckStatus::Failed, Some(1), "boom");
    let gate = Arc::new(Notify::new());
    *f.checks.release.lock().unwrap() = Some(gate.clone());
    let (key, run) = f.finished_with_tests().await;
    f.dispatcher.pass.run().await;
    f.checks.entered.notified().await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in-progress")),
        assignee: Some(Some(String::from("anna"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Taken));
    assert!(f.abort_comments(&key).await.is_empty());
    assert_eq!(f.record(&key).await.assignee.as_deref(), Some("anna"));
}

impl Fixture {
    /// Joins `key` to the worktree of the first ticket by hand and gives it back planned.
    async fn joined(&self, key: &str) {
        self.worktrees
            .start(
                key,
                self.local,
                ROOT,
                StartMode::AutoJoin,
                false,
                false,
                &self.person,
            )
            .await
            .unwrap();
        self.tickets
            .release(
                key,
                Some("planned"),
                &self.person,
                None,
                WriteOptions::default(),
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn checks_wait_for_the_setup_and_the_run_of_another_ticket_in_their_folder() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.wip = 2;
        config.join_worktrees = nullradix_domain::JoinWorktrees::SameSpec;
        config.checks = vec![check_step("cargo test", true)];
    })
    .await;
    let first = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [first.clone()]);
    let run = f.run_id(&first).await;
    f.agent_changes(&first, "done", None).await;
    // the second ticket joins the folder, and its setup is still to run
    f.configure(setup_config).await;
    let (worktree, _) = f.worktrees.setup_state(&first).await.unwrap().unwrap();
    f.worktrees
        .mark_setup(worktree, SetupState::Pending)
        .await
        .unwrap();
    let second = f.ready("Same folder", &["auto"]).await;
    f.joined(&second).await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    // the run ends between the settling and the starts of this pass: the setup goes first
    *f.hook.finish_on_list.lock().unwrap() = Some(run);
    assert_eq!(f.dispatcher.pass.run().await.started, [second.clone()]);
    f.setup.entered.notified().await;
    let during = f.dispatcher.pass.run().await;
    assert!(during.errors.is_empty(), "{during:?}");
    assert!(f.checks.runs.lock().unwrap().is_empty());
    assert_eq!(f.outcome(run).await, None);
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    // the run of the second ticket works in the folder now
    let busy = f.dispatcher.pass.run().await;
    assert!(busy.errors.is_empty(), "{busy:?}");
    assert!(f.checks.runs.lock().unwrap().is_empty());
    assert!(f.dispatcher.starter.checking().is_empty());
    assert_eq!(f.outcome(run).await, None);
    f.agent_changes(&second, "done", None).await;
    f.finish_run(&second).await;
    f.pass_through_checks().await;
    let first_checks = f.checks.runs.lock().unwrap().first().cloned().unwrap();
    assert_eq!(
        first_checks.root,
        f.run_of(run).await.dispatch().unwrap().cwd
    );
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
}

#[tokio::test]
async fn autopilot_merges_a_finished_ticket_only_after_its_checks() {
    let f = fixture().await;
    f.configure(|config| {
        config.autopilot.enabled = true;
        config.checks = vec![check_step("cargo test", true)];
    })
    .await;
    f.enable().await;
    let gate = Arc::new(Notify::new());
    *f.checks.release.lock().unwrap() = Some(gate.clone());
    let key = f.start_tickets(1).await.remove(0);
    f.agent_changes(&key, "done", None).await;
    let run = f.finish_run(&key).await;
    let first = f.dispatcher.pass.run().await;
    f.checks.entered.notified().await;
    // the catch-up of the same pass leaves a ticket alone while its run waits for checks
    assert!(first.merged.is_empty(), "{first:?}");
    assert!(f.jobs_of(&key).await.is_empty());
    let during = f.dispatcher.pass.run().await;
    assert!(during.merged.is_empty(), "{during:?}");
    assert!(f.jobs_of(&key).await.is_empty());
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Done));
    assert_eq!(f.jobs_of(&key).await.len(), 1);
}

#[tokio::test]
async fn a_ticket_whose_folder_is_under_check_is_not_claimed() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.wip = 2;
        config.join_worktrees = nullradix_domain::JoinWorktrees::SameSpec;
        config.checks = vec![check_step("cargo test", true)];
    })
    .await;
    let gate = Arc::new(Notify::new());
    *f.checks.release.lock().unwrap() = Some(gate.clone());
    let first = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [first.clone()]);
    let second = f.ready("Same folder", &["auto"]).await;
    f.joined(&second).await;
    f.agent_changes(&first, "done", None).await;
    f.finish_run(&first).await;
    let report = f.dispatcher.pass.run().await;
    f.checks.entered.notified().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(f.record(&second).await.status, TicketStatus::Planned);
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    assert_eq!(f.dispatcher.pass.run().await.started, [second]);
}

#[tokio::test]
async fn a_waiting_merge_waits_for_the_checks_of_the_last_ticket_on_its_branch() {
    let f = fixture().await;
    f.enable().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    let gate = Arc::new(Notify::new());
    *f.checks.release.lock().unwrap() = Some(gate.clone());
    let first = f.ready("First", &["auto"]).await;
    let second = f.ready("Second", &["auto"]).await;
    f.worktrees
        .start(
            &first,
            f.local,
            ROOT,
            StartMode::New,
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.worktrees
        .start(
            &second,
            f.local,
            ROOT,
            StartMode::JoinTicket(first.clone()),
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    // the first is done and its merge waits for the second, which the dispatcher works on
    f.agent_changes(&first, "done", None).await;
    let record = f.record(&first).await;
    assert!(f.dispatcher.merges.queue(&record).await.unwrap());
    f.tickets
        .release(
            &second,
            Some("planned"),
            &f.person,
            None,
            WriteOptions::default(),
        )
        .await
        .unwrap();
    let started = f.dispatcher.pass.run().await;
    assert_eq!(started.started, [second.clone()], "{started:?}");
    f.agent_changes(&second, "done", None).await;
    let run = f.finish_run(&second).await;
    // every ticket on the branch is done, but the checks of the second still run
    let during = f.dispatcher.pass.run().await;
    f.checks.entered.notified().await;
    assert!(during.merged.is_empty(), "{during:?}");
    assert!(f.git.requests.lock().unwrap().is_empty());
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    let after = f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Done));
    assert_eq!(after.merged.len(), 2, "{after:?}");
    assert_eq!(f.git.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_person_starts_the_work_of_a_manual_ticket() {
    let f = fixture().await;
    // the dispatcher is off and the ticket opts out; a person's start still works
    let key = f.ready("Hand work", &["manual"]).await;
    let started = f.dispatcher.service.start_work(&key).await.unwrap();
    let nullradix_app::dispatch::control::WorkStart::Started(run) = started else {
        panic!("expected a started run, got {started:?}");
    };
    let dispatch = run.dispatch().unwrap();
    assert_eq!(dispatch.kind, nullradix_domain::RunKind::Work);
    assert_eq!(dispatch.trigger, nullradix_domain::RunTrigger::Manual);
    assert_eq!(dispatch.subject_key.as_deref(), Some(key.as_str()));
    let record = f.record(&key).await;
    assert_eq!(record.status, nullradix_domain::TicketStatus::InProgress);
    assert_eq!(record.assignee.as_deref(), Some("worker-ARC-0001"));
    let worktree = record.worktree.clone().unwrap();
    assert_eq!(f.started_cwds(), [worktree]);
}

#[tokio::test]
async fn a_person_cannot_start_an_unplanned_ticket() {
    let f = fixture().await;
    let key = f.unplanned_with("Not planned", None, &[]).await;
    let before = f.record(&key).await;
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "work-not-ready");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Invalid);
    assert_eq!(f.record(&key).await, before);
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_paused_dispatcher_refuses_a_person_start() {
    let f = fixture().await;
    let key = f.ready("Hand work", &["manual"]).await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(15))
        .await
        .unwrap();
    let before = f.record(&key).await;
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "dispatch-paused");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
    assert_eq!(f.record(&key).await, before);
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn the_pass_and_a_person_start_the_same_ticket_once() {
    let f = fixture().await;
    f.with_free_accounts().await;
    let key = f.ready("Both want it", &["auto"]).await;
    // the pass is held before it claims the ticket: only the lock keeps the person out
    let (pass, gate) = f.pass_held_before_its_claim().await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    let mut person = tokio::spawn({
        let service = f.dispatcher.service.clone();
        let key = key.clone();
        async move { service.start_work(&key).await }
    });
    assert_waits_for_the_pass(&mut person).await;
    assert!(f.started_cwds().is_empty());
    gate.notify_one();
    let report = pass.await.unwrap();
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let error = person.await.unwrap().unwrap_err();
    assert_eq!(error.code(), "work-not-ready");
    assert_eq!(f.started_cwds().len(), 1);
}

impl Fixture {
    /// Two accounts with room: with one only, the usage is not read when an account is picked.
    async fn with_free_accounts(&self) {
        for account in self.with_accounts(&["Max", "Pro"]).await {
            self.limits.set(account.id(), 10, 10, Fixture::resets_in(4));
        }
    }

    /// A pass held at its usage reading, which comes before it claims or starts anything.
    async fn pass_held_before_its_claim(
        &self,
    ) -> (
        tokio::task::JoinHandle<nullradix_app::dispatch::pass::PassReport>,
        Arc<Notify>,
    ) {
        let gate = Arc::new(Notify::new());
        *self.limits.hold.lock().unwrap() = Some(gate.clone());
        let pass = tokio::spawn({
            let pass = self.dispatcher.pass.clone();
            async move { pass.run().await }
        });
        self.limits.entered.notified().await;
        (pass, gate)
    }
}

/// A wait for the lock has no event; without the lock the call would end well within this bound.
async fn assert_waits_for_the_pass<T>(person: &mut tokio::task::JoinHandle<T>) {
    let ended = tokio::time::timeout(std::time::Duration::from_secs(1), person).await;
    assert!(ended.is_err(), "the person must wait for the pass");
}

#[tokio::test]
async fn the_pass_and_a_move_into_in_progress_start_the_ticket_once() {
    let f = fixture().await;
    f.with_free_accounts().await;
    let key = f.ready("Both want it", &["auto"]).await;
    let (pass, gate) = f.pass_held_before_its_claim().await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    let mut person = tokio::spawn({
        let service = f.dispatcher.service.clone();
        let (key, actor) = (key.clone(), f.person.clone());
        async move {
            service
                .move_by_person(&key, TicketStatus::InProgress, None, &actor)
                .await
        }
    });
    assert_waits_for_the_pass(&mut person).await;
    assert!(f.started_cwds().is_empty());
    gate.notify_one();
    let report = pass.await.unwrap();
    assert_eq!(report.started, [key.clone()], "{report:?}");
    // the ticket is in progress under a run: the move is refused, not a second start
    let error = person.await.unwrap().unwrap_err();
    assert_eq!(error.code(), "ticket-run-under-way");
    assert_eq!(f.started_cwds().len(), 1);
}

#[tokio::test]
async fn the_pass_and_a_move_into_in_planning_plan_the_ticket_once() {
    let f = fixture().await;
    f.with_free_accounts().await;
    f.auto_planning(5).await;
    // the first pass sets the clock of the automation; only newer tickets are taken up
    assert!(f.dispatcher.pass.run().await.planned.is_empty());
    f.advance(1);
    let key = f.unplanned("Plan me", None).await;
    let (pass, gate) = f.pass_held_before_its_claim().await;
    assert_eq!(f.record(&key).await.planning_claim, None);
    let mut person = tokio::spawn({
        let service = f.dispatcher.service.clone();
        let (key, actor) = (key.clone(), f.person.clone());
        async move {
            service
                .move_by_person(&key, TicketStatus::InPlanning, None, &actor)
                .await
        }
    });
    assert_waits_for_the_pass(&mut person).await;
    assert!(f.plan_runs(&key).await.is_empty());
    gate.notify_one();
    let report = pass.await.unwrap();
    assert_eq!(report.planned, [key.clone()], "{report:?}");
    let error = person.await.unwrap().unwrap_err();
    assert_eq!(error.code(), "ticket-run-under-way");
    assert_eq!(f.plan_runs(&key).await.len(), 1);
    assert_eq!(f.started_cwds().len(), 1);
}

#[tokio::test]
async fn a_person_start_with_a_setup_reports_setting_up_and_the_run_follows() {
    let f = fixture().await;
    f.configure(|config| {
        setup_config(config);
        config.enabled = false;
    })
    .await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let key = f.ready("Build", &["manual"]).await;
    let started = f.dispatcher.service.start_work(&key).await.unwrap();
    assert_eq!(
        started,
        nullradix_app::dispatch::control::WorkStart::SettingUp
    );
    f.setup.entered.notified().await;
    assert!(f.started_cwds().is_empty());
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    assert_eq!(f.started_cwds().len(), 1);
    let runs = f.runs.active().await.unwrap();
    let trigger = runs[0].dispatch().unwrap().trigger;
    assert_eq!(trigger, nullradix_domain::RunTrigger::Manual);
}

#[tokio::test]
async fn a_person_start_of_a_ticket_that_is_planned_but_not_ready_names_what_is_missing() {
    let f = fixture().await;
    let key = f.unplanned_with("Half planned", None, &["manual"]).await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        plan: Some(String::from("Do it.")),
        status: Some(String::from("planned")),
        needs_planning: Some(false),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    let before = f.record(&key).await;
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "work-not-ready");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Invalid);
    assert_eq!(error.message(), "no handbook");
    assert_eq!(f.record(&key).await, before);
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_person_start_in_a_folder_a_run_works_in_is_refused_as_busy() {
    let f = fixture().await;
    let first = f.ready("First", &["manual"]).await;
    f.dispatcher.service.start_work(&first).await.unwrap();
    let second = f.ready("Same folder", &["manual"]).await;
    f.joined(&second).await;
    let before = f.record(&second).await;
    let error = f.dispatcher.service.start_work(&second).await.unwrap_err();
    assert_eq!(error.code(), "work-folder-busy");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
    assert_eq!(f.record(&second).await, before);
    assert_eq!(f.started_cwds().len(), 1);
}

#[tokio::test]
async fn a_person_start_with_no_account_free_says_so_once_and_leaves_the_ticket() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    f.limits
        .set(accounts[0].id(), 95, 10, Fixture::resets_in(3));
    f.limits
        .set(accounts[1].id(), 20, 91, Fixture::resets_in(5));
    let key = f.ready("Build", &["manual"]).await;
    let before = f.record(&key).await;
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "dispatch-no-account");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
    let message = error.message();
    assert!(
        message.starts_with("no account free (default: disabled; max: full"),
        "{message}"
    );
    assert!(!message.contains("waits"), "{message}");
    assert_eq!(f.record(&key).await, before);
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_person_start_the_runner_cannot_make_is_unavailable_and_gives_the_ticket_back() {
    let f = fixture().await;
    f.machine.fail_create.store(true, Ordering::SeqCst);
    let key = f.ready("Build", &["manual"]).await;
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "work-start-failed");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Unavailable);
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert_eq!(record.assignee, None);
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_person_start_while_the_daemon_shuts_down_is_unavailable_not_unready() {
    let f = fixture().await;
    let key = f.ready("Build", &["manual"]).await;
    f.dispatcher
        .starter
        .shutdown(std::time::Duration::from_secs(30))
        .await;
    let before = f.record(&key).await;
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "work-start-failed");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Unavailable);
    assert_eq!(f.record(&key).await, before);
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_ticket_changed_while_a_person_start_prepares_is_a_conflict_and_stays_as_changed() {
    let f = fixture().await;
    let key = f.ready("Build", &["manual"]).await;
    // a person renames the ticket after the start read it, before the claim
    *f.hook.rename_on_get.lock().unwrap() = Some((key.clone(), 2));
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "work-start-conflict");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
    let record = f.record(&key).await;
    assert_eq!(record.title.as_str(), "Renamed");
    assert_eq!(record.status, TicketStatus::Planned);
    assert_eq!(record.assignee, None);
    assert!(f.started_cwds().is_empty());
}

impl Fixture {
    async fn move_by_person(
        &self,
        key: &str,
        to: TicketStatus,
    ) -> Result<nullradix_app::tickets::TicketView, AppError> {
        self.dispatcher
            .service
            .move_by_person(key, to, None, &self.person)
            .await
    }

    /// A ticket with a plan, a handbook and acceptance, back in backlog.
    async fn backlog_with_a_plan(&self, title: &str) -> String {
        let key = self.ready(title, &["manual"]).await;
        let version = self.record(&key).await.version;
        let patch = TicketPatch {
            status: Some(String::from("backlog")),
            ..TicketPatch::default()
        };
        self.tickets
            .update(&key, &patch, &self.person, version, FORCE)
            .await
            .unwrap();
        key
    }
}

#[tokio::test]
async fn moving_into_in_planning_starts_a_plan_run() {
    let f = fixture().await;
    // the dispatcher is off and the ticket opts out; a person's move still plans
    let key = f.unplanned_with("Plan me", None, &["manual"]).await;
    let view = f
        .move_by_person(&key, TicketStatus::InPlanning)
        .await
        .unwrap();
    assert_eq!(view.ticket.record().status, TicketStatus::InPlanning);
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::InPlanning);
    assert_eq!(
        record.planning_claim.as_ref().map(|claim| claim.0.as_str()),
        Some(AGENT_P1)
    );
    let runs = f.plan_runs(&key).await;
    assert_eq!(runs.len(), 1);
    let dispatch = runs[0].dispatch().unwrap();
    assert_eq!(dispatch.kind, RunKind::Plan);
    assert_eq!(dispatch.trigger, nullradix_domain::RunTrigger::Manual);
    assert_eq!(f.dispatcher.service.status(None).await.unwrap().planning, 1);
}

#[tokio::test]
async fn moving_into_in_progress_starts_the_work() {
    let f = fixture().await;
    let key = f.ready("Hand work", &["manual"]).await;
    let view = f
        .move_by_person(&key, TicketStatus::InProgress)
        .await
        .unwrap();
    assert_eq!(view.ticket.record().status, TicketStatus::InProgress);
    assert_eq!(
        view.ticket.record().assignee.as_deref(),
        Some("worker-ARC-0001")
    );
    let runs = f.runs.active().await.unwrap();
    assert_eq!(runs.len(), 1);
    let dispatch = runs[0].dispatch().unwrap();
    assert_eq!(dispatch.kind, RunKind::Work);
    assert_eq!(dispatch.trigger, nullradix_domain::RunTrigger::Manual);
    assert_eq!(f.started_cwds().len(), 1);
}

#[tokio::test]
async fn a_refused_start_leaves_the_ticket_unmoved() {
    let f = fixture().await;
    // not planned: the work cannot start, and the ticket does not move to In Progress
    let key = f.unplanned_with("Not planned", None, &["manual"]).await;
    let before = f.record(&key).await;
    let error = f
        .move_by_person(&key, TicketStatus::InProgress)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "work-not-ready");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Invalid);
    assert_eq!(f.record(&key).await, before);
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_paused_dispatcher_refuses_a_move_that_starts_a_run_and_moves_nothing() {
    let f = fixture().await;
    let plan = f.unplanned_with("Plan me", None, &["manual"]).await;
    let build = f.ready("Hand work", &["manual"]).await;
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(15))
        .await
        .unwrap();
    for (key, to) in [
        (&plan, TicketStatus::InPlanning),
        (&build, TicketStatus::InProgress),
    ] {
        let before = f.record(key).await;
        let error = f.move_by_person(key, to).await.unwrap_err();
        assert_eq!(error.code(), "dispatch-paused", "{key}");
        assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
        assert_eq!(f.record(key).await, before, "{key}");
    }
    assert!(f.plan_runs(&plan).await.is_empty());
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_move_with_a_stale_version_starts_nothing() {
    let f = fixture().await;
    let key = f.ready("Hand work", &["manual"]).await;
    let stale = f.record(&key).await.version;
    f.tickets
        .update(
            &key,
            &TicketPatch {
                description: Some(String::from("Changed meanwhile.")),
                ..TicketPatch::default()
            },
            &f.person,
            stale,
            FORCE,
        )
        .await
        .unwrap();
    let before = f.record(&key).await;
    for to in [TicketStatus::InPlanning, TicketStatus::InProgress] {
        let error = f
            .dispatcher
            .service
            .move_by_person(&key, to, Some(stale), &f.person)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "version-conflict");
    }
    assert_eq!(f.record(&key).await, before);
    assert!(f.plan_runs(&key).await.is_empty());
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_ticket_with_a_run_cannot_be_moved() {
    let f = fixture().await;
    let working = f.ready("Hand work", &["manual"]).await;
    f.move_by_person(&working, TicketStatus::InProgress)
        .await
        .unwrap();
    let planning = f.unplanned_with("Plan me", None, &["manual"]).await;
    f.move_by_person(&planning, TicketStatus::InPlanning)
        .await
        .unwrap();
    for key in [&working, &planning] {
        for to in [TicketStatus::InPlanning, TicketStatus::InProgress] {
            let before = f.record(key).await;
            let error = f.move_by_person(key, to).await.unwrap_err();
            assert_eq!(error.code(), "ticket-run-under-way", "{key} {to:?}");
            assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
            assert_eq!(f.record(key).await, before, "{key} {to:?}");
        }
    }
    assert_eq!(f.plan_runs(&planning).await.len(), 1);
    // one work run and one plan run started; none of the refused moves another
    assert_eq!(f.started_cwds().len(), 2);
    // a plan run that ended but is not settled yet still holds its ticket
    f.end_run(&planning, RunOutcome::Succeeded, Some(0), None)
        .await;
    let error = f
        .move_by_person(&planning, TicketStatus::InPlanning)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "ticket-run-under-way");
}

#[tokio::test]
async fn a_ticket_in_planning_without_a_run_cannot_be_moved_into_planning_again() {
    let f = fixture().await;
    let key = f.unplanned_with("Plan me", None, &["manual"]).await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in-planning")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    let before = f.record(&key).await;
    let error = f
        .move_by_person(&key, TicketStatus::InPlanning)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "ticket-run-under-way");
    assert_eq!(f.record(&key).await, before);
    assert!(f.plan_runs(&key).await.is_empty());
}

#[tokio::test]
async fn a_move_that_starts_no_run_is_not_for_this_path() {
    let f = fixture().await;
    let key = f.ready("Hand work", &["manual"]).await;
    let before = f.record(&key).await;
    let error = f
        .move_by_person(&key, TicketStatus::Backlog)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "move-starts-no-run");
    assert_eq!(f.record(&key).await, before);
}

#[tokio::test]
async fn a_failed_plan_run_leaves_in_planning() {
    let f = fixture().await;
    let key = f.unplanned_with("Plan me", None, &["manual"]).await;
    f.move_by_person(&key, TicketStatus::InPlanning)
        .await
        .unwrap();
    // the fake Claude ends without saving a plan
    let run = f.end_run(&key, RunOutcome::Failed, Some(1), None).await;
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Other));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Backlog);
    assert_eq!(record.planning_claim, None);
    let bodies = f.marked(&key, SystemMarker::PlanEmpty).await;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0].contains("ARC-0001 goes back to backlog."),
        "{bodies:?}"
    );
    // the ticket can be moved again
    f.move_by_person(&key, TicketStatus::InPlanning)
        .await
        .unwrap();
    assert_eq!(f.plan_runs(&key).await.len(), 2);
}

#[tokio::test]
async fn a_plan_run_without_a_new_plan_returns_a_ticket_with_a_plan_to_planned() {
    let f = fixture().await;
    let key = f.backlog_with_a_plan("Plan again").await;
    f.move_by_person(&key, TicketStatus::InPlanning)
        .await
        .unwrap();
    assert_eq!(f.record(&key).await.status, TicketStatus::InPlanning);
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert_eq!(record.plan, "Do it.");
    let bodies = f.marked(&key, SystemMarker::PlanEmpty).await;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0].contains("ARC-0001 goes back to planned."),
        "{bodies:?}"
    );
}

#[tokio::test]
async fn a_plan_run_that_asks_a_question_returns_the_ticket_it_left_in_planning() {
    let f = fixture().await;
    let key = f.unplanned_with("Plan me", None, &["manual"]).await;
    f.move_by_person(&key, TicketStatus::InPlanning)
        .await
        .unwrap();
    let input = NewQuestion {
        title: String::from("Which database?"),
        tickets: vec![key.clone()],
        ..NewQuestion::default()
    };
    f.questions
        .create(
            f.board.project(),
            &input,
            Author::default(),
            false,
            &f.person,
        )
        .await
        .unwrap();
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Question));
    assert_eq!(f.record(&key).await.status, TicketStatus::Backlog);
    // the marker only tells the run's comment apart; the text must not call a question empty
    let bodies = f.marked(&key, SystemMarker::PlanEmpty).await;
    assert_eq!(
        bodies,
        [format!(
            "[dispatch] question: planning asked question ARC-Q0001.\nARC-0001 goes back to backlog.\n\nRun: {run}"
        )]
    );
}

#[tokio::test]
async fn a_saved_plan_of_a_run_a_move_started_leaves_the_ticket_planned() {
    let f = fixture().await;
    let key = f.unplanned_with("Plan me", None, &["manual"]).await;
    f.move_by_person(&key, TicketStatus::InPlanning)
        .await
        .unwrap();
    f.write_plan(&key, AGENT_P1).await;
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert!(f.marked(&key, SystemMarker::PlanEmpty).await.is_empty());
}

#[tokio::test]
async fn a_manual_ticket_started_by_a_move_is_merged() {
    let f = fixture().await;
    f.configure(|config| config.review_before_merge = false)
        .await;
    let key = f.ready("Hand work", &["manual"]).await;
    f.move_by_person(&key, TicketStatus::InProgress)
        .await
        .unwrap();
    f.agent_changes(&key, "done", None).await;
    f.finish_run(&key).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.jobs_of(&key).await.len(), 1, "{report:?}");
}

#[tokio::test]
async fn a_merge_under_way_refuses_a_move_that_starts_a_run() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    // the conflict waits for a session the paused dispatcher may not start; the run is settled
    f.dispatcher
        .service
        .pause(nullradix_app::dispatch::control::PauseFor::Minutes(15))
        .await
        .unwrap();
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    f.dispatcher.service.resume().await.unwrap();
    assert!(f.job(&key).await.phase.active());
    assert!(f.active_runs().await.is_empty());
    for to in [TicketStatus::InPlanning, TicketStatus::InProgress] {
        let before = f.record(&key).await;
        let error = f.move_by_person(&key, to).await.unwrap_err();
        assert_eq!(error.code(), "ticket-run-under-way", "{to:?}");
        assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
        assert!(error.message().contains("a merge under way"), "{error:?}");
        assert_eq!(f.record(&key).await, before, "{to:?}");
    }
    assert!(f.plan_runs(&key).await.is_empty());
    // the work run of the finished ticket is the only one that started
    assert_eq!(f.started_cwds().len(), 1);
}

#[tokio::test]
async fn a_setup_under_way_refuses_a_move_that_starts_a_run() {
    let f = fixture().await;
    f.configure(|config| {
        setup_config(config);
        config.enabled = false;
    })
    .await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let key = f.ready("Build", &["manual"]).await;
    let started = f.dispatcher.service.start_work(&key).await.unwrap();
    assert_eq!(
        started,
        nullradix_app::dispatch::control::WorkStart::SettingUp
    );
    f.setup.entered.notified().await;
    assert!(f.dispatcher.starter.launching_keys().contains(&key));
    for to in [TicketStatus::InPlanning, TicketStatus::InProgress] {
        let before = f.record(&key).await;
        let error = f.move_by_person(&key, to).await.unwrap_err();
        assert_eq!(error.code(), "ticket-run-under-way", "{to:?}");
        assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
        assert!(
            error.message().contains("a setup or checks under way"),
            "{error:?}"
        );
        assert_eq!(f.record(&key).await, before, "{to:?}");
    }
    assert!(f.plan_runs(&key).await.is_empty());
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    // the refused moves started nothing: the one run is the one the setup was for
    assert_eq!(f.started_cwds().len(), 1);
    assert_eq!(f.active_runs().await.len(), 1);
}

#[tokio::test]
async fn checks_under_way_refuse_a_move_that_starts_a_run() {
    let f = fixture().await;
    f.configure(|config| {
        config.autopilot.enabled = true;
        config.checks = vec![check_step("cargo test", true)];
    })
    .await;
    f.enable().await;
    let gate = Arc::new(Notify::new());
    *f.checks.release.lock().unwrap() = Some(gate.clone());
    let key = f.start_tickets(1).await.remove(0);
    f.agent_changes(&key, "done", None).await;
    f.finish_run(&key).await;
    f.dispatcher.pass.run().await;
    f.checks.entered.notified().await;
    assert!(f.dispatcher.starter.launching_keys().contains(&key));
    for to in [TicketStatus::InPlanning, TicketStatus::InProgress] {
        let before = f.record(&key).await;
        let error = f.move_by_person(&key, to).await.unwrap_err();
        assert_eq!(error.code(), "ticket-run-under-way", "{to:?}");
        assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
        // the run waits for its checks, so it is not evaluated yet
        assert!(
            error
                .message()
                .contains("a work run that is not evaluated yet"),
            "{error:?}"
        );
        assert_eq!(f.record(&key).await, before, "{to:?}");
    }
    assert!(f.plan_runs(&key).await.is_empty());
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    assert_eq!(f.started_cwds().len(), 1);
}

#[tokio::test]
async fn a_person_start_that_fails_after_the_claim_counts_as_an_attempt_like_the_dispatchers() {
    let f = fixture().await;
    f.machine.fail_create.store(true, Ordering::SeqCst);
    let key = f.ready("Build", &["manual"]).await;
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "work-start-failed");
    let after_first = f.record(&key).await;
    assert_eq!(after_first.assignee, None, "the claim was given back");
    assert_eq!(after_first.status, TicketStatus::Planned);
    // the comment is the one the dispatcher writes for a failed start, and it is the count
    assert_eq!(
        f.abort_bodies(&key).await,
        [
            "[dispatch] abort: attempt 1/2: the worker could not be started: git is broken.\nThe ticket goes back to planned."
        ]
    );
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "work-start-failed");
    let last = f.record(&key).await;
    assert_eq!(last.status, TicketStatus::Blocked);
    assert_eq!(last.assignee, None);
    assert_eq!(
        last.blocked_reason.as_deref(),
        Some("Automatic implementation aborted 2 times - please look at it")
    );
    let bodies = f.abort_bodies(&key).await;
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    assert!(bodies[1].contains("attempt 2/2"), "{bodies:?}");
    assert!(
        bodies[1].contains("the ticket goes to blocked."),
        "{bodies:?}"
    );
}

#[tokio::test]
async fn a_move_into_in_progress_that_fails_after_the_claim_counts_an_attempt_and_stays_put() {
    let f = fixture().await;
    f.machine.fail_create.store(true, Ordering::SeqCst);
    let key = f.ready("Build", &["manual"]).await;
    let error = f
        .move_by_person(&key, TicketStatus::InProgress)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "work-start-failed");
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert_eq!(record.assignee, None);
    assert_eq!(
        f.abort_bodies(&key).await,
        [
            "[dispatch] abort: attempt 1/2: the worker could not be started: git is broken.\nThe ticket goes back to planned."
        ]
    );
}

impl Fixture {
    /// Two accounts, both full: the first by its five hours, the second by its week.
    async fn with_no_account_free(&self) -> Vec<Account> {
        let accounts = self.with_accounts(&["Max", "Pro"]).await;
        self.limits
            .set(accounts[0].id(), 95, 10, Fixture::resets_in(3));
        self.limits
            .set(accounts[1].id(), 20, 91, Fixture::resets_in(5));
        accounts
    }

    /// Room on both accounts again.
    fn free_the_accounts(&self, accounts: &[Account]) {
        for account in accounts {
            self.limits.set(account.id(), 10, 10, Fixture::resets_in(4));
        }
    }
}

/// What a start says when no account is free: one text, the reason of the account choice.
fn assert_no_account_free(error: &AppError) {
    assert_eq!(error.code(), "dispatch-no-account");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
    let message = error.message();
    assert!(
        message.starts_with("no account free (default: disabled; max: full"),
        "{message}"
    );
    assert!(!message.contains("Claude account"), "{message}");
}

#[tokio::test]
async fn a_plan_start_with_no_account_free_says_so_once_and_leaves_the_ticket() {
    let f = fixture().await;
    f.with_no_account_free().await;
    let key = f.unplanned_with("Plan me", None, &["manual"]).await;
    let before = f.record(&key).await;
    let error = f.dispatcher.service.start_planning(&key).await.unwrap_err();
    assert_no_account_free(&error);
    assert_eq!(f.record(&key).await, before);
    assert!(f.plan_runs(&key).await.is_empty());
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_move_into_in_planning_with_no_account_free_says_so_and_moves_nothing() {
    let f = fixture().await;
    f.with_no_account_free().await;
    let key = f.unplanned_with("Plan me", None, &["manual"]).await;
    let before = f.record(&key).await;
    let error = f
        .move_by_person(&key, TicketStatus::InPlanning)
        .await
        .unwrap_err();
    assert_no_account_free(&error);
    assert_eq!(f.record(&key).await, before);
    assert!(f.plan_runs(&key).await.is_empty());
}

#[tokio::test]
async fn automatic_planning_with_no_account_free_waits_without_pausing_itself() {
    let f = fixture().await;
    let accounts = f.with_no_account_free().await;
    f.auto_planning(5).await;
    assert!(f.dispatcher.pass.run().await.planned.is_empty());
    f.advance(1);
    let key = f.unplanned("Plan me", None).await;
    let report = f.dispatcher.pass.run().await;
    // a busy account is no fault of the ticket and no environment fault: nothing is marked
    assert!(
        report.planned.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    assert!(f.plan_runs(&key).await.is_empty());
    f.free_the_accounts(&accounts);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [key], "{report:?}");
}

#[tokio::test]
async fn a_research_start_with_no_account_free_says_so() {
    let f = fixture().await;
    f.with_no_account_free().await;
    let key = f.open_question("Which database?").await;
    let error = f.dispatcher.service.start_research(&key).await.unwrap_err();
    assert_no_account_free(&error);
    assert!(f.research_runs(&key).await.is_empty());
}

#[tokio::test]
async fn automatic_research_with_no_account_free_waits_without_pausing_itself() {
    let f = fixture().await;
    let accounts = f.with_no_account_free().await;
    f.auto_research(5, 5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    let key = f.open_question("Which database?").await;
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.research.is_empty() && report.errors.is_empty(),
        "{report:?}"
    );
    let research = f.dispatcher.service.overview(None).await.unwrap().research;
    assert_eq!(research.automation.retry_at, None);
    f.free_the_accounts(&accounts);
    assert_eq!(f.dispatcher.pass.run().await.research, [key]);
}

/// Checkouts that are none: the repository is known, its folder on the runner is not.
struct NoCheckouts(Arc<Store>);

#[async_trait]
impl nullradix_app::repositories::CheckoutRepository for NoCheckouts {
    async fn find(
        &self,
        runner: Id<Runner>,
        key: &nullradix_domain::CheckoutPath,
    ) -> Result<Option<(nullradix_domain::Repository, nullradix_domain::Checkout)>, AppError> {
        nullradix_app::repositories::CheckoutRepository::find(self.0.as_ref(), runner, key).await
    }

    async fn insert(
        &self,
        repository: &nullradix_domain::Repository,
        checkout: &nullradix_domain::Checkout,
    ) -> Result<Change, AppError> {
        nullradix_app::repositories::CheckoutRepository::insert(
            self.0.as_ref(),
            repository,
            checkout,
        )
        .await
    }

    async fn list(&self) -> Result<Vec<nullradix_app::repositories::RepositorySummary>, AppError> {
        Ok(Vec::new())
    }
}

fn a_commit(subject: &str) -> nullradix_app::commits::BranchCommit {
    nullradix_app::commits::BranchCommit {
        hash: format!("{:0>40}", subject.len()),
        author: String::from("Ann"),
        at: Timestamp::from_millis(START),
        subject: subject.to_owned(),
    }
}

impl Fixture {
    /// The review of the same store, whose runner knows no checkout folder.
    async fn reviews_without_checkouts(&self) -> ReviewService {
        let runners = Arc::new(
            RunnerService::start(
                self.store.clone(),
                Arc::new(NoCheckouts(self.store.clone())),
                self.machine.clone(),
                self.clock.clone(),
                Arc::new(UuidV7Generator),
                ChangeSignal::new(),
            )
            .await
            .unwrap(),
        );
        ReviewService::new(ReviewParts {
            tickets: self.tickets.clone(),
            worktrees: self.store.clone(),
            runners,
            reviews: self.store.clone(),
            merge_jobs: self.store.clone(),
            clock: self.clock.clone(),
            ids: Arc::new(UuidV7Generator),
            signal: ChangeSignal::new(),
        })
    }

    fn commits_asked(&self) -> Vec<CommitRequest> {
        self.machine.commits_asked.lock().unwrap().clone()
    }

    /// The runner finds these commits for the next requests.
    fn git_lists(&self, subjects: &[&str]) {
        let commits = subjects.iter().map(|subject| a_commit(subject)).collect();
        *self.machine.commits.lock().unwrap() = Some(CommitsRead::Commits(commits));
    }

    /// A ticket for `target` that was merged while its branch and worktree stayed.
    async fn merged_but_linked(&self, target: &str) -> String {
        *self.git.deletion.lock().unwrap() = Some(BranchDeletion::Kept(String::from(
            "branch b stays: it has new commits since the merge",
        )));
        self.enable().await;
        let key = self.ready("Targeted", &["auto"]).await;
        self.tickets
            .update(
                &key,
                &TicketPatch {
                    target_branch: Some(Some(target.to_owned())),
                    ..TicketPatch::default()
                },
                &self.person,
                self.record(&key).await.version,
                FORCE,
            )
            .await
            .unwrap();
        self.dispatcher.pass.run().await;
        self.agent_changes(&key, "done", None).await;
        self.finish_run(&key).await;
        *self.git.created.lock().unwrap() = Some(format!("origin/{target}"));
        let report = self.dispatcher.pass.run().await;
        assert_eq!(report.merged, vec![key.clone()], "{report:?}");
        assert!(self.record(&key).await.branch.is_some());
        key
    }
}

#[tokio::test]
async fn the_commits_of_a_started_ticket_are_read_from_its_branch_in_the_repository_checkout() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    f.git_lists(&["Second", "First"]);
    let view = f.reviews.commits(&key).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Ok, "{view:?}");
    assert_eq!(view.reason, None);
    let subjects: Vec<&str> = view
        .commits
        .iter()
        .map(|commit| commit.subject.as_str())
        .collect();
    assert_eq!(subjects, ["Second", "First"]);
    let record = f.record(&key).await;
    assert_eq!(
        f.commits_asked(),
        [CommitRequest {
            root: ROOT.to_owned(),
            range: CommitRange::Branch {
                branch: record.branch.unwrap(),
                target: record
                    .target_branch
                    .map(|target| target.as_str().to_owned()),
            },
        }]
    );
}

#[tokio::test]
async fn a_ticket_without_branch_and_merge_has_no_commits_to_read() {
    let f = fixture().await;
    let idle = f.ready("Not started", &[]).await;
    let view = f.reviews.commits(&idle).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Unavailable);
    assert_eq!(view.reason.as_deref(), Some(NO_BRANCH_NO_COMMIT));
    assert!(view.commits.is_empty());
    assert!(f.commits_asked().is_empty());
    let missing = f.reviews.commits("ARC-0099").await.unwrap_err();
    assert_eq!(missing.code(), "ticket-not-found");
}

#[tokio::test]
async fn once_the_links_are_gone_the_commits_come_from_the_merge_commit_of_the_newest_job() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.record(&key).await.branch, None);
    f.git_lists(&["Landed"]);
    let view = f.reviews.commits(&key).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Ok, "{view:?}");
    assert_eq!(view.commits.len(), 1);
    assert_eq!(
        f.commits_asked(),
        [CommitRequest {
            root: ROOT.to_owned(),
            range: CommitRange::Merged {
                commit: String::from("abc1234"),
                kept: None,
            },
        }]
    );
}

#[tokio::test]
async fn a_merged_ticket_that_keeps_its_links_reads_the_merge_and_what_its_branch_gained_since() {
    let f = fixture().await;
    let key = f.merged_but_linked("release/1").await;
    let name = f.record(&key).await.branch.unwrap();
    f.git_lists(&["Landed"]);
    f.reviews.commits(&key).await.unwrap();
    let asked = f.commits_asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].range,
        CommitRange::Merged {
            commit: String::from("abc1234"),
            kept: Some(KeptBranch {
                name,
                target: Some(String::from("release/1")),
            }),
        }
    );
}

#[tokio::test]
async fn a_merge_commit_that_is_no_commit_id_is_never_given_to_the_runner() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.dispatcher.pass.run().await;
    f.rewrite_job(&key, |job| {
        let mut record = job.record().clone();
        record.merged_commit = Some(String::from("--all"));
        nullradix_domain::MergeJob::restore(record)
    })
    .await;
    let view = f.reviews.commits(&key).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Unavailable);
    assert_eq!(
        view.reason.as_deref(),
        Some("the merged commit of the ticket is not a commit id")
    );
    assert!(f.commits_asked().is_empty());
}

#[tokio::test]
async fn a_branch_or_merge_commit_the_runner_does_not_find_is_unavailable() {
    let f = fixture().await;
    f.enable().await;
    let started = f.start_tickets(1).await.remove(0);
    let view = f.reviews.commits(&started).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Unavailable);
    assert_eq!(
        view.reason.as_deref(),
        Some("the branch is not in the repository")
    );

    let g = fixture().await;
    let merged = g.finished_ticket().await;
    g.dispatcher.pass.run().await;
    let view = g.reviews.commits(&merged).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Unavailable);
    assert_eq!(
        view.reason.as_deref(),
        Some("the merge commit is not in the repository")
    );
}

#[tokio::test]
async fn a_problem_with_git_is_a_failed_view_and_any_other_error_stays_an_error() {
    let f = fixture().await;
    f.enable().await;
    let key = f.start_tickets(1).await.remove(0);
    *f.machine.commits_error.lock().unwrap() =
        Some(AppError::invalid("git-failed", "git is not installed"));
    let view = f.reviews.commits(&key).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Failed);
    assert_eq!(view.reason.as_deref(), Some("git is not installed"));
    assert!(view.commits.is_empty());

    *f.machine.commits_error.lock().unwrap() = Some(AppError::invalid(
        "review-branch-invalid",
        "\"-x\" is not a branch name a review can use",
    ));
    let view = f.reviews.commits(&key).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Failed);

    *f.machine.commits_error.lock().unwrap() =
        Some(AppError::unavailable("runner-failed", "the runner is gone"));
    let error = f.reviews.commits(&key).await.unwrap_err();
    assert_eq!(error.code(), "runner-failed");
}

#[tokio::test]
async fn without_a_checkout_on_the_runner_there_is_nothing_to_read() {
    let f = fixture().await;
    f.enable().await;
    let started = f.start_tickets(1).await.remove(0);
    let reviews = f.reviews_without_checkouts().await;
    let view = reviews.commits(&started).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Unavailable);
    assert_eq!(
        view.reason.as_deref(),
        Some("the repository has no checkout on its runner and no merged commit")
    );

    let g = fixture().await;
    let merged = g.finished_ticket().await;
    g.dispatcher.pass.run().await;
    let reviews = g.reviews_without_checkouts().await;
    let view = reviews.commits(&merged).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Unavailable);
    assert_eq!(
        view.reason.as_deref(),
        Some("the repository has no checkout on its runner")
    );
    assert!(f.commits_asked().is_empty() && g.commits_asked().is_empty());
}

#[tokio::test]
async fn a_ticket_started_again_after_its_merge_reads_its_new_branch() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.record(&key).await.branch, None);
    f.agent_changes(&key, "planned", None).await;
    f.worktrees
        .start(&key, f.local, ROOT, StartMode::New, false, false, &f.person)
        .await
        .unwrap();
    let record = f.record(&key).await;
    let branch = record.branch.clone().unwrap();
    f.git_lists(&["Again"]);
    let view = f.reviews.commits(&key).await.unwrap();
    assert_eq!(view.status, CommitsStatus::Ok, "{view:?}");
    let asked = f.commits_asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].range,
        CommitRange::Branch {
            branch,
            target: record
                .target_branch
                .map(|target| target.as_str().to_owned()),
        }
    );
}

const OTHER_ROOT: &str = if cfg!(windows) {
    "C:/work/bridges"
} else {
    "/work/bridges"
};

impl Fixture {
    /// A planned ticket of a second project, `BRD`, on a board with its own checkout.
    async fn ready_of_bridges(&self, title: &str) -> String {
        let (project, board) = self.bridges_board().await;
        self.ready_on(project, board, title, &["auto"], None).await
    }

    /// A backlog ticket of `BRD` needing planning; its board is made on first use.
    async fn unplanned_of_bridges(&self, title: &str) -> String {
        let (project, board) = self.bridges_board().await;
        let input = NewTicket {
            title: title.to_owned(),
            labels: vec![String::from("auto")],
            ..NewTicket::default()
        };
        self.tickets
            .create(project, board, &input, &self.person, FORCE)
            .await
            .unwrap()
            .ticket
            .key()
            .to_string()
    }

    /// The project `BRD` and its board with a checkout of its own; made once.
    async fn bridges_board(&self) -> (Id<nullradix_domain::Project>, Id<Board>) {
        if let Some(found) = *self.bridges.lock().unwrap() {
            return found;
        }
        let signal = ChangeSignal::new();
        let ids = Arc::new(UuidV7Generator);
        let projects = ProjectService::new(
            self.store.clone(),
            self.clock.clone(),
            ids.clone(),
            signal.clone(),
        );
        let boards = BoardService::new(
            self.store.clone(),
            self.store.clone(),
            self.store.clone(),
            self.runners.clone(),
            self.clock.clone(),
            ids,
            signal,
        );
        let project = projects.create("BRD", "Bridges").await.unwrap();
        let created = boards
            .create(project.id(), "Main", &self.person)
            .await
            .unwrap();
        let board = boards
            .set_repository(
                project.id(),
                created.board.id(),
                self.local,
                OTHER_ROOT,
                Version::INITIAL,
            )
            .await
            .unwrap()
            .board;
        self.machine
            .folders
            .lock()
            .unwrap()
            .insert(OTHER_ROOT.to_owned());
        let found = (project.id(), board.id());
        *self.bridges.lock().unwrap() = Some(found);
        found
    }

    /// The runner reports the run of the ticket as ended with this cost.
    async fn finish_costing(&self, key: &str, cost_usd: f64) {
        let filter = RunFilter {
            subject_key: Some(key.to_owned()),
            ..RunFilter::default()
        };
        let runs = nullradix_app::runs::RunRepository::find(self.store.as_ref(), &filter, 1);
        let run = runs.await.unwrap().remove(0);
        let end = RunEnd {
            exit_code: Some(0),
            error: None,
        };
        let result = RunResult {
            session_id: None,
            usage: Some(nullradix_domain::RunUsage {
                cost_usd: Some(cost_usd),
                ..nullradix_domain::RunUsage::default()
            }),
            denied_count: None,
            abort: None,
            outcome: None,
        };
        let next = run
            .finished_with(
                RunOutcome::Succeeded,
                end,
                Some(result),
                Timestamp::from_millis(START + 1),
            )
            .unwrap();
        nullradix_app::runs::RunRepository::update(self.store.as_ref(), &next, run.version())
            .await
            .unwrap();
    }

    /// A ticket that is started, done and ended with a cost; the next pass settles it.
    async fn spend(&self, title: &str, cost_usd: f64) -> String {
        let key = self.ready(title, &["auto"]).await;
        let report = self.dispatcher.pass.run().await;
        assert_eq!(report.started, [key.clone()], "{report:?}");
        self.agent_changes(&key, "done", None).await;
        self.finish_costing(&key, cost_usd).await;
        key
    }

    async fn budget(
        &self,
        scope: &str,
        target: (Option<Id<nullradix_domain::Project>>, Option<Id<Account>>),
        period: &str,
        limit_usd: f64,
    ) -> nullradix_app::budgets::BudgetView {
        self.budgets
            .create(&nullradix_app::budgets::NewBudget {
                scope,
                project_id: target.0,
                account_id: target.1,
                period,
                limit_usd: Some(limit_usd),
                limit_tokens: None,
            })
            .await
            .unwrap()
    }

    async fn warnings(&self) -> Vec<String> {
        let mut lines = self.dispatcher.log.recent(200).await.unwrap();
        lines.retain(|line| line.level == nullradix_app::dispatch::log::LogLevel::Warn);
        lines.into_iter().map(|line| line.message).collect()
    }
}

#[tokio::test]
async fn a_reached_all_runs_budget_holds_every_start_until_a_person_releases_it() {
    let f = fixture().await;
    f.enable().await;
    f.configure(|config| config.wip = 3).await;
    let budget = f.budget("all", (None, None), "day", 0.40).await;
    let id = budget.budget.record().id;
    f.spend("First", 0.4321).await;
    let second = f.ready("Second", &["auto"]).await;
    let unplanned = f.unplanned_with("Not planned yet", None, &[]).await;
    let reason = "day budget of all runs reached (0.43 of 0.40 USD)";
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(report.idle.as_deref(), Some(reason));
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(status.phase, nullradix_domain::DispatcherPhase::Budget);
    assert_eq!(status.message, reason);
    // the log hears of it once, however many passes follow
    f.dispatcher.pass.run().await;
    assert_eq!(f.warnings().await, [reason]);
    // a person's work, plan and research starts are held too
    let error = f.dispatcher.service.start_work(&second).await.unwrap_err();
    assert_eq!(error.code(), "budget-reached");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
    assert_eq!(error.message(), reason);
    let error = f
        .dispatcher
        .service
        .start_planning(&unplanned)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "budget-reached");
    let question = f.open_question("Which database?").await;
    let error = f
        .dispatcher
        .service
        .start_research(&question)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "budget-reached");
    assert_eq!(error.message(), reason);
    assert!(f.research_runs(&question).await.is_empty());
    assert_eq!(f.record(&second).await.assignee, None);
    // a stale release changes nothing, a right one lets the next pass start
    let version = budget.budget.record().version;
    let error = f
        .budgets
        .release(id, Version::from_stored(version.value() + 1))
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    let released = f.budgets.release(id, version).await.unwrap();
    assert_eq!(
        released.standing.state,
        nullradix_domain::BudgetState::Released
    );
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [second], "{report:?}");
    assert_eq!(report.idle, None);
    // released is not reached: there is nothing more to release
    let error = f
        .budgets
        .release(id, released.budget.record().version)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "budget-not-reached");
}

#[tokio::test]
async fn a_budget_that_is_not_reached_cannot_be_released() {
    let f = fixture().await;
    let budget = f.budget("all", (None, None), "month", 100.0).await;
    let error = f
        .budgets
        .release(budget.budget.record().id, budget.budget.record().version)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "budget-not-reached");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
    assert!(f.warnings().await.is_empty());
}

#[tokio::test]
async fn a_budget_at_80_percent_warns_once_and_holds_nothing() {
    let f = fixture().await;
    f.enable().await;
    f.configure(|config| config.wip = 3).await;
    f.budget("all", (None, None), "day", 0.50).await;
    f.spend("First", 0.4321).await;
    let second = f.ready("Second", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [second], "{report:?}");
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.warnings().await,
        ["day budget of all runs at 86 % (0.43 of 0.50 USD)"]
    );
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_ne!(status.phase, nullradix_domain::DispatcherPhase::Budget);
}

#[tokio::test]
async fn the_person_is_told_once_when_a_budget_warns_and_once_when_it_is_reached() {
    let f = fixture().await;
    f.enable().await;
    f.configure(|config| config.wip = 3).await;
    let budget = f.budget("all", (None, None), "day", 0.50).await;
    f.spend("First", 0.4321).await;
    for _ in 0..3 {
        f.dispatcher.pass.run().await;
    }
    let kinds = |f: &Fixture| {
        let notices = f.notices.0.lock().unwrap();
        notices
            .iter()
            .filter(|notice| matches!(notice.subject, NoticeSubject::Budget(_)))
            .map(|notice| (notice.kind, notice.title.clone(), notice.text.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        kinds(&f),
        [(
            NoticeKind::BudgetWarning,
            String::from("Day budget of all runs"),
            String::from("0.43 of 0.50 USD (86 %)")
        )]
    );
    // a lower limit reaches it
    f.budgets
        .update(
            budget.budget.record().id,
            &nullradix_app::budgets::BudgetChanges {
                limit_usd: nullradix_domain::LimitChange::Set(0.40),
                limit_tokens: nullradix_domain::LimitChange::Keep,
            },
            budget.budget.record().version,
        )
        .await
        .unwrap();
    for _ in 0..3 {
        f.dispatcher.pass.run().await;
    }
    let told = kinds(&f);
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[1].0, NoticeKind::BudgetReached);
    assert_eq!(told[1].2, "0.43 of 0.40 USD (108 %)");
}

#[tokio::test]
async fn a_project_budget_holds_only_the_tickets_of_that_project() {
    let f = fixture().await;
    f.enable().await;
    f.configure(|config| config.wip = 3).await;
    f.budget("project", (Some(f.board.project()), None), "month", 0.40)
        .await;
    f.spend("Arches first", 0.4321).await;
    let held = f.ready("Arches second", &["auto"]).await;
    let other = f.ready_of_bridges("Bridges").await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [other], "{report:?}");
    let reason = "month budget of ARC reached (0.43 of 0.40 USD)";
    assert_eq!(f.status_row(&held).await, reason);
    assert_eq!(f.record(&held).await.assignee, None);
    // a person starting it is refused with the same words
    let error = f.dispatcher.service.start_work(&held).await.unwrap_err();
    assert_eq!(error.code(), "budget-reached");
    assert_eq!(error.message(), reason);
    assert_eq!(f.warnings().await, [reason]);
}

#[tokio::test]
async fn the_planning_automation_skips_a_held_project_and_plans_the_others() {
    let f = fixture().await;
    f.enable().await;
    f.configure(|config| config.wip = 3).await;
    f.budget("project", (Some(f.board.project()), None), "month", 0.40)
        .await;
    f.spend("Arches first", 0.4321).await;
    f.auto_planning(5).await;
    f.dispatcher.pass.run().await;
    f.advance(1);
    // the held project comes first by priority: it must not stop the others
    let held = f.unplanned("Arches", Some("urgent")).await;
    let other = f.unplanned_of_bridges("Bridges").await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [other.clone()], "{report:?}");
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(f.plan_runs(&held).await.is_empty());
    // nothing was suspended: the next ticket of the free project is planned in the next pass
    let next = f.unplanned_of_bridges("Bridges again").await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.planned, [next], "{report:?}");
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(f.plan_runs(&held).await.is_empty());
}

#[tokio::test]
async fn an_account_budget_sends_the_next_run_to_another_account() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    let (max, pro) = (&accounts[0], &accounts[1]);
    f.configure(|config| config.wip = 3).await;
    f.limits.set(max.id(), 10, 5, Fixture::resets_in(4));
    f.limits.set(pro.id(), 60, 5, Fixture::resets_in(4));
    f.budget("account", (None, Some(max.id())), "day", 0.40)
        .await;
    let first = f.ready("First", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [first.clone()], "{report:?}");
    assert_eq!(f.run_accounts().await, [Some(max.id().as_uuid())]);
    f.agent_changes(&first, "done", None).await;
    f.finish_costing(&first, 0.4321).await;
    let second = f.ready("Second", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [second.clone()], "{report:?}");
    // max was the freest account; its budget is reached, so pro takes the run
    let used: Vec<_> = f
        .active_runs()
        .await
        .iter()
        .filter_map(|run| run.dispatch().and_then(|dispatch| dispatch.account))
        .collect();
    assert_eq!(used, [pro.id().as_uuid()]);
    let comments = f.comments.list(&second).await.unwrap();
    let body = comments.last().unwrap().comment.body().to_owned();
    assert!(
        body.contains("skipped default: disabled; max: day budget of account Max reached"),
        "{body}"
    );
}

/// A profile of the configuration runs Codex, with the settings Codex allows.
fn make_codex(config: &mut nullradix_domain::DispatcherConfig, name: &str) {
    for profile in &mut config.profiles {
        if profile.name == name {
            profile.agent = nullradix_domain::AgentKind::Codex;
            profile.model = None;
            profile.effort = None;
        }
    }
}

impl Fixture {
    async fn codex_account(&self) -> Account {
        self.accounts
            .create_of_kind(
                "Codex One",
                None,
                nullradix_domain::AccountKind::Codex,
                None,
            )
            .await
            .unwrap()
    }

    /// The last call the runner got, as its arguments and its input.
    fn last_call(&self) -> (nullradix_app::runs::RunSpec, String) {
        let spec = self.machine.specs.lock().unwrap().last().unwrap().clone();
        let input = spec.stdin.clone().unwrap_or_default();
        (spec, input)
    }
}

fn sandbox_of(spec: &nullradix_app::runs::RunSpec) -> &str {
    let at = spec.args.iter().position(|arg| arg == "-s").unwrap();
    &spec.args[at + 1]
}

#[tokio::test]
async fn a_ticket_with_agent_codex_runs_with_a_codex_account_and_records_the_agent() {
    let f = fixture().await;
    f.enable().await;
    let codex = f.codex_account().await;
    let key = f.ready("Labelled", &["auto", "agent:codex"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let (spec, input) = f.last_call();
    assert_eq!(spec.agent, Some(nullradix_domain::AgentKind::Codex));
    assert_eq!(spec.program, "codex");
    assert_eq!(sandbox_of(&spec), "danger-full-access");
    assert!(input.contains("Labelled"), "{input}");
    assert_eq!(
        spec.env.set.get("CODEX_HOME").map(String::as_str),
        codex.config_dir().map(nullradix_domain::ConfigDir::as_str)
    );
    let runs = f.active_runs().await;
    let dispatch = runs[0].dispatch().unwrap();
    assert_eq!(dispatch.profile.agent, nullradix_domain::AgentKind::Codex);
    assert_eq!(dispatch.account, Some(codex.id().as_uuid()));
}

#[tokio::test]
async fn a_ticket_with_agent_codex_waits_without_a_codex_account_and_says_so() {
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Labelled", &["auto", "agent:codex"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert!(f.machine.specs.lock().unwrap().is_empty());
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert_eq!(record.assignee, None);
    let row = f.status_row(&key).await;
    assert!(row.contains("no codex account"), "{row}");
    let error = f.dispatcher.service.start_work(&key).await.unwrap_err();
    assert_eq!(error.code(), "dispatch-no-account");
    assert!(f.machine.specs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_ladder_lift_onto_a_codex_profile_starts_with_a_codex_account() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.max_attempts = 3;
    })
    .await;
    f.codex_account().await;
    let key = f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()]);
    f.time_out(&key).await;
    // the second attempt climbs to large, which now runs Codex
    f.configure(|config| make_codex(config, "large")).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let (spec, _) = f.last_call();
    assert_eq!(spec.agent, Some(nullradix_domain::AgentKind::Codex));
}

#[tokio::test]
async fn a_merge_session_on_a_codex_profile_runs_with_full_access() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    f.conflict_in(&["a.rs"]);
    f.dispatcher.pass.run().await;
    assert_eq!(f.sessions_of(&key).await, 1);
    let (spec, _) = f.last_call();
    assert_eq!(spec.agent, Some(nullradix_domain::AgentKind::Codex));
    assert_eq!(sandbox_of(&spec), "danger-full-access");
}

#[tokio::test]
async fn planning_on_a_codex_profile_runs_read_only_and_asks_for_the_plan_as_its_final_message() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let (spec, input) = f.last_call();
    assert_eq!(spec.agent, Some(nullradix_domain::AgentKind::Codex));
    assert_eq!(sandbox_of(&spec), "read-only");
    assert!(input.contains("final answer as one JSON object"), "{input}");
    assert!(
        input.contains("You cannot run nullradix commands"),
        "{input}"
    );
    // the ticket comes with the instruction, as the run cannot read it
    assert!(input.contains("Material of ticket"), "{input}");
    assert!(input.contains("Plan me"), "{input}");
    assert!(!input.contains("--file -"), "{input}");
}

#[tokio::test]
async fn planning_on_a_codex_profile_without_a_codex_account_is_refused_before_a_claim() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    let key = f.unplanned("Plan me", None).await;
    assert_eq!(f.plan_error(&key).await, "dispatch-no-account");
    assert_eq!(f.record(&key).await.planning_claim, None);
    assert!(f.detached.created.lock().unwrap().is_empty());
    assert!(f.machine.specs.lock().unwrap().is_empty());
    assert!(f.plan_runs(&key).await.is_empty());
}

#[tokio::test]
async fn research_on_a_codex_profile_runs_read_only() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    let key = f.open_question("Which database?").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    let (spec, input) = f.last_call();
    assert_eq!(spec.agent, Some(nullradix_domain::AgentKind::Codex));
    assert_eq!(sandbox_of(&spec), "read-only");
    assert!(input.contains("final answer as one JSON object"), "{input}");
    assert!(input.contains("Material of question"), "{input}");
    assert!(input.contains("Which database?"), "{input}");
    assert!(input.contains("\"options\""), "{input}");
}

/// The lines a Codex run prints when its last message is `message`.
fn codex_output(message: &str) -> Vec<String> {
    let event = |value: serde_json::Value| value.to_string();
    vec![
        event(serde_json::json!({"type": "thread.started", "thread_id": "t1"})),
        event(serde_json::json!({"type": "turn.started"})),
        event(serde_json::json!({
            "type": "item.completed",
            "item": {"id": "i0", "type": "agent_message", "text": message}
        })),
        event(serde_json::json!({
            "type": "turn.completed",
            "usage": {"input_tokens": 10, "cached_input_tokens": 0, "output_tokens": 5}
        })),
    ]
}

#[tokio::test]
async fn a_codex_plan_run_stores_the_plan_of_its_final_message() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let run = f.latest_run(&key).await.id();
    let message = "{\"plan\": \"Do it in two steps.\", \"handbook\": \"cargo test\", \"diagram\": \"graph TD\"}";
    f.print(run, &codex_output(message));
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(
        f.outcome(run).await,
        Some(DispatchOutcome::Planned),
        "{report:?}"
    );
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert_eq!(record.plan, "Do it in two steps.");
    assert_eq!(record.handbook, "cargo test");
    assert_eq!(
        record.planned.as_ref().map(|(by, _)| by.as_str()),
        Some(AGENT_P1)
    );
    assert!(f.marked(&key, SystemMarker::PlanEmpty).await.is_empty());
}

#[tokio::test]
async fn a_codex_plan_run_with_an_invalid_final_message_ends_without_a_plan_and_says_why() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let run = f.latest_run(&key).await.id();
    f.print(run, &codex_output("I looked around but have no plan yet."));
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Other));
    let bodies = f.marked(&key, SystemMarker::PlanEmpty).await;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0].starts_with("[dispatch] plan-empty: the final message holds no JSON object"),
        "{bodies:?}"
    );
    assert_eq!(f.record(&key).await.plan, "");
}

#[tokio::test]
async fn a_codex_plan_run_with_an_empty_plan_object_is_refused_with_the_reason_of_the_write() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let run = f.latest_run(&key).await.id();
    f.print(run, &codex_output("{}"));
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    let bodies = f.marked(&key, SystemMarker::PlanEmpty).await;
    assert!(
        bodies[0].starts_with("[dispatch] plan-empty: the plan was refused: give at least a plan"),
        "{bodies:?}"
    );
}

#[tokio::test]
async fn a_codex_research_run_stores_the_research_of_its_final_message() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    let key = f.open_question("Which database?").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    let run = f.latest_run(&key).await.id();
    let message = "{\"context\": \"Today.\", \"options\": [{\"title\": \"A\", \"text\": \"x\", \"recommended\": true}, {\"title\": \"B\", \"text\": \"y\"}]}";
    f.print(run, &codex_output(message));
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(
        f.outcome(run).await,
        Some(DispatchOutcome::Research),
        "{report:?}"
    );
    let detail = f.questions.get(&key).await.unwrap();
    assert_eq!(detail.research.len(), 1);
    assert_eq!(detail.research[0].options.len(), 2);
    assert!(detail.comments.is_empty());
}

#[tokio::test]
async fn a_codex_research_run_with_an_invalid_final_message_ends_without_research_and_says_why() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    let key = f.open_question("Which database?").await;
    f.dispatcher.service.start_research(&key).await.unwrap();
    let run = f.latest_run(&key).await.id();
    f.print(run, &codex_output("{\"context\": 5}"));
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Other));
    let detail = f.questions.get(&key).await.unwrap();
    assert!(detail.research.is_empty());
    let body = detail.comments[0].comment.record().body.as_str();
    assert!(
        body.starts_with("[dispatch] research-empty: the final message is not a research"),
        "{body}"
    );
}

#[tokio::test]
async fn a_codex_work_run_names_the_forbidden_commands_and_gets_its_rules_file() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    f.enable().await;
    let key = f.ready("Labelled", &["auto", "agent:codex"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key], "{report:?}");
    let (spec, input) = f.last_call();
    assert_eq!(sandbox_of(&spec), "danger-full-access");
    for needle in [
        "Never run these commands",
        "nullradix run,",
        "nullradix ticket merge",
        "--profile",
    ] {
        assert!(input.contains(needle), "{needle}");
    }
    let written = f.rules.written.lock().unwrap().clone();
    assert_eq!(written.len(), 1, "{written:?}");
    assert!(written[0].contains("decision=\"forbidden\""));
    assert!(written[0].contains("\"ticket\", \"merge\""));
}

#[tokio::test]
async fn a_codex_plan_run_writes_no_rules_file() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    assert!(f.rules.written.lock().unwrap().is_empty());
}

impl Fixture {
    async fn estimator(&self, change: impl FnOnce(&mut nullradix_domain::EstimatorSettings)) {
        self.configure(|config| change(&mut config.estimator)).await;
    }

    async fn estimate_of(&self, key: &str) -> Option<TicketEstimate> {
        let ticket = self.record(key).await.id;
        estimate_store::EstimateRepository::get(self.store.as_ref(), ticket)
            .await
            .unwrap()
    }

    /// The run of the estimate ends as the runner reports it, with this output.
    async fn end_estimate(&self, key: &str, outcome: RunOutcome, output: Option<String>) {
        self.end_estimate_lines(key, outcome, output.into_iter().collect())
            .await;
    }

    /// The run of the estimate ends with these output lines.
    async fn end_estimate_lines(&self, key: &str, outcome: RunOutcome, output: Vec<String>) {
        let run = self.estimate_of(key).await.unwrap().run.unwrap();
        let lines = output
            .into_iter()
            .zip(1..)
            .map(|(text, seq)| OutputLine {
                seq,
                stream: OutputStream::Stdout,
                text,
                continues: false,
                at: None,
            })
            .collect();
        self.machine.outputs.lock().unwrap().insert(run, lines);
        let run = self.run_of(run).await;
        let end = RunEnd {
            exit_code: Some(i32::from(outcome != RunOutcome::Succeeded)),
            error: (outcome == RunOutcome::Failed).then(|| String::from("it broke")),
        };
        let now = Timestamp::from_millis(START + 1);
        let next = run.finished(outcome, end, now).unwrap();
        nullradix_app::runs::RunRepository::update(self.store.as_ref(), &next, run.version())
            .await
            .unwrap();
    }

    /// The run of the estimate ends with this answer.
    async fn answer_estimate(&self, key: &str, answer: &str) {
        let text = serde_json::json!({
            "type": "result", "subtype": "success", "is_error": false, "result": answer,
        })
        .to_string();
        self.end_estimate(key, RunOutcome::Succeeded, Some(text))
            .await;
    }

    async fn change_plan(&self, key: &str, plan: &str) {
        let version = self.record(key).await.version;
        let patch = TicketPatch {
            plan: Some(plan.to_owned()),
            ..TicketPatch::default()
        };
        self.tickets
            .update(key, &patch, &self.person, version, FORCE)
            .await
            .unwrap();
    }
}

const ANSWER: &str =
    r#"{"minutes":25,"level":"medium","mode":"single","reason":"Touches two crates.","split":[]}"#;

#[tokio::test]
async fn an_estimate_run_uses_haiku_and_a_second_start_is_refused() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Estimate me", &[]).await;
    let estimate = f.dispatcher.service.start_estimate(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Running);
    let spec = f.machine.specs.lock().unwrap().last().cloned().unwrap();
    let at = spec.args.iter().position(|arg| arg == "--model").unwrap();
    assert_eq!(spec.args[at + 1], "haiku");
    assert!(spec.stdin.unwrap().contains(&key));
    let run = f.run_of(estimate.run.unwrap()).await;
    assert!(run.dispatch().is_none());
    assert_eq!(run.label().as_str(), format!("estimate {key}"));
    let error = f.dispatcher.service.start_estimate(&key).await.unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (nullradix_app::ErrorKind::Conflict, "estimate-running")
    );
    assert_eq!(f.machine.specs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_finished_estimate_run_settles_even_while_the_dispatcher_is_off() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Estimate me", &["auto"]).await;
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.answer_estimate(&key, ANSWER).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Proposed);
    assert_eq!(estimate.values.minutes, Some(25));
    assert_eq!(estimate.values.proposed_level, Some(Level::Medium));
    assert_eq!(estimate.values.source, Some(EstimateSource::Model));
    assert!(estimate.values.budget_minutes.is_some());
    // the dispatcher is off: nothing new starts
    assert_eq!(f.machine.specs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn two_settles_at_once_write_the_result_once() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Estimate me", &[]).await;
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.answer_estimate(&key, ANSWER).await;
    // both settles read the running row before either one writes
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    *f.estimates.barrier.lock().unwrap() = Some(barrier);
    let (first, second) = tokio::join!(
        f.dispatcher.estimates.settle_rows(),
        f.dispatcher.estimates.settle_rows()
    );
    assert!(first.unwrap().is_empty() && second.unwrap().is_empty());
    assert_eq!(f.estimates.written.load(Ordering::SeqCst), 1);
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Proposed);
    assert_eq!(estimate.version, Version::from_stored(2));
}

#[tokio::test]
async fn a_new_plan_marks_the_estimate_stale() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Estimate me", &["auto"]).await;
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.answer_estimate(&key, ANSWER).await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Proposed
    );
    // the same plan keeps it
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Proposed
    );
    f.change_plan(&key, "Do it another way.").await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Stale
    );
}

#[tokio::test]
async fn a_pass_settles_then_marks_stale_then_starts() {
    let f = fixture().await;
    f.estimator(|settings| {
        settings.enabled = true;
        settings.wip = 1;
    })
    .await;
    let first = f.ready("First", &["auto"]).await;
    let second = f.ready("Second", &["auto"]).await;
    f.dispatcher.service.start_estimate(&second).await.unwrap();
    f.answer_estimate(&second, ANSWER).await;
    f.dispatcher.pass.run().await;
    let old_run = f.estimate_of(&second).await.unwrap().run;
    f.change_plan(&second, "Do it another way.").await;
    f.dispatcher.service.start_estimate(&first).await.unwrap();
    f.answer_estimate(&first, ANSWER).await;
    // the only place is taken by the finished run until the pass settles it
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let first = f.estimate_of(&first).await.unwrap();
    assert_eq!(first.state, EstimateState::Proposed);
    let second = f.estimate_of(&second).await.unwrap();
    assert_eq!(second.state, EstimateState::Running);
    assert_ne!(second.run, old_run);
}

#[tokio::test]
async fn the_estimator_limit_keeps_the_next_ticket_waiting() {
    let f = fixture().await;
    f.estimator(|settings| {
        settings.enabled = true;
        settings.wip = 2;
    })
    .await;
    let keys = [
        f.ready("One", &["auto"]).await,
        f.ready("Two", &["auto"]).await,
        f.ready("Three", &["auto"]).await,
    ];
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let mut running = 0;
    for key in &keys {
        if let Some(estimate) = f.estimate_of(key).await {
            assert_eq!(estimate.state, EstimateState::Running);
            running += 1;
        }
    }
    assert_eq!(running, 2);
}

#[tokio::test]
async fn nothing_is_estimated_while_the_estimator_is_off() {
    let f = fixture().await;
    let key = f.ready("Auto", &["auto"]).await;
    // the fixture starts with the estimator switched off
    let error = f.dispatcher.service.start_estimate(&key).await.unwrap_err();
    assert_eq!(error.code(), "estimate-not-possible");
    f.enable().await;
    f.dispatcher.pass.run().await;
    assert!(f.estimate_of(&key).await.is_none());
}

#[tokio::test]
async fn only_auto_tickets_are_estimated_by_the_pass() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let manual = f.ready("By hand", &[]).await;
    let auto = f.ready("Auto", &["auto"]).await;
    f.enable().await;
    f.dispatcher.pass.run().await;
    assert!(f.estimate_of(&manual).await.is_none());
    assert_eq!(
        f.estimate_of(&auto).await.unwrap().state,
        EstimateState::Running
    );
}

#[tokio::test]
async fn a_codex_estimator_without_a_codex_account_waits_without_an_error() {
    let f = fixture().await;
    f.estimator(|settings| {
        settings.enabled = true;
        settings.agent = AgentKind::Codex;
        settings.model = None;
        settings.effort = None;
    })
    .await;
    let key = f.ready("Auto", &["auto"]).await;
    let error = f.dispatcher.service.start_estimate(&key).await.unwrap_err();
    assert_eq!(error.code(), "dispatch-no-account", "{}", error.message());
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(f.estimate_of(&key).await.is_none());
    assert_eq!(f.status_row(&key).await, "no estimate yet");
}

#[tokio::test]
async fn a_codex_estimate_run_starts_with_a_codex_account_and_records_the_estimate() {
    let f = fixture().await;
    f.estimator(|settings| {
        settings.enabled = true;
        settings.agent = AgentKind::Codex;
        settings.model = Some(String::from("gpt-5.5"));
        settings.effort = Some(String::from("max"));
    })
    .await;
    let codex = f.codex_account().await;
    let key = f.ready("Estimate me", &["auto"]).await;
    // the estimate gates the build, and a pass starts it on Codex
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Running);
    let (spec, input) = f.last_call();
    assert_eq!(spec.agent, Some(AgentKind::Codex));
    assert_eq!(spec.program, "codex");
    assert_eq!(sandbox_of(&spec), "read-only");
    assert_eq!(
        spec.env.set.get("CODEX_HOME").map(String::as_str),
        codex.config_dir().map(nullradix_domain::ConfigDir::as_str)
    );
    assert!(spec.args.iter().any(|arg| arg == "gpt-5.5"), "{spec:?}");
    assert!(
        spec.args.iter().any(|arg| arg.contains("'xhigh'")),
        "{spec:?}"
    );
    assert!(input.contains(&key), "{input}");
    let run = f.run_of(estimate.run.unwrap()).await;
    assert!(run.dispatch().is_none());
    f.end_estimate_lines(&key, RunOutcome::Succeeded, codex_output(ANSWER))
        .await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Proposed);
    assert_eq!(estimate.values.minutes, Some(25));
    assert_eq!(estimate.values.proposed_level, Some(Level::Medium));
    assert_eq!(estimate.values.source, Some(EstimateSource::Model));
}

#[tokio::test]
async fn a_held_codex_makes_the_estimate_wait_in_a_pass_instead_of_starting() {
    let f = fixture().await;
    f.estimator(|settings| {
        settings.enabled = true;
        settings.agent = AgentKind::Codex;
        settings.model = None;
        settings.effort = None;
    })
    .await;
    f.codex_account().await;
    let key = f.ready("Estimate me", &["auto"]).await;
    f.enable().await;
    hold_codex(&f);
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(report.started.is_empty(), "{report:?}");
    assert!(f.estimate_of(&key).await.is_none());
    assert!(f.machine.specs.lock().unwrap().is_empty());
    f.dispatcher.accounts.holds().clear();
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Running
    );
    assert_eq!(f.last_call().0.agent, Some(AgentKind::Codex));
}

#[tokio::test]
async fn estimate_runs_that_end_badly_settle_as_failed_with_the_fallback_source() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Estimate me", &[]).await;
    let error_result = serde_json::json!({
        "type": "result", "subtype": "error_during_execution", "is_error": true,
    })
    .to_string();
    let cases = [
        (RunOutcome::Failed, None, "estimate-run-failed"),
        (RunOutcome::TimedOut, None, "estimate-run-failed"),
        (RunOutcome::Cancelled, None, "estimate-run-cancelled"),
        (RunOutcome::Succeeded, None, "estimate-answer-invalid"),
        (
            RunOutcome::Succeeded,
            Some(error_result),
            "estimate-run-failed",
        ),
    ];
    for (outcome, output, code) in cases {
        f.dispatcher.service.start_estimate(&key).await.unwrap();
        f.end_estimate(&key, outcome, output).await;
        let report = f.dispatcher.pass.run().await;
        assert!(report.errors.is_empty(), "{report:?}");
        let estimate = f.estimate_of(&key).await.unwrap();
        assert_eq!(estimate.state, EstimateState::Failed, "{code}");
        let failure = estimate.values.failure.unwrap();
        assert!(failure.starts_with(code), "{failure}");
        assert_eq!(estimate.values.source, Some(EstimateSource::Fallback));
        assert_eq!(estimate.values.minutes, None);
    }
    // an answer that is no estimate
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.answer_estimate(&key, "I think it is big.").await;
    f.dispatcher.pass.run().await;
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Failed);
    assert!(
        estimate
            .values
            .failure
            .unwrap()
            .starts_with("estimate-answer-invalid")
    );
}

#[tokio::test]
async fn only_planned_tickets_are_marked_stale() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Estimate me", &[]).await;
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.answer_estimate(&key, ANSWER).await;
    f.dispatcher.pass.run().await;
    // the ticket leaves Planned with another plan
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        plan: Some(String::from("Another plan.")),
        status: Some(String::from("backlog")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Proposed
    );
}

#[tokio::test]
async fn a_failed_estimate_of_the_same_plan_is_not_started_again() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Estimate me", &["auto"]).await;
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.end_estimate(&key, RunOutcome::Failed, None).await;
    f.dispatcher.pass.run().await;
    let failed = f.estimate_of(&key).await.unwrap();
    assert_eq!(failed.state, EstimateState::Failed);
    f.enable().await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.estimate_of(&key).await.unwrap(), failed);
}

#[tokio::test]
async fn estimates_never_hold_back_a_build_and_do_not_count_for_the_work_limit() {
    let f = fixture().await;
    f.estimator(|settings| {
        settings.enabled = true;
        settings.wip = 2;
    })
    .await;
    f.configure(|config| config.wip = 1).await;
    f.confirm_off().await;
    let first = f.ready("One", &["auto"]).await;
    f.dispatcher.service.start_estimate(&first).await.unwrap();
    f.answer_estimate(&first, ANSWER).await;
    let second = f.ready("Two", &["auto"]).await;
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    // the first is confirmed by the pass and takes the only place while the second is estimated
    assert_eq!(
        f.estimate_of(&first).await.unwrap().state,
        EstimateState::Confirmed
    );
    assert_eq!(
        f.estimate_of(&second).await.unwrap().state,
        EstimateState::Running
    );
    assert_eq!(report.started.len(), 1, "{report:?}");
}

#[tokio::test]
async fn a_ticket_being_planned_is_not_estimated_yet() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let planned = f.ready("Planned", &["auto"]).await;
    let waiting = f.ready("Waiting", &["auto"]).await;
    f.enable().await;
    // a plan run of the first ticket is under way
    let run = f.dispatcher.service.start_planning(&planned).await.unwrap();
    assert!(run.status().is_active());
    f.dispatcher.pass.run().await;
    assert!(f.estimate_of(&planned).await.is_none());
    assert!(f.estimate_of(&waiting).await.is_some());
}

#[tokio::test]
async fn a_reached_budget_holds_estimates_like_other_runs() {
    let f = fixture().await;
    f.enable().await;
    f.configure(|config| config.wip = 3).await;
    f.budget("all", (None, None), "day", 0.40).await;
    f.spend("First", 0.4321).await;
    f.estimator(|settings| settings.enabled = true).await;
    let second = f.ready("Second", &["auto"]).await;
    let reason = "day budget of all runs reached (0.43 of 0.40 USD)";
    let error = f
        .dispatcher
        .service
        .start_estimate(&second)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "budget-reached");
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Conflict);
    assert_eq!(error.message(), reason);
    f.dispatcher.pass.run().await;
    assert!(f.estimate_of(&second).await.is_none());
}

#[tokio::test]
async fn a_reached_project_budget_holds_its_estimates() {
    let f = fixture().await;
    f.enable().await;
    f.configure(|config| config.wip = 3).await;
    f.budget("project", (Some(f.board.project()), None), "month", 0.40)
        .await;
    f.spend("First", 0.4321).await;
    f.estimator(|settings| settings.enabled = true).await;
    let second = f.ready("Second", &["auto"]).await;
    f.dispatcher.pass.run().await;
    assert!(f.estimate_of(&second).await.is_none());
    let error = f
        .dispatcher
        .service
        .start_estimate(&second)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "budget-reached");
}

fn confirm_input(version: Version) -> ConfirmInput {
    ConfirmInput {
        version,
        level: None,
        minutes: None,
        mode: None,
    }
}

fn part(title: &str, depends_on: &[usize]) -> TicketDraft {
    TicketDraft {
        title: title.to_owned(),
        description: Some(format!("{title} text")),
        acceptance: Some(String::from("It works")),
        steps: Vec::new(),
        labels: Vec::new(),
        depends_on: depends_on.to_vec(),
        source: None,
    }
}

impl Fixture {
    /// The project of the board stops asking a person to confirm estimates.
    async fn confirm_off(&self) {
        let id = self.board.project();
        let project = nullradix_app::projects::ProjectRepository::get(self.store.as_ref(), id)
            .await
            .unwrap()
            .unwrap();
        let off = project
            .estimate_confirm_set(false, Timestamp::from_millis(START))
            .unwrap();
        nullradix_app::projects::ProjectRepository::update(
            self.store.as_ref(),
            &off,
            project.version(),
        )
        .await
        .unwrap();
    }

    /// A planned ticket whose estimate the model proposed; the dispatcher stays off.
    async fn proposed(&self, title: &str, labels: &[&str]) -> (String, TicketEstimate) {
        let key = self.ready(title, labels).await;
        self.dispatcher.service.start_estimate(&key).await.unwrap();
        self.answer_estimate(&key, ANSWER).await;
        self.dispatcher.pass.run().await;
        let estimate = self.estimate_of(&key).await.unwrap();
        assert_eq!(estimate.state, EstimateState::Proposed);
        (key, estimate)
    }
}

#[tokio::test]
async fn an_auto_ticket_waits_for_its_estimate_and_for_a_person_to_confirm_it() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Auto", &["auto"]).await;
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Running
    );
    f.answer_estimate(&key, ANSWER).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    let proposed = f.estimate_of(&key).await.unwrap();
    assert_eq!(proposed.state, EstimateState::Proposed);
    // a pass never confirms what a person has to
    f.dispatcher.pass.run().await;
    assert_eq!(f.estimate_of(&key).await.unwrap(), proposed);
    f.dispatcher
        .service
        .confirm_estimate(&key, confirm_input(proposed.version), "Tester")
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started.len(), 1, "{report:?}");
}

#[tokio::test]
async fn with_the_project_switch_off_the_pass_confirms_and_starts_after_the_estimate() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    f.confirm_off().await;
    let key = f.ready("Auto", &["auto"]).await;
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    f.answer_estimate(&key, ANSWER).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Confirmed);
    assert_eq!(estimate.values.confirmed_by.as_deref(), Some("dispatcher"));
    assert_eq!(estimate.values.source, Some(EstimateSource::Model));
    assert_eq!(estimate.values.level, Some(Level::Medium));
    assert!(estimate.confirmed_at.is_some());
    assert_eq!(report.started.len(), 1, "{report:?}");
}

#[tokio::test]
async fn a_level_label_skips_the_confirmation_and_fixes_the_level() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Labelled", &["auto", "effort:light"]).await;
    f.enable().await;
    f.dispatcher.pass.run().await;
    f.answer_estimate(&key, ANSWER).await;
    let report = f.dispatcher.pass.run().await;
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Confirmed);
    assert_eq!(estimate.values.level, Some(Level::Light));
    assert_eq!(estimate.values.proposed_level, Some(Level::Medium));
    assert_eq!(estimate.values.source, Some(EstimateSource::Label));
    assert_eq!(report.started.len(), 1, "{report:?}");
}

#[tokio::test]
async fn a_person_starting_by_hand_skips_the_estimate_gate() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Auto", &["auto"]).await;
    let started = f.dispatcher.service.start_work(&key).await.unwrap();
    assert!(matches!(
        started,
        nullradix_app::dispatch::control::WorkStart::Started(_)
    ));
    assert!(f.estimate_of(&key).await.is_none());
}

#[tokio::test]
async fn a_proposal_of_an_old_plan_is_never_confirmed_in_the_same_pass() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    f.confirm_off().await;
    let key = f.ready("Auto", &["auto"]).await;
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.answer_estimate(&key, ANSWER).await;
    // the plan changes before the pass settles the finished run
    f.change_plan(&key, "Another plan.").await;
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(report.started.is_empty(), "{report:?}");
    let estimate = f.estimate_of(&key).await.unwrap();
    // the old proposal went stale and a new estimate runs for the new plan
    assert_eq!(estimate.state, EstimateState::Running);
    assert_eq!(estimate.confirmed_at, None);
    assert_eq!(estimate.values.confirmed_by, None);
}

#[tokio::test]
async fn a_person_confirms_the_proposal_or_changes_it() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Estimate me", &["auto"]).await;
    let change = ConfirmInput {
        level: Some(Level::Strong),
        minutes: Some(60),
        mode: Some(EstimateMode::Team),
        ..confirm_input(proposed.version)
    };
    let confirmed = f
        .dispatcher
        .service
        .confirm_estimate(&key, change, "Tester")
        .await
        .unwrap();
    assert_eq!(confirmed.state, EstimateState::Confirmed);
    let values = &confirmed.values;
    assert_eq!(values.minutes, Some(60));
    assert_eq!(values.level, Some(Level::Strong));
    assert_eq!(values.mode, Some(EstimateMode::Team));
    assert_eq!(values.source, Some(EstimateSource::Person));
    assert_eq!(values.confirmed_by.as_deref(), Some("Tester"));
    // the proposal stays and the budget follows the new minutes
    assert_eq!(values.proposed_level, Some(Level::Medium));
    assert!(values.budget_minutes > proposed.values.budget_minutes);
    // the version it was read at guards the write
    let stale = f
        .dispatcher
        .service
        .confirm_estimate(&key, confirm_input(proposed.version), "Tester")
        .await
        .unwrap_err();
    assert_eq!(
        (stale.kind(), stale.code()),
        (nullradix_app::ErrorKind::Conflict, "version-conflict")
    );
    for minutes in [0, 481] {
        let input = ConfirmInput {
            minutes: Some(minutes),
            ..confirm_input(confirmed.version)
        };
        let error = f
            .dispatcher
            .service
            .confirm_estimate(&key, input, "Tester")
            .await
            .unwrap_err();
        assert_eq!(
            (error.kind(), error.code()),
            (nullradix_app::ErrorKind::Invalid, "estimate-invalid")
        );
        // the refusal names the field that broke the rule
        let named: Vec<&str> = error.fields().iter().map(|f| f.field.as_str()).collect();
        assert_eq!(named, ["minutes"]);
    }
    // the same values again keep the person as the source
    let again = f
        .dispatcher
        .service
        .confirm_estimate(&key, confirm_input(confirmed.version), "Tester")
        .await
        .unwrap();
    assert_eq!(again.values.source, Some(EstimateSource::Person));
    assert_eq!(again.values.budget_minutes, confirmed.values.budget_minutes);
}

#[tokio::test]
async fn a_proposal_confirmed_unchanged_keeps_the_model_as_source() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Estimate me", &["auto"]).await;
    let confirmed = f
        .dispatcher
        .service
        .confirm_estimate(&key, confirm_input(proposed.version), "Tester")
        .await
        .unwrap();
    assert_eq!(confirmed.values.source, Some(EstimateSource::Model));
    assert_eq!(confirmed.values.level, Some(Level::Medium));
    assert_eq!(
        confirmed.values.budget_minutes,
        proposed.values.budget_minutes
    );
}

#[tokio::test]
async fn a_stale_estimate_cannot_be_confirmed() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, _) = f.proposed("Estimate me", &["auto"]).await;
    f.change_plan(&key, "Another plan.").await;
    f.dispatcher.pass.run().await;
    let stale = f.estimate_of(&key).await.unwrap();
    assert_eq!(stale.state, EstimateState::Stale);
    let error = f
        .dispatcher
        .service
        .confirm_estimate(&key, confirm_input(stale.version), "Tester")
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (nullradix_app::ErrorKind::Conflict, "estimate-not-ready")
    );
    let split = SplitInput {
        version: stale.version,
        drafts: vec![part("One", &[]), part("Two", &[])],
    };
    let error = f
        .dispatcher
        .service
        .split_estimate(&key, split, &f.person)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "estimate-not-ready");
}

#[tokio::test]
async fn a_split_creates_the_parts_in_dependency_order_and_sets_the_original_aside() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Big", &["auto", "backend"]).await;
    // the first part needs the second one, which is created first
    let input = SplitInput {
        version: proposed.version,
        drafts: vec![part("Backend", &[1]), part("Frontend", &[])],
    };
    let created = f
        .dispatcher
        .service
        .split_estimate(&key, input, &f.person)
        .await
        .unwrap();
    let keys: Vec<String> = created
        .iter()
        .map(|view| view.ticket.key().to_string())
        .collect();
    assert_eq!(keys, ["ARC-0003", "ARC-0002"]);
    let backend = f.record(&keys[0]).await;
    let frontend = f.record(&keys[1]).await;
    assert_eq!(backend.depends_on, [frontend.key.clone()]);
    for part in [&backend, &frontend] {
        assert!(part.needs_planning);
        assert_eq!(part.status, TicketStatus::Backlog);
        assert!(part.labels.iter().any(|label| label == "auto"));
        assert!(part.labels.iter().any(|label| label == "backend"));
    }
    let original = f.record(&key).await;
    assert_eq!(original.status, TicketStatus::NotNeeded);
    let comments = f.comments.list(&key).await.unwrap();
    let text = comments.last().unwrap().comment.record().body.as_str();
    assert!(
        text.contains("ARC-0003") && text.contains("ARC-0002"),
        "{text}"
    );
}

#[tokio::test]
async fn a_duplicate_title_creates_nothing_and_a_stale_version_is_refused() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Big", &["auto"]).await;
    let before = f.record(&key).await;
    let split = |version, drafts| SplitInput { version, drafts };
    let service = &f.dispatcher.service;
    // a part with the title of an open ticket, and two parts with one title
    for drafts in [
        vec![part("Big", &[]), part("Other", &[])],
        vec![part("Same", &[]), part("same", &[])],
    ] {
        let error = service
            .split_estimate(&key, split(proposed.version, drafts), &f.person)
            .await
            .unwrap_err();
        assert_eq!(
            (error.kind(), error.code()),
            (nullradix_app::ErrorKind::Conflict, "ticket-duplicate")
        );
    }
    let stale = service
        .split_estimate(
            &key,
            split(
                Version::from_stored(proposed.version.value() + 5),
                vec![part("One", &[]), part("Two", &[])],
            ),
            &f.person,
        )
        .await
        .unwrap_err();
    assert_eq!(
        (stale.kind(), stale.code()),
        (nullradix_app::ErrorKind::Conflict, "version-conflict")
    );
    // too few parts and a circle
    let one = service
        .split_estimate(
            &key,
            split(proposed.version, vec![part("One", &[])]),
            &f.person,
        )
        .await
        .unwrap_err();
    assert_eq!(
        (one.kind(), one.code()),
        (nullradix_app::ErrorKind::Invalid, "estimate-invalid")
    );
    let circle = service
        .split_estimate(
            &key,
            split(proposed.version, vec![part("One", &[1]), part("Two", &[0])]),
            &f.person,
        )
        .await
        .unwrap_err();
    assert_eq!(circle.code(), "ticket-draft-cycle");
    // nothing was created and the original is as it was
    assert_eq!(f.record(&key).await, before);
    assert_eq!(
        f.tickets.get("ARC-0002").await.unwrap_err().code(),
        "ticket-not-found"
    );
}

#[tokio::test]
async fn a_split_points_the_open_dependents_at_all_the_parts() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Big", &["auto"]).await;
    let waiting = f.ready_after("Waiting", &[&key]).await;
    let other = f.ready("Other", &["auto"]).await;
    let both = f.ready_after("Both", &[&other, &key]).await;
    let input = SplitInput {
        version: proposed.version,
        drafts: vec![part("One", &[]), part("Two", &[])],
    };
    let created = f
        .dispatcher
        .service
        .split_estimate(&key, input, &f.person)
        .await
        .unwrap();
    let parts: Vec<String> = created
        .iter()
        .map(|view| view.ticket.key().to_string())
        .collect();
    let depends = |record: nullradix_domain::TicketRecord| -> Vec<String> {
        record.depends_on.iter().map(ToString::to_string).collect()
    };
    assert_eq!(depends(f.record(&waiting).await), parts);
    let mut expected = vec![other.clone()];
    expected.extend(parts.clone());
    assert_eq!(depends(f.record(&both).await), expected);
    // the dependent waits for every part, not for the set-aside original
    let open: Vec<String> = f
        .tickets
        .get(&waiting)
        .await
        .unwrap()
        .view
        .depends_open
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(open, parts);
}

#[tokio::test]
async fn a_split_that_fails_after_the_parts_were_written_leaves_nothing() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Big", &["auto"]).await;
    // a person renames the ticket after the split read it, so retiring it meets a newer version
    *f.hook.rename_on_get.lock().unwrap() = Some((key.clone(), 1));
    let input = SplitInput {
        version: proposed.version,
        drafts: vec![part("One", &[]), part("Two", &[])],
    };
    let error = f
        .dispatcher
        .service
        .split_estimate(&key, input, &f.person)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    assert_eq!(
        f.tickets.get("ARC-0002").await.unwrap_err().code(),
        "ticket-not-found"
    );
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
}

#[tokio::test]
async fn a_changed_plan_cannot_be_confirmed_before_the_pass_marks_it() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Estimate me", &["auto"]).await;
    f.change_plan(&key, "Another plan.").await;
    let error = f
        .dispatcher
        .service
        .confirm_estimate(&key, confirm_input(proposed.version), "Tester")
        .await
        .unwrap_err();
    assert_eq!(error.code(), "estimate-not-ready");
    // readiness already calls the estimate missing
    f.enable().await;
    let status = f.dispatcher.service.status(None).await.unwrap();
    let row = status.tickets.iter().find(|row| row.key == key).unwrap();
    assert_eq!(row.reason, "no estimate yet");
}

#[tokio::test]
async fn an_estimate_of_a_ticket_that_is_no_longer_planned_is_not_confirmed() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Estimate me", &["auto"]).await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("backlog")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    let error = f
        .dispatcher
        .service
        .confirm_estimate(&key, confirm_input(proposed.version), "Tester")
        .await
        .unwrap_err();
    assert_eq!(error.code(), "estimate-not-possible");
}

#[tokio::test]
async fn starting_by_hand_confirms_the_proposed_estimate_as_it_is() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Estimate me", &["auto"]).await;
    f.dispatcher.service.start_work(&key).await.unwrap();
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Confirmed);
    assert_eq!(estimate.values.confirmed_by.as_deref(), Some("person"));
    assert_eq!(estimate.values.source, Some(EstimateSource::Model));
    assert_eq!(estimate.values.minutes, proposed.values.minutes);
}

#[tokio::test]
async fn a_reached_budget_names_itself_instead_of_the_estimate() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (waiting, _) = f.proposed("Waits for a person", &["auto"]).await;
    // the proposed ticket comes last, so the spending one takes the only place
    let version = f.record(&waiting).await.version;
    let patch = TicketPatch {
        priority: Some(String::from("low")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&waiting, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.estimator(|settings| settings.enabled = false).await;
    f.enable().await;
    f.budget("project", (Some(f.board.project()), None), "month", 0.40)
        .await;
    f.spend("First", 0.4321).await;
    f.estimator(|settings| settings.enabled = true).await;
    let missing = f.ready("Without estimate", &["auto"]).await;
    let status = f.dispatcher.service.status(None).await.unwrap();
    for key in [&waiting, &missing] {
        let row = status.tickets.iter().find(|row| &row.key == key).unwrap();
        assert!(row.reason.contains("budget"), "{}", row.reason);
    }
}

const STRONG_ANSWER: &str =
    r#"{"minutes":80,"level":"strong","mode":"single","reason":"Cross-cutting.","split":[]}"#;

impl Fixture {
    /// An auto ticket whose estimate the pass confirmed as medium, 25 minutes; its build runs.
    async fn estimated_build(&self, plan: &str) -> String {
        self.estimator(|settings| settings.enabled = true).await;
        self.confirm_off().await;
        let key = self.ready("Auto", &["auto"]).await;
        self.change_plan(&key, plan).await;
        self.enable().await;
        self.dispatcher.pass.run().await;
        self.answer_estimate(&key, ANSWER).await;
        let report = self.dispatcher.pass.run().await;
        assert_eq!(report.started.len(), 1, "{report:?}");
        key
    }

    /// The budget of the confirmed estimate of the ticket.
    async fn budget_of(&self, key: &str) -> i64 {
        let estimate = self.estimate_of(key).await.unwrap();
        estimate.values.budget_minutes.unwrap()
    }

    /// The comments the estimate wrote on the ticket.
    async fn estimate_notes(&self, key: &str) -> Vec<String> {
        let lines = self.comments.list(key).await.unwrap();
        lines
            .iter()
            .map(|line| line.comment.body().to_owned())
            .filter(|body| body.starts_with("[dispatch] estimate:"))
            .collect()
    }

    async fn over_budget_warnings(&self) -> usize {
        let lines = self.warnings().await;
        lines
            .iter()
            .filter(|line| line.contains("over the budget"))
            .count()
    }
}

#[tokio::test]
async fn the_confirmed_level_picks_its_profile_over_the_plans_effort_line() {
    let f = fixture().await;
    let key = f.estimated_build("Effort: small\nDo it.").await;
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Confirmed);
    let run = f.latest_run(&key).await;
    let profile = run.dispatch().unwrap().profile.clone();
    assert_eq!(profile.name, "medium");
    let start = f.marked(&key, SystemMarker::Start).await.remove(0);
    assert!(
        start.contains("Reason: estimate level medium -> medium."),
        "{start}"
    );
}

#[tokio::test]
async fn the_run_timeout_stays_the_profiles_and_the_start_comment_names_the_budget() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    let budget = f
        .estimate_of(&key)
        .await
        .unwrap()
        .values
        .budget_minutes
        .unwrap();
    let profile = f.latest_run(&key).await.dispatch().unwrap().profile.clone();
    assert!(budget < i64::from(profile.timeout_minutes));
    let timeout = f.machine.specs.lock().unwrap().last().unwrap().timeout;
    let minutes = u64::from(profile.timeout_minutes);
    assert_eq!(timeout, Some(std::time::Duration::from_secs(minutes * 60)));
    let start = f.marked(&key, SystemMarker::Start).await.remove(0);
    let line = format!("\nEstimate: 25 min estimated, level medium, budget {budget} min.");
    assert!(start.contains(&line), "{start}");
}

#[tokio::test]
async fn a_level_a_person_confirmed_builds_on_its_profile() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Estimate me", &["auto"]).await;
    let change = ConfirmInput {
        level: Some(Level::Strong),
        minutes: Some(60),
        ..confirm_input(proposed.version)
    };
    f.dispatcher
        .service
        .confirm_estimate(&key, change, "Tester")
        .await
        .unwrap();
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started.len(), 1, "{report:?}");
    let profile = f.latest_run(&key).await.dispatch().unwrap().profile.clone();
    assert_eq!(profile.name, "large");
}

#[tokio::test]
async fn a_manual_start_builds_on_the_proposed_level_and_confirms_it() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Manual", &[]).await;
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.answer_estimate(&key, STRONG_ANSWER).await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Proposed
    );
    f.dispatcher.service.start_work(&key).await.unwrap();
    let profile = f.latest_run(&key).await.dispatch().unwrap().profile.clone();
    assert_eq!(profile.name, "large");
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Confirmed);
    assert_eq!(estimate.values.level, Some(Level::Strong));
}

#[tokio::test]
async fn a_build_over_its_budget_is_noted_once_and_keeps_running() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    let budget = f
        .estimate_of(&key)
        .await
        .unwrap()
        .values
        .budget_minutes
        .unwrap();
    // at the budget it is not over yet
    f.advance(budget);
    f.dispatcher.pass.run().await;
    assert!(f.estimate_notes(&key).await.is_empty());
    assert_eq!(f.estimate_of(&key).await.unwrap().over_budget_at, None);
    f.advance(2);
    for _ in 0..3 {
        let report = f.dispatcher.pass.run().await;
        assert!(report.errors.is_empty(), "{report:?}");
    }
    let notes = f.estimate_notes(&key).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains(&format!("over the budget of {budget} min")));
    assert!(f.estimate_of(&key).await.unwrap().over_budget_at.is_some());
    assert_eq!(f.over_budget_warnings().await, 1);
    // the run is not stopped
    assert_eq!(f.active_runs().await.len(), 1);
}

#[tokio::test]
async fn the_real_minutes_are_written_when_the_build_settles_and_a_repeat_changes_nothing() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    f.advance(20);
    f.agent_changes(&key, "done", None).await;
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.actual_minutes, Some(20));
    assert_eq!(estimate.over_budget_at, None);
    let again = f.dispatcher.estimates.record_actual(&key, run, true).await;
    assert_eq!(again.unwrap(), None);
    f.dispatcher.pass.run().await;
    assert_eq!(f.estimate_of(&key).await.unwrap(), estimate);
}

#[tokio::test]
async fn a_build_that_ends_without_a_result_writes_no_minutes() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    f.advance(20);
    f.time_out(&key).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.estimate_of(&key).await.unwrap().actual_minutes, None);
}

#[tokio::test]
async fn a_build_that_passed_its_budget_between_two_passes_is_noted_when_it_settles() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    let budget = f
        .estimate_of(&key)
        .await
        .unwrap()
        .values
        .budget_minutes
        .unwrap();
    f.advance(budget + 5);
    f.agent_changes(&key, "done", None).await;
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    f.dispatcher.pass.run().await;
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.actual_minutes, Some(budget + 5));
    assert!(estimate.over_budget_at.is_some());
    assert_eq!(f.estimate_notes(&key).await.len(), 1);
    assert_eq!(f.over_budget_warnings().await, 1);
}

#[tokio::test]
async fn two_writers_of_the_over_budget_note_leave_one_note() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    let budget = f.budget_of(&key).await;
    f.advance(budget + 3);
    let active = f.active_runs().await;
    let estimates = &f.dispatcher.estimates;
    // both read the open budget before either marks it
    *f.estimates.mark_barrier.lock().unwrap() = Some(Arc::new(tokio::sync::Barrier::new(2)));
    let (first, second) = tokio::join!(
        estimates.over_budget(&active),
        estimates.over_budget(&active)
    );
    *f.estimates.mark_barrier.lock().unwrap() = None;
    let notes = first.unwrap().notices.len() + second.unwrap().notices.len();
    assert_eq!(notes, 1);
    assert!(f.estimate_of(&key).await.unwrap().over_budget_at.is_some());
}

#[tokio::test]
async fn a_pass_and_a_settle_noting_the_same_build_leave_one_note() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    let budget = f.budget_of(&key).await;
    f.advance(budget + 3);
    let active = f.active_runs().await;
    let run = active[0].id();
    let estimates = &f.dispatcher.estimates;
    *f.estimates.mark_barrier.lock().unwrap() = Some(Arc::new(tokio::sync::Barrier::new(2)));
    let (scan, settled) = tokio::join!(
        estimates.over_budget(&active),
        estimates.record_actual(&key, run, true)
    );
    *f.estimates.mark_barrier.lock().unwrap() = None;
    let notes = scan.unwrap().notices.len() + usize::from(settled.unwrap().is_some());
    assert_eq!(notes, 1);
    assert_eq!(
        f.estimate_of(&key).await.unwrap().actual_minutes,
        Some(budget + 3)
    );
}

#[tokio::test]
async fn two_settles_of_a_build_over_its_budget_leave_one_note() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    let budget = f.budget_of(&key).await;
    f.advance(budget + 3);
    f.agent_changes(&key, "done", None).await;
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    let estimates = &f.dispatcher.estimates;
    *f.estimates.mark_barrier.lock().unwrap() = Some(Arc::new(tokio::sync::Barrier::new(2)));
    let (first, second) = tokio::join!(
        estimates.record_actual(&key, run, true),
        estimates.record_actual(&key, run, true)
    );
    *f.estimates.mark_barrier.lock().unwrap() = None;
    let notes = [first.unwrap(), second.unwrap()];
    assert_eq!(notes.iter().flatten().count(), 1, "{notes:?}");
}

#[tokio::test]
async fn a_run_gone_while_the_daemon_was_down_is_no_over_budget_build() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    let budget = f.budget_of(&key).await;
    f.advance(budget + 5);
    let active = f.active_runs().await;
    let run = active[0].id();
    let estimates = &f.dispatcher.estimates;
    // the process ended unseen: nothing says how long it really ran
    f.machine.gone.lock().unwrap().insert(run);
    assert!(
        estimates
            .over_budget(&active)
            .await
            .unwrap()
            .notices
            .is_empty()
    );
    assert_eq!(f.estimate_of(&key).await.unwrap().over_budget_at, None);
    // a run that is alive does count
    f.machine.gone.lock().unwrap().remove(&run);
    assert_eq!(
        estimates.over_budget(&active).await.unwrap().notices.len(),
        1
    );
}

#[tokio::test]
async fn a_build_over_its_budget_is_noted_when_it_settles_with_review_and_keeps_its_minutes() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    f.review_on().await;
    let budget = f.budget_of(&key).await;
    let id = f.run_id(&key).await;
    f.print(
        id,
        &[
            tool_use("t1", "npx vitest run"),
            tool_result("t1", "7 passed", false),
        ],
    );
    f.git_says(vec![changed("src/a.ts", "M", 3, 1)]);
    f.advance(budget + 4);
    f.agent_changes(&key, "done", None).await;
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Review));
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.actual_minutes, Some(budget + 4));
    assert!(estimate.over_budget_at.is_some());
    assert_eq!(f.estimate_notes(&key).await.len(), 1);
}

#[tokio::test]
async fn a_build_over_its_budget_that_ends_without_a_result_is_noted_but_writes_no_minutes() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    let budget = f.budget_of(&key).await;
    f.advance(budget + 4);
    f.time_out(&key).await;
    f.dispatcher.pass.run().await;
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.actual_minutes, None);
    assert!(estimate.over_budget_at.is_some());
    assert_eq!(f.estimate_notes(&key).await.len(), 1);
}

#[tokio::test]
async fn an_estimate_that_cannot_be_written_does_not_keep_the_run_unsettled() {
    let f = fixture().await;
    let key = f.estimated_build("Do it.").await;
    f.advance(20);
    f.agent_changes(&key, "done", None).await;
    let run = f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.estimates.get_fails.store(true, Ordering::SeqCst);
    f.dispatcher.pass.run().await;
    f.estimates.get_fails.store(false, Ordering::SeqCst);
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::Done));
    assert_eq!(f.estimate_of(&key).await.unwrap().actual_minutes, None);
}

#[tokio::test]
async fn a_person_start_with_a_setup_confirms_the_proposal_the_run_builds_on() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    f.configure(|config| {
        setup_config(config);
        config.enabled = false;
    })
    .await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let key = f.ready("Manual", &["manual"]).await;
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.answer_estimate(&key, STRONG_ANSWER).await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Proposed
    );
    let started = f.dispatcher.service.start_work(&key).await.unwrap();
    assert_eq!(
        started,
        nullradix_app::dispatch::control::WorkStart::SettingUp
    );
    // confirmed before the deferred run exists, so its budget and minutes are kept
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Confirmed);
    assert_eq!(estimate.values.level, Some(Level::Strong));
    f.setup.entered.notified().await;
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    let profile = f.latest_run(&key).await.dispatch().unwrap().profile.clone();
    assert_eq!(profile.name, "large");
    f.advance(15);
    f.agent_changes(&key, "done", None).await;
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.estimate_of(&key).await.unwrap().actual_minutes, Some(15));
}

#[tokio::test]
async fn a_person_start_takes_the_level_label_over_the_proposal() {
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let key = f.ready("Labelled", &["manual", "effort:light"]).await;
    f.dispatcher.service.start_estimate(&key).await.unwrap();
    f.answer_estimate(&key, STRONG_ANSWER).await;
    f.dispatcher.pass.run().await;
    f.dispatcher.service.start_work(&key).await.unwrap();
    let profile = f.latest_run(&key).await.dispatch().unwrap().profile.clone();
    assert_ne!(profile.name, "large");
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Confirmed);
    assert_eq!(estimate.values.level, Some(Level::Light));
    assert_eq!(estimate.values.source, Some(EstimateSource::Label));
}

/// Two Codex accounts and two Claude accounts, the first profile on Codex with a Claude fallback.
async fn codex_with_fallback() -> (Fixture, Vec<Account>, Vec<Account>) {
    let f = fixture().await;
    let claude = f.with_accounts(&["Max", "Pro"]).await;
    let mut codex = Vec::new();
    for name in ["Codex One", "Codex Two"] {
        codex.push(
            f.accounts
                .create_of_kind(name, None, nullradix_domain::AccountKind::Codex, None)
                .await
                .unwrap(),
        );
    }
    f.configure(|config| {
        let name = config.default_profile.clone();
        make_codex(config, &name);
        for profile in &mut config.profiles {
            if profile.name == name {
                profile.fallback = Some(String::from("small"));
            }
        }
    })
    .await;
    (f, codex, claude)
}

fn is_among(accounts: &[Account], id: uuid::Uuid) -> bool {
    accounts.iter().any(|account| account.id().as_uuid() == id)
}

#[tokio::test]
async fn a_codex_run_at_its_limit_pauses_only_that_account_and_the_retry_takes_the_other() {
    let (f, codex, claude) = codex_with_fallback().await;
    let key = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    f.stop_starting().await;
    let limited = f.account_of(&key).await;
    assert!(is_among(&codex, limited));
    let run = f
        .end_run(&key, RunOutcome::Failed, Some(1), Some(limit_abort()))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(f.outcome(run).await, Some(DispatchOutcome::PauseLimit));
    let pauses = f.dispatcher.pauses.active().await.unwrap();
    assert_eq!(pauses.len(), 1, "{pauses:?}");
    assert_eq!(pauses[0].account.as_uuid(), limited);
    assert_eq!(f.paused_until().await, None);
    f.dispatcher.service.set_enabled(true).await.unwrap();
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    let second = f.account_of(&key).await;
    assert!(is_among(&codex, second));
    assert_ne!(second, limited);
    let profile = f.latest_run(&key).await.dispatch().unwrap().profile.clone();
    assert_eq!(profile.agent, nullradix_domain::AgentKind::Codex);
    assert_eq!(profile.fallback_from, None);
    let untouched = f.dispatcher.pauses.active().await.unwrap();
    assert!(
        untouched
            .iter()
            .all(|pause| !is_among(&claude, pause.account.as_uuid()))
    );
}

#[tokio::test]
async fn with_every_codex_account_out_the_fallback_profile_starts_and_says_where_from() {
    let (f, codex, claude) = codex_with_fallback().await;
    let default = f.config.get().await.unwrap().config.default_profile;
    for account in &codex {
        f.pause(account, Timestamp::from_millis(START + 3 * HOUR))
            .await;
    }
    let key = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    let run = f.latest_run(&key).await;
    let dispatch = run.dispatch().unwrap();
    assert_eq!(dispatch.profile.name, "small");
    assert_eq!(dispatch.profile.agent, nullradix_domain::AgentKind::Claude);
    assert_eq!(
        dispatch.profile.fallback_from.as_deref(),
        Some(default.as_str())
    );
    assert!(is_among(&claude, dispatch.account.unwrap()));
    let (spec, _) = f.last_call();
    assert_eq!(spec.agent, Some(nullradix_domain::AgentKind::Claude));
    assert_eq!(spec.program, "claude");
    let body = f.marked(&key, SystemMarker::Start).await.remove(0);
    assert!(body.contains("fallback profile small"), "{body}");
    assert!(body.contains(&default), "{body}");
}

#[tokio::test]
async fn a_label_naming_an_agent_or_an_account_ignores_the_fallback_profile() {
    let (f, codex, _) = codex_with_fallback().await;
    for account in &codex {
        f.pause(account, Timestamp::from_millis(START + 3 * HOUR))
            .await;
    }
    let key = f.ready("Pinned", &["auto", "agent:codex"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert!(f.status_row(&key).await.contains("no account free"));
}

#[tokio::test]
async fn claude_accounts_are_not_read_while_a_codex_account_is_free() {
    let (f, codex, claude) = codex_with_fallback().await;
    let key = f.ready("Build", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    assert!(is_among(&codex, f.account_of(&key).await));
    let asked = f.limits.asked.lock().unwrap().clone();
    assert!(!asked.is_empty());
    assert!(
        asked.iter().all(|id| !is_among(&claude, id.as_uuid())),
        "{asked:?}"
    );
}

#[tokio::test]
async fn the_fallback_profile_waits_too_when_its_accounts_are_out_and_the_reason_names_both() {
    let (f, codex, claude) = codex_with_fallback().await;
    for account in codex.iter().chain(&claude) {
        f.pause(account, Timestamp::from_millis(START + 3 * HOUR))
            .await;
    }
    let key = f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    let row = f.status_row(&key).await;
    assert!(row.contains("fallback profile small"), "{row}");
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
    assert_eq!(f.record(&key).await.assignee, None);
}

#[tokio::test]
async fn a_missing_codex_holds_back_codex_tickets_with_a_note_and_claude_tickets_go_on() {
    let f = fixture().await;
    f.enable().await;
    f.codex_account().await;
    let codex_key = f.ready("Codex work", &["auto", "agent:codex"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [codex_key.clone()]);
    let missing = abort_of(
        AbortCategory::StartFailed,
        "codex could not be started: not found",
    );
    let run = f
        .end_run(&codex_key, RunOutcome::Failed, Some(127), Some(missing))
        .await;
    f.dispatcher.pass.run().await;
    assert_eq!(
        f.outcome(run).await,
        Some(DispatchOutcome::PauseClaudeMissing)
    );
    assert_eq!(f.paused_until().await, None, "the dispatcher goes on");
    assert!(f.dispatcher.pauses.active().await.unwrap().is_empty());
    assert!(f.abort_bodies(&codex_key).await.is_empty());
    let body = f.marked(&codex_key, SystemMarker::Pause).await.remove(0);
    assert!(
        body.contains("Codex was not found (command \"codex\")"),
        "{body}"
    );
    assert!(body.contains("all other tickets go on"), "{body}");
    f.configure(|config| config.wip = 3).await;
    let claude_key = f.ready("Claude work", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [claude_key], "{report:?}");
    let row = f.status_row(&codex_key).await;
    assert!(row.contains("Codex was not found"), "{row}");
    let error = f
        .dispatcher
        .service
        .start_work(&codex_key)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "work-not-ready");
    f.advance(61);
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [codex_key], "the hold ends with its time");
}

fn codex_missing_text() -> String {
    String::from("Codex was not found (command \"codex\"), Codex runs wait until 12:00")
}

fn hold_codex(f: &Fixture) {
    f.dispatcher.starter.hold_agent(
        nullradix_domain::AgentKind::Codex,
        Timestamp::from_millis(START + 3 * HOUR),
        "codex",
        codex_missing_text(),
    );
}

#[tokio::test]
async fn a_missing_codex_keeps_planning_on_a_codex_profile_from_starting_again() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    let key = f.unplanned("Plan me", None).await;
    f.dispatcher.service.start_planning(&key).await.unwrap();
    let missing = abort_of(
        AbortCategory::StartFailed,
        "codex could not be started: not found",
    );
    f.end_run(&key, RunOutcome::Failed, Some(127), Some(missing))
        .await;
    f.dispatcher.pass.run().await;
    let started = f.machine.specs.lock().unwrap().len();
    let error = f.dispatcher.service.start_planning(&key).await.unwrap_err();
    assert_eq!(error.code(), "dispatch-no-account");
    assert!(error.message().contains("Codex was not found"), "{error:?}");
    f.dispatcher.pass.run().await;
    assert_eq!(f.machine.specs.lock().unwrap().len(), started);
}

#[tokio::test]
async fn a_fallback_whose_agent_is_held_is_no_way_out() {
    let (f, codex, claude) = codex_with_fallback().await;
    // the Claude profile falls back to the Codex one
    f.configure(|config| {
        let name = config.default_profile.clone();
        for profile in &mut config.profiles {
            if profile.name == name {
                profile.agent = nullradix_domain::AgentKind::Claude;
                profile.fallback = Some(String::from("large"));
            }
        }
        make_codex(config, "large");
    })
    .await;
    for account in &claude {
        f.pause(account, Timestamp::from_millis(START + 3 * HOUR))
            .await;
    }
    hold_codex(&f);
    let key = f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert!(f.machine.specs.lock().unwrap().is_empty());
    assert_eq!(f.record(&key).await.assignee, None);
    f.dispatcher.accounts.holds().clear();
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    assert!(is_among(&codex, f.account_of(&key).await));
}

#[tokio::test]
async fn a_hold_ends_when_the_command_changes_and_when_the_dispatcher_is_resumed() {
    let f = fixture().await;
    f.enable().await;
    f.codex_account().await;
    hold_codex(&f);
    let key = f.ready("Codex work", &["auto", "agent:codex"]).await;
    let row = f.status_row(&key).await;
    assert!(row.contains("Codex was not found"), "{row}");
    f.configure(|config| config.codex.command = String::from("codex-next"))
        .await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key], "a new command ends the hold");
    hold_codex(&f);
    f.dispatcher.service.set_enabled(true).await.unwrap();
    assert_eq!(
        f.dispatcher.accounts.holds().active(
            nullradix_domain::AgentKind::Codex,
            Timestamp::from_millis(START),
            "codex"
        ),
        None
    );
    hold_codex(&f);
    f.dispatcher.service.resume().await.unwrap();
    assert_eq!(
        f.dispatcher.accounts.holds().active(
            nullradix_domain::AgentKind::Codex,
            Timestamp::from_millis(START),
            "codex"
        ),
        None
    );
}

#[tokio::test]
async fn a_pause_during_the_setup_that_moves_the_run_to_the_fallback_profile_gives_the_claim_back()
{
    let (f, codex, _) = codex_with_fallback().await;
    f.configure(setup_config).await;
    let gate = Arc::new(Notify::new());
    *f.setup.release.lock().unwrap() = Some(gate.clone());
    let key = f.ready("Build", &["auto"]).await;
    f.dispatcher.pass.run().await;
    f.setup.entered.notified().await;
    for account in &codex {
        f.pause(account, Timestamp::from_millis(START + HOUR)).await;
    }
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    assert!(f.run_accounts().await.is_empty());
    assert_eq!(f.record(&key).await.assignee, None);
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
}

#[tokio::test]
async fn a_held_codex_keeps_research_and_a_codex_estimate_from_starting() {
    let f = fixture().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.estimator(|settings| {
        settings.enabled = true;
        settings.agent = AgentKind::Codex;
        settings.model = None;
        settings.effort = None;
    })
    .await;
    f.codex_account().await;
    hold_codex(&f);
    let question = f.open_question("Which database?").await;
    let error = f
        .dispatcher
        .service
        .start_research(&question)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "dispatch-no-account");
    assert!(error.message().contains("Codex was not found"), "{error:?}");
    let key = f.ready("Estimate me", &[]).await;
    let error = f.dispatcher.service.start_estimate(&key).await.unwrap_err();
    assert_eq!(error.code(), "dispatch-no-account");
    assert!(error.message().contains("Codex was not found"), "{error:?}");
    assert!(f.machine.specs.lock().unwrap().is_empty());
    assert!(f.estimate_of(&key).await.is_none());
}

#[tokio::test]
async fn a_held_codex_keeps_a_merge_session_from_starting() {
    let f = fixture().await;
    let key = f.finished_ticket().await;
    f.configure(|config| make_codex(config, "medium")).await;
    f.codex_account().await;
    hold_codex(&f);
    f.conflict_in(&["a.rs"]);
    let before = f.machine.specs.lock().unwrap().len();
    f.dispatcher.pass.run().await;
    assert_eq!(f.sessions_of(&key).await, 0);
    assert_eq!(f.machine.specs.lock().unwrap().len(), before);
}

/// The first profile and the medium one run Codex, with the small Claude one as their fallback.
async fn codex_levels_with_fallback() -> (Fixture, Vec<Account>) {
    let (f, codex, _) = codex_with_fallback().await;
    f.configure(|config| {
        make_codex(config, "medium");
        for profile in &mut config.profiles {
            if profile.name == "medium" {
                profile.fallback = Some(String::from("small"));
            }
        }
    })
    .await;
    f.estimator(|settings| settings.enabled = true).await;
    f.confirm_off().await;
    (f, codex)
}

#[tokio::test]
async fn the_estimate_runs_before_a_held_agent_and_the_hold_then_keeps_the_build_back() {
    let (f, _) = codex_levels_with_fallback().await;
    hold_codex(&f);
    let key = f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Running
    );
    assert_eq!(f.status_row(&key).await, "estimate running");
    f.answer_estimate(&key, ANSWER).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(
        f.estimate_of(&key).await.unwrap().state,
        EstimateState::Confirmed
    );
    let row = f.status_row(&key).await;
    assert!(row.contains("Codex was not found"), "{row}");
    assert_eq!(f.record(&key).await.assignee, None);
    f.dispatcher.accounts.holds().clear();
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let profile = f.latest_run(&key).await.dispatch().unwrap().profile.clone();
    assert_eq!(profile.name, "medium");
    assert_eq!(profile.agent, AgentKind::Codex);
    assert_eq!(profile.fallback_from, None);
}

#[tokio::test]
async fn the_fallback_applies_to_the_build_after_the_estimate_has_run_on_its_own_agent() {
    let (f, codex) = codex_levels_with_fallback().await;
    for account in &codex {
        f.pause(account, Timestamp::from_millis(START + 3 * HOUR))
            .await;
    }
    let key = f.ready("Build", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    // the estimate is a Claude run: the Codex accounts being out does not touch it
    let (spec, _) = f.last_call();
    assert_eq!(spec.agent, Some(AgentKind::Claude));
    assert_eq!(f.status_row(&key).await, "estimate running");
    f.answer_estimate(&key, ANSWER).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let run = f.latest_run(&key).await;
    let dispatch = run.dispatch().unwrap();
    assert_eq!(dispatch.profile.name, "small");
    assert_eq!(dispatch.profile.agent, AgentKind::Claude);
    assert_eq!(dispatch.profile.fallback_from.as_deref(), Some("medium"));
    let estimate = f.estimate_of(&key).await.unwrap();
    assert_eq!(estimate.state, EstimateState::Confirmed);
    assert_eq!(estimate.values.level, Some(Level::Medium));
}

#[tokio::test]
async fn an_old_codex_cli_is_a_note_on_a_ready_codex_ticket_and_nothing_else() {
    use nullradix_app::dispatch::codex_cli::ProbeReply;
    let f = fixture().await;
    f.enable().await;
    f.codex_account().await;
    let codex = f.ready("Codex work", &["auto", "agent:codex"]).await;
    let claude = f.ready("Claude work", &["auto"]).await;
    f.configure(|config| config.wip = 5).await;
    let note_of = |status: &nullradix_app::dispatch::control::DispatcherStatus, key: &str| {
        status
            .tickets
            .iter()
            .find(|row| row.key == key)
            .map(|row| (row.reason.clone(), row.note.clone()))
            .unwrap()
    };

    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(note_of(&status, &codex), (String::from("ready"), None));
    assert_eq!(f.cli.calls.load(Ordering::SeqCst), 1);

    *f.cli.reply.lock().unwrap() = ProbeReply::Output(String::from("codex-cli 0.150.0"));
    f.configure(|config| config.codex.command = String::from("codex-old"))
        .await;
    let status = f.dispatcher.service.status(None).await.unwrap();
    let (reason, note) = note_of(&status, &codex);
    assert_eq!(reason, "ready", "the note blocks nothing");
    let note = note.unwrap();
    assert!(
        note.contains("0.150.0") && note.contains("0.162.0"),
        "{note}"
    );
    assert_eq!(note_of(&status, &claude), (String::from("ready"), None));
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.contains(&codex), "{report:?}");
}

#[tokio::test]
async fn a_missing_codex_cli_adds_no_note_to_a_ticket() {
    use nullradix_app::dispatch::codex_cli::ProbeReply;
    let f = fixture().await;
    f.enable().await;
    f.codex_account().await;
    *f.cli.reply.lock().unwrap() = ProbeReply::NotFound;
    let codex = f.ready("Codex work", &["auto", "agent:codex"]).await;
    let status = f.dispatcher.service.status(None).await.unwrap();
    let row = status.tickets.iter().find(|row| row.key == codex).unwrap();
    assert_eq!((row.reason.as_str(), row.note.as_deref()), ("ready", None));
}

static MEMBER_RUNS: AtomicUsize = AtomicUsize::new(0);

impl Fixture {
    fn team_channel(&self) -> nullradix_app::teams::TeamChannel {
        nullradix_app::teams::TeamChannel::new(
            self.store.clone(),
            self.store.clone(),
            self.clock.clone(),
            Arc::new(UuidV7Generator),
            ChangeSignal::new(),
        )
    }

    /// The newest team of the ticket.
    async fn team_of(&self, key: &str) -> Option<nullradix_app::teams::TeamRecord> {
        let ticket = self.record(key).await.id;
        self.store.latest_team(ticket).await.unwrap()
    }

    async fn parts_of(
        &self,
        team: &nullradix_app::teams::TeamRecord,
    ) -> Vec<nullradix_app::teams::TeamPartRecord> {
        nullradix_app::teams::TeamRepository::parts(self.store.as_ref(), team.id, team.round)
            .await
            .unwrap()
    }

    async fn members_of(
        &self,
        team: &nullradix_app::teams::TeamRecord,
    ) -> Vec<nullradix_app::teams::TeamMemberRecord> {
        nullradix_app::teams::TeamRepository::members(self.store.as_ref(), team.id)
            .await
            .unwrap()
    }

    /// The run of the newest member of the team that splits.
    async fn orchestrator_of(&self, team: &nullradix_app::teams::TeamRecord) -> Id<Run> {
        self.members_of(team)
            .await
            .iter()
            .rev()
            .find(|member| member.step == nullradix_domain::MemberStep::Split)
            .unwrap()
            .run
    }

    /// A team whose orchestrator split and ended, so it builds and no run keeps its ticket.
    async fn team_building(&self) -> (String, nullradix_app::teams::TeamRecord) {
        let (key, team) = self.team_started(&["auto", "team:default"]).await;
        let run = self.orchestrator_of(&team).await;
        self.team_channel()
            .report_split(run, None, &one_part())
            .await
            .unwrap();
        self.end_run(&key, RunOutcome::Succeeded, Some(0), None)
            .await;
        let report = self.dispatcher.pass.run().await;
        assert!(report.errors.is_empty(), "{report:?}");
        let team = self.team_of(&key).await.unwrap();
        assert_eq!(team.state, nullradix_domain::TeamState::Building);
        (key, team)
    }

    /// Marks every part of the team as built, so no builder starts for it.
    async fn build_parts(&self, team: &nullradix_app::teams::TeamRecord) {
        for part in self.parts_of(team).await {
            let built = nullradix_app::teams::TeamPartRecord {
                state: nullradix_domain::TeamPartState::Built,
                ..part
            };
            nullradix_app::teams::TeamRepository::update_part(
                self.store.as_ref(),
                &built,
                Timestamp::from_millis(START),
            )
            .await
            .unwrap()
            .unwrap();
        }
    }

    /// The runner reports a member run as ended cleanly.
    async fn finish_member(&self, run: Id<Run>) {
        let row = self.run_of(run).await;
        let end = RunEnd {
            exit_code: Some(0),
            error: None,
        };
        let next = row
            .finished(
                RunOutcome::Succeeded,
                end,
                Timestamp::from_millis(START + 1),
            )
            .unwrap();
        nullradix_app::runs::RunRepository::update(self.store.as_ref(), &next, row.version())
            .await
            .unwrap();
    }

    /// Starts a team ticket and runs the pass that starts its orchestrator.
    async fn team_started(&self, labels: &[&str]) -> (String, nullradix_app::teams::TeamRecord) {
        self.enable().await;
        let key = self.ready("Build the team part", labels).await;
        let report = self.dispatcher.pass.run().await;
        assert_eq!(report.started, [key.clone()], "{report:?}");
        let team = self.team_of(&key).await.unwrap();
        (key, team)
    }
}

fn one_part() -> Vec<nullradix_app::teams::PartInput> {
    vec![nullradix_app::teams::PartInput {
        title: Some(String::from("Everything")),
        brief: Some(String::from("Build it.")),
        touches: vec![String::from("src/")],
    }]
}

#[tokio::test]
async fn a_team_label_starts_an_orchestrator_run_instead_of_a_work_run() {
    use nullradix_domain::{MemberStep, RunKind, TeamRole, TeamState};
    let f = fixture().await;
    let (key, team) = f.team_started(&["auto", "team:default"]).await;
    assert_eq!(team.state, TeamState::Splitting);
    assert_eq!(team.round, 1);
    assert_eq!(team.base_commit.as_deref(), Some("tip0001"));
    let record = f.record(&key).await;
    assert_eq!(record.assignee.as_deref(), Some("worker-ARC-0001-team"));
    let runs = f.active_runs().await;
    assert_eq!(runs.len(), 1);
    let kind = runs[0].dispatch().unwrap().kind;
    assert_eq!(kind, RunKind::Orchestrate);
    let members = f.members_of(&team).await;
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].run, runs[0].id());
    assert_eq!(
        (members[0].role, members[0].step, members[0].part),
        (TeamRole::Orchestrator, MemberStep::Split, None)
    );
    // a status message tells the channel who started
    let page = f.team_channel().messages(&key, 0, None).await.unwrap();
    assert!(page.items[0].body.contains("started on ARC-0001"));
    // the next pass leaves it alone: the orchestrator is running
    let again = f.dispatcher.pass.run().await;
    assert!(
        again.started.is_empty() && again.errors.is_empty(),
        "{again:?}"
    );
    assert_eq!(f.active_runs().await.len(), 1);
}

#[tokio::test]
async fn a_confirmed_team_estimate_starts_a_team_without_a_label() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Estimate me", &["auto"]).await;
    let change = ConfirmInput {
        mode: Some(EstimateMode::Team),
        ..confirm_input(proposed.version)
    };
    f.dispatcher
        .service
        .confirm_estimate(&key, change, "Tester")
        .await
        .unwrap();
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Splitting);
}

#[tokio::test]
async fn team_single_starts_a_work_run_even_when_teams_are_the_default() {
    let f = fixture().await;
    f.templates.by_default.store(true, Ordering::SeqCst);
    f.enable().await;
    let key = f.ready("Alone", &["auto", "team:single"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    assert!(f.team_of(&key).await.is_none());
    let runs = f.active_runs().await;
    assert_eq!(
        runs[0].dispatch().unwrap().kind,
        nullradix_domain::RunKind::Work
    );
}

#[tokio::test]
async fn a_default_team_on_a_shared_worktree_starts_a_work_run_with_the_work_agent() {
    let f = fixture().await;
    f.templates.by_default.store(true, Ordering::SeqCst);
    f.configure(|config| {
        config.enabled = true;
        config.review_before_merge = false;
        config.wip = 1;
        config.join_worktrees = nullradix_domain::JoinWorktrees::SameSpec;
    })
    .await;
    let first = f
        .ready_in("First of the spec", &["auto"], Some("one-spec"))
        .await;
    let second = f
        .ready_in("Second of the spec", &["auto"], Some("one-spec"))
        .await;
    for key in [&first, &second] {
        f.worktrees
            .start(
                key,
                f.local,
                ROOT,
                StartMode::AutoJoin,
                false,
                false,
                &f.person,
            )
            .await
            .unwrap();
        f.tickets
            .release(
                key,
                Some("planned"),
                &f.person,
                None,
                WriteOptions::default(),
            )
            .await
            .unwrap();
    }
    assert!(f.worktrees.shared(&first).await.unwrap());
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [first.clone()], "{report:?}");
    // a team chosen by the default switch works alone, so this ticket is single
    assert!(f.team_of(&first).await.is_none());
    assert_eq!(
        f.active_runs().await[0].dispatch().unwrap().kind,
        nullradix_domain::RunKind::Work
    );
    assert_eq!(
        f.record(&first).await.assignee.as_deref(),
        Some("worker-ARC-0001")
    );
}

#[tokio::test]
async fn the_by_default_switch_starts_a_team_without_a_label() {
    let f = fixture().await;
    f.templates.by_default.store(true, Ordering::SeqCst);
    let (key, team) = f.team_started(&["auto"]).await;
    assert_eq!(team.state, nullradix_domain::TeamState::Splitting);
    assert_eq!(
        f.active_runs().await[0].dispatch().unwrap().kind,
        nullradix_domain::RunKind::Orchestrate
    );
    assert_eq!(
        f.record(&key).await.assignee.as_deref(),
        Some("worker-ARC-0001-team")
    );
}

#[tokio::test]
async fn an_unknown_team_template_keeps_the_ticket_back_and_says_why() {
    let f = fixture().await;
    f.enable().await;
    f.ready("Named", &["auto", "team:nobody"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert!(
        status.tickets[0].reason.contains("nobody"),
        "{}",
        status.tickets[0].reason
    );
    assert!(f.started_cwds().is_empty());
}

#[tokio::test]
async fn a_valid_split_creates_the_parts_and_moves_the_team_to_building() {
    use nullradix_domain::{TeamPartState, TeamState};
    let f = fixture().await;
    let (key, team) = f.team_started(&["auto", "team:default"]).await;
    let run = f.orchestrator_of(&team).await;
    let parts = [
        nullradix_app::teams::PartInput {
            title: Some(String::from("The model")),
            brief: Some(String::from("Add the model.")),
            touches: vec![String::from("src/model/")],
        },
        nullradix_app::teams::PartInput {
            title: Some(String::from("The view")),
            brief: Some(String::from("Add the view.")),
            touches: vec![String::from("src/view/")],
        },
    ];
    f.team_channel()
        .report_split(run, None, &parts)
        .await
        .unwrap();
    // the orchestrator ends; its report stays
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let after = f.team_of(&key).await.unwrap();
    assert_eq!(after.state, TeamState::Building);
    let given = f.parts_of(&after).await;
    let titles: Vec<&str> = given.iter().map(|part| part.title.as_str()).collect();
    assert_eq!(titles, ["The model", "The view"]);
    assert!(
        given
            .iter()
            .all(|part| part.state == TeamPartState::Waiting)
    );
    // the member row of the orchestrator settled and no new run started yet
    assert!(f.members_of(&after).await[0].settled_at.is_some());
    assert!(f.active_runs().await.is_empty());
    // the next pass starts one builder per part, each in its own folder on its own branch
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let again = f.team_of(&key).await.unwrap();
    let given = f.parts_of(&again).await;
    assert!(
        given
            .iter()
            .all(|part| part.state == TeamPartState::Building)
    );
    assert_eq!(f.active_runs().await.len(), 2);
    let made: Vec<_> = f
        .detached
        .created
        .lock()
        .unwrap()
        .iter()
        .filter(|made| made.purpose == DetachedPurpose::Build)
        .cloned()
        .collect();
    let branches: Vec<_> = made.iter().filter_map(|made| made.branch.clone()).collect();
    assert_eq!(branches, [format!("team/{key}/1"), format!("team/{key}/2")]);
    assert_ne!(made[0].subject, made[1].subject);
    let folders = f.detached.folders.lock().unwrap().len();
    assert_eq!(folders, 2);
    // a further pass changes nothing
    let version = again.version;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let last = f.team_of(&key).await.unwrap();
    assert_eq!((last.state, last.version), (TeamState::Building, version));
    assert_eq!(f.parts_of(&last).await.len(), 2);
    assert_eq!(f.active_runs().await.len(), 2);
}

#[tokio::test]
async fn two_missed_splits_fall_back_to_one_part_once() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f.team_started(&["auto", "team:default"]).await;
    // the first orchestrator ends without a split: it is asked again
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let asked = f.team_of(&key).await.unwrap();
    assert_eq!(asked.state, TeamState::Splitting);
    assert_eq!(f.members_of(&asked).await.len(), 2);
    assert_eq!(f.active_runs().await.len(), 1);
    // the second misses too: one part with the whole ticket
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let fallen = f.team_of(&key).await.unwrap();
    assert_eq!(fallen.state, TeamState::Building);
    let parts = f.parts_of(&fallen).await;
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].title, "Build the team part");
    assert!(f.active_runs().await.is_empty());
    // the next pass starts the builder of the only part
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.active_runs().await.len(), 1);
    // another pass neither adds a part nor a run
    let started = f.team_of(&key).await.unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let again = f.team_of(&key).await.unwrap();
    assert_eq!(again.version, started.version);
    assert_eq!(f.parts_of(&again).await.len(), 1);
    assert_eq!(f.members_of(&again).await.len(), 3);
    assert_eq!(f.active_runs().await.len(), 1);
    assert_eq!(team.id, again.id);
}

#[tokio::test]
async fn only_the_orchestrator_of_a_split_may_answer_it() {
    use nullradix_domain::{MemberStep, TeamRole};
    let f = fixture().await;
    let (key, team) = f.team_started(&["auto", "team:default"]).await;
    let channel = f.team_channel();
    // a run that is no member of any team
    let stranger = Id::<Run>::from_uuid(uuid::Uuid::from_u128(0xdead));
    let error = channel
        .report_split(stranger, None, &one_part())
        .await
        .unwrap_err();
    assert_eq!(error.code(), "team-not-member");
    // a reviewer and a merge run sit in the team but may not split
    for (role, step) in [
        (TeamRole::Reviewer, MemberStep::Review),
        (TeamRole::Orchestrator, MemberStep::Merge),
    ] {
        let run = f.insert_member_run(&team, role, step).await;
        let error = channel
            .report_split(run, None, &one_part())
            .await
            .unwrap_err();
        assert_eq!(
            (error.kind(), error.code()),
            (nullradix_app::ErrorKind::Forbidden, "team-not-member"),
            "{role:?} {step:?}"
        );
    }
    // a bad split of the right run is refused as invalid
    let run = f.orchestrator_of(&team).await;
    let error = channel.report_split(run, None, &[]).await.unwrap_err();
    assert_eq!(error.code(), "team-split-invalid");
    // and a key of another ticket does not match the seat
    let other = f.ready("Other", &["auto"]).await;
    let error = channel
        .report_split(run, Some(&other), &one_part())
        .await
        .unwrap_err();
    assert_eq!(error.code(), "team-not-member");
    channel
        .report_split(run, Some(&key), &one_part())
        .await
        .unwrap();
}

impl Fixture {
    /// A running member run of the team in the given seat, for refusal tests.
    async fn insert_member_run(
        &self,
        team: &nullradix_app::teams::TeamRecord,
        role: nullradix_domain::TeamRole,
        step: nullradix_domain::MemberStep,
    ) -> Id<Run> {
        self.insert_member_run_of(team, role, step, nullradix_domain::RunKind::Review)
            .await
    }

    async fn insert_member_run_of(
        &self,
        team: &nullradix_app::teams::TeamRecord,
        role: nullradix_domain::TeamRole,
        step: nullradix_domain::MemberStep,
        kind: nullradix_domain::RunKind,
    ) -> Id<Run> {
        let key = self.record_by_id(team.ticket).await;
        let template = self.latest_run(&key).await;
        let mut dispatch = template.dispatch().unwrap().clone();
        dispatch.subject_key = Some(key);
        dispatch.kind = kind;
        let n = MEMBER_RUNS.fetch_add(1, Ordering::SeqCst) as u128;
        let row = Run::new(
            Id::from_uuid(uuid::Uuid::from_u128(0xbeef_0000 + n)),
            nullradix_domain::RunLabel::parse("team member").unwrap(),
            Timestamp::from_millis(START),
        )
        .with_dispatch(dispatch);
        let seat = nullradix_app::teams::NewMember {
            team: team.id,
            role,
            slot: 3,
            part: None,
            round: team.round,
            step,
        };
        self.store.insert_member_run(&row, &seat).await.unwrap();
        row.id()
    }

    async fn record_by_id(&self, ticket: Id<nullradix_domain::Ticket>) -> String {
        nullradix_app::teams::TeamRepository::ticket_key(self.store.as_ref(), ticket)
            .await
            .unwrap()
            .unwrap()
            .to_string()
    }
}

#[tokio::test]
async fn a_team_holds_one_place_of_the_limit_and_keeps_its_ticket_alive() {
    let f = fixture().await;
    f.enable().await;
    f.configure(|config| config.wip = 2).await;
    let team_key = f.ready("The team", &["auto", "team:default"]).await;
    let first = f.ready("First", &["auto"]).await;
    let second = f.ready("Second", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [team_key.clone(), first], "{report:?}");
    assert_eq!(report.queued, [second]);
    // the orchestrator splits and ends: no run keeps the ticket, the team still holds its place
    let team = f.team_of(&team_key).await.unwrap();
    let run = f.orchestrator_of(&team).await;
    f.team_channel()
        .report_split(run, None, &one_part())
        .await
        .unwrap();
    f.end_run(&team_key, RunOutcome::Succeeded, Some(0), None)
        .await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!((status.active, status.wip), (2, 2));
    assert!(
        f.active_runs().await.iter().all(|run| {
            run.dispatch().unwrap().subject_key.as_deref() != Some(team_key.as_str())
        })
    );
    // an old claim is not stale while the team works
    f.advance(24 * 60 * 30);
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let record = f.record(&team_key).await;
    assert_eq!(record.assignee.as_deref(), Some("worker-ARC-0001-team"));
    assert_eq!(record.status, nullradix_domain::TicketStatus::InProgress);
    assert!(f.team_of(&team_key).await.unwrap().finished_at.is_none());
}

#[tokio::test]
async fn a_finished_member_run_is_not_settled_by_the_state_of_the_ticket() {
    use nullradix_domain::{MemberStep, RunKind, TeamRole};
    let f = fixture().await;
    let (key, team) = f.team_building().await;
    f.build_parts(&team).await;
    let run = f
        .insert_member_run_of(&team, TeamRole::Builder, MemberStep::Build, RunKind::Work)
        .await;
    // the builder ends and leaves the ticket as it was: no work-run rule applies to it
    f.finish_member(run).await;
    let before = f.record(&key).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let after = f.record(&key).await;
    assert_eq!(
        (after.status, after.assignee.clone(), after.version),
        (before.status, before.assignee.clone(), before.version)
    );
    assert_eq!(f.outcome(run).await, None);
    assert!(f.comments.list(&key).await.unwrap().iter().all(|line| {
        line.comment.record().system_marker != Some(nullradix_domain::SystemMarker::Abort)
    }));
    // the team step settled the member row of the ended run
    let members = f.members_of(&team).await;
    let member = members.iter().find(|member| member.run == run).unwrap();
    assert!(member.settled_at.is_some());
}

#[tokio::test]
async fn many_finished_member_runs_do_not_starve_the_evaluation_of_a_work_run() {
    use nullradix_domain::{MemberStep, RunKind, TeamRole};
    let f = fixture().await;
    f.configure(|config| config.wip = 2).await;
    let (_, team) = f.team_building().await;
    f.build_parts(&team).await;
    for _ in 0..51 {
        let run = f
            .insert_member_run_of(&team, TeamRole::Builder, MemberStep::Build, RunKind::Work)
            .await;
        f.finish_member(run).await;
    }
    let plain = f.ready("Plain", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [plain.clone()]);
    let run = f.finish_run(&plain).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(f.outcome(run).await.is_some(), "the work run was evaluated");
}

#[tokio::test]
async fn a_team_is_stopped_when_its_ticket_leaves_in_progress() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f.team_started(&["auto", "team:default"]).await;
    let run = f.orchestrator_of(&team).await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("backlog")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let stopped = f.team_of(&key).await.unwrap();
    assert_eq!(stopped.state, TeamState::Stopped);
    assert!(stopped.finished_at.is_some());
    assert_eq!(f.machine.cancelled.lock().unwrap().as_slice(), [run]);
    assert!(f.members_of(&stopped).await[0].settled_at.is_some());
    // the place is free again
    let status = f.dispatcher.service.status(None).await.unwrap();
    assert_eq!(status.active, 0);
    let page = f.team_channel().messages(&key, 0, None).await.unwrap();
    assert!(page.items.last().unwrap().body.contains("stopped"));
}

#[tokio::test]
async fn a_team_is_stopped_when_its_ticket_belongs_to_another_agent() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, _) = f.team_building().await;
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        assignee: Some(Some(String::from("someone-else"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(f.team_of(&key).await.unwrap().state, TeamState::Stopped);
}

#[tokio::test]
async fn a_ticket_with_an_active_team_is_not_ready_to_be_taken_again() {
    let f = fixture().await;
    let (key, _) = f.team_started(&["auto", "team:default"]).await;
    f.tickets
        .release(
            &key,
            Some("planned"),
            &f.person,
            None,
            WriteOptions::default(),
        )
        .await
        .unwrap();
    let status = f.dispatcher.service.status(None).await.unwrap();
    let row = status.tickets.iter().find(|row| row.key == key).unwrap();
    assert_eq!(row.reason, "the ticket has an active team");
}

#[tokio::test]
async fn a_failed_orchestrator_spawn_gives_the_claim_back_at_once() {
    let f = fixture().await;
    f.enable().await;
    f.machine.fail_start.store(true, Ordering::SeqCst);
    let key = f.ready("Build", &["auto", "team:default"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.errors.len(), 1, "{report:?}");
    let record = f.record(&key).await;
    assert_eq!(record.assignee, None);
    assert_eq!(record.status, nullradix_domain::TicketStatus::Planned);
    // the team of the failed start is over, so nothing holds a place
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, nullradix_domain::TeamState::Stopped);
    assert!(f.abort_bodies(&key).await.is_empty());
    assert_eq!(f.dispatcher.service.status(None).await.unwrap().active, 0);
}

#[tokio::test]
async fn the_team_starts_with_the_fallback_profile_and_account_the_start_confirmed() {
    let (f, codex, claude) = codex_with_fallback().await;
    f.configure(|config| {
        make_codex(config, "medium");
        for profile in &mut config.profiles {
            if profile.name == "medium" {
                profile.fallback = Some(String::from("small"));
            }
        }
    })
    .await;
    for account in &codex {
        f.pause(account, Timestamp::from_millis(START + 3 * HOUR))
            .await;
    }
    let key = f.ready("Build", &["auto", "team:default"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    let run = f.latest_run(&key).await;
    let dispatch = run.dispatch().unwrap();
    assert_eq!(dispatch.kind, nullradix_domain::RunKind::Orchestrate);
    assert_eq!(dispatch.profile.name, "small");
    assert_eq!(dispatch.profile.agent, nullradix_domain::AgentKind::Claude);
    assert_eq!(dispatch.profile.fallback_from.as_deref(), Some("medium"));
    let used = dispatch.account.unwrap();
    assert!(is_among(&claude, used));
    let body = f.marked(&key, SystemMarker::Start).await.remove(0);
    assert!(body.contains("fallback profile small"), "{body}");
    let account = claude
        .iter()
        .find(|account| account.id().as_uuid() == used)
        .unwrap();
    assert!(body.contains(account.slug().as_str()), "{body}");
}

#[tokio::test]
async fn with_automatic_starts_off_a_confirmed_team_estimate_starts_a_work_run() {
    let f = fixture_with(false).await;
    f.estimator(|settings| settings.enabled = true).await;
    let (key, proposed) = f.proposed("Estimate me", &["auto"]).await;
    let change = ConfirmInput {
        mode: Some(EstimateMode::Team),
        ..confirm_input(proposed.version)
    };
    f.dispatcher
        .service
        .confirm_estimate(&key, change, "Tester")
        .await
        .unwrap();
    f.enable().await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    assert!(f.team_of(&key).await.is_none());
    assert_eq!(
        f.active_runs().await[0].dispatch().unwrap().kind,
        nullradix_domain::RunKind::Work
    );
}

#[tokio::test]
async fn with_automatic_starts_off_the_by_default_switch_starts_a_work_run() {
    let f = fixture_with(false).await;
    f.templates.by_default.store(true, Ordering::SeqCst);
    f.enable().await;
    let key = f.ready("Alone", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    assert!(f.team_of(&key).await.is_none());
    assert_eq!(
        f.active_runs().await[0].dispatch().unwrap().kind,
        nullradix_domain::RunKind::Work
    );
}

#[tokio::test]
async fn with_automatic_starts_off_the_label_still_starts_a_team() {
    let f = fixture_with(false).await;
    f.enable().await;
    let key = f.ready("Team", &["auto", "team:default"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [key.clone()]);
    assert!(f.team_of(&key).await.is_some());
}

#[tokio::test]
async fn a_ticket_that_changes_while_its_team_starts_stops_the_team() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    f.enable().await;
    let key = f.ready("Build", &["auto", "team:default"]).await;
    let gate = Arc::new(Notify::new());
    *f.machine.hold_start.lock().unwrap() = Some(gate.clone());
    let pass = tokio::spawn({
        let pass = f.dispatcher.pass.clone();
        async move { pass.run().await }
    });
    f.machine.start_entered.notified().await;
    f.tickets
        .release(
            &key,
            Some("planned"),
            &f.person,
            None,
            WriteOptions::default(),
        )
        .await
        .unwrap();
    gate.notify_one();
    let report = pass.await.unwrap();
    assert!(report.started.is_empty(), "{report:?}");
    assert_eq!(f.machine.cancelled.lock().unwrap().len(), 1);
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Stopped);
    assert!(f.comments.list(&key).await.unwrap().iter().all(|line| {
        line.comment.record().system_marker != Some(nullradix_domain::SystemMarker::Start)
    }));
}

/// A template named `name` with an orchestrator, `builders` builders and one reviewer.
fn pair_template(name: &str, builders: usize) -> nullradix_domain::TeamTemplate {
    let mut template = nullradix_domain::team::default_template();
    name.clone_into(&mut template.name);
    let mut kept = 0;
    template.members.retain(|member| match member.role {
        nullradix_domain::TeamRole::Builder => {
            kept += 1;
            kept <= builders
        }
        nullradix_domain::TeamRole::Reviewer => member.slot == 0,
        nullradix_domain::TeamRole::Orchestrator => true,
    });
    template
}

#[tokio::test]
async fn a_project_template_named_by_the_label_starts_a_team_with_its_snapshot() {
    use nullradix_app::teams::snapshot::template_of;
    use nullradix_domain::TeamRole;
    let f = fixture_stored().await;
    f.enable().await;
    let key = f.ready("Pair", &["auto", "team:pair"]).await;
    let project = f.record(&key).await.project;
    let stored = f
        .catalog
        .create(Some(project), pair_template("pair", 1), false)
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let team = f.team_of(&key).await.unwrap();
    let snapshot = template_of(&team.template).unwrap();
    assert_eq!(snapshot.name, "pair");
    assert_eq!(snapshot.members_of(TeamRole::Builder).len(), 1);
    assert_eq!(team.template_id, Some(stored.id.as_uuid()));
    // a template deleted meanwhile leaves the team and its snapshot as they are
    f.catalog
        .delete(stored.id, stored.version.value())
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let again = f.team_of(&key).await.unwrap();
    assert_eq!(template_of(&again.template).unwrap().name, "pair");
}

#[tokio::test]
async fn a_name_without_a_stored_template_keeps_the_ticket_back() {
    let f = fixture_stored().await;
    f.enable().await;
    let key = f.ready("Named", &["auto", "team:nobody"]).await;
    let report = f.dispatcher.pass.run().await;
    assert!(report.started.is_empty(), "{report:?}");
    let status = f.dispatcher.service.status(None).await.unwrap();
    let row = status.tickets.iter().find(|row| row.key == key).unwrap();
    assert!(row.reason.contains("nobody"), "{}", row.reason);
}

#[tokio::test]
async fn the_stored_by_default_switch_starts_teams_and_a_project_row_overrides_it() {
    let f = fixture_stored().await;
    f.enable().await;
    f.configure(|config| config.wip = 2).await;
    let global = f.catalog.settings(None).await.unwrap();
    f.catalog
        .put_settings(
            None,
            Some(true),
            global.version.map_or(0, nullradix_domain::Version::value),
        )
        .await
        .unwrap();
    let first = f.ready("Plain", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [first.clone()]);
    assert!(f.team_of(&first).await.is_some());
    // the project says no: the next ticket is a single run
    let project = f.record(&first).await.project;
    f.catalog
        .put_settings(Some(project), Some(false), 0)
        .await
        .unwrap();
    let second = f.ready("Single", &["auto"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [second.clone()]);
    assert!(f.team_of(&second).await.is_none());
    // team:single and a named template still win over the switch
    f.catalog
        .put_settings(Some(project), None, 1)
        .await
        .unwrap();
    f.configure(|config| config.wip = 3).await;
    let third = f.ready("Alone", &["auto", "team:single"]).await;
    assert_eq!(f.dispatcher.pass.run().await.started, [third.clone()]);
    assert!(f.team_of(&third).await.is_none());
}

fn part_input(title: &str, touches: &[&str]) -> nullradix_app::teams::PartInput {
    nullradix_app::teams::PartInput {
        title: Some(title.to_owned()),
        brief: Some(format!("Do {title}.")),
        touches: touches.iter().map(|touch| (*touch).to_owned()).collect(),
    }
}

impl Fixture {
    /// A team whose orchestrator split into `parts` and ended; no pass has settled it yet.
    async fn team_split(
        &self,
        parts: &[nullradix_app::teams::PartInput],
    ) -> (String, nullradix_app::teams::TeamRecord) {
        let (key, team) = self.team_started(&["auto", "team:default"]).await;
        let run = self.orchestrator_of(&team).await;
        self.team_channel()
            .report_split(run, None, parts)
            .await
            .unwrap();
        self.end_run(&key, RunOutcome::Succeeded, Some(0), None)
            .await;
        (key, team)
    }

    /// A team that split into `parts`, with the pass that starts the builders already run.
    async fn team_with_parts(
        &self,
        parts: &[nullradix_app::teams::PartInput],
    ) -> (String, nullradix_app::teams::TeamRecord) {
        let (key, _) = self.team_split(parts).await;
        // one pass settles the split, the next starts the builders
        for _ in 0..2 {
            let report = self.dispatcher.pass.run().await;
            assert!(report.errors.is_empty(), "{report:?}");
        }
        let team = self.team_of(&key).await.unwrap();
        (key, team)
    }

    /// The builder runs of the team that no pass has settled yet.
    async fn open_builders(&self, team: &nullradix_app::teams::TeamRecord) -> Vec<Id<Run>> {
        self.members_of(team)
            .await
            .iter()
            .filter(|member| {
                member.role == nullradix_domain::TeamRole::Builder && member.settled_at.is_none()
            })
            .map(|member| member.run)
            .collect()
    }

    /// A member run ends the way the runner reports it.
    async fn end_member(&self, run: Id<Run>, outcome: RunOutcome, abort: Option<Abort>) {
        let row = self.run_of(run).await;
        let end = RunEnd {
            exit_code: Some(1),
            error: None,
        };
        let result = RunResult {
            abort,
            ..RunResult::default()
        };
        let now = Timestamp::from_millis(self.clock.now().as_millis());
        let next = row.finished_with(outcome, end, Some(result), now).unwrap();
        nullradix_app::runs::RunRepository::update(self.store.as_ref(), &next, row.version())
            .await
            .unwrap();
    }

    async fn team_after(
        &self,
        team: &nullradix_app::teams::TeamRecord,
    ) -> nullradix_app::teams::TeamRecord {
        let key = self.record_by_id(team.ticket).await;
        self.team_of(&key).await.unwrap()
    }

    async fn passes(&self, count: usize) {
        for _ in 0..count {
            let report = self.dispatcher.pass.run().await;
            assert!(report.errors.is_empty(), "{report:?}");
        }
    }

    async fn builder_started_for(&self, team: &nullradix_app::teams::TeamRecord) -> usize {
        self.members_of(team)
            .await
            .iter()
            .filter(|member| member.role == nullradix_domain::TeamRole::Builder)
            .count()
    }
}

#[tokio::test]
async fn parts_that_do_not_overlap_build_in_separate_folders_on_separate_branches() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f
        .team_with_parts(&[
            part_input("one", &["src/a/"]),
            part_input("two", &["src/b/"]),
        ])
        .await;
    let parts = f.parts_of(&team).await;
    assert!(
        parts
            .iter()
            .all(|part| part.state == TeamPartState::Building)
    );
    let made = f.detached.created.lock().unwrap().clone();
    let made: Vec<_> = made
        .iter()
        .filter(|made| made.purpose == DetachedPurpose::Build)
        .collect();
    assert_eq!(made.len(), 2);
    assert_ne!(made[0].subject, made[1].subject);
    assert_eq!(
        made[0].branch.as_deref(),
        Some(format!("team/{key}/1").as_str())
    );
    assert_eq!(
        made[1].branch.as_deref(),
        Some(format!("team/{key}/2").as_str())
    );
    // the runs cut from the tip of the ticket branch and keep their folders apart
    assert!(made.iter().all(|made| made.at == "tip0001"));
    let cwds = f.started_cwds();
    let builders: Vec<_> = cwds.iter().filter(|cwd| cwd.contains("build-")).collect();
    assert_eq!(builders.len(), 2, "{cwds:?}");
    assert_ne!(builders[0], builders[1]);
    // every builder member sits on its part
    let seats: Vec<_> = f
        .members_of(&team)
        .await
        .iter()
        .filter(|member| member.role == nullradix_domain::TeamRole::Builder)
        .map(|member| (member.slot, member.part))
        .collect();
    assert_eq!(seats, [(0, Some(0)), (1, Some(1))]);
}

#[tokio::test]
async fn overlapping_parts_never_build_together() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (_, team) = f
        .team_with_parts(&[
            part_input("one", &["src/a/"]),
            part_input("two", &["src/a/b/"]),
        ])
        .await;
    let parts = f.parts_of(&team).await;
    assert_eq!(parts[0].state, TeamPartState::Building);
    assert_eq!(parts[1].state, TeamPartState::Waiting);
    assert_eq!(f.open_builders(&team).await.len(), 1);
    // a built part still holds its area until it is merged, so the second part keeps waiting
    f.hold_merges(3);
    let run = f.open_builders(&team).await[0];
    f.team_channel()
        .report_builder(run, None, Some("done"), Some("built one"), None)
        .await
        .unwrap();
    let branch = f.parts_of(&team).await[0].branch.clone().unwrap();
    f.kept_branch(&branch, false);
    f.end_member(run, RunOutcome::Succeeded, None).await;
    f.passes(3).await;
    let team = f.team_after(&team).await;
    let parts = f.parts_of(&team).await;
    assert_eq!(parts[0].state, TeamPartState::Built);
    assert!(parts[0].tip.is_some());
    assert_eq!(parts[1].state, TeamPartState::Waiting);
    assert_eq!(f.builder_started_for(&team).await, 1);
}

#[tokio::test]
async fn a_builder_without_a_report_costs_an_attempt_and_the_limit_blocks_the_team() {
    use nullradix_domain::{TeamPartState, TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let first = f.open_builders(&team).await[0];
    f.end_member(first, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    // the first miss restarts the part in a fresh worktree
    assert_eq!((part.state, part.attempts), (TeamPartState::Building, 1));
    let second = f.open_builders(&team).await;
    assert_eq!(second.len(), 1);
    assert_ne!(second[0], first);
    f.end_member(second[0], RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Blocked);
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Failed, 2));
    let hold = team.hold_reason.clone().unwrap_or_default();
    assert!(hold.contains("part 1"), "{hold}");
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert!(f.open_builders(&team).await.is_empty());
    assert!(f.active_runs().await.is_empty());
}

#[tokio::test]
async fn a_usage_limit_pauses_only_the_account_of_the_builder_and_costs_no_attempt() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    f.limits.set(accounts[0].id(), 10, 10, None);
    f.limits.set(accounts[1].id(), 10, 10, None);
    let (key, team) = f.team_with_parts(&one_part()).await;
    let run = f.open_builders(&team).await[0];
    let limited = f.run_of(run).await.dispatch().unwrap().account.unwrap();
    f.end_member(run, RunOutcome::Failed, Some(limit_abort()))
        .await;
    f.passes(2).await;
    let pauses = f.dispatcher.pauses.active().await.unwrap();
    assert_eq!(pauses.len(), 1);
    assert_eq!(pauses[0].account.as_uuid(), limited);
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!(part.attempts, 0);
    // the part goes on with the other account, in the folder it has
    assert_eq!(part.state, TeamPartState::Building);
    let next = f.open_builders(&team).await;
    assert_eq!(next.len(), 1);
    let account = f.run_of(next[0]).await.dispatch().unwrap().account.unwrap();
    assert_ne!(account, limited);
}

#[tokio::test]
async fn only_the_running_builder_of_the_ticket_reports_and_a_member_never_changes_the_status() {
    use nullradix_domain::{MemberStep, TeamRole, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let channel = f.team_channel();
    let builder = f.open_builders(&team).await[0];
    // the orchestrator and a reviewer may not answer with a build report
    let orchestrator = f
        .insert_member_run(&team, TeamRole::Orchestrator, MemberStep::Split)
        .await;
    let reviewer = f
        .insert_member_run(&team, TeamRole::Reviewer, MemberStep::Review)
        .await;
    for run in [orchestrator, reviewer] {
        let error = channel
            .report_builder(run, None, Some("done"), Some("built"), None)
            .await
            .unwrap_err();
        assert_eq!(
            (error.kind(), error.code()),
            (nullradix_app::ErrorKind::Forbidden, "team-not-member")
        );
    }
    // a stranger is no member either
    let stranger = Id::<Run>::from_uuid(uuid::Uuid::from_u128(0xdead));
    let error = channel
        .report_builder(stranger, None, Some("done"), Some("built"), None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "team-not-member");
    // every member run is known as a member, a stranger and no run are not
    for run in [builder, orchestrator, reviewer] {
        assert!(channel.is_member(Some(&run.to_string())).await.unwrap());
    }
    assert!(
        !channel
            .is_member(Some(&stranger.to_string()))
            .await
            .unwrap()
    );
    assert!(!channel.is_member(None).await.unwrap());
    // the right builder reports, once
    channel
        .report_builder(builder, None, Some("done"), Some("built"), None)
        .await
        .unwrap();
    let member = f
        .members_of(&team)
        .await
        .into_iter()
        .find(|member| member.run == builder)
        .unwrap();
    assert!(member.report.is_some());
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
}

#[tokio::test]
async fn stopping_a_team_removes_the_builder_folders_keeps_the_branches_and_names_them() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f
        .team_with_parts(&[
            part_input("one", &["src/a/"]),
            part_input("two", &["src/b/"]),
        ])
        .await;
    let builders = f.open_builders(&team).await;
    assert_eq!(builders.len(), 2);
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("backlog")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.passes(1).await;
    let stopped = f.team_of(&key).await.unwrap();
    assert_eq!(stopped.state, TeamState::Stopped);
    // the builder runs were cancelled and their members settled
    let cancelled = f.machine.cancelled.lock().unwrap().clone();
    assert!(
        builders.iter().all(|run| cancelled.contains(run)),
        "{cancelled:?}"
    );
    assert!(f.open_builders(&stopped).await.is_empty());
    // the folders are gone, no branch was deleted, and a comment names them
    assert!(f.detached.folders.lock().unwrap().is_empty());
    assert_eq!(f.detached.removed.lock().unwrap().len(), 2);
    assert!(f.git.deleted.lock().unwrap().is_empty());
    let comments = f.comments.list(&key).await.unwrap();
    let named = comments.iter().any(|line| {
        let body = line.comment.body();
        body.contains(&format!("team/{key}/1")) && body.contains(&format!("team/{key}/2"))
    });
    assert!(named, "no comment names the builder branches");
}

#[tokio::test]
async fn a_builder_run_that_vanished_counts_one_attempt_and_the_part_restarts() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let run = f.open_builders(&team).await[0];
    // the daemon was down and the runner lost the process
    let row = f.run_of(run).await;
    let now = Timestamp::from_millis(f.clock.now().as_millis());
    let lost = row.lost(now).unwrap();
    nullradix_app::runs::RunRepository::update(f.store.as_ref(), &lost, row.version())
        .await
        .unwrap();
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Building, 1));
    let next = f.open_builders(&team).await;
    assert_eq!(next.len(), 1);
    assert_ne!(next[0], run);
    // a further pass neither counts it again nor starts a second builder
    f.passes(2).await;
    let again = f.team_of(&key).await.unwrap();
    assert_eq!(f.parts_of(&again).await[0].attempts, 1);
    assert_eq!(f.builder_started_for(&again).await, 2);
}

#[tokio::test]
async fn a_broken_template_store_does_not_stop_single_ticket_starts() {
    let f = fixture().await;
    f.enable().await;
    f.templates.broken.store(true, Ordering::SeqCst);
    let key = f.ready("Alone", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    assert!(f.team_of(&key).await.is_none());
}

#[tokio::test]
async fn an_orchestrator_that_cannot_start_leaves_a_stopped_team_with_a_settled_member() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    f.enable().await;
    f.machine.fail_start.store(true, Ordering::SeqCst);
    let key = f
        .ready("Build the team part", &["auto", "team:default"])
        .await;
    f.dispatcher.pass.run().await;
    let team = f.team_of(&key).await.expect("the team stays as a record");
    assert_eq!(team.state, TeamState::Stopped);
    let members = f.members_of(&team).await;
    assert!(members.iter().all(|member| member.settled_at.is_some()));
    assert!(f.active_runs().await.is_empty());
}

#[tokio::test]
async fn a_member_request_cannot_write_status_plan_or_link_of_its_ticket() {
    use nullradix_domain::TicketStatus;
    let f = fixture().await;
    let (key, _) = f.team_with_parts(&one_part()).await;
    let before = f.record(&key).await;
    assert!(before.branch.is_some());
    let refused = |error: nullradix_app::AppError| {
        assert_eq!(
            (error.kind(), error.code()),
            (
                nullradix_app::ErrorKind::Forbidden,
                "team-member-status-refused"
            )
        );
    };
    let patches = [
        TicketPatch {
            status: Some(String::from("blocked")),
            ..TicketPatch::default()
        },
        TicketPatch {
            clear_link: true,
            ..TicketPatch::default()
        },
    ];
    for patch in &patches {
        let error = nullradix_app::teams::as_member(f.tickets.update(
            &key,
            patch,
            &f.person,
            before.version,
            FORCE,
        ))
        .await
        .unwrap_err();
        refused(error);
    }
    let plan = nullradix_app::tickets::PlanInput {
        plan: Some(String::from("A new plan.")),
        ..nullradix_app::tickets::PlanInput::default()
    };
    let error = nullradix_app::teams::as_member(f.tickets.plan(&key, &plan, &f.person, FORCE))
        .await
        .unwrap_err();
    refused(error);
    let error = nullradix_app::teams::as_member(f.tickets.move_to(
        &key,
        Some("done"),
        None,
        &f.person,
        None,
        FORCE,
    ))
    .await
    .unwrap_err();
    refused(error);
    let after = f.record(&key).await;
    assert_eq!(after.status, TicketStatus::InProgress);
    assert_eq!(after.version, before.version);
    // the same writes outside a member request go through, and other fields are free
    let title = TicketPatch {
        title: Some(String::from("A new title")),
        ..TicketPatch::default()
    };
    nullradix_app::teams::as_member(f.tickets.update(
        &key,
        &title,
        &f.person,
        before.version,
        FORCE,
    ))
    .await
    .unwrap();
}

impl Fixture {
    /// Sets a worktree setup up that waits for the returned gate.
    async fn with_gated_setup(&self) -> Arc<Notify> {
        self.configure(|config| {
            config.worktree_setup = vec![WorktreeSetupStep {
                cwd: String::from("."),
                run: String::from("npm ci"),
            }];
        })
        .await;
        let gate = Arc::new(Notify::new());
        *self.setup.release.lock().unwrap() = Some(gate.clone());
        gate
    }

    /// The next `count` merges wait for a clean ticket folder.
    fn hold_merges(&self, count: usize) {
        let mut merges = self.git.merges.lock().unwrap();
        for _ in 0..count {
            merges.push_back(MergeOutcome::Held {
                kind: nullradix_domain::HoldKind::Staged,
                place: String::from("the ticket folder"),
                text: String::from("changes are staged"),
            });
        }
    }

    /// Records a branch the git double knows, with whether the ticket branch holds it.
    fn kept_branch(&self, name: &str, integrated: bool) {
        self.git
            .team_branches
            .lock()
            .unwrap()
            .insert(name.to_owned(), integrated);
    }

    async fn answer_open_question(&self, key: &str) {
        let detail = self.tickets.get(key).await.unwrap();
        let question = detail.view.open_questions[0].key.to_string();
        let author = Author {
            by_person: true,
            name: None,
            session: None,
        };
        self.questions
            .discard(&question, Some("not needed"), author, &self.person, None)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_builder_sets_up_in_the_background_and_is_not_settled_while_it_seats() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, _) = f.team_split(&one_part()).await;
    let gate = f.with_gated_setup().await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    f.setup.entered.notified().await;
    // the part shows as launching and has no run yet
    assert_eq!(f.dispatcher.teams.launching_parts().len(), 1);
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Waiting);
    assert!(f.open_builders(&team).await.is_empty());
    // passes meanwhile start no second setup and count no attempt
    f.passes(2).await;
    assert_eq!(f.setup.runs.lock().unwrap().len(), 1);
    assert_eq!(f.parts_of(&team).await[0].attempts, 0);
    // the setup ends while passes run: the seated builder is never settled as ended
    gate.notify_one();
    tokio::join!(f.dispatcher.teams.wait_idle(), f.passes(4));
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Building, 0));
    assert_eq!(f.open_builders(&team).await.len(), 1);
    assert!(f.machine.cancelled.lock().unwrap().is_empty());
    assert!(f.dispatcher.teams.launching_parts().is_empty());
    assert_eq!(
        f.started_cwds()
            .iter()
            .filter(|cwd| cwd.contains("build-"))
            .count(),
        1
    );
}

#[tokio::test]
async fn a_failed_setup_of_a_builder_counts_an_attempt_and_two_block_the_team() {
    use nullradix_domain::{TeamPartState, TeamState};
    let f = fixture().await;
    let (key, _) = f.team_split(&one_part()).await;
    let _gate = f.with_gated_setup().await;
    *f.setup.release.lock().unwrap() = None;
    *f.setup.failure.lock().unwrap() = Some(SetupFailure {
        cwd: String::from("."),
        run: String::from("npm ci"),
        code: Some(1),
        timed_out: false,
        output: String::from("ERESOLVE"),
    });
    f.passes(2).await;
    f.dispatcher.teams.wait_idle().await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Waiting, 1));
    for _ in 0..3 {
        f.passes(1).await;
        f.dispatcher.teams.wait_idle().await;
    }
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Failed, 2));
    assert_eq!(team.state, TeamState::Blocked);
    let hold = team.hold_reason.clone().unwrap_or_default();
    assert!(hold.contains("npm ci"), "{hold}");
    assert!(f.started_cwds().iter().all(|cwd| !cwd.contains("build-")));
}

#[tokio::test]
async fn a_folder_in_the_way_counts_an_attempt_instead_of_failing_every_pass() {
    use nullradix_domain::{TeamPartState, TeamState};
    let f = fixture().await;
    f.detached.busy.store(true, Ordering::SeqCst);
    let (key, team) = f.team_with_parts(&one_part()).await;
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Waiting, 1));
    f.passes(3).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Failed, 2));
    assert_eq!(team.state, TeamState::Blocked);
}

#[tokio::test]
async fn a_question_parks_the_part_and_the_answer_resumes_it_in_the_same_worktree() {
    use nullradix_domain::{TeamPartState, TeamState};
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let run = f.open_builders(&team).await[0];
    let branch = f.parts_of(&team).await[0].branch.clone().unwrap();
    f.ask_as_agent(&key).await;
    f.end_member(run, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let waiting = f.team_of(&key).await.unwrap();
    assert_eq!(waiting.state, TeamState::Waiting);
    let part = f.parts_of(&waiting).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Waiting, 0));
    assert_eq!(part.branch.as_deref(), Some(branch.as_str()));
    assert!(f.open_builders(&waiting).await.is_empty());
    f.answer_open_question(&key).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Building);
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Building, 0));
    assert_eq!(part.branch.as_deref(), Some(branch.as_str()));
    let next = f.open_builders(&team).await;
    assert_eq!(next.len(), 1);
    assert_ne!(next[0], run);
    // the folder of the first start was kept, not made again
    let made = f.detached.created.lock().unwrap().clone();
    assert_eq!(
        made.iter()
            .filter(|made| made.purpose == DetachedPurpose::Build)
            .count(),
        1
    );
}

#[tokio::test]
async fn two_builders_that_ask_in_one_pass_do_not_error_the_team() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f
        .team_with_parts(&[
            part_input("one", &["src/a/"]),
            part_input("two", &["src/b/"]),
        ])
        .await;
    let builders = f.open_builders(&team).await;
    assert_eq!(builders.len(), 2);
    f.ask_as_agent(&key).await;
    for run in &builders {
        f.end_member(*run, RunOutcome::Succeeded, None).await;
    }
    f.passes(1).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Waiting);
    assert!(f.open_builders(&team).await.is_empty());
}

#[tokio::test]
async fn a_done_report_is_taken_and_settled_while_the_team_waits() {
    use nullradix_domain::{TeamPartState, TeamState};
    let f = fixture().await;
    let (key, team) = f
        .team_with_parts(&[
            part_input("one", &["src/a/"]),
            part_input("two", &["src/b/"]),
        ])
        .await;
    let builders = f.open_builders(&team).await;
    f.ask_as_agent(&key).await;
    f.end_member(builders[0], RunOutcome::Succeeded, None).await;
    f.passes(1).await;
    assert_eq!(f.team_of(&key).await.unwrap().state, TeamState::Waiting);
    // the other builder still runs and may report while the team waits
    f.team_channel()
        .report_builder(builders[1], None, Some("done"), Some("built two"), None)
        .await
        .unwrap();
    f.end_member(builders[1], RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Waiting);
    let parts = f.parts_of(&team).await;
    assert_eq!(parts[1].state, TeamPartState::Built);
    assert_eq!(parts[0].state, TeamPartState::Waiting);
}

#[tokio::test]
async fn a_blocked_report_blocks_the_team_once_and_a_person_moving_back_stays() {
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    // the part is tried twice before the team blocks
    let mut run = f.open_builders(&team).await[0];
    for round in 0..2 {
        f.team_channel()
            .report_builder(
                run,
                None,
                Some("blocked"),
                Some("stuck"),
                Some("no access to the registry"),
            )
            .await
            .unwrap();
        f.end_member(run, RunOutcome::Succeeded, None).await;
        f.passes(2).await;
        if round == 0 {
            let team = f.team_of(&key).await.unwrap();
            run = f.open_builders(&team).await[0];
        }
    }
    f.passes(3).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Blocked);
    let hold = team.hold_reason.clone().unwrap_or_default();
    assert!(hold.contains("no access to the registry"), "{hold}");
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    // a person moves it back: the blocked team leaves the ticket alone
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in_progress")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.passes(3).await;
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    assert_eq!(f.team_of(&key).await.unwrap().state, TeamState::Blocked);
}

#[tokio::test]
async fn stopping_a_team_that_is_over_or_changed_leaves_everything_alone() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let builders = f.open_builders(&team).await;
    // a stale record: someone moved the team since it was read
    let stale = f.team_of(&key).await.unwrap();
    let mut moved = stale.clone();
    moved.hold_reason = Some(String::from("moved"));
    nullradix_app::teams::TeamRepository::update_team(f.store.as_ref(), &moved, f.clock.now())
        .await
        .unwrap()
        .unwrap();
    let error = f.dispatcher.teams.stop(&stale, "a test").await.unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    assert!(f.machine.cancelled.lock().unwrap().is_empty());
    assert_eq!(f.open_builders(&team).await, builders);
    assert_eq!(f.team_of(&key).await.unwrap().state, TeamState::Building);
    // a fresh record stops it, and a second stop of the over team does nothing more
    let fresh = f.team_of(&key).await.unwrap();
    f.dispatcher.teams.stop(&fresh, "a test").await.unwrap();
    let stopped = f.team_of(&key).await.unwrap();
    assert_eq!(stopped.state, TeamState::Stopped);
    let comments = f.comments.list(&key).await.unwrap().len();
    let cancelled = f.machine.cancelled.lock().unwrap().len();
    f.dispatcher.teams.stop(&stopped, "again").await.unwrap();
    assert_eq!(f.comments.list(&key).await.unwrap().len(), comments);
    assert_eq!(f.machine.cancelled.lock().unwrap().len(), cancelled);
}

#[tokio::test]
async fn a_new_team_never_resets_the_branch_a_stopped_team_kept() {
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let kept = format!("team/{key}/1");
    f.kept_branch(&kept, false);
    let fresh = f.team_of(&key).await.unwrap();
    f.dispatcher.teams.stop(&fresh, "a test").await.unwrap();
    for run in f.active_runs().await {
        f.end_member(run.id(), RunOutcome::Cancelled, None).await;
    }
    let comments = f.comments.list(&key).await.unwrap();
    assert!(
        comments
            .iter()
            .any(|line| line.comment.body().contains(&kept))
    );
    // the ticket goes back to planned and gets a second team on the same ticket
    f.tickets
        .release(&key, Some("planned"), &f.person, None, FORCE)
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let second = f.team_of(&key).await.unwrap();
    assert_ne!(second.id, team.id);
    let run = f.orchestrator_of(&second).await;
    f.team_channel()
        .report_split(run, None, &one_part())
        .await
        .unwrap();
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.passes(2).await;
    let part = f.parts_of(&second).await.remove(0);
    let next = format!("{kept}-2");
    assert_eq!(part.branch.as_deref(), Some(next.as_str()));
    let made = f.detached.created.lock().unwrap().clone();
    let last = made.last().unwrap();
    assert_eq!(
        (last.branch.as_deref(), last.existing),
        (Some(next.as_str()), false)
    );
}

#[tokio::test]
async fn a_failed_attempt_leaves_its_branch_and_the_stop_names_every_branch() {
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let first = format!("team/{key}/1");
    f.kept_branch(&first, false);
    let run = f.open_builders(&team).await[0];
    f.end_member(run, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    let second = format!("{first}-2");
    assert_eq!(part.attempts, 1);
    assert_eq!(part.branch.as_deref(), Some(second.as_str()));
    f.kept_branch(&second, false);
    f.dispatcher.teams.stop(&team, "a test").await.unwrap();
    let comments = f.comments.list(&key).await.unwrap();
    let named = comments.iter().any(|line| {
        let body = line.comment.body();
        body.contains(&format!("{first},")) || body.contains(&format!("{first}."))
    });
    assert!(
        named
            && comments
                .iter()
                .any(|line| line.comment.body().contains(&second))
    );
}

#[tokio::test]
async fn a_part_that_restarts_after_a_pause_keeps_its_commits_on_the_branch() {
    let f = fixture().await;
    let accounts = f.with_accounts(&["Max", "Pro"]).await;
    f.limits.set(accounts[0].id(), 10, 10, None);
    f.limits.set(accounts[1].id(), 10, 10, None);
    let (key, team) = f.team_with_parts(&one_part()).await;
    let branch = f.parts_of(&team).await[0].branch.clone().unwrap();
    f.kept_branch(&branch, false);
    let run = f.open_builders(&team).await[0];
    f.end_member(run, RunOutcome::Failed, Some(limit_abort()))
        .await;
    // the folder is gone, the branch is not
    f.detached.folders.lock().unwrap().clear();
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!(part.branch.as_deref(), Some(branch.as_str()));
    let made = f.detached.created.lock().unwrap().clone();
    let last = made.last().unwrap();
    assert_eq!(
        (last.branch.as_deref(), last.existing),
        (Some(branch.as_str()), true)
    );
}

#[tokio::test]
async fn a_team_waits_for_a_ticket_with_its_own_worktree_and_claims_nothing() {
    let f = fixture().await;
    f.configure(|config| {
        config.enabled = true;
        config.wip = 3;
    })
    .await;
    let other = f.ready("Other", &["auto"]).await;
    let key = f.ready("Team ticket", &["auto", "team:default"]).await;
    f.worktrees
        .start(
            &other,
            f.local,
            ROOT,
            StartMode::New,
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.worktrees
        .start(
            &key,
            f.local,
            ROOT,
            StartMode::JoinTicket(other.clone()),
            false,
            false,
            &f.person,
        )
        .await
        .unwrap();
    f.tickets
        .release(&key, Some("planned"), &f.person, None, FORCE)
        .await
        .unwrap();
    let before = f.record(&key).await;
    assert!(before.branch.is_some());
    f.passes(2).await;
    assert_eq!(
        f.record(&key).await,
        before,
        "nothing was claimed or released"
    );
    assert!(f.team_of(&key).await.is_none());
}

#[tokio::test]
async fn the_labels_of_a_ticket_tune_the_builders_and_not_the_orchestrator() {
    let f = fixture().await;
    let (key, team) = f
        .team_started(&["auto", "team:default", "model:haiku"])
        .await;
    let orchestrator = f.orchestrator_of(&team).await;
    assert_ne!(
        f.profile_of(orchestrator).await.model.as_deref(),
        Some("haiku")
    );
    f.team_channel()
        .report_split(orchestrator, None, &one_part())
        .await
        .unwrap();
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let builder = f.open_builders(&team).await[0];
    assert_eq!(f.profile_of(builder).await.model.as_deref(), Some("haiku"));
}

#[tokio::test]
async fn stopping_a_team_ends_the_setups_under_way_without_counting_attempts() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, _) = f.team_split(&one_part()).await;
    let _gate = f.with_gated_setup().await;
    f.passes(2).await;
    f.setup.entered.notified().await;
    let team = f.team_of(&key).await.unwrap();
    f.dispatcher.teams.stop(&team, "a test").await.unwrap();
    let idle = f.dispatcher.teams.wait_idle();
    tokio::time::timeout(std::time::Duration::from_secs(5), idle)
        .await
        .expect("the setup was not cancelled");
    let stopped = f.team_of(&key).await.unwrap();
    assert_eq!(stopped.state, TeamState::Stopped);
    assert_eq!(f.parts_of(&stopped).await[0].attempts, 0);
    assert!(f.open_builders(&stopped).await.is_empty());
    assert!(f.started_cwds().iter().all(|cwd| !cwd.contains("build-")));
}

#[tokio::test]
async fn a_failing_run_read_leaves_a_running_builder_alone_and_starts_no_second_one() {
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let run = f.open_builders(&team).await[0];
    f.end_member(run, RunOutcome::Succeeded, None).await;
    // the run ended, but the read of it fails: no verdict is made on it
    f.run_reads.store(true, Ordering::SeqCst);
    let report = f.dispatcher.pass.run().await;
    f.run_reads.store(false, Ordering::SeqCst);
    assert_eq!(
        report.errors,
        [format!("team {}: the store is down", team.id)],
        "{report:?}"
    );
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(f.open_builders(&team).await, [run]);
    assert_eq!(f.builder_started_for(&team).await, 1);
    assert_eq!(f.parts_of(&team).await[0].attempts, 0);
    // the next pass reads it again and settles it once, as any ended run
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(f.parts_of(&team).await[0].attempts, 1);
}

#[tokio::test]
async fn a_post_that_fails_counts_one_attempt_and_not_two() {
    use nullradix_app::teams::{AppendLimits, NewTeamMessage};
    use nullradix_domain::{MessageAuthor, MessageKind, TeamPartState};
    let f = fixture().await;
    let (key, team) = f.team_split(&one_part()).await;
    let gate = f.with_gated_setup().await;
    f.passes(2).await;
    f.setup.entered.notified().await;
    // a channel full of chat takes no status message
    let channel = nullradix_app::teams::CHANNEL_MAX;
    for n in 0..channel {
        let message = NewTeamMessage {
            id: Id::from_uuid(uuid::Uuid::from_u128(0xc0de_0000 + u128::from(n))),
            ticket: team.ticket,
            team: Some(team.id),
            author: MessageAuthor::Person,
            run: None,
            actor: None,
            role: None,
            to_role: None,
            to_slot: None,
            kind: MessageKind::Chat,
            body: String::from("chat"),
            data: None,
            at: f.clock.now(),
        };
        let limits = AppendLimits {
            run: None,
            channel: u32::MAX,
        };
        f.store.append_message(&message, limits).await.unwrap();
    }
    *f.setup.failure.lock().unwrap() = Some(SetupFailure {
        cwd: String::from("."),
        run: String::from("npm ci"),
        code: Some(1),
        timed_out: false,
        output: String::from("ERESOLVE"),
    });
    gate.notify_one();
    f.dispatcher.teams.wait_idle().await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Waiting, 1));
}

#[tokio::test]
async fn a_blocked_team_stays_blocked_when_another_builder_asks() {
    use nullradix_domain::{TeamPartState, TeamState};
    let f = fixture().await;
    let (key, team) = f
        .team_with_parts(&[
            part_input("one", &["src/a/"]),
            part_input("two", &["src/b/"]),
        ])
        .await;
    let builders = f.open_builders(&team).await;
    assert_eq!(builders.len(), 2);
    // part 1 ends without a report twice and blocks the team; part 2 builds on
    f.end_member(builders[0], RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let again: Vec<_> = f
        .open_builders(&team)
        .await
        .into_iter()
        .filter(|run| *run != builders[1])
        .collect();
    assert_eq!(again.len(), 1);
    f.end_member(again[0], RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    assert_eq!(f.team_of(&key).await.unwrap().state, TeamState::Blocked);
    // part 2 asks a question and ends: the blocked team does not turn waiting
    f.ask_as_agent(&key).await;
    f.end_member(builders[1], RunOutcome::Succeeded, None).await;
    f.passes(3).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Blocked);
    let part = f.parts_of(&team).await.remove(1);
    assert_eq!((part.state, part.attempts), (TeamPartState::Waiting, 0));
}

#[tokio::test]
async fn a_hold_that_failed_is_made_on_a_later_pass_and_a_made_one_stays() {
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let first = f.open_builders(&team).await[0];
    f.end_member(first, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let second = f.open_builders(&team).await[0];
    f.end_member(second, RunOutcome::Succeeded, None).await;
    // the write of the hold fails once
    f.hook.fail_next_begin.store(true, Ordering::SeqCst);
    let _ = f.dispatcher.pass.run().await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Blocked);
    let pending = team.hold_reason.clone().unwrap_or_default();
    assert!(pending.contains("not held yet"), "{pending}");
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    // the next pass completes it and drops the marker
    f.passes(1).await;
    let team = f.team_of(&key).await.unwrap();
    let hold = team.hold_reason.clone().unwrap_or_default();
    assert!(!hold.contains("not held yet"), "{hold}");
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    // a person moves it back: the made hold is not made again
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in_progress")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.passes(3).await;
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
}

#[tokio::test]
async fn a_setup_done_for_a_part_that_is_not_seated_is_kept_for_the_next_start() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, _) = f.team_split(&one_part()).await;
    let gate = f.with_gated_setup().await;
    f.passes(2).await;
    f.setup.entered.notified().await;
    // a person blocks the ticket while the setup runs: nothing seats after it
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("blocked")),
        blocked_reason: Some(Some(String::from("hold on"))),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    gate.notify_one();
    f.dispatcher.teams.wait_idle().await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    // the part keeps its branch, so the folder with its setup is the one the next start uses
    assert_eq!((part.state, part.attempts), (TeamPartState::Waiting, 0));
    assert_eq!(part.branch, Some(format!("team/{key}/1")));
    assert_eq!(f.setup.runs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_member_request_cannot_start_claim_release_or_resume_and_the_same_goes_outside() {
    use nullradix_app::worktrees::StartMode;
    use nullradix_domain::TicketStatus;
    let f = fixture().await;
    let (key, _) = f.team_with_parts(&one_part()).await;
    let before = f.record(&key).await;
    let refused = |error: nullradix_app::AppError| {
        assert_eq!(
            (error.kind(), error.code()),
            (
                nullradix_app::ErrorKind::Forbidden,
                "team-member-status-refused"
            )
        );
    };
    let error = nullradix_app::teams::as_member(f.worktrees.start(
        &key,
        f.local,
        ROOT,
        StartMode::New,
        true,
        false,
        &f.person,
    ))
    .await
    .unwrap_err();
    refused(error);
    let error = nullradix_app::teams::as_member(f.tickets.claim(
        &key,
        "other-agent",
        None,
        &f.person,
        None,
        true,
        false,
    ))
    .await
    .unwrap_err();
    refused(error);
    let error = nullradix_app::teams::as_member(f.tickets.release(
        &key,
        Some("planned"),
        &f.person,
        None,
        FORCE,
    ))
    .await
    .unwrap_err();
    refused(error);
    let error = nullradix_app::teams::as_member(f.worktrees.resume(&key, &f.person))
        .await
        .unwrap_err();
    refused(error);
    let error = nullradix_app::teams::as_member(f.dispatcher.retries.retry(&key, &f.person, None))
        .await
        .unwrap_err();
    refused(error);
    let after = f.record(&key).await;
    assert_eq!(after.status, TicketStatus::InProgress);
    assert_eq!(after.version, before.version);
    // the same release outside a member request goes through
    f.tickets
        .release(&key, Some("planned"), &f.person, None, FORCE)
        .await
        .unwrap();
    assert_eq!(f.record(&key).await.status, TicketStatus::Planned);
}

#[tokio::test]
async fn a_builder_reason_ending_in_the_mark_of_an_open_hold_never_reaches_the_ticket() {
    use nullradix_domain::{TeamState, TicketStatus};
    let mark = " [the ticket is not held yet @5]";
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let mut run = f.open_builders(&team).await[0];
    for round in 0..2 {
        f.team_channel()
            .report_builder(
                run,
                None,
                Some("blocked"),
                Some("stuck"),
                Some(&format!("no access{mark}")),
            )
            .await
            .unwrap();
        f.end_member(run, RunOutcome::Succeeded, None).await;
        f.passes(2).await;
        if round == 0 {
            let team = f.team_of(&key).await.unwrap();
            run = f.open_builders(&team).await[0];
        }
    }
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Blocked);
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    let reason = record.blocked_reason.unwrap_or_default();
    assert!(
        reason.contains("no access") && !reason.contains("not held yet"),
        "{reason}"
    );
    let hold = team.hold_reason.unwrap_or_default();
    assert!(!hold.contains("not held yet"), "{hold}");
    // a person moves it back: the hold is made and stays alone
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in_progress")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.passes(3).await;
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
}

#[tokio::test]
async fn stopping_a_team_also_frees_the_entries_of_folders_deleted_by_hand() {
    let f = fixture().await;
    let (_key, team) = f.team_with_parts(&one_part()).await;
    // the folder of the builder was deleted by hand: git still lists its entry
    let folder = f
        .detached
        .folders
        .lock()
        .unwrap()
        .iter()
        .next()
        .cloned()
        .unwrap();
    f.detached.folders.lock().unwrap().remove(&folder);
    f.detached.missing.lock().unwrap().insert(folder.clone());
    f.dispatcher.teams.stop(&team, "a test").await.unwrap();
    assert!(f.detached.removed.lock().unwrap().contains(&folder));
    assert!(f.detached.missing.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_hold_made_stays_alone_when_its_mark_is_still_on_the_team() {
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let first = f.open_builders(&team).await[0];
    f.end_member(first, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let second = f.open_builders(&team).await[0];
    f.end_member(second, RunOutcome::Succeeded, None).await;
    f.passes(1).await;
    let blocked = f.team_of(&key).await.unwrap();
    assert_eq!(blocked.state, TeamState::Blocked);
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    // the mark comes back, as when dropping it failed after the hold was made
    let mut marked = blocked.clone();
    let reason = marked.hold_reason.clone().unwrap_or_default();
    let since = blocked.created_at.as_millis();
    marked.hold_reason = Some(format!("{reason} [the ticket is not held yet @{since}]"));
    f.store
        .update_team(&marked, Timestamp::from_millis(START + 5))
        .await
        .unwrap();
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in_progress")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.passes(3).await;
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    let team = f.team_of(&key).await.unwrap();
    assert!(
        !team
            .hold_reason
            .unwrap_or_default()
            .contains("not held yet")
    );
}

#[tokio::test]
async fn a_builder_folder_with_unsaved_work_survives_a_stop_and_is_named() {
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let folder = f
        .detached
        .folders
        .lock()
        .unwrap()
        .iter()
        .next()
        .cloned()
        .unwrap();
    f.detached.dirty.lock().unwrap().insert(folder.clone());
    f.dispatcher.teams.stop(&team, "a test").await.unwrap();
    assert!(f.detached.folders.lock().unwrap().contains(&folder));
    let comments = f.comments.list(&key).await.unwrap();
    let named = comments.iter().any(|line| {
        let body = line.comment.body();
        body.contains(&folder) && body.contains("team/ARC-1/1") && body.contains("uncommitted")
    });
    assert!(
        named,
        "{:?}",
        comments
            .iter()
            .map(|c| c.comment.body())
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn an_orchestrator_that_asks_gets_its_split_tried_again_and_the_question_stays_open() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f.team_started(&["auto", "team:default"]).await;
    assert_eq!(team.state, TeamState::Splitting);
    f.ask_as_agent(&key).await;
    let orchestrator = f.orchestrator_of(&team).await;
    f.end_member(orchestrator, RunOutcome::Succeeded, None)
        .await;
    f.passes(2).await;
    let after = f.team_of(&key).await.unwrap();
    let splits = f
        .members_of(&after)
        .await
        .iter()
        .filter(|member| member.step == nullradix_domain::MemberStep::Split)
        .count();
    let open = f.tickets.get(&key).await.unwrap().view.open_questions.len();
    // the question does not hold the split: it is tried again, and the question stays open
    assert_eq!(after.state, TeamState::Splitting);
    assert_eq!(splits, 2);
    assert_eq!(open, 1);
}

#[tokio::test]
async fn a_retry_after_a_failed_attempt_with_unsaved_work_builds_in_a_new_folder() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let first = f.open_builders(&team).await[0];
    let old = f.detached.created.lock().unwrap()[0].clone();
    let old_path = detached_path(&old.root, old.purpose, &old.subject);
    f.detached.dirty.lock().unwrap().insert(old_path.clone());
    f.end_member(first, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Building, 1));
    let created = f.detached.created.lock().unwrap().clone();
    assert_eq!(created.len(), 2);
    assert_ne!(created[1].subject, old.subject, "{created:?}");
    assert!(f.detached.folders.lock().unwrap().contains(&old_path));
    assert_eq!(f.open_builders(&team).await.len(), 1);
}

#[tokio::test]
async fn a_new_team_starts_its_part_although_a_stopped_one_kept_a_dirty_folder() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let old = f.detached.created.lock().unwrap()[0].clone();
    let old_path = detached_path(&old.root, old.purpose, &old.subject);
    f.detached.dirty.lock().unwrap().insert(old_path.clone());
    f.dispatcher.teams.stop(&team, "a test").await.unwrap();
    assert!(f.detached.folders.lock().unwrap().contains(&old_path));
    for run in f.active_runs().await {
        f.end_member(run.id(), RunOutcome::Cancelled, None).await;
    }
    f.tickets
        .release(&key, Some("planned"), &f.person, None, FORCE)
        .await
        .unwrap();
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [key.clone()], "{report:?}");
    let second = f.team_of(&key).await.unwrap();
    let run = f.orchestrator_of(&second).await;
    f.team_channel()
        .report_split(run, None, &one_part())
        .await
        .unwrap();
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.passes(2).await;
    let part = f.parts_of(&second).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Building, 0));
    let created = f.detached.created.lock().unwrap().clone();
    assert_ne!(created.last().unwrap().subject, old.subject, "{created:?}");
    assert!(f.detached.folders.lock().unwrap().contains(&old_path));
}

#[tokio::test]
async fn a_folder_present_but_not_listed_moves_the_attempt_to_the_next_name() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let first = f.open_builders(&team).await[0];
    let old = f.detached.created.lock().unwrap()[0].clone();
    let old_path = detached_path(&old.root, old.purpose, &old.subject);
    // a locked file keeps the folder on disk while git no longer lists it
    f.detached.dirty.lock().unwrap().insert(old_path.clone());
    f.detached.folders.lock().unwrap().remove(&old_path);
    f.end_member(first, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Building, 1));
    let created = f.detached.created.lock().unwrap().clone();
    assert_eq!(created.len(), 2, "{created:?}");
    assert_ne!(created[1].subject, old.subject);
}

#[tokio::test]
async fn a_retry_on_the_second_branch_name_resumes_in_its_own_folder_after_a_question() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let first_branch = format!("team/{key}/1");
    f.kept_branch(&first_branch, false);
    let first = f.open_builders(&team).await[0];
    f.end_member(first, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    let second_branch = format!("{first_branch}-2");
    assert_eq!(part.branch.as_deref(), Some(second_branch.as_str()));
    let folder = format!(
        "{ROOT}-worktrees/build-{}",
        nullradix_domain::branch_subject(&second_branch)
    );
    let run = f.open_builders(&team).await[0];
    f.ask_as_agent(&key).await;
    f.end_member(run, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    f.answer_open_question(&key).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Building, 1));
    assert_eq!(part.branch.as_deref(), Some(second_branch.as_str()));
    let made = f.detached.created.lock().unwrap().clone();
    assert_eq!(made.len(), 2, "{made:?}");
    let cwds = f.started_cwds();
    assert_eq!(
        cwds.last().map(String::as_str),
        Some(folder.as_str()),
        "{cwds:?}"
    );
    assert_eq!(
        cwds.iter().filter(|cwd| **cwd == folder).count(),
        2,
        "{cwds:?}"
    );
}

impl Fixture {
    /// The builders of the team report done and end; their branches exist for the git double.
    async fn finish_builders(&self, team: &nullradix_app::teams::TeamRecord) {
        for part in self.parts_of(team).await {
            if let Some(branch) = &part.branch {
                self.kept_branch(branch, false);
            }
        }
        for run in self.open_builders(team).await {
            self.team_channel()
                .report_builder(run, None, Some("done"), Some("built"), None)
                .await
                .unwrap();
            self.end_member(run, RunOutcome::Succeeded, None).await;
        }
    }

    /// A team whose builders are done and settled by one pass, so its parts are built.
    async fn team_built(
        &self,
        parts: &[nullradix_app::teams::PartInput],
    ) -> (String, nullradix_app::teams::TeamRecord) {
        let (key, team) = self.team_with_parts(parts).await;
        self.finish_builders(&team).await;
        self.passes(1).await;
        let team = self.team_of(&key).await.unwrap();
        (key, team)
    }

    /// The text of the channel of the ticket, one message per line.
    async fn channel_text(&self, key: &str) -> String {
        let page = self
            .team_channel()
            .messages(key, 0, Some(200))
            .await
            .unwrap();
        let lines: Vec<String> = page.items.iter().map(|item| item.body.clone()).collect();
        lines.join("\n")
    }

    /// The merge runs of the team and their runs, oldest first.
    async fn resolvers_of(
        &self,
        team: &nullradix_app::teams::TeamRecord,
    ) -> Vec<nullradix_app::teams::TeamMemberRecord> {
        self.members_of(team)
            .await
            .into_iter()
            .filter(|member| member.step == nullradix_domain::MemberStep::Merge)
            .collect()
    }

    /// The merge requests the git double got for the branches of the parts.
    fn part_merges(&self) -> Vec<MergeRequest> {
        self.git
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.branch.starts_with("team/"))
            .cloned()
            .collect()
    }
}

#[tokio::test]
async fn a_built_part_is_merged_once_into_the_ticket_branch_and_its_branch_and_folder_go() {
    use nullradix_domain::{TeamPartState, TeamState};
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!(part.state, TeamPartState::Built);
    let branch = part.branch.clone().unwrap();
    let tip = format!("ptip-{branch}");
    f.passes(4).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!(
        (part.state, part.tip.as_deref()),
        (TeamPartState::Merged, Some(tip.as_str()))
    );
    // one merge into the ticket branch, whatever the number of passes
    let ticket_branch = f.record(&key).await.branch.unwrap();
    let merges = f.part_merges();
    assert_eq!(merges.len(), 1, "{merges:?}");
    assert_eq!(merges[0].branch, branch);
    assert_eq!(merges[0].target.as_deref(), Some(ticket_branch.as_str()));
    assert_eq!(merges[0].strategy, nullradix_domain::MergeStrategy::Merge);
    // the branch goes at the tip that was merged, and the folder with it
    let deleted = f.git.deleted.lock().unwrap().clone();
    assert_eq!(deleted.len(), 1, "{deleted:?}");
    assert_eq!(
        (deleted[0].branch.as_str(), deleted[0].tip.as_str()),
        (branch.as_str(), tip.as_str())
    );
    assert_eq!(deleted[0].into, ticket_branch);
    let folder = format!(
        "{ROOT}-worktrees/build-{}",
        nullradix_domain::branch_subject(&branch)
    );
    assert!(f.detached.removed.lock().unwrap().contains(&folder));
    // all parts merged: the team checked and reviews, with the tip noted for the round
    assert_eq!(team.state, TeamState::Reviewing);
    let rounds = f.store.rounds(team.id).await.unwrap();
    assert_eq!(rounds.len(), 1);
    assert_eq!(
        (rounds[0].round, rounds[0].tip.as_deref()),
        (1, Some("tip-after-1"))
    );
    assert!(f.channel_text(&key).await.contains("is merged into"));
}

#[tokio::test]
async fn a_tip_the_ticket_branch_holds_is_marked_merged_without_a_merge() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    let part = f.parts_of(&team).await.remove(0);
    // the daemon died between the merge and the write
    f.git
        .contained
        .lock()
        .unwrap()
        .insert(part.tip.clone().unwrap());
    f.passes(3).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Merged);
    assert!(f.part_merges().is_empty());
    assert!(f.channel_text(&key).await.contains("is in "));
    // later passes neither merge nor write it again
    f.passes(2).await;
    assert!(f.part_merges().is_empty());
}

#[tokio::test]
async fn a_pass_that_lost_its_write_to_another_writer_marks_the_part_merged_once() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    // the merge stops at the gate while another writer touches the part
    let gate = Arc::new(Notify::new());
    *f.git.hold_merge.lock().unwrap() = Some(gate.clone());
    let pass = {
        let pass = f.dispatcher.pass.clone();
        tokio::spawn(async move { pass.run().await })
    };
    f.git.merge_entered.notified().await;
    let part = f.parts_of(&team).await.remove(0);
    nullradix_app::teams::TeamRepository::update_part(
        f.store.as_ref(),
        &part,
        Timestamp::from_millis(START),
    )
    .await
    .unwrap()
    .unwrap();
    gate.notify_one();
    let report = pass.await.unwrap();
    assert!(report.errors.is_empty(), "{report:?}");
    // the stale write took nothing; the next pass finds the tip in the branch and writes it
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Built);
    f.passes(2).await;
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Merged);
    assert_eq!(f.part_merges().len(), 1);
    let text = f.channel_text(&key).await;
    assert_eq!(text.matches("already").count(), 1, "{text}");
    assert!(!text.contains("is merged into"), "{text}");
}

#[tokio::test]
async fn a_dirty_ticket_folder_holds_the_merge_without_counting_an_attempt() {
    use nullradix_domain::{TeamPartState, TeamState};
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    let attempts = f.parts_of(&team).await[0].attempts;
    f.hold_merges(3);
    f.passes(3).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!(
        (part.state, part.attempts),
        (TeamPartState::Built, attempts)
    );
    assert_ne!(team.state, TeamState::Blocked);
    assert!(f.resolvers_of(&team).await.is_empty());
    // the folder is clean again: the merge goes through
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Merged);
}

#[tokio::test]
async fn a_conflict_starts_one_merge_run_and_its_resolution_merges_the_part() {
    use nullradix_domain::{MemberStep, RunKind, TeamPartState, TeamRole};
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    let part = f.parts_of(&team).await.remove(0);
    f.git
        .merges
        .lock()
        .unwrap()
        .push_back(MergeOutcome::Conflict {
            files: vec![String::from("src/lib.rs")],
        });
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let resolvers = f.resolvers_of(&team).await;
    assert_eq!(resolvers.len(), 1, "one run per conflict");
    let seat = &resolvers[0];
    assert_eq!((seat.role, seat.part), (TeamRole::Orchestrator, Some(0)));
    assert_eq!(seat.step, MemberStep::Merge);
    let run = f.run_of(seat.run).await;
    assert_eq!(
        run.dispatch().map(|dispatch| dispatch.kind),
        Some(RunKind::Merge)
    );
    // it works in the ticket folder with the files, the part and the branch in its instruction
    let ticket = f.record(&key).await;
    let spec = f.machine.specs.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        spec.cwd.to_string_lossy().replace('\\', "/"),
        ticket.worktree.clone().unwrap().replace('\\', "/")
    );
    let prompt = spec.stdin.clone().unwrap_or_default();
    assert!(prompt.contains("src/lib.rs"), "{prompt}");
    assert!(prompt.contains(part.branch.as_deref().unwrap()), "{prompt}");
    assert!(prompt.contains("Build it."), "{prompt}");
    // a running resolver holds every other merge: nothing is started twice
    f.passes(2).await;
    assert_eq!(f.resolvers_of(&team).await.len(), 1);
    // the resolver commits the merge: the tip is in the branch, the part is merged
    f.git
        .contained
        .lock()
        .unwrap()
        .insert(part.tip.clone().unwrap());
    f.end_member(seat.run, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!(part.state, TeamPartState::Merged);
    let seat = f.resolvers_of(&team).await.remove(0);
    assert!(seat.settled_at.is_some());
    assert_eq!(f.resolvers_of(&team).await.len(), 1);
    assert!(f.channel_text(&key).await.contains("is resolved"));
}

#[tokio::test]
async fn a_second_failed_resolution_blocks_the_team_and_undoes_the_half_merge() {
    use nullradix_domain::{TeamPartState, TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    f.git.abort_finds.store(true, Ordering::SeqCst);
    for _ in 0..2 {
        f.git
            .merges
            .lock()
            .unwrap()
            .push_back(MergeOutcome::Conflict {
                files: vec![String::from("src/lib.rs")],
            });
    }
    f.passes(2).await;
    let first = f.resolvers_of(&team).await;
    assert_eq!(first.len(), 1);
    // the first resolver ends with the conflict still there: one more is tried
    f.end_member(first[0].run, RunOutcome::Succeeded, None)
        .await;
    f.passes(1).await;
    let team = f.team_of(&key).await.unwrap();
    let both = f.resolvers_of(&team).await;
    assert_eq!(both.len(), 2);
    assert_eq!(f.git.aborts.lock().unwrap().len(), 1);
    f.end_member(both[1].run, RunOutcome::Succeeded, None).await;
    f.passes(3).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Blocked);
    let hold = team.hold_reason.clone().unwrap_or_default();
    assert!(
        hold.contains("part 1") && hold.contains("conflict"),
        "{hold}"
    );
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Built);
    // the folder was cleaned after each failed run and no third resolver started
    assert_eq!(f.git.aborts.lock().unwrap().len(), 2);
    assert_eq!(f.resolvers_of(&team).await.len(), 2);
}

#[tokio::test]
async fn a_stop_leaves_a_running_resolver_to_end_then_undoes_its_merge_and_closes_its_run() {
    let f = fixture().await;
    let (key, _team) = f.team_built(&one_part()).await;
    f.git
        .merges
        .lock()
        .unwrap()
        .push_back(MergeOutcome::Conflict {
            files: vec![String::from("src/lib.rs")],
        });
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let seat = f.resolvers_of(&team).await.remove(0);
    f.dispatcher.teams.stop(&team, "a test").await.unwrap();
    // the run is cancelled but still running: nothing is undone under it
    assert!(f.machine.cancelled.lock().unwrap().contains(&seat.run));
    f.passes(2).await;
    assert!(f.git.aborts.lock().unwrap().is_empty());
    let team = f.team_of(&key).await.unwrap_or(team);
    assert!(f.resolvers_of(&team).await[0].settled_at.is_none());
    // the run has ended: the half merge goes, the member settles, the run gets its outcome
    f.end_member(seat.run, RunOutcome::Cancelled, None).await;
    f.passes(2).await;
    let ticket = f.record(&key).await;
    assert_eq!(
        *f.git.aborts.lock().unwrap(),
        vec![ticket.worktree.unwrap()]
    );
    assert!(f.resolvers_of(&team).await[0].settled_at.is_some());
    assert!(f.run_of(seat.run).await.outcome().is_some());
    f.passes(2).await;
    assert_eq!(f.git.aborts.lock().unwrap().len(), 1, "asked once");
}

#[tokio::test]
async fn the_resolver_of_a_stopped_team_does_not_hold_a_merge_job() {
    let f = fixture().await;
    let (key, _team) = f.team_built(&one_part()).await;
    f.git
        .merges
        .lock()
        .unwrap()
        .push_back(MergeOutcome::Conflict { files: Vec::new() });
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let seat = f.resolvers_of(&team).await.remove(0);
    f.dispatcher.teams.stop(&team, "a test").await.unwrap();
    f.end_member(seat.run, RunOutcome::Cancelled, None).await;
    // no pass yet: the run has no outcome, and still no merge session is open for the ticket
    assert!(f.run_of(seat.run).await.outcome().is_none());
    let open = nullradix_app::dispatch::merge_jobs::merge_session_open(&f.runs, [key.clone()])
        .await
        .unwrap();
    assert!(!open);
}

#[tokio::test]
async fn a_failed_undo_settles_nothing_and_is_asked_again_before_an_attempt_counts() {
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    for _ in 0..2 {
        f.git
            .merges
            .lock()
            .unwrap()
            .push_back(MergeOutcome::Conflict { files: Vec::new() });
    }
    f.passes(2).await;
    let first = f.resolvers_of(&team).await.remove(0);
    f.end_member(first.run, RunOutcome::Succeeded, None).await;
    f.git.abort_fails.store(true, Ordering::SeqCst);
    let report = f.dispatcher.pass.run().await;
    assert!(!report.errors.is_empty(), "{report:?}");
    assert_eq!(f.git.aborts.lock().unwrap().len(), 1);
    let team = f.team_of(&key).await.unwrap();
    assert!(f.resolvers_of(&team).await[0].settled_at.is_none());
    assert_eq!(f.resolvers_of(&team).await.len(), 1, "no second resolver");
    // git works again: the undo goes through and the miss settles
    f.git.abort_fails.store(false, Ordering::SeqCst);
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    assert!(f.resolvers_of(&team).await[0].settled_at.is_some());
    assert_eq!(f.git.aborts.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_held_merge_says_where_and_why_once() {
    let f = fixture().await;
    let (key, _team) = f.team_built(&one_part()).await;
    f.hold_merges(5);
    f.passes(2).await;
    // a chat message in between is no reason to say it again
    let post = nullradix_app::teams::Post::chat("how is it going", None);
    let poster = nullradix_app::teams::Poster::Person(&f.person);
    f.team_channel().post(&key, poster, &post).await.unwrap();
    f.passes(3).await;
    let text = f.channel_text(&key).await;
    assert_eq!(text.matches("waits to merge").count(), 1, "{text}");
    assert!(
        text.contains("the ticket folder") && text.contains("changes are staged"),
        "{text}"
    );
}

#[tokio::test]
async fn a_foreign_merge_in_the_ticket_folder_is_left_alone_and_named() {
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    for _ in 0..2 {
        f.git
            .merges
            .lock()
            .unwrap()
            .push_back(MergeOutcome::Conflict { files: Vec::new() });
    }
    f.passes(2).await;
    let first = f.resolvers_of(&team).await.remove(0);
    // somebody else's merge is under way when the resolver ends
    *f.git.foreign_merge.lock().unwrap() = Some(String::from("feedface"));
    f.end_member(first.run, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    assert!(f.resolvers_of(&team).await[0].settled_at.is_some());
    let text = f.channel_text(&key).await;
    assert_eq!(text.matches("feedface").count(), 1, "{text}");
    assert!(text.contains("not the resolver's"), "{text}");
    // it was asked about the merge of the part tip, not about any merge
    assert!(!f.git.abort_heads.lock().unwrap()[0].is_empty());
    // a stopped team: the same
    let second = f.resolvers_of(&team).await.remove(1);
    f.dispatcher.teams.stop(&team, "a test").await.unwrap();
    f.end_member(second.run, RunOutcome::Cancelled, None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap_or(team);
    assert!(f.resolvers_of(&team).await[1].settled_at.is_some());
    assert!(f.run_of(second.run).await.outcome().is_some());
}

#[tokio::test]
async fn a_cancelled_resolver_of_a_stopped_team_cannot_post() {
    use nullradix_app::teams::{AppendError, AppendLimits};
    use nullradix_domain::MessageAuthor;
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    f.git
        .merges
        .lock()
        .unwrap()
        .push_back(MergeOutcome::Conflict { files: Vec::new() });
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap_or(team);
    let seat = f.resolvers_of(&team).await.remove(0);
    // a post that names no team is checked against the run alone
    let mut message = f.team_channel().status_message(&team, "still here");
    message.author = MessageAuthor::Member;
    message.team = None;
    message.run = Some(seat.run);
    let limits = AppendLimits {
        run: Some(5),
        channel: 100,
    };
    f.store.append_message(&message, limits).await.unwrap();
    f.dispatcher.teams.stop(&team, "a test").await.unwrap();
    // the run is cancelled but still running: the stopped team takes nothing from it
    let error = f.store.append_message(&message, limits).await.unwrap_err();
    assert!(matches!(error, AppendError::Settled), "{error:?}");
}

#[tokio::test]
async fn a_merge_run_that_vanished_counts_one_attempt() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    for _ in 0..3 {
        f.git
            .merges
            .lock()
            .unwrap()
            .push_back(MergeOutcome::Conflict { files: Vec::new() });
    }
    f.passes(2).await;
    let seat = f.resolvers_of(&team).await.remove(0);
    // the daemon was down and the runner lost the process
    let row = f.run_of(seat.run).await;
    let now = Timestamp::from_millis(f.clock.now().as_millis());
    let lost = row.lost(now).unwrap();
    nullradix_app::runs::RunRepository::update(f.store.as_ref(), &lost, row.version())
        .await
        .unwrap();
    f.passes(1).await;
    let team = f.team_of(&key).await.unwrap();
    // one miss: a second resolver starts, and a further pass does not count it again
    assert_eq!(f.resolvers_of(&team).await.len(), 2);
    f.passes(2).await;
    assert_eq!(f.resolvers_of(&team).await.len(), 2);
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Built);
}

#[tokio::test]
async fn a_moved_branch_and_a_dirty_folder_stay_and_are_named() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    let part = f.parts_of(&team).await.remove(0);
    let branch = part.branch.clone().unwrap();
    let folder = format!(
        "{ROOT}-worktrees/build-{}",
        nullradix_domain::branch_subject(&branch)
    );
    f.detached.dirty.lock().unwrap().insert(folder.clone());
    *f.git.deletion.lock().unwrap() = Some(BranchDeletion::Kept(String::from("it moved on")));
    f.passes(3).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Merged);
    let text = f.channel_text(&key).await;
    assert!(
        text.contains(&folder) && text.contains("these stay"),
        "{text}"
    );
    assert!(text.contains(&format!("{branch} (it moved on)")), "{text}");
    // the folder was not forced out
    assert!(!f.detached.removed.lock().unwrap().contains(&folder));
}

#[tokio::test]
async fn failed_attempts_of_a_merged_part_go_when_merged_and_stay_when_not() {
    let f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    let base = f.parts_of(&team).await[0].branch.clone().unwrap();
    let (gone, kept) = (format!("{base}-2"), format!("{base}-3"));
    f.kept_branch(&gone, true);
    f.kept_branch(&kept, false);
    f.passes(3).await;
    let deleted: Vec<String> = f
        .git
        .deleted
        .lock()
        .unwrap()
        .iter()
        .map(|request| request.branch.clone())
        .collect();
    assert!(
        deleted.contains(&base) && deleted.contains(&gone),
        "{deleted:?}"
    );
    assert!(!deleted.contains(&kept), "{deleted:?}");
    let text = f.channel_text(&key).await;
    assert!(
        text.contains(&format!("{kept} (an earlier attempt, not merged)")),
        "{text}"
    );
}

#[tokio::test]
async fn two_built_parts_merge_one_per_pass_in_position_order() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team) = f
        .team_built(&[
            part_input("one", &["src/a/"]),
            part_input("two", &["src/b/"]),
        ])
        .await;
    let parts = f.parts_of(&team).await;
    assert!(parts.iter().all(|part| part.state == TeamPartState::Built));
    // the pass that settled both only moved the team on
    assert!(f.part_merges().is_empty());
    f.passes(1).await;
    let merged = f.part_merges();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].branch, format!("team/{key}/1"));
    f.passes(1).await;
    let merged = f.part_merges();
    let branches: Vec<_> = merged
        .iter()
        .map(|request| request.branch.clone())
        .collect();
    assert_eq!(branches, [format!("team/{key}/1"), format!("team/{key}/2")]);
    f.passes(2).await;
    assert_eq!(f.part_merges().len(), 2);
    let team = f.team_of(&key).await.unwrap();
    assert!(
        f.parts_of(&team)
            .await
            .iter()
            .all(|part| part.state == TeamPartState::Merged)
    );
}

#[tokio::test]
async fn a_waiting_overlapping_part_starts_only_after_the_merge_and_from_the_new_tip() {
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    f.hold_merges(2);
    let (key, team) = f
        .team_built(&[
            part_input("one", &["src/a/"]),
            part_input("two", &["src/a/b/"]),
        ])
        .await;
    let parts = f.parts_of(&team).await;
    assert_eq!(
        (parts[0].state, parts[1].state),
        (TeamPartState::Built, TeamPartState::Waiting)
    );
    // the built part holds its area until it is merged: while the folder is busy nothing starts
    f.passes(1).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Built);
    assert_eq!(f.builder_started_for(&team).await, 1);
    f.passes(1).await;
    let team = f.team_of(&key).await.unwrap();
    let parts = f.parts_of(&team).await;
    assert_eq!(parts[0].state, TeamPartState::Merged);
    assert_eq!(parts[1].state, TeamPartState::Waiting);
    // the next pass builds it from the ticket branch as the merge left it
    f.passes(1).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(f.parts_of(&team).await[1].state, TeamPartState::Building);
    assert_eq!(f.builder_started_for(&team).await, 2);
    let made = f.detached.created.lock().unwrap().clone();
    let second = made
        .iter()
        .find(|made| made.branch.as_deref() == Some(format!("team/{key}/2").as_str()))
        .unwrap();
    assert_eq!(second.at, "tip-after-1");
    assert_eq!(f.git.part_merges.load(Ordering::SeqCst), 1);
}

impl Fixture {
    /// A team whose only part ran out of attempts: the team and its ticket are blocked.
    async fn team_with_exhausted_part(&self) -> (String, nullradix_app::teams::TeamRecord) {
        let (key, team) = self.team_with_parts(&one_part()).await;
        for _ in 0..2 {
            let run = self.open_builders(&team).await[0];
            self.end_member(run, RunOutcome::Succeeded, None).await;
            self.passes(2).await;
        }
        let team = self.team_of(&key).await.unwrap();
        assert_eq!(team.state, nullradix_domain::TeamState::Blocked);
        (key, team)
    }
    /// A one-part team whose part is merged, so it stands in the checks of its round.
    async fn team_checking(&self) -> (String, nullradix_app::teams::TeamRecord) {
        let (key, mut team) = self.team_built(&one_part()).await;
        for _ in 0..4 {
            if team.state == nullradix_domain::TeamState::Checking {
                break;
            }
            self.passes(1).await;
            team = self.team_of(&key).await.unwrap();
        }
        assert_eq!(team.state, nullradix_domain::TeamState::Checking);
        (key, team)
    }

    /// A team past its checks whose reviewers run, one run per seat of the template.
    async fn team_reviewing(&self) -> (String, nullradix_app::teams::TeamRecord) {
        let (key, _) = self.team_checking().await;
        self.passes(2).await;
        let team = self.team_of(&key).await.unwrap();
        assert_eq!(team.state, nullradix_domain::TeamState::Reviewing);
        assert_eq!(self.reviewers_of(&team).await.len(), 2);
        (key, team)
    }

    async fn reviewers_of(
        &self,
        team: &nullradix_app::teams::TeamRecord,
    ) -> Vec<nullradix_app::teams::TeamMemberRecord> {
        self.members_of(team)
            .await
            .into_iter()
            .filter(|member| member.role == nullradix_domain::TeamRole::Reviewer)
            .collect()
    }

    /// The reviewer of a seat reports the verdict the way its tool does.
    async fn review_as(
        &self,
        run: Id<Run>,
        key: &str,
        verdict: &str,
        findings: &[nullradix_app::teams::FindingInput],
    ) -> Result<nullradix_domain::ReviewReport, nullradix_app::AppError> {
        self.team_channel()
            .report_review(run, Some(key), Some(verdict), findings)
            .await
    }

    /// Every reviewer of the team reports a pass.
    async fn reviewers_pass(&self, team: &nullradix_app::teams::TeamRecord, key: &str) {
        for member in self.reviewers_of(team).await {
            self.review_as(member.run, key, "pass", &[]).await.unwrap();
        }
    }

    async fn end_reviewers(&self, team: &nullradix_app::teams::TeamRecord) {
        for member in self.reviewers_of(team).await {
            if member.settled_at.is_none() {
                self.end_member(member.run, RunOutcome::Succeeded, None)
                    .await;
            }
        }
    }

    fn must_finding(text: &str) -> nullradix_app::teams::FindingInput {
        nullradix_app::teams::FindingInput {
            severity: Some(String::from("must")),
            path: Some(String::from("src/lib.rs")),
            line: Some(3),
            text: Some(text.to_owned()),
        }
    }
}

#[tokio::test]
async fn the_checks_of_a_round_run_once_under_its_anchor_run() {
    let f = fixture().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    let (key, team) = f.team_checking().await;
    let report = f.pass_through_checks().await;
    assert!(report.errors.is_empty(), "{report:?}");
    // later passes read the report and never run the checks again
    f.passes(3).await;
    assert_eq!(f.checks.runs.lock().unwrap().len(), 1);
    let rounds = f.store.rounds(team.id).await.unwrap();
    let anchor = rounds[0].anchor_run.expect("the round names its anchor");
    let kept = f.machine.checks.lock().unwrap().get(&anchor).cloned();
    assert!(kept.is_some());
    // the anchor is the last member run of the round that is no reviewer: the builder
    let builder = f
        .members_of(&team)
        .await
        .into_iter()
        .rev()
        .find(|member| member.role == nullradix_domain::TeamRole::Builder)
        .unwrap();
    assert_eq!(anchor, builder.run);
    // the checks ran in the folder of the ticket
    let ticket = f.record(&key).await;
    let root = f.checks.runs.lock().unwrap()[0].root.clone();
    assert_eq!(root, ticket.worktree.unwrap());
}

#[tokio::test]
async fn a_round_without_a_check_report_runs_them_again_and_files_them_under_the_same_run() {
    let f = fixture().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    let (_, team) = f.team_checking().await;
    let first = f.dispatcher.pass.run().await;
    assert!(first.errors.is_empty(), "{first:?}");
    f.dispatcher.starter.wait_idle().await;
    let anchor = f.store.rounds(team.id).await.unwrap()[0]
        .anchor_run
        .unwrap();
    // the daemon died before the report was kept
    f.machine.checks.lock().unwrap().remove(&anchor);
    f.passes(1).await;
    f.dispatcher.starter.wait_idle().await;
    assert_eq!(f.checks.runs.lock().unwrap().len(), 2);
    let again = f.store.rounds(team.id).await.unwrap()[0].anchor_run;
    assert_eq!(again, Some(anchor));
    assert!(f.machine.checks.lock().unwrap().contains_key(&anchor));
}

#[tokio::test]
async fn a_failed_required_check_starts_a_round_with_one_general_fix_part() {
    use nullradix_domain::{RoundVerdict, TeamState};
    let f = fixture().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    f.check_ends("cargo test", CheckStatus::Failed, Some(1), "1 test failed");
    let (_, team) = f.team_checking().await;
    let report = f.pass_through_checks().await;
    assert!(report.errors.is_empty(), "{report:?}");
    let team = f.team_after(&team).await;
    assert_eq!((team.state, team.round), (TeamState::Building, 2));
    let rounds = f.store.rounds(team.id).await.unwrap();
    assert_eq!(rounds[0].verdict, Some(RoundVerdict::FailedChecks));
    // the checks belong to no part: one general fix part with every touch, and no reviewer
    let parts = f.parts_of(&team).await;
    assert_eq!(parts.len(), 1);
    assert_eq!(
        (parts[0].position, parts[0].touches.clone()),
        (1, vec![String::from("src")])
    );
    assert!(parts[0].brief.contains("cargo test"), "{}", parts[0].brief);
    assert!(f.reviewers_of(&team).await.is_empty());
}

#[tokio::test]
async fn reviewers_start_after_passing_checks_in_the_ticket_folder_with_their_focus() {
    let f = fixture().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    let (key, team) = f.team_checking().await;
    // while the checks have not ended no reviewer starts
    let gate = Arc::new(Notify::new());
    *f.checks.release.lock().unwrap() = Some(gate.clone());
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    f.checks.entered.notified().await;
    f.passes(2).await;
    assert!(f.reviewers_of(&team).await.is_empty());
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
    f.passes(2).await;
    let team = f.team_after(&team).await;
    let reviewers = f.reviewers_of(&team).await;
    assert_eq!(reviewers.len(), 2);
    assert!(reviewers.iter().all(|member| {
        member.step == nullradix_domain::MemberStep::Review && member.round == team.round
    }));
    assert_eq!(
        reviewers
            .iter()
            .map(|member| member.slot)
            .collect::<Vec<_>>(),
        [0, 1]
    );
    // each runs in the folder of the ticket with its own focus and the diff of the round
    let ticket = f.record(&key).await;
    let specs = f.machine.specs.lock().unwrap().clone();
    let prompts: Vec<String> = specs
        .iter()
        .rev()
        .take(2)
        .map(|spec| spec.stdin.clone().unwrap_or_default())
        .collect();
    let folder = ticket.worktree.clone().unwrap().replace('\\', "/");
    for spec in specs.iter().rev().take(2) {
        assert_eq!(spec.cwd.to_string_lossy().replace('\\', "/"), folder);
    }
    let correctness = prompts.iter().find(|text| text.contains("Correctness."));
    let security = prompts.iter().find(|text| text.contains("Security."));
    let (correctness, security) = (correctness.unwrap(), security.unwrap());
    assert!(!correctness.contains("Security."));
    assert!(!security.contains("Correctness."));
    for prompt in &prompts {
        assert!(prompt.contains("tip0001..HEAD"), "{prompt}");
        assert!(prompt.contains("Build it."), "{prompt}");
        assert!(prompt.contains("1/1 passed"), "{prompt}");
    }
    // builders and reviewers never run together
    let members = f.members_of(&team).await;
    assert!(
        members
            .iter()
            .filter(|member| member.role != nullradix_domain::TeamRole::Reviewer)
            .all(|member| member.settled_at.is_some())
    );
}

#[tokio::test]
async fn no_reviewer_starts_while_a_builder_or_merge_run_is_not_over() {
    use nullradix_domain::{MemberStep, TeamRole, TeamState};
    let f = fixture().await;
    let (key, team) = f.team_checking().await;
    f.passes(1).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Reviewing);
    // a builder seat that runs holds the reviewers back
    let busy = f
        .insert_member_run_of(
            &team,
            TeamRole::Builder,
            MemberStep::Fix,
            nullradix_domain::RunKind::Work,
        )
        .await;
    f.passes(3).await;
    let team = f.team_after(&team).await;
    assert!(f.reviewers_of(&team).await.is_empty());
    f.end_member(busy, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    assert_eq!(f.reviewers_of(&team).await.len(), 2, "{key}");
}

#[tokio::test]
async fn a_review_of_51_findings_is_a_422_field_problem_and_changes_nothing() {
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    let run = f.reviewers_of(&team).await[0].run;
    let many: Vec<_> = (0..51).map(|_| Fixture::must_finding("x")).collect();
    let error = f.review_as(run, &key, "changes", &many).await.unwrap_err();
    assert_eq!(error.kind(), nullradix_app::ErrorKind::Invalid);
    assert_eq!(error.code(), "team-review-invalid");
    assert_eq!(error.fields().len(), 1);
    let kept = f.reviewers_of(&team).await;
    assert!(kept[0].report.is_none());
    // 50 findings of 2000 characters are taken
    let long = "a".repeat(2000);
    let fifty: Vec<_> = (0..50).map(|_| Fixture::must_finding(&long)).collect();
    f.review_as(run, &key, "changes", &fifty).await.unwrap();
    let too_long = vec![Fixture::must_finding(&"a".repeat(2001))];
    let error = f
        .review_as(run, &key, "changes", &too_long)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "team-review-invalid");
}

#[tokio::test]
async fn only_a_running_reviewer_of_the_team_may_review() {
    use nullradix_domain::{MemberStep, TeamRole};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    for (role, step) in [
        (TeamRole::Builder, MemberStep::Build),
        (TeamRole::Orchestrator, MemberStep::Split),
        (TeamRole::Orchestrator, MemberStep::Merge),
    ] {
        let run = f.insert_member_run(&team, role, step).await;
        let error = f.review_as(run, &key, "pass", &[]).await.unwrap_err();
        assert_eq!(
            (error.kind(), error.code()),
            (nullradix_app::ErrorKind::Forbidden, "team-not-member"),
            "{role:?}"
        );
    }
    let stranger = Id::<Run>::from_uuid(uuid::Uuid::from_u128(0xdead_beef));
    let error = f.review_as(stranger, &key, "pass", &[]).await.unwrap_err();
    assert_eq!(error.code(), "team-not-member");
    // a reviewer of another ticket does not match
    let other = f.ready("Other", &["auto"]).await;
    let run = f.reviewers_of(&team).await[0].run;
    let error = f.review_as(run, &other, "pass", &[]).await.unwrap_err();
    assert_eq!(error.code(), "team-not-member");
}

#[tokio::test]
async fn the_findings_of_a_review_go_to_the_channel_as_finding_messages() {
    use nullradix_domain::MessageKind;
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    let run = f.reviewers_of(&team).await[0].run;
    let findings = [
        Fixture::must_finding("Leaks a handle"),
        nullradix_app::teams::FindingInput {
            severity: Some(String::from("nit")),
            text: Some(String::from("Rename x")),
            ..nullradix_app::teams::FindingInput::default()
        },
    ];
    f.review_as(run, &key, "changes", &findings).await.unwrap();
    let page = f.team_channel().messages(&key, 0, Some(200)).await.unwrap();
    let found: Vec<&str> = page
        .items
        .iter()
        .filter(|item| item.kind == MessageKind::Finding)
        .map(|item| item.body.as_str())
        .collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].contains("src/lib.rs:3") && found[0].contains("Leaks a handle"));
    // the review is kept on the member row
    let kept = f.reviewers_of(&team).await;
    assert!(kept[0].report.as_deref().unwrap().contains("\"changes\""));
}

#[tokio::test]
async fn the_reviews_are_read_only_when_no_reviewer_run_is_going() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    // both verdicts are in, but both runs still go
    f.passes(2).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Reviewing);
    let seats = f.reviewers_of(&team).await;
    f.end_member(seats[0].run, RunOutcome::Succeeded, None)
        .await;
    f.passes(2).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Reviewing);
    f.end_member(seats[1].run, RunOutcome::Succeeded, None)
        .await;
    f.passes(1).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Passed);
}

#[tokio::test]
async fn all_reviewers_passing_passes_the_team_and_marks_the_ticket_done() {
    use nullradix_domain::{RoundVerdict, TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.passes(1).await;
    let team = f.team_after(&team).await;
    assert_eq!(team.state, TeamState::Passed);
    assert!(team.finished_at.is_some());
    let rounds = f.store.rounds(team.id).await.unwrap();
    assert_eq!(rounds[0].verdict, Some(RoundVerdict::Pass));
    assert!(f.channel_text(&key).await.contains("The team passed"));
    // the team itself marks the ticket done, as a daemon write and not as a member
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    f.passes(2).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Passed);
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
}

#[tokio::test]
async fn a_passed_team_with_review_before_merge_leaves_its_ticket_to_the_review_gate() {
    use nullradix_domain::{TeamState, TicketStatus, review_reason};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.review_on().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.passes(1).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Passed);
    let record = f.record(&key).await;
    // the review gate holds the ticket with the reason of a review
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(record.blocked_reason, Some(review_reason()));
}

#[tokio::test]
async fn a_review_asking_for_changes_starts_a_round_with_a_fix_part_for_the_findings() {
    use nullradix_domain::{MemberStep, RoundVerdict, TeamState};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    let seats = f.reviewers_of(&team).await;
    f.review_as(seats[0].run, &key, "pass", &[]).await.unwrap();
    let findings = [Fixture::must_finding("Wrong result")];
    f.review_as(seats[1].run, &key, "changes", &findings)
        .await
        .unwrap();
    f.end_reviewers(&team).await;
    f.passes(1).await;
    let team = f.team_after(&team).await;
    assert_eq!((team.state, team.round), (TeamState::Building, 2));
    let rounds = f.store.rounds(team.id).await.unwrap();
    assert_eq!(rounds[0].verdict, Some(RoundVerdict::Changes));
    // the finding on src/lib.rs belongs to the part that touches src/: the same position
    let parts = f.parts_of(&team).await;
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].position, 0);
    assert!(
        parts[0].brief.contains("Wrong result"),
        "{}",
        parts[0].brief
    );
    assert!(f.channel_text(&key).await.contains("round 2 starts"));
    // the fix builder starts in a worktree of its own and is a fix step
    f.passes(1).await;
    let fix = f
        .members_of(&team)
        .await
        .into_iter()
        .find(|member| member.round == 2)
        .expect("a fix builder");
    assert_eq!(fix.step, MemberStep::Fix);
    let made = f.detached.created.lock().unwrap().clone();
    assert!(
        made.iter()
            .any(|made| made.branch.as_deref() == Some(format!("team/{key}/1-r2").as_str())),
        "{made:?}"
    );
}

#[tokio::test]
async fn findings_go_to_the_fix_part_that_owns_the_path_and_the_rest_to_one_general_part() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let parts = [part_input("A", &["src/a/"]), part_input("B", &["src/b/"])];
    let (key, mut team) = f.team_built(&parts).await;
    for _ in 0..8 {
        if team.state == TeamState::Reviewing {
            break;
        }
        f.passes(1).await;
        team = f.team_of(&key).await.unwrap();
    }
    f.passes(1).await;
    let team = f.team_of(&key).await.unwrap();
    let seats = f.reviewers_of(&team).await;
    assert_eq!(seats.len(), 2);
    let on = |path: &str, text: &str| nullradix_app::teams::FindingInput {
        severity: Some(String::from("must")),
        path: Some(path.to_owned()),
        line: Some(1),
        text: Some(text.to_owned()),
    };
    let findings = [
        on("src/b/x.rs", "B is wrong"),
        on("docs/y.md", "Nobody owns this"),
    ];
    f.review_as(seats[0].run, &key, "changes", &findings)
        .await
        .unwrap();
    f.review_as(seats[1].run, &key, "pass", &[]).await.unwrap();
    f.end_reviewers(&team).await;
    f.passes(1).await;
    let team = f.team_after(&team).await;
    assert_eq!((team.state, team.round), (TeamState::Building, 2));
    let fixes = f.parts_of(&team).await;
    let positions: Vec<u32> = fixes.iter().map(|part| part.position).collect();
    assert_eq!(positions, [1, 2]);
    assert!(fixes[0].brief.contains("B is wrong") && !fixes[0].brief.contains("Nobody"));
    assert!(fixes[1].brief.contains("Nobody owns this") && !fixes[1].brief.contains("B is"));
    assert_eq!(fixes[1].touches, ["src/a", "src/b"]);
    // the general part touches everything, so it waits until the part fix is merged
    f.passes(1).await;
    let started = f.parts_of(&team).await;
    assert_eq!(started[0].state, nullradix_domain::TeamPartState::Building);
    assert_eq!(started[1].state, nullradix_domain::TeamPartState::Waiting);
}

#[tokio::test]
async fn a_review_that_asks_for_changes_at_the_last_round_blocks_the_ticket_with_the_reason() {
    use nullradix_domain::{RoundVerdict, TeamState, TicketStatus};
    let f = fixture().await;
    let (key, mut team) = f.team_reviewing().await;
    team.max_rounds = 1;
    nullradix_app::teams::TeamRepository::update_team(f.store.as_ref(), &team, f.clock.now())
        .await
        .unwrap();
    let team = f.team_of(&key).await.unwrap();
    let seats = f.reviewers_of(&team).await;
    f.review_as(seats[0].run, &key, "pass", &[]).await.unwrap();
    let findings = [Fixture::must_finding("Wrong result")];
    f.review_as(seats[1].run, &key, "changes", &findings)
        .await
        .unwrap();
    f.end_reviewers(&team).await;
    f.passes(2).await;
    let team = f.team_after(&team).await;
    // no round 2 with a limit of 1
    assert_eq!((team.state, team.round), (TeamState::Blocked, 1));
    let reason = team.hold_reason.clone().unwrap_or_default();
    assert!(reason.contains("review rounds used up (1/1)"), "{reason}");
    let rounds = f.store.rounds(team.id).await.unwrap();
    assert_eq!(rounds[0].verdict, Some(RoundVerdict::Changes));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert!(
        record
            .blocked_reason
            .clone()
            .unwrap_or_default()
            .contains("review rounds used up (1/1)"),
        "{record:?}"
    );
}

#[tokio::test]
async fn a_reviewer_without_a_verdict_restarts_once_and_a_second_miss_blocks_the_team() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    let seats = f.reviewers_of(&team).await;
    f.review_as(seats[0].run, &key, "pass", &[]).await.unwrap();
    f.end_reviewers(&team).await;
    // the second seat ended without a verdict: it starts again, the first stays
    f.passes(2).await;
    let team = f.team_after(&team).await;
    assert_eq!(team.state, TeamState::Reviewing);
    let again = f.reviewers_of(&team).await;
    assert_eq!(again.len(), 3);
    assert_eq!(again[2].slot, 1);
    // it misses again: the team is blocked and no third run starts
    f.end_reviewers(&team).await;
    f.passes(2).await;
    let team = f.team_after(&team).await;
    assert_eq!(team.state, TeamState::Blocked);
    let reason = team.hold_reason.clone().unwrap_or_default();
    assert!(reason.contains("without a valid verdict"), "{reason}");
    assert_eq!(f.reviewers_of(&team).await.len(), 3);
    let rounds = f.store.rounds(team.id).await.unwrap();
    assert_eq!(rounds[0].verdict, None);
}

#[tokio::test]
async fn a_dirty_folder_after_the_reviews_voids_the_verdict_and_blocks_the_team() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.git.unclean.store(true, Ordering::SeqCst);
    f.passes(1).await;
    let team = f.team_after(&team).await;
    assert_eq!(team.state, TeamState::Blocked);
    let reason = team.hold_reason.clone().unwrap_or_default();
    assert!(reason.contains("not committed"), "{reason}");
    let rounds = f.store.rounds(team.id).await.unwrap();
    assert_eq!(rounds[0].verdict, None);
}

#[tokio::test]
async fn a_moved_tip_after_the_reviews_voids_the_verdict_and_blocks_the_team() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.git.part_merges.store(7, Ordering::SeqCst);
    f.passes(1).await;
    let team = f.team_after(&team).await;
    assert_eq!(team.state, TeamState::Blocked);
    let reason = team.hold_reason.clone().unwrap_or_default();
    assert!(
        reason.contains("moved from tip-after-1 to tip-after-7"),
        "{reason}"
    );
    let rounds = f.store.rounds(team.id).await.unwrap();
    assert_eq!(rounds[0].verdict, None);
}

#[tokio::test]
async fn an_orchestrator_that_leaves_the_folder_dirty_or_moves_the_tip_blocks_the_team() {
    use nullradix_domain::TeamState;
    for moved in [false, true] {
        let f = fixture().await;
        let (key, team) = f.team_started(&["auto", "team:default"]).await;
        let run = f.orchestrator_of(&team).await;
        f.team_channel()
            .report_split(run, None, &one_part())
            .await
            .unwrap();
        f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
        if moved {
            f.git.part_merges.store(2, Ordering::SeqCst);
        } else {
            f.git.unclean.store(true, Ordering::SeqCst);
        }
        f.passes(1).await;
        let team = f.team_after(&team).await;
        assert_eq!(team.state, TeamState::Blocked, "moved {moved}");
        let reason = team.hold_reason.clone().unwrap_or_default();
        assert!(reason.contains("the split changed the ticket"), "{reason}");
        assert!(f.parts_of(&team).await.is_empty());
    }
}

#[tokio::test]
async fn a_team_in_its_checks_holds_one_place_of_the_limit_not_two() {
    let f = fixture().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    f.configure(|config| config.wip = 2).await;
    let (_, _team) = f.team_checking().await;
    let gate = Arc::new(Notify::new());
    *f.checks.release.lock().unwrap() = Some(gate.clone());
    let report = f.dispatcher.pass.run().await;
    assert!(report.errors.is_empty(), "{report:?}");
    f.checks.entered.notified().await;
    // the checks run behind the gate: the team still counts once, so a second ticket starts
    let second = f.ready("Other", &["auto"]).await;
    let report = f.dispatcher.pass.run().await;
    assert_eq!(report.started, [second], "{report:?}");
    gate.notify_one();
    f.dispatcher.starter.wait_idle().await;
}

#[tokio::test]
async fn a_passed_team_leaves_a_done_ticket_that_the_stale_release_does_not_touch() {
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.passes(1).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Passed);
    f.advance(151);
    let report = f.dispatcher.pass.run().await;
    assert!(report.released.is_empty(), "{report:?}");
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Done);
    assert!(f.abort_bodies(&key).await.is_empty());
}

#[tokio::test]
async fn a_reviewer_that_ended_on_the_usage_limit_keeps_its_restart() {
    reviewer_keeps_its_restart_after(limit_abort()).await;
}

#[tokio::test]
async fn a_reviewer_that_ended_on_a_start_failure_keeps_its_restart() {
    let failed = abort_of(
        AbortCategory::StartFailed,
        "claude could not be started: not found",
    );
    reviewer_keeps_its_restart_after(failed).await;
}

#[tokio::test]
async fn reviewers_get_a_diff_command_they_may_run_when_the_team_has_no_base_commit() {
    for unresolved in [false, true] {
        let f = fixture().await;
        let (key, mut team) = f.team_checking().await;
        team.base_commit = None;
        nullradix_app::teams::TeamRepository::update_team(f.store.as_ref(), &team, f.clock.now())
            .await
            .unwrap();
        f.git.no_base.store(unresolved, Ordering::SeqCst);
        f.passes(3).await;
        let team = f.team_of(&key).await.unwrap();
        assert_eq!(f.reviewers_of(&team).await.len(), 2, "{unresolved}");
        let branch = f.record(&key).await.branch.unwrap();
        let specs = f.machine.specs.lock().unwrap().clone();
        for spec in specs.iter().rev().take(2) {
            let prompt = spec.stdin.clone().unwrap_or_default();
            assert!(!prompt.contains("$("), "{prompt}");
            assert!(!prompt.contains("merge-base"), "{prompt}");
            if unresolved {
                assert!(
                    prompt.contains(&format!("git log --first-parent -p -n 30 {branch}")),
                    "{prompt}"
                );
            } else {
                assert!(prompt.contains("git diff head0001...HEAD"), "{prompt}");
            }
        }
    }
}

async fn reviewer_keeps_its_restart_after(abort: Abort) {
    use nullradix_domain::{RunOutcome, TeamState};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    let seats = f.reviewers_of(&team).await;
    f.review_as(seats[0].run, &key, "pass", &[]).await.unwrap();
    f.end_member(seats[0].run, RunOutcome::Succeeded, None)
        .await;
    // the limit ends the second reviewer twice: neither end spends the restart
    for round in 0..2 {
        let team = f.team_after(&team).await;
        let open = f
            .reviewers_of(&team)
            .await
            .into_iter()
            .find(|member| member.slot == 1 && member.settled_at.is_none())
            .unwrap_or_else(|| panic!("a second reviewer runs in round {round}"));
        f.end_member(open.run, RunOutcome::Failed, Some(abort.clone()))
            .await;
        // the limit pauses the dispatcher; the restart waits until the pause is over
        f.passes(1).await;
        f.advance(24 * 60);
        f.passes(2).await;
    }
    let team = f.team_after(&team).await;
    assert_eq!(team.state, TeamState::Reviewing);
    assert_eq!(f.reviewers_of(&team).await.len(), 4);
    // a miss without a limit is a real one: one restart, then the block
    let open = f
        .reviewers_of(&team)
        .await
        .into_iter()
        .find(|member| member.slot == 1 && member.settled_at.is_none())
        .unwrap();
    f.end_member(open.run, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let team = f.team_after(&team).await;
    assert_eq!(team.state, TeamState::Reviewing);
    let open = f
        .reviewers_of(&team)
        .await
        .into_iter()
        .find(|member| member.slot == 1 && member.settled_at.is_none())
        .unwrap();
    f.end_member(open.run, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Blocked);
}

#[tokio::test]
async fn the_same_review_twice_posts_its_findings_once() {
    use nullradix_domain::MessageKind;
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    let run = f.reviewers_of(&team).await[0].run;
    let findings = [Fixture::must_finding("Leaks a handle")];
    f.review_as(run, &key, "changes", &findings).await.unwrap();
    f.review_as(run, &key, "changes", &findings).await.unwrap();
    let count = |page: &nullradix_app::teams::MessagePage| {
        page.items
            .iter()
            .filter(|item| item.kind == MessageKind::Finding)
            .count()
    };
    let page = f.team_channel().messages(&key, 0, Some(200)).await.unwrap();
    assert_eq!(count(&page), 1);
    // another review of the same seat is news again
    let other = [Fixture::must_finding("Wrong result")];
    f.review_as(run, &key, "changes", &other).await.unwrap();
    let page = f.team_channel().messages(&key, 0, Some(200)).await.unwrap();
    assert_eq!(count(&page), 2);
}

#[tokio::test]
async fn a_person_stopping_a_team_cancels_it_names_its_branches_and_plans_the_ticket_again() {
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f
        .team_with_parts(&[
            part_input("one", &["src/a/"]),
            part_input("two", &["src/b/"]),
        ])
        .await;
    let builders = f.open_builders(&team).await;
    f.dispatcher
        .service
        .teams()
        .stop_by_person(&key, team.version)
        .await
        .unwrap();
    let stopped = f.team_of(&key).await.unwrap();
    assert_eq!(stopped.state, TeamState::Stopped);
    let cancelled = f.machine.cancelled.lock().unwrap().clone();
    assert!(builders.iter().all(|run| cancelled.contains(run)));
    assert!(f.git.deleted.lock().unwrap().is_empty());
    let comments = f.comments.list(&key).await.unwrap();
    assert!(comments.iter().any(|line| {
        let body = line.comment.body();
        body.contains(&format!("team/{key}/1")) && body.contains("unmerged")
    }));
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Planned);
    assert!(record.assignee.is_none());
    // a second stop finds no active team
    let again = f
        .dispatcher
        .service
        .teams()
        .stop_by_person(&key, stopped.version)
        .await
        .unwrap_err();
    assert_eq!(again.code(), "team-not-active");
}

#[tokio::test]
async fn stopping_a_team_at_a_stale_version_is_a_version_conflict_and_changes_nothing() {
    use nullradix_domain::{TeamState, Version};
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let stale = Version::from_stored(team.version.value() + 5);
    let error = f
        .dispatcher
        .service
        .teams()
        .stop_by_person(&key, stale)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    assert_eq!(f.team_of(&key).await.unwrap().state, TeamState::Building);
}

#[tokio::test]
async fn resuming_a_team_whose_rounds_are_used_up_with_an_extra_round_starts_the_next_one() {
    use nullradix_app::teams::ResumeRequest;
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, mut team) = f.team_reviewing().await;
    team.max_rounds = 1;
    nullradix_app::teams::TeamRepository::update_team(f.store.as_ref(), &team, f.clock.now())
        .await
        .unwrap();
    let team = f.team_of(&key).await.unwrap();
    let seats = f.reviewers_of(&team).await;
    f.review_as(seats[0].run, &key, "pass", &[]).await.unwrap();
    let findings = [Fixture::must_finding("Wrong result")];
    f.review_as(seats[1].run, &key, "changes", &findings)
        .await
        .unwrap();
    f.end_reviewers(&team).await;
    f.passes(2).await;
    let blocked = f.team_after(&team).await;
    assert_eq!(blocked.state, TeamState::Blocked);
    // a plain resume cannot start a round that is not allowed
    let plain = f
        .dispatcher
        .service
        .teams()
        .resume_by_person(&key, blocked.version, &ResumeRequest::default())
        .await
        .unwrap_err();
    assert_eq!(plain.code(), "team-rounds-used-up");
    let extra = ResumeRequest {
        extra_round: true,
        ..ResumeRequest::default()
    };
    f.dispatcher
        .service
        .teams()
        .resume_by_person(&key, blocked.version, &extra)
        .await
        .unwrap();
    let resumed = f.team_of(&key).await.unwrap();
    assert_eq!(
        (resumed.state, resumed.round, resumed.max_rounds),
        (TeamState::Building, 2, 2)
    );
    assert_eq!(resumed.hold_reason, None);
    assert!(f.parts_of(&resumed).await[0].brief.contains("Wrong result"));
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    // the team goes on: the fix builder starts
    f.passes(2).await;
    assert_eq!(f.team_of(&key).await.unwrap().state, TeamState::Building);
    assert!(
        f.members_of(&resumed)
            .await
            .iter()
            .any(|member| member.round == 2)
    );
}

#[tokio::test]
async fn a_team_that_is_not_blocked_or_held_cannot_be_resumed() {
    use nullradix_app::teams::ResumeRequest;
    let f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let error = f
        .dispatcher
        .service
        .teams()
        .resume_by_person(&key, team.version, &ResumeRequest::default())
        .await
        .unwrap_err();
    assert_eq!(error.code(), "team-not-resumable");
}

#[tokio::test]
async fn an_orchestrator_that_asks_twice_falls_back_to_one_part_and_the_question_stays_open() {
    use nullradix_domain::{MemberStep, TeamState};
    let f = fixture().await;
    let (key, team) = f.team_started(&["auto", "team:default"]).await;
    f.ask_as_agent(&key).await;
    let first = f.orchestrator_of(&team).await;
    f.end_member(first, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let second = f.orchestrator_of(&team).await;
    assert_ne!(first, second);
    f.end_member(second, RunOutcome::Succeeded, None).await;
    f.passes(2).await;
    let after = f.team_of(&key).await.unwrap();
    let splits = f
        .members_of(&after)
        .await
        .iter()
        .filter(|member| member.step == MemberStep::Split)
        .count();
    assert_eq!(splits, 2);
    assert_eq!(after.state, TeamState::Building);
    assert_eq!(f.parts_of(&after).await.len(), 1);
    let open = f.tickets.get(&key).await.unwrap().view.open_questions.len();
    assert_eq!(open, 1);
}

#[tokio::test]
async fn a_person_reopening_a_done_ticket_is_not_overruled_by_its_passed_team() {
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.passes(1).await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in-progress")),
        ..TicketPatch::default()
    };
    f.clock.0.fetch_add(1000, Ordering::SeqCst);
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    f.passes(2).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Passed);
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
}

#[tokio::test]
async fn a_passed_team_whose_ticket_was_left_in_progress_is_finished_by_the_next_pass() {
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.passes(1).await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    // a pass that stopped after the team passed leaves the ticket as it was
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in-progress")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    let mut passed = f.team_after(&team).await;
    passed.finished_at = Some(f.clock.now());
    nullradix_app::teams::TeamRepository::update_team(f.store.as_ref(), &passed, f.clock.now())
        .await
        .unwrap();
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    assert_eq!(f.team_after(&team).await.state, TeamState::Passed);
    f.passes(1).await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
}

#[tokio::test]
async fn a_gate_that_failed_after_the_ticket_was_done_is_tried_again() {
    use nullradix_domain::{TicketStatus, review_reason};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    // the merge of the ticket fails, so its folder stays while the gate is tried again
    *f.git.fail_merge.lock().unwrap() = Some(AppError::unavailable("runner-failed", "boom"));
    let report = f.dispatcher.pass.run().await;
    assert!(
        report.errors.iter().all(|error| error.contains("boom")),
        "{report:?}"
    );
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    assert_eq!(f.jobs_of(&key).await.len(), 1);
    // the merge job of that try is over, so only the gate is missing
    let job = f.jobs_of(&key).await.remove(0).job;
    let cancelled = job.clone().cancelled(f.clock.now());
    nullradix_app::dispatch::merge_jobs::MergeJobRepository::save(
        f.store.as_ref(),
        &cancelled,
        job.record().version,
        f.clock.now(),
    )
    .await
    .unwrap()
    .unwrap();
    // the team passed again after that merge was queued: the done ticket never met the gate
    f.review_on().await;
    let mut passed = f.team_after(&team).await;
    passed.finished_at = Some(Timestamp::from_millis(f.clock.now().as_millis() + 1000));
    nullradix_app::teams::TeamRepository::update_team(f.store.as_ref(), &passed, f.clock.now())
        .await
        .unwrap();
    f.passes(1).await;
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(record.blocked_reason, Some(review_reason()));
    f.dispatcher.starter.wait_idle().await;
}

#[tokio::test]
async fn a_review_hold_that_never_blocked_the_done_ticket_is_finished_by_the_recovery() {
    use nullradix_domain::{TeamRole, TicketStatus, review_reason};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    // the merge of the ticket fails, so its folder stays while the gate is tried again
    *f.git.fail_merge.lock().unwrap() = Some(AppError::unavailable("runner-failed", "boom"));
    f.dispatcher.pass.run().await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    let job = f.jobs_of(&key).await.remove(0).job;
    let cancelled = job.clone().cancelled(f.clock.now());
    nullradix_app::dispatch::merge_jobs::MergeJobRepository::save(
        f.store.as_ref(),
        &cancelled,
        job.record().version,
        f.clock.now(),
    )
    .await
    .unwrap()
    .unwrap();
    f.review_on().await;
    let mut passed = f.team_after(&team).await;
    passed.finished_at = Some(Timestamp::from_millis(f.clock.now().as_millis() + 1000));
    nullradix_app::teams::TeamRepository::update_team(f.store.as_ref(), &passed, f.clock.now())
        .await
        .unwrap();
    // the gate made its hold, then the pass was lost before the ticket was blocked
    let members = nullradix_app::teams::TeamRepository::members(f.store.as_ref(), team.id)
        .await
        .unwrap();
    let anchor = members
        .iter()
        .rev()
        .find(|member| member.round == passed.round && member.role != TeamRole::Reviewer)
        .map(|member| member.run)
        .unwrap();
    f.earlier_review(&key, anchor, f.clock.now().as_millis())
        .await;
    f.passes(1).await;
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    assert_eq!(record.blocked_reason, Some(review_reason()));
    f.dispatcher.starter.wait_idle().await;
}

#[tokio::test]
async fn a_ticket_a_person_made_done_from_the_review_hold_is_left_alone_by_the_recovery() {
    use nullradix_domain::{TicketStatus, review_reason};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.review_on().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.passes(1).await;
    let held = f.record(&key).await;
    assert_eq!(held.status, TicketStatus::Blocked);
    assert_eq!(held.blocked_reason, Some(review_reason()));
    // a person decides without the accept button: the ticket is done, no merge is queued
    f.tickets
        .move_to(&key, Some("done"), None, &f.person, None, FORCE)
        .await
        .unwrap();
    let done = f.record(&key).await;
    assert_eq!(done.status, TicketStatus::Done);
    let waiting =
        nullradix_app::teams::TeamRepository::passed_teams_without_merge(f.store.as_ref())
            .await
            .unwrap();
    assert_eq!(waiting.len(), 1);
    f.passes(3).await;
    let after = f.record(&key).await;
    assert_eq!(after.status, TicketStatus::Done);
    assert_eq!(after.version, done.version);
    assert!(f.jobs_of(&key).await.is_empty());
    f.dispatcher.starter.wait_idle().await;
}

#[tokio::test]
async fn a_passed_team_with_an_older_open_merge_job_is_not_a_case_for_the_recovery() {
    use nullradix_domain::TicketStatus;
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    // the merge fails, so its job stays open while the ticket is done
    *f.git.fail_merge.lock().unwrap() = Some(AppError::unavailable("runner-failed", "boom"));
    f.dispatcher.pass.run().await;
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
    let jobs = f.jobs_of(&key).await;
    assert_eq!(jobs.len(), 1);
    assert!(
        jobs[0].job.record().phase.active(),
        "{:?}",
        jobs[0].job.record().phase
    );
    // the team passed after the job was queued: the job is still the answer, not a new try
    let mut passed = f.team_after(&team).await;
    passed.finished_at = Some(Timestamp::from_millis(f.clock.now().as_millis() + 1000));
    nullradix_app::teams::TeamRepository::update_team(f.store.as_ref(), &passed, f.clock.now())
        .await
        .unwrap();
    let waiting =
        nullradix_app::teams::TeamRepository::passed_teams_without_merge(f.store.as_ref())
            .await
            .unwrap();
    assert!(waiting.is_empty(), "{waiting:?}");
}

#[tokio::test]
async fn a_team_that_passes_while_the_ticket_cannot_be_done_blocks_the_ticket_once() {
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    f.ask_as_agent(&key).await;
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.passes(1).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Passed);
    let record = f.record(&key).await;
    assert_eq!(record.status, TicketStatus::Blocked);
    let reason = record.blocked_reason.clone().unwrap_or_default();
    assert!(
        reason.starts_with("Team passed, ticket cannot be done:"),
        "{reason}"
    );
    // the later passes neither fail nor hold the ticket again
    f.passes(3).await;
    let again = f.record(&key).await;
    assert_eq!(again.status, TicketStatus::Blocked);
    assert_eq!(again.version, record.version);
}

#[tokio::test]
async fn a_person_resuming_a_part_that_ran_out_of_attempts_builds_it_again() {
    use nullradix_app::teams::ResumeRequest;
    use nullradix_domain::{TeamPartState, TeamState, TicketStatus};
    let f = fixture().await;
    let (key, blocked) = f.team_with_exhausted_part().await;
    f.dispatcher
        .service
        .teams()
        .resume_by_person(&key, blocked.version, &ResumeRequest::default())
        .await
        .unwrap();
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Building);
    assert_eq!(team.hold_reason, None);
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Waiting, 0));
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    // the part is built again by a new builder
    f.passes(2).await;
    assert_eq!(f.open_builders(&team).await.len(), 1);
}

#[tokio::test]
async fn a_resume_that_lost_the_team_write_leaves_the_ticket_to_the_winner() {
    use nullradix_app::teams::ResumeRequest;
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, blocked) = f.team_with_exhausted_part().await;
    f.racing.lose_next_give.store(true, Ordering::SeqCst);
    let lost = f
        .dispatcher
        .service
        .teams()
        .resume_by_person(&key, blocked.version, &ResumeRequest::default())
        .await;
    assert!(lost.is_err());
    // the other resume owns the team now, so the ticket is not blocked again under it
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Building);
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
}

#[tokio::test]
async fn a_resume_with_a_budget_of_zero_or_less_is_refused_before_anything_changes() {
    use nullradix_app::teams::ResumeRequest;
    use nullradix_domain::{TeamPartState, TeamState, TicketStatus};
    let f = fixture().await;
    let (key, blocked) = f.team_with_exhausted_part().await;
    for request in [
        ResumeRequest {
            budget_cents: Some(0),
            ..ResumeRequest::default()
        },
        ResumeRequest {
            budget_tokens: Some(-5),
            ..ResumeRequest::default()
        },
    ] {
        let error = f
            .dispatcher
            .service
            .teams()
            .resume_by_person(&key, blocked.version, &request)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "team-budget-invalid");
    }
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(
        (team.state, team.version),
        (TeamState::Blocked, blocked.version)
    );
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!(part.state, TeamPartState::Failed);
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
}

#[tokio::test]
async fn a_resume_after_a_reviewer_without_a_verdict_is_refused_with_the_cause() {
    use nullradix_app::teams::ResumeRequest;
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    let seats = f.reviewers_of(&team).await;
    f.review_as(seats[0].run, &key, "pass", &[]).await.unwrap();
    f.end_reviewers(&team).await;
    f.passes(2).await;
    f.end_reviewers(&team).await;
    f.passes(2).await;
    let blocked = f.team_after(&team).await;
    assert_eq!(blocked.state, TeamState::Blocked);
    let error = f
        .dispatcher
        .service
        .teams()
        .resume_by_person(&key, blocked.version, &ResumeRequest::default())
        .await
        .unwrap_err();
    assert_eq!(error.code(), "team-resume-refused");
    assert!(error.message().contains("no valid verdict"), "{error}");
    assert_eq!(f.team_after(&team).await.version, blocked.version);
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
}

#[tokio::test]
async fn a_second_round_that_passes_ends_with_the_ticket_done() {
    use nullradix_domain::{RoundVerdict, TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.team_reviewing().await;
    let seats = f.reviewers_of(&team).await;
    f.review_as(seats[0].run, &key, "pass", &[]).await.unwrap();
    let findings = [Fixture::must_finding("Wrong result")];
    f.review_as(seats[1].run, &key, "changes", &findings)
        .await
        .unwrap();
    f.end_reviewers(&team).await;
    f.passes(2).await;
    let second = f.team_after(&team).await;
    assert_eq!((second.state, second.round), (TeamState::Building, 2));
    // the fix builder builds, the checks pass, and both reviewers pass
    f.passes(2).await;
    f.finish_builders(&second).await;
    f.passes(3).await;
    let mut team = f.team_after(&second).await;
    for _ in 0..4 {
        if team.state == TeamState::Reviewing {
            break;
        }
        f.passes(1).await;
        team = f.team_after(&second).await;
    }
    assert_eq!((team.state, team.round), (TeamState::Reviewing, 2));
    // the reviewers of the round are seated by the next pass
    f.passes(1).await;
    for member in f.reviewers_of(&team).await {
        if member.round == 2 {
            f.review_as(member.run, &key, "pass", &[]).await.unwrap();
        }
    }
    f.end_reviewers(&team).await;
    f.passes(1).await;
    let done = f.team_after(&team).await;
    assert_eq!(done.state, TeamState::Passed);
    let rounds = f.store.rounds(done.id).await.unwrap();
    assert_eq!(rounds[1].verdict, Some(RoundVerdict::Pass));
    assert_eq!(f.record(&key).await.status, TicketStatus::Done);
}

fn two_parts() -> Vec<nullradix_app::teams::PartInput> {
    vec![
        part_input("one", &["src/a/"]),
        part_input("two", &["src/b/"]),
    ]
}

impl Fixture {
    /// The team gets a budget of `cents`; the write is version guarded like any other.
    async fn set_team_budget(
        &self,
        team: &nullradix_app::teams::TeamRecord,
        cents: i64,
    ) -> nullradix_app::teams::TeamRecord {
        let now = Timestamp::from_millis(self.clock.now().as_millis());
        let current = self.team_after(team).await;
        let next = nullradix_app::teams::TeamRecord {
            budget_cents: Some(cents),
            ..current
        };
        nullradix_app::teams::TeamRepository::update_team(self.store.as_ref(), &next, now)
            .await
            .unwrap()
            .unwrap()
            .value
    }

    /// One builder reports done and ends with a cost; its branch exists for the git double.
    async fn builder_done_costing(&self, run: Id<Run>, cost_usd: f64) {
        let row = self.run_of(run).await;
        self.team_channel()
            .report_builder(run, None, Some("done"), Some("built"), None)
            .await
            .unwrap();
        let end = RunEnd {
            exit_code: Some(0),
            error: None,
        };
        let result = RunResult {
            usage: Some(nullradix_domain::RunUsage {
                cost_usd: Some(cost_usd),
                ..nullradix_domain::RunUsage::default()
            }),
            ..RunResult::default()
        };
        let now = Timestamp::from_millis(self.clock.now().as_millis());
        let next = row
            .finished_with(RunOutcome::Succeeded, end, Some(result), now)
            .unwrap();
        nullradix_app::runs::RunRepository::update(self.store.as_ref(), &next, row.version())
            .await
            .unwrap();
    }

    /// The runner lost the process of the run while the daemon was down.
    async fn lose_run(&self, run: Id<Run>) {
        let row = self.run_of(run).await;
        let now = Timestamp::from_millis(self.clock.now().as_millis());
        let lost = row.lost(now).unwrap();
        nullradix_app::runs::RunRepository::update(self.store.as_ref(), &lost, row.version())
            .await
            .unwrap();
    }

    /// Every branch of the parts exists for the git double.
    async fn keep_branches(&self, team: &nullradix_app::teams::TeamRecord) {
        for part in self.parts_of(team).await {
            if let Some(branch) = &part.branch {
                self.kept_branch(branch, false);
            }
        }
    }

    /// A team with two builders that run; the first ends with `cost_usd`, the second runs on.
    async fn team_one_builder_costing(
        &self,
        cents: i64,
        cost_usd: f64,
    ) -> (String, nullradix_app::teams::TeamRecord, Id<Run>) {
        let (key, team) = self.team_with_parts(&two_parts()).await;
        let team = self.set_team_budget(&team, cents).await;
        let open = self.open_builders(&team).await;
        assert_eq!(open.len(), 2, "both parts build at once");
        self.keep_branches(&team).await;
        self.builder_done_costing(open[0], cost_usd).await;
        (key, team, open[1])
    }

    fn budget_notices(&self, kind: nullradix_app::notifier::NoticeKind) -> Vec<String> {
        self.notices
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|notice| notice.kind == kind)
            .map(|notice| notice.text.clone())
            .collect()
    }
}

#[tokio::test]
async fn a_team_at_its_budget_starts_no_member_lets_the_running_ones_finish_and_is_held() {
    use nullradix_app::notifier::NoticeKind;
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team, second) = f.team_one_builder_costing(100, 1.20).await;
    let members = f.members_of(&team).await.len();
    f.passes(3).await;
    // the second builder still runs: the team waits for it and starts nobody
    let waiting = f.team_after(&team).await;
    assert_eq!(waiting.state, TeamState::Building);
    assert_eq!(f.members_of(&team).await.len(), members);
    assert!(f.run_of(second).await.status().is_active());
    f.builder_done_costing(second, 0.0).await;
    f.passes(6).await;
    let held = f.team_after(&team).await;
    assert_eq!(held.state, TeamState::Held);
    let reason = held.hold_reason.clone().unwrap_or_default();
    assert!(
        reason.starts_with("Team: budget reached (120 %)"),
        "{reason}"
    );
    assert!(held.budget_warned_at.is_some());
    // no reviewer, no further builder; the ticket is blocked with the reason
    assert!(f.reviewers_of(&held).await.is_empty());
    assert_eq!(f.members_of(&held).await.len(), members);
    let ticket = f.record(&key).await;
    assert_eq!(ticket.status, TicketStatus::Blocked);
    assert!(
        ticket
            .blocked_reason
            .clone()
            .unwrap_or_default()
            .contains("budget reached"),
        "{ticket:?}"
    );
    assert_eq!(f.budget_notices(NoticeKind::BudgetReached).len(), 1);
    // later passes change nothing and tell nothing
    f.passes(3).await;
    assert_eq!(f.budget_notices(NoticeKind::BudgetReached).len(), 1);
    assert_eq!(f.team_after(&team).await.version, held.version);
}

#[tokio::test]
async fn a_team_budget_warns_once_at_80_percent_also_after_a_restart() {
    use nullradix_app::notifier::NoticeKind;
    use nullradix_domain::TeamState;
    let mut f = fixture().await;
    let (key, team, _) = f.team_one_builder_costing(100, 0.85).await;
    f.passes(2).await;
    let warned = f.team_after(&team).await;
    assert!(warned.budget_warned_at.is_some());
    assert_eq!(warned.state, TeamState::Building);
    assert_eq!(
        f.budget_notices(NoticeKind::BudgetWarning),
        ["Team: 85 % of the budget is spent"]
    );
    let said = |text: String| text.matches("85 % of the budget").count();
    assert_eq!(said(f.channel_text(&key).await), 1);
    // a restart finds the mark in the store and says nothing again
    f.restart();
    f.passes(3).await;
    assert_eq!(f.budget_notices(NoticeKind::BudgetWarning).len(), 1);
    assert_eq!(said(f.channel_text(&key).await), 1);
}

#[tokio::test]
async fn a_resume_with_a_higher_budget_lifts_the_hold_and_the_team_goes_on() {
    use nullradix_app::teams::ResumeRequest;
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team, second) = f.team_one_builder_costing(100, 1.20).await;
    f.builder_done_costing(second, 0.0).await;
    f.passes(6).await;
    let held = f.team_after(&team).await;
    assert_eq!(held.state, TeamState::Held);
    // the same budget would hold again at once: refused, nothing changes
    let error = f
        .dispatcher
        .service
        .teams()
        .resume_by_person(&key, held.version, &ResumeRequest::default())
        .await
        .unwrap_err();
    assert_eq!(error.code(), "team-budget-reached");
    assert_eq!(f.team_after(&team).await.version, held.version);
    let more = ResumeRequest {
        budget_cents: Some(500),
        ..ResumeRequest::default()
    };
    f.dispatcher
        .service
        .teams()
        .resume_by_person(&key, held.version, &more)
        .await
        .unwrap();
    assert_eq!(f.record(&key).await.status, TicketStatus::InProgress);
    f.passes(6).await;
    let going = f.team_after(&team).await;
    assert_ne!(going.state, TeamState::Held);
    assert_eq!(going.budget_cents, Some(500));
    // it continued where it stopped: the reviewers run now
    assert!(!f.reviewers_of(&going).await.is_empty());
}

#[tokio::test]
async fn a_global_budget_hold_stops_the_member_starts_and_lifting_it_goes_on_alone() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    let budget = f.budget("all", (None, None), "day", 0.40).await;
    let (_, team, second) = f.team_one_builder_costing(10_000, 0.50).await;
    f.builder_done_costing(second, 0.0).await;
    f.passes(6).await;
    // the parts are built and checked, but no reviewer starts while the hold stands
    let team = f.team_after(&team).await;
    assert_ne!(team.state, TeamState::Held);
    assert!(f.reviewers_of(&team).await.is_empty());
    let members = f.members_of(&team).await.len();
    f.passes(3).await;
    assert_eq!(f.members_of(&team).await.len(), members);
    // a person lifts the global hold; the team needs nobody else
    let id = budget.budget.record().id;
    f.budgets
        .release(id, budget.budget.record().version)
        .await
        .unwrap();
    f.passes(4).await;
    let team = f.team_after(&team).await;
    assert!(!f.reviewers_of(&team).await.is_empty());
}

#[tokio::test]
async fn a_project_budget_hold_stops_the_member_starts_of_its_team() {
    let f = fixture().await;
    let budget = f
        .budget("project", (Some(f.board.project()), None), "day", 0.40)
        .await;
    let (_, team, second) = f.team_one_builder_costing(10_000, 0.50).await;
    f.builder_done_costing(second, 0.0).await;
    f.passes(6).await;
    let team = f.team_after(&team).await;
    assert!(f.reviewers_of(&team).await.is_empty());
    assert!(
        f.channel_text(&f.record_by_id(team.ticket).await)
            .await
            .contains("waits for a budget hold")
    );
    f.budgets
        .release(budget.budget.record().id, budget.budget.record().version)
        .await
        .unwrap();
    f.passes(4).await;
    assert!(!f.reviewers_of(&team).await.is_empty());
}

#[tokio::test]
async fn a_restart_while_a_builder_vanished_counts_one_attempt_and_builds_again_once() {
    use nullradix_domain::TeamPartState;
    let mut f = fixture().await;
    let (key, team) = f.team_with_parts(&one_part()).await;
    let open = f.open_builders(&team).await;
    assert_eq!(open.len(), 1);
    f.restart();
    f.lose_run(open[0]).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    let part = f.parts_of(&team).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Building, 1));
    assert_eq!(f.builder_started_for(&team).await, 2);
    // further passes and another restart leave it alone
    f.restart();
    f.passes(3).await;
    assert_eq!(f.builder_started_for(&team).await, 2);
    assert_eq!(f.parts_of(&team).await[0].attempts, 1);
}

#[tokio::test]
async fn a_restart_after_the_merge_marks_the_part_merged_without_another_merge() {
    use nullradix_domain::TeamPartState;
    let mut f = fixture().await;
    let (key, team) = f.team_built(&one_part()).await;
    let part = f.parts_of(&team).await.remove(0);
    // the daemon died between the merge and the write
    f.git
        .contained
        .lock()
        .unwrap()
        .insert(part.tip.clone().unwrap());
    f.restart();
    f.passes(3).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(f.parts_of(&team).await[0].state, TeamPartState::Merged);
    assert!(f.part_merges().is_empty());
}

#[tokio::test]
async fn a_restart_before_the_check_report_runs_the_checks_again_under_the_same_run() {
    let mut f = fixture().await;
    f.checks_on(vec![check_step("cargo test", true)]).await;
    let (_, team) = f.team_checking().await;
    let first = f.dispatcher.pass.run().await;
    assert!(first.errors.is_empty(), "{first:?}");
    f.dispatcher.starter.wait_idle().await;
    let anchor = f.store.rounds(team.id).await.unwrap()[0]
        .anchor_run
        .unwrap();
    f.machine.checks.lock().unwrap().remove(&anchor);
    f.restart();
    f.passes(1).await;
    f.dispatcher.starter.wait_idle().await;
    assert_eq!(f.checks.runs.lock().unwrap().len(), 2);
    assert_eq!(
        f.store.rounds(team.id).await.unwrap()[0].anchor_run,
        Some(anchor)
    );
}

#[tokio::test]
async fn a_restart_with_reviews_in_flight_starts_each_lost_reviewer_once() {
    let mut f = fixture().await;
    let (_, team) = f.team_reviewing().await;
    let seats = f.reviewers_of(&team).await;
    f.restart();
    for seat in &seats {
        f.lose_run(seat.run).await;
    }
    f.passes(3).await;
    let team = f.team_after(&team).await;
    assert_eq!(f.reviewers_of(&team).await.len(), 4);
    f.restart();
    f.passes(3).await;
    assert_eq!(f.reviewers_of(&team).await.len(), 4);
}

#[tokio::test]
async fn the_real_minutes_of_a_team_ticket_are_the_wall_clock_of_its_team() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    f.templates.by_default.store(true, Ordering::SeqCst);
    let key = f.estimated_build("Do it.").await;
    let team = f.team_of(&key).await.unwrap();
    f.advance(7);
    let run = f.orchestrator_of(&team).await;
    f.team_channel()
        .report_split(run, None, &one_part())
        .await
        .unwrap();
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    f.advance(8);
    f.finish_builders(&team).await;
    for _ in 0..8 {
        if f.team_of(&key).await.unwrap().state == TeamState::Reviewing {
            break;
        }
        f.passes(1).await;
    }
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Reviewing);
    assert_eq!(f.reviewers_of(&team).await.len(), 2);
    // nothing is written while the team works
    assert_eq!(f.estimate_of(&key).await.unwrap().actual_minutes, None);
    f.advance(5);
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.passes(1).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Passed);
    // the member runs lasted no time on the fake clock: the minutes are the team's
    assert_eq!(f.estimate_of(&key).await.unwrap().actual_minutes, Some(20));
}

#[tokio::test]
async fn the_minutes_a_crash_cost_a_passed_team_are_written_by_the_next_pass() {
    use nullradix_domain::TeamState;
    let f = fixture().await;
    f.templates.by_default.store(true, Ordering::SeqCst);
    let key = f.estimated_build("Do it.").await;
    let team = f.team_of(&key).await.unwrap();
    f.advance(7);
    let run = f.orchestrator_of(&team).await;
    f.team_channel()
        .report_split(run, None, &one_part())
        .await
        .unwrap();
    f.end_run(&key, RunOutcome::Succeeded, Some(0), None).await;
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    f.advance(8);
    f.finish_builders(&team).await;
    for _ in 0..8 {
        if f.team_of(&key).await.unwrap().state == TeamState::Reviewing {
            break;
        }
        f.passes(1).await;
    }
    f.passes(2).await;
    let team = f.team_of(&key).await.unwrap();
    assert_eq!(team.state, TeamState::Reviewing);
    assert_eq!(f.reviewers_of(&team).await.len(), 2);
    // nothing is written while the team works
    assert_eq!(f.estimate_of(&key).await.unwrap().actual_minutes, None);
    f.advance(5);
    // the estimate cannot be read when the team passes, as in a crash after the write
    f.estimates.get_fails.store(true, Ordering::SeqCst);
    f.reviewers_pass(&team, &key).await;
    f.end_reviewers(&team).await;
    f.passes(1).await;
    assert_eq!(f.team_after(&team).await.state, TeamState::Passed);
    f.estimates.get_fails.store(false, Ordering::SeqCst);
    assert_eq!(f.estimate_of(&key).await.unwrap().actual_minutes, None);
    // the pass stopped before it finished the ticket: the recovery finds the team again
    let version = f.record(&key).await.version;
    let patch = TicketPatch {
        status: Some(String::from("in-progress")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, version, FORCE)
        .await
        .unwrap();
    let mut passed = f.team_after(&team).await;
    passed.finished_at = Some(f.clock.now());
    nullradix_app::teams::TeamRepository::update_team(f.store.as_ref(), &passed, f.clock.now())
        .await
        .unwrap();
    f.passes(2).await;
    // the member runs lasted no time on the fake clock: the minutes are the team's
    assert_eq!(f.estimate_of(&key).await.unwrap().actual_minutes, Some(20));
}

impl Fixture {
    /// A one-part team whose builder ended with `cost_usd` and whose merge conflicts.
    async fn conflicting_team_costing(
        &self,
        cents: i64,
        cost_usd: f64,
    ) -> (String, nullradix_app::teams::TeamRecord) {
        let (key, team) = self.team_with_parts(&one_part()).await;
        let team = self.set_team_budget(&team, cents).await;
        self.keep_branches(&team).await;
        let run = self.open_builders(&team).await.remove(0);
        self.builder_done_costing(run, cost_usd).await;
        for _ in 0..30 {
            self.git
                .merges
                .lock()
                .unwrap()
                .push_back(MergeOutcome::Conflict { files: Vec::new() });
        }
        (key, team)
    }
}

#[tokio::test]
async fn a_conflicting_part_at_the_team_budget_holds_the_team_once() {
    use nullradix_app::notifier::NoticeKind;
    use nullradix_domain::{TeamState, TicketStatus};
    let f = fixture().await;
    let (key, team) = f.conflicting_team_costing(100, 1.20).await;
    f.passes(6).await;
    let held = f.team_after(&team).await;
    assert_eq!(held.state, TeamState::Held);
    assert!(f.resolvers_of(&held).await.is_empty());
    assert_eq!(f.record(&key).await.status, TicketStatus::Blocked);
    assert_eq!(f.budget_notices(NoticeKind::BudgetReached).len(), 1);
    f.passes(3).await;
    assert_eq!(f.budget_notices(NoticeKind::BudgetReached).len(), 1);
}

#[tokio::test]
async fn a_conflict_under_a_global_hold_waits_once_and_is_resolved_after_the_lift() {
    let f = fixture().await;
    let budget = f.budget("all", (None, None), "day", 0.40).await;
    let (key, team) = f.conflicting_team_costing(10_000, 0.50).await;
    f.passes(6).await;
    let team = f.team_after(&team).await;
    assert!(f.resolvers_of(&team).await.is_empty());
    let waits = |text: String| text.matches("waits for a budget hold").count();
    assert_eq!(waits(f.channel_text(&key).await), 1);
    f.passes(3).await;
    assert_eq!(waits(f.channel_text(&key).await), 1);
    f.budgets
        .release(budget.budget.record().id, budget.budget.record().version)
        .await
        .unwrap();
    f.passes(4).await;
    assert!(!f.resolvers_of(&team).await.is_empty());
    assert!(f.channel_text(&key).await.contains("hold is lifted"));
}

#[tokio::test]
async fn a_plain_resume_of_a_held_team_keeps_the_attempts_of_its_parts() {
    use nullradix_app::teams::ResumeRequest;
    use nullradix_domain::TeamPartState;
    let f = fixture().await;
    let (key, team, second) = f.team_one_builder_costing(100, 1.20).await;
    f.builder_done_costing(second, 0.0).await;
    f.passes(6).await;
    let held = f.team_after(&team).await;
    // a part that used its attempts before the hold is no budget matter
    let part = f.parts_of(&held).await.remove(0);
    let failed = nullradix_app::teams::TeamPartRecord {
        state: TeamPartState::Failed,
        attempts: 2,
        ..part
    };
    nullradix_app::teams::TeamRepository::update_part(
        f.store.as_ref(),
        &failed,
        Timestamp::from_millis(START),
    )
    .await
    .unwrap()
    .unwrap();
    let more = ResumeRequest {
        budget_cents: Some(500),
        ..ResumeRequest::default()
    };
    f.dispatcher
        .service
        .teams()
        .resume_by_person(&key, held.version, &more)
        .await
        .unwrap();
    let part = f.parts_of(&held).await.remove(0);
    assert_eq!((part.state, part.attempts), (TeamPartState::Failed, 2));
}
