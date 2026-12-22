#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::Clock;
use nullradix_app::accounts::{AccountFolders, AccountPatch, AccountService};
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::budgets::{BudgetPorts, BudgetService};
use nullradix_app::commits::{CommitRequest, CommitsRead};
use nullradix_app::dispatch::accounts::{AccountLimits, AccountPauses, AccountPicker, PickerParts};
use nullradix_app::dispatch::drafts::{DraftParts, DraftState, TicketDrafts};
use nullradix_app::dispatch::local_time::UtcTime;
use nullradix_app::dispatch::state::DispatcherStateService;
use nullradix_app::dispatcher_config::DispatcherConfigService;
use nullradix_app::docs::{
    DocFiles, DocListing, DocRead, DocWrite, DocsService, SidecarRead, SidecarScan, SidecarWrite,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::repositories::RunnerService;
use nullradix_app::repositories::{BranchCreation, Located};
use nullradix_app::review::{BranchChanges, BranchFile, FilePatch, ReviewRequest};
use nullradix_app::runs::{
    OutputLine, OutputStream, RunEnv, RunProgress, RunReport, RunRepository, RunService, RunSpec,
    RunnerPort,
};
use nullradix_app::secrets::testing::memory_vault;
use nullradix_app::session_detail::{
    ChangeRequest, DiffRequest, FileDiff, SessionChanges, TranscriptChunk, TranscriptRead,
    TranscriptSource, TranscriptSummary,
};
use nullradix_app::tickets::{
    CardSnapshot, NewTicket, TicketFilter, TicketRead, TicketRepository, TicketScope,
    TicketService, TicketSnapshot, TicketView, TicketWrite, WriteOptions,
};
use nullradix_app::usage::{
    AccountStatus, AccountUsage, CodexAccounts, CodexCatalogRead, CodexLoginRead, CodexUsage,
    UsageWindow,
};
use nullradix_app::worktrees::{
    CreatedWorktree, EnsureWorktree, EnsuredWorktree, NewWorktree, RemoveWorktree, WorktreeRemoval,
};
use nullradix_app::{
    AppError, ChangeFeed, ChangeOp, ChangeSignal, Entity, ErrorKind, SystemClock, UuidV7Generator,
};
use nullradix_domain::doc::{DocSource, parse_source};
use nullradix_domain::doc_draft::DraftSource;
use nullradix_domain::ticket_draft::TicketDraft;
use nullradix_domain::{
    Account, AccountKind, AccountSlug, Actor, AgentKind, Board, CodexModel, ConfigDir, DispatchRun,
    DocPath, Id, Priority, Project, Run, RunEnd, RunKind, RunLabel, RunOutcome, RunProfile,
    RunStatus, RunTrigger, TicketKey, TicketStatus, Version,
};
use nullradix_store::Store;
use serde_json::json;
use sqlx::ConnectOptions;
use sqlx::sqlite::SqliteConnectOptions;
use tokio::sync::Notify;

/// What the test decides about one run.
#[derive(Default)]
struct Script {
    lines: Vec<OutputLine>,
    report: Option<RunReport>,
    alive: bool,
}

/// Runner whose processes the test ends by hand; the check of the next start can wait for a gate.
#[derive(Default)]
struct ScriptedRunner {
    scripts: Mutex<HashMap<Id<Run>, Script>>,
    specs: Mutex<Vec<RunSpec>>,
    cancels: Mutex<Vec<Id<Run>>>,
    /// The next check waits for this gate when set.
    hold: Mutex<Option<Arc<Notify>>>,
    entered: Notify,
}

impl ScriptedRunner {
    fn end(&self, id: Id<Run>, lines: Vec<OutputLine>, outcome: Option<RunOutcome>, error: &str) {
        let report = outcome.map(|outcome| RunReport {
            outcome,
            end: RunEnd {
                exit_code: Some(0),
                error: (!error.is_empty()).then(|| error.to_owned()),
            },
            claude: None,
        });
        self.scripts.lock().unwrap().insert(
            id,
            Script {
                lines,
                report,
                alive: false,
            },
        );
    }
}

#[async_trait]
impl RunnerPort for ScriptedRunner {
    async fn check(&self, _spec: &RunSpec) -> Result<(), AppError> {
        // the check comes before the run is recorded
        let gate = self.hold.lock().unwrap().take();
        if let Some(gate) = gate {
            self.entered.notify_one();
            gate.notified().await;
        }
        Ok(())
    }

    async fn start(&self, run: Id<Run>, spec: &RunSpec) -> Result<u32, AppError> {
        self.specs.lock().unwrap().push(spec.clone());
        self.scripts.lock().unwrap().insert(
            run,
            Script {
                alive: true,
                ..Script::default()
            },
        );
        Ok(4242)
    }

    async fn cancel(&self, run: Id<Run>) -> Result<(), AppError> {
        self.cancels.lock().unwrap().push(run);
        Ok(())
    }

    async fn progress(
        &self,
        run: Id<Run>,
        after: i64,
        limit: u32,
    ) -> Result<RunProgress, AppError> {
        let scripts = self.scripts.lock().unwrap();
        let script = scripts.get(&run).unwrap();
        let lines = script
            .lines
            .iter()
            .filter(|line| line.seq > after)
            .take(limit as usize)
            .cloned()
            .collect();
        Ok(RunProgress {
            lines,
            more: false,
            report: script.report.clone(),
            alive: script.alive,
        })
    }

    async fn locate(&self, path: &str) -> Result<Located, AppError> {
        common::FolderRunner.locate(path).await
    }

    async fn create_worktree(&self, request: &NewWorktree) -> Result<CreatedWorktree, AppError> {
        common::FolderRunner.create_worktree(request).await
    }

    async fn folders_exist(&self, paths: &[String]) -> Result<Vec<bool>, AppError> {
        common::FolderRunner.folders_exist(paths).await
    }

    async fn ensure_worktree(&self, request: &EnsureWorktree) -> Result<EnsuredWorktree, AppError> {
        common::FolderRunner.ensure_worktree(request).await
    }

    async fn remove_worktree(&self, request: &RemoveWorktree) -> Result<WorktreeRemoval, AppError> {
        common::FolderRunner.remove_worktree(request).await
    }

    async fn read_transcript(
        &self,
        request: &TranscriptRead,
    ) -> Result<Option<TranscriptChunk>, AppError> {
        common::FolderRunner.read_transcript(request).await
    }

    async fn transcript_facts(
        &self,
        source: &TranscriptSource,
    ) -> Result<Option<TranscriptSummary>, AppError> {
        common::FolderRunner.transcript_facts(source).await
    }

    async fn session_changes(&self, request: &ChangeRequest) -> Result<SessionChanges, AppError> {
        common::FolderRunner.session_changes(request).await
    }

    async fn session_diff(&self, request: &DiffRequest) -> Result<FileDiff, AppError> {
        common::FolderRunner.session_diff(request).await
    }

    async fn review_changes(&self, request: &ReviewRequest) -> Result<BranchChanges, AppError> {
        common::FolderRunner.review_changes(request).await
    }

    async fn review_patch(
        &self,
        request: &ReviewRequest,
        path: &str,
    ) -> Result<FilePatch, AppError> {
        common::FolderRunner.review_patch(request, path).await
    }

    async fn review_file(
        &self,
        root: &str,
        branch: &str,
        path: &str,
    ) -> Result<BranchFile, AppError> {
        common::FolderRunner.review_file(root, branch, path).await
    }

    async fn branch_commits(&self, request: &CommitRequest) -> Result<CommitsRead, AppError> {
        common::FolderRunner.branch_commits(request).await
    }

    async fn branches(&self, root: &str) -> Result<Vec<String>, AppError> {
        common::FolderRunner.branches(root).await
    }

    async fn create_branch(&self, root: &str, name: &str) -> Result<BranchCreation, AppError> {
        common::FolderRunner.create_branch(root, name).await
    }
}

struct NoFolders;

#[async_trait]
impl AccountFolders for NoFolders {
    fn root(&self) -> String {
        String::from("/accounts")
    }

    async fn create(&self, slug: &AccountSlug) -> Result<ConfigDir, AppError> {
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

    fn slug_key(&self, slug: &AccountSlug) -> String {
        format!("/accounts/{}", slug.as_str())
    }

    fn owns(&self, _dir: &ConfigDir) -> bool {
        true
    }

    async fn remove(&self, _dir: &ConfigDir) -> Result<(), AppError> {
        Ok(())
    }
}

/// Every account has room.
struct OpenLimits;

#[async_trait]
impl AccountLimits for OpenLimits {
    async fn status(&self, accounts: &[Account], _fresh: bool) -> Vec<AccountStatus> {
        let window = Some(UsageWindow {
            percent: 10,
            resets_at: None,
        });
        accounts
            .iter()
            .map(|account| AccountStatus {
                account: account.id(),
                logged_in: true,
                email: None,
                folder: String::new(),
                usage: AccountUsage {
                    reason: None,
                    plan: None,
                    five_hour: window,
                    seven_day: window,
                    fetched_at: None,
                },
            })
            .collect()
    }

    async fn logged_in(&self, accounts: &[Account]) -> HashMap<Id<Account>, bool> {
        accounts
            .iter()
            .map(|account| (account.id(), true))
            .collect()
    }
}

struct Fixture {
    runner: Arc<ScriptedRunner>,
    store: Arc<Store>,
    signal: ChangeSignal,
    runs: Arc<RunService>,
    config: Arc<DispatcherConfigService>,
    accounts: Arc<AccountService>,
    boards: Arc<BoardService>,
    runners: Arc<RunnerService>,
    tickets: Arc<TicketService>,
    person: Actor,
    drafts: Arc<TicketDrafts>,
    folder: PathBuf,
    project: Id<Project>,
    board: Board,
    other: Board,
}

fn run_service(
    store: &Arc<Store>,
    runner: &Arc<ScriptedRunner>,
    signal: &ChangeSignal,
) -> Arc<RunService> {
    RunService::new(
        store.clone(),
        runner.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
        Duration::from_millis(20),
    )
}

fn picker(
    store: &Arc<Store>,
    accounts: &Arc<AccountService>,
    runs: &Arc<RunService>,
    signal: &ChangeSignal,
) -> Arc<AccountPicker> {
    let clock = Arc::new(SystemClock);
    let state = Arc::new(DispatcherStateService::new(
        store.clone(),
        clock.clone(),
        signal.clone(),
    ));
    let pauses = Arc::new(AccountPauses::new(
        store.clone(),
        accounts.clone(),
        state,
        clock.clone(),
        signal.clone(),
    ));
    Arc::new(AccountPicker::new(PickerParts {
        accounts: accounts.clone(),
        limits: Arc::new(OpenLimits),
        pauses,
        samples: store.clone(),
        runs: runs.clone(),
        budgets: Arc::new(BudgetService::new(
            BudgetPorts {
                repository: store.clone(),
                spend: store.clone(),
                projects: store.clone(),
                accounts: store.clone(),
                local: Arc::new(UtcTime),
            },
            clock.clone(),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )),
        clock,
        ids: Arc::new(UuidV7Generator),
    }))
}

fn ticket_service(
    repository: Arc<dyn TicketRepository>,
    store: &Arc<Store>,
    signal: &ChangeSignal,
) -> Arc<TicketService> {
    Arc::new(TicketService::new(
        repository,
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ))
}

/// Only the home of the account `Codex` has a model, which lists `max`.
struct MaxModels;

#[async_trait]
impl CodexAccounts for MaxModels {
    async fn login(&self, _dir: Option<&ConfigDir>) -> CodexLoginRead {
        CodexLoginRead::Missing
    }

    async fn limits(&self, _dir: Option<&ConfigDir>) -> Option<CodexUsage> {
        None
    }

    fn folder(&self, _dir: Option<&ConfigDir>) -> String {
        String::new()
    }

    async fn ensure_rules(&self, _dir: Option<&ConfigDir>, _content: &str) -> Result<(), String> {
        Ok(())
    }

    async fn models(&self, dir: Option<&ConfigDir>) -> Option<CodexCatalogRead> {
        if dir.map(ConfigDir::as_str) != Some("/accounts/codex") {
            return None;
        }
        Some(CodexCatalogRead {
            models: vec![CodexModel {
                slug: String::from("gpt-deep"),
                name: String::from("Deep"),
                efforts: vec![String::from("max")],
                default_effort: None,
                listed: true,
            }],
            fetched_at: None,
        })
    }
}

fn drafts_over(
    store: &Arc<Store>,
    config: &Arc<DispatcherConfigService>,
    accounts: &Arc<AccountService>,
    runs: &Arc<RunService>,
    tickets: &Arc<TicketService>,
    signal: &ChangeSignal,
    folder: &std::path::Path,
) -> Arc<TicketDrafts> {
    TicketDrafts::new(DraftParts {
        runs: runs.clone(),
        config: config.clone(),
        accounts: accounts.clone(),
        picker: picker(store, accounts, runs, signal),
        codex: None,
        boards: store.clone(),
        projects: store.clone(),
        tickets: tickets.clone(),
        signal: signal.clone(),
        memory_plugin: String::from("nullradix"),
        folder: folder.to_path_buf(),
    })
}

async fn fixture() -> Fixture {
    fixture_over(Arc::new(Store::in_memory().await.unwrap())).await
}

async fn fixture_over(store: Arc<Store>) -> Fixture {
    let signal = ChangeSignal::new();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let runner = Arc::new(ScriptedRunner::default());
    let runners = common::runners(&store, &signal).await;
    let person = local_person(store.as_ref(), "anna", ids.as_ref(), clock.as_ref())
        .await
        .unwrap();
    let projects = ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone());
    let boards = Arc::new(BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        runners.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let project = projects.create("ARC", "Arches").await.unwrap();
    let board = boards
        .create(project.id(), "Main", &person)
        .await
        .unwrap()
        .board;
    let other = boards
        .create(project.id(), "Other", &person)
        .await
        .unwrap()
        .board;
    let config = Arc::new(DispatcherConfigService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let accounts = Arc::new(AccountService::new(
        store.clone(),
        memory_vault(store.clone()),
        Arc::new(NoFolders),
        clock,
        ids,
        signal.clone(),
    ));
    let runs = run_service(&store, &runner, &signal);
    let folder = std::env::temp_dir().join("nullradix-ticket-drafts-test");
    let tickets = ticket_service(store.clone(), &store, &signal);
    let drafts = drafts_over(
        &store, &config, &accounts, &runs, &tickets, &signal, &folder,
    );
    Fixture {
        runner,
        store,
        signal,
        runs,
        config,
        accounts,
        boards,
        runners,
        tickets,
        person,
        drafts,
        folder,
        project: project.id(),
        board,
        other,
    }
}

impl Fixture {
    /// The default account is off and one account with its own folder is the only choice.
    async fn work_account(&self) -> Account {
        let default = self.accounts.find("default").await.unwrap();
        let patch = AccountPatch {
            enabled: Some(false),
            ..AccountPatch::default()
        };
        self.accounts
            .update(default.id(), patch, default.version())
            .await
            .unwrap();
        self.accounts
            .create("Work", Some("/accounts/work"), None)
            .await
            .unwrap()
    }

    async fn start(
        &self,
        text: &str,
    ) -> Result<nullradix_app::dispatch::drafts::TicketDraftView, AppError> {
        self.drafts.start(self.project, self.board.id(), text).await
    }

    fn last_spec(&self) -> RunSpec {
        self.runner.specs.lock().unwrap().last().cloned().unwrap()
    }

    /// Ends the run as the supervisor would and waits until the daemon settled it.
    async fn finish(
        &self,
        run: Id<Run>,
        lines: Vec<OutputLine>,
        outcome: Option<RunOutcome>,
    ) -> Run {
        self.runner.end(run, lines, outcome, "");
        wait_until_finished(&self.runs, run).await
    }
}

fn line(seq: i64, stream: OutputStream, text: &str, continues: bool) -> OutputLine {
    OutputLine {
        seq,
        stream,
        text: text.to_owned(),
        continues,
        at: None,
    }
}

fn stdout(seq: i64, text: &str) -> OutputLine {
    line(seq, OutputStream::Stdout, text, false)
}

fn init() -> String {
    json!({"type":"system","subtype":"init","model":"fake-opus","session_id":"s1"}).to_string()
}

fn success(answer: &str) -> String {
    json!({"type":"result","subtype":"success","is_error":false,"result":answer}).to_string()
}

/// The output of a run answering `answer`.
fn answered(answer: &str) -> Vec<OutputLine> {
    vec![stdout(1, &init()), stdout(2, &success(answer))]
}

async fn wait_until_finished(runs: &RunService, id: Id<Run>) -> Run {
    for _ in 0..300 {
        let run = runs.get(id).await.unwrap();
        if !run.status().is_active() {
            return run;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("run did not finish");
}

fn code(error: &AppError) -> (ErrorKind, &'static str) {
    (error.kind(), error.code())
}

#[tokio::test]
async fn a_start_writes_a_plain_run_with_the_draft_call() {
    let fx = fixture().await;
    fx.work_account().await;
    let text = "  Build a login.\n>>> not the end <<<  ";
    let view = fx.start(text).await.unwrap();
    assert_eq!(view.state, DraftState::Running);
    assert_eq!((view.project, view.board), (fx.project, fx.board.id()));
    assert!(view.drafts.is_empty() && view.dropped.is_empty() && view.failure.is_none());

    let run = fx.runs.get(view.run).await.unwrap();
    assert_eq!(run.status(), RunStatus::Running);
    assert!(run.dispatch().is_none(), "a plain run has no dispatch row");
    assert_eq!(
        run.label().as_str(),
        format!("ticket-draft {}", fx.board.id())
    );
    let spec = fx.last_spec();
    assert_eq!(spec.agent, Some(AgentKind::Claude));
    assert_eq!(spec.cwd, fx.folder);
    assert_eq!(spec.timeout, Some(Duration::from_mins(5)));
    assert_eq!(spec.args[0], "-p");
    let args = spec.args.join(" ");
    assert!(
        args.contains("--max-turns 1") && args.contains("--strict-mcp-config"),
        "{args}"
    );
    let tools = spec.args.iter().position(|arg| arg == "--tools").unwrap();
    assert_eq!(spec.args[tools + 1], "", "no built-in tool");
    assert!(!spec.args.contains(&String::from("--allowedTools")));
    assert_eq!(spec.env.set["CLAUDE_CONFIG_DIR"], "/accounts/work");
    assert_eq!(spec.env.set["NULLRADIX_RUN"], view.run.to_string());
    assert!(spec.env.remove.contains(&String::from("NULLRADIX_TICKET")));
    let prompt = spec.stdin.unwrap();
    assert!(
        prompt.starts_with(
            "You turn a rough description into tickets for the board \"Main\" of project ARC."
        ),
        "{prompt}"
    );
    let marker = marker_of(&prompt);
    assert!(
        prompt.contains(&format!(
            "<<<{marker}\nBuild a login.\n>>> not the end <<<\n{marker}>>>"
        )),
        "{prompt}"
    );
}

/// The marker a prompt names in its rules: the text after `between <<<` up to the next space.
fn marker_of(prompt: &str) -> String {
    let rest = prompt.split("between <<<").nth(1).unwrap();
    let marker = rest.split(' ').next().unwrap();
    assert_eq!(marker.len(), 32, "{marker}");
    assert!(
        marker.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{marker}"
    );
    marker.to_owned()
}

#[tokio::test]
async fn a_second_start_on_a_board_waits_for_the_first_but_another_board_goes() {
    let fx = fixture().await;
    let first = fx.start("one").await.unwrap();
    let error = fx.start("two").await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "ticket-draft-running"));
    let other = fx
        .drafts
        .start(fx.project, fx.other.id(), "three")
        .await
        .unwrap();
    assert_ne!(other.run, first.run);
    // a finished draft frees the board
    fx.finish(first.run, answered("[]"), Some(RunOutcome::Succeeded))
        .await;
    fx.start("four").await.unwrap();
}

#[tokio::test]
async fn two_starts_interleaving_on_one_board_start_one_run() {
    let fx = fixture().await;
    let gate = Arc::new(Notify::new());
    *fx.runner.hold.lock().unwrap() = Some(gate.clone());
    let drafts = fx.drafts.clone();
    let (project, board) = (fx.project, fx.board.id());
    let first = tokio::spawn(async move { drafts.start(project, board, "one").await });
    fx.runner.entered.notified().await;
    let error = fx.start("two").await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "ticket-draft-running"));
    gate.notify_one();
    first.await.unwrap().unwrap();
    assert_eq!(fx.runner.specs.lock().unwrap().len(), 1);
    let again = fx.start("three").await.unwrap_err();
    assert_eq!(code(&again), (ErrorKind::Conflict, "ticket-draft-running"));
}

#[tokio::test]
async fn no_free_account_is_a_conflict_and_leaves_no_run() {
    let fx = fixture().await;
    let default = fx.accounts.find("default").await.unwrap();
    let patch = AccountPatch {
        enabled: Some(false),
        ..AccountPatch::default()
    };
    fx.accounts
        .update(default.id(), patch, default.version())
        .await
        .unwrap();
    let error = fx.start("one").await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "dispatch-no-account"));
    assert_eq!(fx.runs.list(10).await.unwrap(), Vec::new());
    assert!(fx.runner.specs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn text_board_and_project_are_checked() {
    let fx = fixture().await;
    let too_long = "x".repeat(32_769);
    for text in ["", " \n\t ", too_long.as_str()] {
        let error = fx.start(text).await.unwrap_err();
        assert_eq!(
            code(&error),
            (ErrorKind::Invalid, "ticket-draft-text-invalid")
        );
        assert_eq!(error.fields().len(), 1);
        assert_eq!(error.fields()[0].field, "text");
    }
    assert_eq!(fx.runs.list(10).await.unwrap(), Vec::new());
    fx.start(&"x".repeat(32_768)).await.unwrap();

    let missing = Id::from_uuid(uuid::Uuid::now_v7());
    let error = fx
        .drafts
        .start(fx.project, missing, "text")
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::NotFound, "board-not-found"));
    let error = fx
        .drafts
        .start(missing_project(), fx.other.id(), "text")
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::NotFound, "project-not-found"));
}

fn missing_project() -> Id<Project> {
    Id::from_uuid(uuid::Uuid::now_v7())
}

#[tokio::test]
async fn a_board_of_another_project_is_not_found() {
    let fx = fixture().await;
    let projects = ProjectService::new(
        fx.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        fx.signal.clone(),
    );
    let elsewhere = projects.create("ELS", "Elsewhere").await.unwrap();
    let error = fx
        .drafts
        .start(elsewhere.id(), fx.board.id(), "text")
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::NotFound, "board-not-found"));
}

#[tokio::test]
async fn read_maps_every_run_status() {
    let fx = fixture().await;
    let cases = [
        (None, DraftState::Running, None),
        (Some(RunOutcome::Cancelled), DraftState::Cancelled, None),
        (
            Some(RunOutcome::Failed),
            DraftState::Failed,
            Some("ticket-draft-run-failed"),
        ),
        (
            Some(RunOutcome::TimedOut),
            DraftState::Failed,
            Some("ticket-draft-run-failed"),
        ),
    ];
    for (outcome, state, failure) in cases {
        let view = fx.start("text").await.unwrap();
        if let Some(outcome) = outcome {
            fx.finish(view.run, Vec::new(), Some(outcome)).await;
        }
        let read = fx.drafts.read(view.run).await.unwrap();
        assert_eq!(read.state, state, "{outcome:?}");
        assert_eq!(read.failure.as_ref().map(|failure| failure.code), failure);
        assert_eq!(read.drafts, Vec::new());
        if outcome.is_none() {
            fx.finish(view.run, Vec::new(), Some(RunOutcome::Cancelled))
                .await;
        }
    }
    // a run the supervisor lost has no report
    let view = fx.start("text").await.unwrap();
    let lost = fx.finish(view.run, Vec::new(), None).await;
    assert_eq!(lost.status(), RunStatus::Lost);
    let read = fx.drafts.read(view.run).await.unwrap();
    assert_eq!(read.state, DraftState::Failed);
    assert_eq!(read.failure.unwrap().code, "ticket-draft-run-failed");
    // a run still starting reads as running; the lost run above no longer holds the board
    let id = fx.runs.next_id();
    let label = RunLabel::parse(&format!("ticket-draft {}", fx.board.id())).unwrap();
    let starting = Run::new(id, label, SystemClock.now());
    assert_eq!(starting.status(), RunStatus::Starting);
    fx.store.insert(&starting).await.unwrap();
    let read = fx.drafts.read(id).await.unwrap();
    assert_eq!(read.state, DraftState::Running);
    assert!(read.failure.is_none());
}

#[tokio::test]
async fn a_failed_run_says_why() {
    let fx = fixture().await;
    let view = fx.start("text").await.unwrap();
    fx.runner.end(
        view.run,
        Vec::new(),
        Some(RunOutcome::Failed),
        "claude crashed",
    );
    wait_until_finished(&fx.runs, view.run).await;
    let failure = fx.drafts.read(view.run).await.unwrap().failure.unwrap();
    assert_eq!(failure.message, "claude crashed");
}

fn three_drafts() -> String {
    json!([
        {"title": "Add the login form", "description": "Why", "acceptance": "- works", "steps": ["Form"], "labels": ["ui"]},
        {"title": "Check the password", "dependsOn": [1]},
        {"title": "Lock the account", "dependsOn": [0]},
        {"description": "no title"}
    ])
    .to_string()
}

#[tokio::test]
async fn a_succeeded_run_gives_its_drafts_and_what_was_left_out_without_writing() {
    let fx = fixture().await;
    let view = fx.start("text").await.unwrap();
    let answer = format!("Here you are:\n{}\nDone.", three_drafts());
    let run = fx
        .finish(view.run, answered(&answer), Some(RunOutcome::Succeeded))
        .await;
    let read = fx.drafts.read(view.run).await.unwrap();
    assert_eq!(read.state, DraftState::Ready);
    assert!(read.failure.is_none());
    let titles: Vec<&str> = read
        .drafts
        .iter()
        .map(|draft| draft.title.as_str())
        .collect();
    assert_eq!(
        titles,
        [
            "Add the login form",
            "Check the password",
            "Lock the account"
        ]
    );
    assert_eq!(read.drafts[0].labels, ["ui"]);
    assert_eq!(read.drafts[2].depends_on, [0]);
    assert!(
        read.drafts[1].depends_on.is_empty(),
        "the self dependency is gone"
    );
    let reasons: Vec<(usize, &str)> = read
        .dropped
        .iter()
        .map(|dropped| (dropped.index, dropped.reason.as_str()))
        .collect();
    assert!(reasons.iter().any(|(index, _)| *index == 3), "{reasons:?}");
    assert!(reasons.iter().any(|(index, _)| *index == 1), "{reasons:?}");
    // reading again changes nothing
    let again = fx.runs.get(view.run).await.unwrap();
    assert_eq!(again.version(), run.version());
    assert_eq!(fx.drafts.read(view.run).await.unwrap(), read);
}

#[tokio::test]
async fn an_answer_that_is_no_usable_result_fails_the_draft() {
    let fx = fixture().await;
    let error_result =
        json!({"type":"result","subtype":"error_max_turns","is_error":true,"result":"[]"})
            .to_string();
    let flagged =
        json!({"type":"result","subtype":"success","is_error":true,"result":"[]"}).to_string();
    let after_success = vec![
        stdout(1, &success(&three_drafts())),
        stdout(2, &error_result),
    ];
    let cases: Vec<(&str, Vec<OutputLine>)> = vec![
        (
            "an error result",
            vec![stdout(1, &init()), stdout(2, &error_result)],
        ),
        (
            "a flagged error",
            vec![stdout(1, &init()), stdout(2, &flagged)],
        ),
        ("the last result wins", after_success),
        ("no result", vec![stdout(1, &init())]),
        ("no output", Vec::new()),
        ("prose only", answered("I cannot do that.")),
        (
            "a stderr result",
            vec![line(
                1,
                OutputStream::Stderr,
                &success(&three_drafts()),
                false,
            )],
        ),
        (
            "a result without text",
            vec![stdout(1, r#"{"type":"result","subtype":"success"}"#)],
        ),
    ];
    for (name, lines) in cases {
        let view = fx.start("text").await.unwrap();
        fx.finish(view.run, lines, Some(RunOutcome::Succeeded))
            .await;
        let read = fx.drafts.read(view.run).await.unwrap();
        assert_eq!(read.state, DraftState::Failed, "{name}");
        assert_eq!(
            read.failure.unwrap().code,
            "ticket-draft-answer-invalid",
            "{name}"
        );
        assert!(read.drafts.is_empty(), "{name}");
    }
}

#[tokio::test]
async fn a_result_line_cut_into_pieces_is_joined() {
    let fx = fixture().await;
    let view = fx.start("text").await.unwrap();
    let result = success(&three_drafts());
    let (head, rest) = result.split_at(40);
    let (middle, tail) = rest.split_at(30);
    let lines = vec![
        stdout(1, &init()),
        line(2, OutputStream::Stdout, head, true),
        line(3, OutputStream::Stderr, "warning", false),
        line(4, OutputStream::Stdout, middle, true),
        line(5, OutputStream::Stdout, tail, false),
    ];
    fx.finish(view.run, lines, Some(RunOutcome::Succeeded))
        .await;
    let read = fx.drafts.read(view.run).await.unwrap();
    assert_eq!(read.state, DraftState::Ready);
    assert_eq!(read.drafts.len(), 3);
}

#[tokio::test]
async fn the_output_is_read_page_after_page_and_bounded() {
    let fx = fixture().await;
    let view = fx.start("text").await.unwrap();
    // more lines than one page holds
    let mut lines: Vec<OutputLine> = (1..=2500)
        .map(|seq| stdout(seq, r#"{"type":"assistant"}"#))
        .collect();
    lines.push(stdout(2501, &success(&three_drafts())));
    fx.finish(view.run, lines, Some(RunOutcome::Succeeded))
        .await;
    let read = fx.drafts.read(view.run).await.unwrap();
    assert_eq!(read.state, DraftState::Ready);

    // a lot of output in all does not matter while the result is whole
    let view = fx
        .drafts
        .start(fx.project, fx.other.id(), "text")
        .await
        .unwrap();
    let filler = "x".repeat(1024 * 1024);
    let mut lines: Vec<OutputLine> = (1..=9).map(|seq| stdout(seq, &filler)).collect();
    lines.push(stdout(10, &success(&three_drafts())));
    fx.finish(view.run, lines, Some(RunOutcome::Succeeded))
        .await;
    let read = fx.drafts.read(view.run).await.unwrap();
    assert_eq!(read.state, DraftState::Ready);

    // a line over one MiB before a whole result does not fail the run
    let view = fx.start("text").await.unwrap();
    let huge = "y".repeat(1024 * 1024 + 1);
    let (head, tail) = huge.split_at(huge.len() / 2);
    let pieces = vec![
        line(1, OutputStream::Stdout, head, true),
        line(2, OutputStream::Stdout, tail, false),
        stdout(3, &success(&three_drafts())),
    ];
    fx.finish(view.run, pieces, Some(RunOutcome::Succeeded))
        .await;
    let read = fx.drafts.read(view.run).await.unwrap();
    assert_eq!(read.state, DraftState::Ready);

    // a result line over one MiB is dropped and says so
    let view = fx.start("text").await.unwrap();
    let fat = success(&format!("[{}]", " ".repeat(1024 * 1024 + 1)));
    let (head, tail) = fat.split_at(fat.len() / 2);
    let pieces = vec![
        line(1, OutputStream::Stdout, head, true),
        line(2, OutputStream::Stdout, tail, false),
    ];
    fx.finish(view.run, pieces, Some(RunOutcome::Succeeded))
        .await;
    let read = fx.drafts.read(view.run).await.unwrap();
    assert_eq!(read.state, DraftState::Failed);
    assert!(read.failure.unwrap().message.contains("too large"));
}

#[tokio::test]
async fn an_answer_over_the_cap_fails_the_draft() {
    let fx = fixture().await;
    let view = fx.start("text").await.unwrap();
    let answer = format!("[{}]", " ".repeat(256 * 1024));
    fx.finish(view.run, answered(&answer), Some(RunOutcome::Succeeded))
        .await;
    let read = fx.drafts.read(view.run).await.unwrap();
    assert_eq!(read.state, DraftState::Failed);
    assert_eq!(read.failure.unwrap().code, "ticket-draft-answer-invalid");
}

#[tokio::test]
async fn runs_that_are_no_drafts_are_not_found() {
    let fx = fixture().await;
    let unknown = Id::from_uuid(uuid::Uuid::now_v7());
    for run in [unknown] {
        let error = fx.drafts.read(run).await.unwrap_err();
        assert_eq!(
            code(&error),
            (ErrorKind::NotFound, "ticket-draft-not-found")
        );
        let error = fx.drafts.cancel(run).await.unwrap_err();
        assert_eq!(
            code(&error),
            (ErrorKind::NotFound, "ticket-draft-not-found")
        );
    }
    let spec = RunSpec {
        program: String::from("echo"),
        args: Vec::new(),
        cwd: std::env::temp_dir(),
        timeout: None,
        env: RunEnv::default(),
        stdin: None,
        agent: None,
    };
    let plain = fx.runs.start("echo", &spec).await.unwrap();
    // the label of a draft on a run of the dispatcher is not enough
    let dispatch = DispatchRun {
        kind: RunKind::Plan,
        trigger: RunTrigger::Manual,
        subject_key: None,
        profile: RunProfile {
            id: None,
            name: String::from("medium"),
            agent: AgentKind::Claude,
            fallback_from: None,
            model: None,
            effort: None,
            max_turns: 1,
            timeout_minutes: 1,
        },
        account: None,
        config_hash: {
            fx.config.sync_hash().await.unwrap();
            fx.config.get().await.unwrap().hash
        },
        agent: None,
        cwd: String::from("/"),
        args: Vec::new(),
        prompt: String::from("prompt"),
    };
    let label = format!("ticket-draft {}", fx.board.id());
    let planned = fx
        .runs
        .start_planned(fx.runs.next_id(), &label, &spec, Some(dispatch))
        .await
        .unwrap();
    // the label of a draft is kept for the draft service
    let started = fx.runner.specs.lock().unwrap().len();
    let padded = format!(" \t{label}");
    for reserved in [
        label.as_str(),
        padded.as_str(),
        "ticket-draft nope",
        "ticket-draft ",
    ] {
        let error = fx.runs.start(reserved, &spec).await.unwrap_err();
        assert_eq!(code(&error), (ErrorKind::Invalid, "run-label-reserved"));
    }
    assert_eq!(fx.runner.specs.lock().unwrap().len(), started);
    let other_label = fx.runs.start("ticket-drafts", &spec).await.unwrap();
    for run in [plain.id(), planned.id(), other_label.id()] {
        let error = fx.drafts.read(run).await.unwrap_err();
        assert_eq!(
            code(&error),
            (ErrorKind::NotFound, "ticket-draft-not-found")
        );
        let error = fx.drafts.cancel(run).await.unwrap_err();
        assert_eq!(
            code(&error),
            (ErrorKind::NotFound, "ticket-draft-not-found")
        );
    }
    assert!(fx.runner.cancels.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_codex_draft_keeps_max_for_a_model_that_lists_it() {
    let fx = fixture().await;
    let drafts = TicketDrafts::new(DraftParts {
        runs: fx.runs.clone(),
        config: fx.config.clone(),
        accounts: fx.accounts.clone(),
        picker: picker(&fx.store, &fx.accounts, &fx.runs, &fx.signal),
        codex: Some(Arc::new(MaxModels)),
        boards: fx.store.clone(),
        projects: fx.store.clone(),
        tickets: fx.tickets.clone(),
        signal: fx.signal.clone(),
        memory_plugin: String::from("nullradix"),
        folder: fx.folder.clone(),
    });
    let view = fx.config.get().await.unwrap();
    let mut config = view.config;
    let name = config.default_profile.clone();
    for profile in &mut config.profiles {
        if profile.name == name {
            profile.agent = AgentKind::Codex;
            profile.model = Some(String::from("gpt-deep"));
            profile.effort = Some(String::from("max"));
        }
    }
    fx.config.update(config, view.version, None).await.unwrap();
    fx.accounts
        .create_of_kind("Codex", None, AccountKind::Codex, None)
        .await
        .unwrap();

    drafts
        .start(fx.project, fx.board.id(), "Build a login.")
        .await
        .unwrap();

    let spec = fx.last_spec();
    assert_eq!(spec.agent, Some(AgentKind::Codex));
    let effort = String::from("model_reasoning_effort='max'");
    assert!(spec.args.contains(&effort), "{:?}", spec.args);
}

#[tokio::test]
async fn a_cancel_stops_a_running_draft_and_a_finished_one_is_a_conflict() {
    let fx = fixture().await;
    let view = fx.start("text").await.unwrap();
    fx.drafts.cancel(view.run).await.unwrap();
    assert_eq!(*fx.runner.cancels.lock().unwrap(), [view.run]);
    fx.finish(view.run, Vec::new(), Some(RunOutcome::Cancelled))
        .await;
    assert_eq!(
        fx.drafts.read(view.run).await.unwrap().state,
        DraftState::Cancelled
    );
    let error = fx.drafts.cancel(view.run).await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "run-finished"));
    assert_eq!(fx.runner.cancels.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_running_draft_of_a_deleted_board_can_still_be_cancelled() {
    let fx = fixture().await;
    let view = fx.start("text").await.unwrap();
    fx.boards
        .delete(
            fx.project,
            fx.board.id(),
            fx.board.version(),
            true,
            &fx.person,
            false,
        )
        .await
        .unwrap();
    let error = fx.drafts.read(view.run).await.unwrap_err();
    assert_eq!(
        code(&error),
        (ErrorKind::NotFound, "ticket-draft-not-found")
    );
    fx.drafts.cancel(view.run).await.unwrap();
    assert_eq!(fx.runner.cancels.lock().unwrap().as_slice(), [view.run]);
}

#[tokio::test]
async fn a_draft_of_a_deleted_board_is_gone() {
    let fx = fixture().await;
    let view = fx.start("text").await.unwrap();
    fx.finish(
        view.run,
        answered(&three_drafts()),
        Some(RunOutcome::Succeeded),
    )
    .await;
    assert_eq!(
        fx.drafts.read(view.run).await.unwrap().state,
        DraftState::Ready
    );
    fx.boards
        .delete(
            fx.project,
            fx.board.id(),
            fx.board.version(),
            true,
            &fx.person,
            false,
        )
        .await
        .unwrap();
    let error = fx.drafts.read(view.run).await.unwrap_err();
    assert_eq!(
        code(&error),
        (ErrorKind::NotFound, "ticket-draft-not-found")
    );
    let error = fx.drafts.cancel(view.run).await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "run-finished"));
}

#[tokio::test]
async fn a_draft_survives_a_restart_of_the_daemon() {
    let fx = fixture().await;
    let view = fx.start("text").await.unwrap();
    // a new daemon: new services over the same store and the same processes
    let runs = run_service(&fx.store, &fx.runner, &fx.signal);
    let drafts = drafts_over(
        &fx.store,
        &fx.config,
        &fx.accounts,
        &runs,
        &fx.tickets,
        &fx.signal,
        &fx.folder,
    );
    assert_eq!(
        drafts.read(view.run).await.unwrap().state,
        DraftState::Running
    );
    fx.runner.end(
        view.run,
        answered(&three_drafts()),
        Some(RunOutcome::Succeeded),
        "",
    );
    assert_eq!(runs.recover().await.unwrap(), 1);
    wait_until_finished(&runs, view.run).await;
    let read = drafts.read(view.run).await.unwrap();
    assert_eq!(read.state, DraftState::Ready);
    assert_eq!(read.drafts.len(), 3);
}

fn input(title: &str, depends_on: &[usize]) -> TicketDraft {
    TicketDraft {
        title: title.to_owned(),
        description: None,
        acceptance: None,
        steps: Vec::new(),
        labels: Vec::new(),
        depends_on: depends_on.to_vec(),
        source: None,
    }
}

fn keys(views: &[TicketView]) -> Vec<String> {
    views
        .iter()
        .map(|view| view.ticket.key().to_string())
        .collect()
}

fn field_names(error: &AppError) -> Vec<&str> {
    error
        .fields()
        .iter()
        .map(|field| field.field.as_str())
        .collect()
}

impl Fixture {
    /// A draft run that finished with the drafts of `three_drafts`.
    async fn ready(&self) -> Id<Run> {
        let view = self.start("text").await.unwrap();
        self.finish(
            view.run,
            answered(&three_drafts()),
            Some(RunOutcome::Succeeded),
        )
        .await;
        view.run
    }

    async fn accept(
        &self,
        run: Id<Run>,
        drafts: &[TicketDraft],
    ) -> Result<Vec<TicketView>, AppError> {
        self.drafts
            .accept(self.project, self.board.id(), run, drafts, &self.person)
            .await
    }

    async fn ticket_count(&self) -> usize {
        self.tickets
            .list(&TicketFilter::default())
            .await
            .unwrap()
            .len()
    }

    async fn head(&self) -> i64 {
        ChangeFeed::head(self.store.as_ref()).await.unwrap()
    }

    /// Fails unless no ticket exists and the change feed has not moved since `head`.
    async fn assert_nothing_written(&self, head: i64) {
        assert_eq!(self.ticket_count().await, 0);
        assert_eq!(self.head().await, head);
    }
}

#[tokio::test]
async fn drafts_become_tickets_in_dependency_order_with_the_dependencies_between_them() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let drafts = [
        TicketDraft {
            title: String::from("  Add the login form "),
            description: Some(String::from("Why")),
            acceptance: Some(String::from("- works")),
            steps: vec![String::from("Form"), String::from("Check")],
            labels: vec![String::from("ui"), String::from("web, api")],
            depends_on: vec![1],
            source: None,
        },
        input("Check the password", &[]),
        input("Lock the account", &[0]),
    ];
    let created = fx.accept(run, &drafts).await.unwrap();
    // draft 1 goes first, then 0, then 2; the views keep the request order
    assert_eq!(keys(&created), ["ARC-0002", "ARC-0001", "ARC-0003"]);

    let form = fx.tickets.get("ARC-2").await.unwrap();
    let record = form.view.ticket.record();
    assert_eq!(record.title.as_str(), "Add the login form");
    assert_eq!(record.description, "Why");
    assert_eq!(record.acceptance, "- works");
    assert_eq!(record.labels, ["ui", "web", "api"]);
    assert_eq!(record.depends_on, [TicketKey::parse("ARC-1").unwrap()]);
    assert_eq!(form.view.created_by_name, "anna");
    let steps: Vec<&str> = form.steps.iter().map(|step| step.text.as_str()).collect();
    assert_eq!(steps, ["Form", "Check"]);
    let password = fx.tickets.get("ARC-1").await.unwrap();
    assert_eq!(
        password.view.ticket.record().depends_on,
        Vec::<TicketKey>::new()
    );
    let lock = fx.tickets.get("ARC-3").await.unwrap();
    assert_eq!(
        lock.view.ticket.record().depends_on,
        [TicketKey::parse("ARC-2").unwrap()]
    );
    for detail in [&form, &password, &lock] {
        let record = detail.view.ticket.record();
        assert!(record.needs_planning, "{}", record.key);
        assert_eq!(record.status, TicketStatus::Backlog);
        assert_eq!(record.priority, Priority::Normal);
        assert_eq!(record.board, fx.board.id());
        assert_eq!(record.assignee, None);
    }
    assert!(
        lock.view.ticket.record().labels.is_empty(),
        "no autopilot label"
    );

    // the first ticket was written before its dependents, and its view knows them
    let names = |keys: &[TicketKey]| keys.iter().map(ToString::to_string).collect::<Vec<_>>();
    let dependents: Vec<Vec<String>> = created.iter().map(|view| names(&view.dependents)).collect();
    assert_eq!(dependents, [vec!["ARC-0003"], vec!["ARC-0002"], vec![]]);
    let open: Vec<Vec<String>> = created
        .iter()
        .map(|view| names(&view.depends_open))
        .collect();
    assert_eq!(open, [vec!["ARC-0001"], vec![], vec!["ARC-0002"]]);
}

#[tokio::test]
async fn the_change_feed_gets_every_ticket_and_the_signal_the_newest_change() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let before = fx.head().await;
    let mut head = fx.signal.subscribe();
    head.borrow_and_update();
    fx.accept(run, &[input("One", &[]), input("Two", &[0])])
        .await
        .unwrap();
    let changes = fx.store.changes_since(before, 100).await.unwrap();
    let inserted = changes
        .iter()
        .filter(|change| change.entity == Entity::Ticket && change.op == ChangeOp::Insert)
        .count();
    assert_eq!(inserted, 2);
    assert!(head.has_changed().unwrap());
    assert_eq!(*head.borrow_and_update(), fx.head().await);
}

#[tokio::test]
async fn an_open_ticket_with_a_title_refuses_the_whole_accept() {
    let fx = fixture().await;
    let run = fx.ready().await;
    fx.tickets
        .create(
            fx.project,
            fx.board.id(),
            &NewTicket {
                title: String::from("CHECK the password"),
                ..NewTicket::default()
            },
            &fx.person,
            WriteOptions::default(),
        )
        .await
        .unwrap();
    let before = fx.head().await;
    let drafts = [input("One", &[]), input(" check the Password ", &[0])];
    let error = fx.accept(run, &drafts).await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "ticket-duplicate"));
    assert_eq!(error.existing(), Some("ARC-0001"));
    assert_eq!(field_names(&error), ["drafts.1.title"]);
    assert_eq!(
        error.fields()[0].message,
        "draft 2 has the title of an open ticket"
    );
    assert_eq!(fx.ticket_count().await, 1);
    assert_eq!(fx.head().await, before);
}

#[tokio::test]
async fn two_drafts_with_one_title_are_refused_and_name_each_other() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let before = fx.head().await;
    let drafts = [input("A", &[]), input("B", &[]), input("  a ", &[])];
    let error = fx.accept(run, &drafts).await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "ticket-duplicate"));
    assert_eq!(field_names(&error), ["drafts.2.title"]);
    assert_eq!(error.message(), "draft 3 has the same title as draft 1");
    assert_eq!(error.existing(), None);
    fx.assert_nothing_written(before).await;
}

#[tokio::test]
async fn dependencies_in_a_circle_are_refused_and_nothing_is_written() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let before = fx.head().await;
    for drafts in [
        vec![input("A", &[1]), input("B", &[0])],
        vec![input("A", &[2]), input("B", &[0]), input("C", &[1])],
    ] {
        let error = fx.accept(run, &drafts).await.unwrap_err();
        assert_eq!(code(&error), (ErrorKind::Invalid, "ticket-draft-cycle"));
        fx.assert_nothing_written(before).await;
    }
}

#[tokio::test]
async fn a_broken_field_is_a_field_error_of_its_draft_and_nothing_is_written() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let before = fx.head().await;
    let mut steps = input("Two", &[]);
    steps.steps = vec![String::from("x"); 31];
    let drafts = [
        input("One", &[]),
        steps,
        input("Three", &[1, 1]),
        input("  ", &[7]),
    ];
    let error = fx.accept(run, &drafts).await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Invalid, "ticket-draft-invalid"));
    assert_eq!(
        field_names(&error),
        [
            "drafts.1.steps",
            "drafts.2.dependsOn",
            "drafts.3.title",
            "drafts.3.dependsOn"
        ]
    );
    fx.assert_nothing_written(before).await;
    let drafts = [
        input("A", &[]),
        input("B", &[]),
        input("C", &[]),
        input("", &[]),
    ];
    let error = fx.accept(run, &drafts).await.unwrap_err();
    assert_eq!(field_names(&error), ["drafts.3.title"]);
    fx.assert_nothing_written(before).await;
}

#[tokio::test]
async fn one_to_fifteen_drafts_are_taken_and_other_counts_refused() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let before = fx.head().await;
    for count in [0, 16] {
        let drafts: Vec<TicketDraft> = (0..count)
            .map(|at| input(&format!("Ticket {at}"), &[]))
            .collect();
        let error = fx.accept(run, &drafts).await.unwrap_err();
        assert_eq!(code(&error), (ErrorKind::Invalid, "ticket-draft-invalid"));
        assert_eq!(field_names(&error), ["drafts"], "{count}");
        fx.assert_nothing_written(before).await;
    }
    let drafts: Vec<TicketDraft> = (0..15)
        .map(|at| input(&format!("Ticket {at}"), &[]))
        .collect();
    assert_eq!(fx.accept(run, &drafts).await.unwrap().len(), 15);
}

#[tokio::test]
async fn a_draft_that_is_not_ready_creates_nothing() {
    let fx = fixture().await;
    let one = [input("One", &[])];
    let running = fx.start("text").await.unwrap();
    let error = fx.accept(running.run, &one).await.unwrap_err();
    assert_eq!(
        code(&error),
        (ErrorKind::Conflict, "ticket-draft-not-ready")
    );
    // the state is checked before the drafts
    let error = fx.accept(running.run, &[]).await.unwrap_err();
    assert_eq!(error.code(), "ticket-draft-not-ready");
    fx.finish(running.run, Vec::new(), Some(RunOutcome::Cancelled))
        .await;
    let error = fx.accept(running.run, &one).await.unwrap_err();
    assert_eq!(error.code(), "ticket-draft-not-ready");
    let failed = fx.start("text").await.unwrap();
    fx.finish(failed.run, Vec::new(), Some(RunOutcome::Failed))
        .await;
    let error = fx.accept(failed.run, &one).await.unwrap_err();
    assert_eq!(error.code(), "ticket-draft-not-ready");
    let prose = fx.start("text").await.unwrap();
    fx.finish(
        prose.run,
        answered("I cannot do that."),
        Some(RunOutcome::Succeeded),
    )
    .await;
    let error = fx.accept(prose.run, &one).await.unwrap_err();
    assert_eq!(error.code(), "ticket-draft-not-ready");
    assert_eq!(fx.ticket_count().await, 0);
}

#[tokio::test]
async fn a_draft_of_another_board_or_project_or_no_draft_is_not_found() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let drafts = [input("One", &[])];
    let error = fx
        .drafts
        .accept(fx.project, fx.other.id(), run, &drafts, &fx.person)
        .await
        .unwrap_err();
    assert_eq!(
        code(&error),
        (ErrorKind::NotFound, "ticket-draft-not-found")
    );
    let projects = ProjectService::new(
        fx.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        fx.signal.clone(),
    );
    let elsewhere = projects.create("ELS", "Elsewhere").await.unwrap();
    let error = fx
        .drafts
        .accept(elsewhere.id(), fx.board.id(), run, &drafts, &fx.person)
        .await
        .unwrap_err();
    assert_eq!(
        code(&error),
        (ErrorKind::NotFound, "ticket-draft-not-found")
    );
    let unknown = Id::from_uuid(uuid::Uuid::now_v7());
    let error = fx.accept(unknown, &drafts).await.unwrap_err();
    assert_eq!(
        code(&error),
        (ErrorKind::NotFound, "ticket-draft-not-found")
    );
    assert_eq!(fx.ticket_count().await, 0);
}

#[tokio::test]
async fn a_second_accept_of_the_same_drafts_is_a_duplicate_and_creates_nothing() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let drafts = [input("One", &[]), input("Two", &[0])];
    fx.accept(run, &drafts).await.unwrap();
    let before = fx.head().await;
    let error = fx.accept(run, &drafts).await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "ticket-duplicate"));
    assert_eq!(error.existing(), Some("ARC-0001"));
    assert_eq!(fx.ticket_count().await, 2);
    assert_eq!(fx.head().await, before);
}

#[tokio::test]
async fn two_accepts_at_once_create_the_tickets_once() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let drafts = [input("One", &[]), input("Two", &[0]), input("Three", &[])];
    let (first, second) = tokio::join!(fx.accept(run, &drafts), fx.accept(run, &drafts));
    let (created, refused) = match (first, second) {
        (Ok(created), Err(refused)) | (Err(refused), Ok(created)) => (created, refused),
        (first, second) => panic!("one must win: {first:?} {second:?}"),
    };
    assert_eq!(created.len(), 3);
    assert_eq!(code(&refused), (ErrorKind::Conflict, "ticket-duplicate"));
    assert_eq!(fx.ticket_count().await, 3);
}

/// Hands out the store's writes, but a rival acts just before the first one.
struct Rival {
    store: Arc<Store>,
    service: Arc<TicketService>,
    boards: Arc<BoardService>,
    project: Id<Project>,
    board: Board,
    actor: Actor,
    deletes_board: bool,
    armed: AtomicBool,
}

#[async_trait]
impl TicketRepository for Rival {
    async fn begin(&self) -> Result<Box<dyn TicketWrite>, AppError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            if self.deletes_board {
                self.boards
                    .delete(
                        self.project,
                        self.board.id(),
                        self.board.version(),
                        true,
                        &self.actor,
                        false,
                    )
                    .await?;
            } else {
                let input = NewTicket {
                    title: String::from("Two"),
                    ..NewTicket::default()
                };
                self.service
                    .create(
                        self.project,
                        self.board.id(),
                        &input,
                        &self.actor,
                        WriteOptions::default(),
                    )
                    .await?;
            }
        }
        TicketRepository::begin(self.store.as_ref()).await
    }

    async fn list(&self, scope: TicketScope) -> Result<TicketSnapshot, AppError> {
        TicketRepository::list(self.store.as_ref(), scope).await
    }

    async fn get(&self, key: &TicketKey) -> Result<Option<TicketRead>, AppError> {
        TicketRepository::get(self.store.as_ref(), key).await
    }

    async fn cards(&self, scope: TicketScope) -> Result<CardSnapshot, AppError> {
        TicketRepository::cards(self.store.as_ref(), scope).await
    }
}

/// Drafts whose first write is preceded by a rival.
fn drafts_with_rival(fx: &Fixture, deletes_board: bool) -> Arc<TicketDrafts> {
    let rival = Rival {
        store: fx.store.clone(),
        service: fx.tickets.clone(),
        boards: fx.boards.clone(),
        project: fx.project,
        board: fx.board.clone(),
        actor: fx.person.clone(),
        deletes_board,
        armed: AtomicBool::new(true),
    };
    let tickets = ticket_service(Arc::new(rival), &fx.store, &fx.signal);
    drafts_over(
        &fx.store,
        &fx.config,
        &fx.accounts,
        &fx.runs,
        &tickets,
        &fx.signal,
        &fx.folder,
    )
}

#[tokio::test]
async fn a_title_taken_after_the_draft_was_read_is_still_a_duplicate() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let drafts = drafts_with_rival(&fx, false);
    let error = drafts
        .accept(
            fx.project,
            fx.board.id(),
            run,
            &[input("One", &[]), input("Two", &[0])],
            &fx.person,
        )
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "ticket-duplicate"));
    assert_eq!(error.existing(), Some("ARC-0001"));
    assert_eq!(field_names(&error), ["drafts.1.title"]);
    assert_eq!(fx.ticket_count().await, 1);
}

#[tokio::test]
async fn a_board_deleted_after_the_draft_was_read_makes_the_draft_not_found() {
    let fx = fixture().await;
    let run = fx.ready().await;
    let drafts = drafts_with_rival(&fx, true);
    let error = drafts
        .accept(
            fx.project,
            fx.board.id(),
            run,
            &[input("One", &[])],
            &fx.person,
        )
        .await
        .unwrap_err();
    assert_eq!(
        code(&error),
        (ErrorKind::NotFound, "ticket-draft-not-found")
    );
    assert_eq!(fx.ticket_count().await, 0);
}

#[tokio::test]
async fn a_failure_in_the_third_insert_leaves_no_ticket_and_takes_no_number() {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let fx = fixture_over(store).await;
    let run = fx.ready().await;
    // the database itself refuses the third ticket
    let mut other = SqliteConnectOptions::new()
        .filename(&path)
        .connect()
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER refuse_boom BEFORE INSERT ON tickets WHEN NEW.title = 'Boom' \
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .execute(&mut other)
    .await
    .unwrap();
    let before = fx.head().await;
    let mut head = fx.signal.subscribe();
    head.borrow_and_update();
    let drafts = [input("One", &[]), input("Two", &[0]), input("Boom", &[])];
    let error = fx.accept(run, &drafts).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Internal);
    fx.assert_nothing_written(before).await;
    assert!(!head.has_changed().unwrap(), "nothing was announced");
    // the numbers the first two took went back with them
    let created = fx.accept(run, &[input("One", &[])]).await.unwrap();
    assert_eq!(keys(&created), ["ARC-0001"]);
}

const PLAN: &str = "docs/superpowers/plans/2026-01-02-login.md";
/// Ten lines: the final newline starts an empty tenth one.
const PLAN_TEXT: &str = "# Login plan\n\n## Task 1: Form\n\nBuild the form.\n\n## Task 2: Check\n\nCheck the password.\n";

/// Reads the folder `real` whatever root it is asked for.
struct Mapped {
    inner: Arc<Store>,
    real: String,
}

#[async_trait]
impl DocFiles for Mapped {
    async fn list(&self, _root: &str) -> Result<DocListing, AppError> {
        DocFiles::list(self.inner.as_ref(), &self.real).await
    }

    async fn read(&self, _root: &str, path: &DocPath) -> Result<DocRead, AppError> {
        DocFiles::read(self.inner.as_ref(), &self.real, path).await
    }

    async fn read_many(
        &self,
        _root: &str,
        paths: Vec<DocPath>,
    ) -> Result<Vec<(DocPath, String)>, AppError> {
        DocFiles::read_many(self.inner.as_ref(), &self.real, paths).await
    }

    async fn write(
        &self,
        _root: &str,
        path: &DocPath,
        text: String,
        expected_hash: &str,
    ) -> Result<DocWrite, AppError> {
        DocFiles::write(self.inner.as_ref(), &self.real, path, text, expected_hash).await
    }

    async fn read_sidecar(&self, _root: &str, path: &DocPath) -> Result<SidecarRead, AppError> {
        DocFiles::read_sidecar(self.inner.as_ref(), &self.real, path).await
    }

    async fn read_sidecars(
        &self,
        _root: &str,
        paths: Vec<DocPath>,
        budget: u64,
    ) -> Result<SidecarScan, AppError> {
        DocFiles::read_sidecars(self.inner.as_ref(), &self.real, paths, budget).await
    }

    async fn write_sidecar(
        &self,
        _root: &str,
        path: &DocPath,
        text: String,
        expected: Option<&str>,
    ) -> Result<SidecarWrite, AppError> {
        DocFiles::write_sidecar(self.inner.as_ref(), &self.real, path, text, expected).await
    }
}

/// The fixture with both boards pointing at a repository whose checkout is a temp folder.
struct DocFixture {
    fx: Fixture,
    docs: Arc<DocsService>,
    dir: nullradix_testkit::TestDir,
}

async fn doc_fixture() -> DocFixture {
    let fx = fixture().await;
    for board in [fx.board.id(), fx.other.id()] {
        fx.boards
            .set_repository(
                fx.project,
                board,
                fx.runners.local().id(),
                "/work/Arches",
                Version::INITIAL,
            )
            .await
            .unwrap();
    }
    let dir = nullradix_testkit::tempdir();
    let docs = Arc::new(DocsService::new(
        fx.boards.clone(),
        fx.runners.clone(),
        Arc::new(Mapped {
            inner: fx.store.clone(),
            real: dir.path().to_str().unwrap().to_owned(),
        }),
        fx.store.clone(),
        Arc::new(SystemClock),
        fx.signal.clone(),
    ));
    let doc_fx = DocFixture { fx, docs, dir };
    doc_fx.put(PLAN, PLAN_TEXT);
    doc_fx.put("GLOSSARY.md", "# Glossary\n\nTerm: meaning.\n");
    doc_fx
}

impl DocFixture {
    fn put(&self, relative: &str, text: &str) {
        let path = self.dir.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    async fn start(
        &self,
        board: Id<Board>,
        path: &str,
    ) -> Result<nullradix_app::dispatch::drafts::TicketDraftView, AppError> {
        self.fx
            .drafts
            .start_document(&self.docs, self.fx.project, board, path)
            .await
    }

    /// A draft run over the plan that answered `answer`.
    async fn ready(&self, answer: &str) -> Id<Run> {
        let view = self.start(self.fx.board.id(), PLAN).await.unwrap();
        self.fx
            .finish(view.run, answered(answer), Some(RunOutcome::Succeeded))
            .await;
        view.run
    }

    async fn accept(
        &self,
        run: Id<Run>,
        path: &str,
        drafts: &[TicketDraft],
    ) -> Result<Vec<TicketView>, AppError> {
        self.fx
            .drafts
            .accept_document(
                &self.docs,
                path,
                (self.fx.project, self.fx.board.id(), run),
                drafts,
                &self.fx.person,
            )
            .await
    }
}

fn sourced(title: &str, heading: Option<&str>, lines: (usize, usize)) -> TicketDraft {
    TicketDraft {
        source: Some(DraftSource {
            heading: heading.map(str::to_owned),
            start_line: lines.0,
            end_line: lines.1,
        }),
        ..input(title, &[])
    }
}

#[tokio::test]
async fn a_document_draft_prompts_with_the_numbered_lines_of_the_board_checkout() {
    let dx = doc_fixture().await;
    let view = dx.start(dx.fx.board.id(), PLAN).await.unwrap();
    assert_eq!(view.state, DraftState::Running);
    let run = dx.fx.runs.get(view.run).await.unwrap();
    assert_eq!(
        run.label().as_str(),
        format!("ticket-draft {}", dx.fx.board.id())
    );
    let prompt = dx.fx.last_spec().stdin.unwrap();
    assert!(
        prompt.starts_with(&format!(
            "You turn the Markdown document \"{PLAN}\" into tickets for the board \"Main\" of project ARC."
        )),
        "{prompt}"
    );
    let marker = prompt
        .split("between <<<")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .unwrap();
    assert_eq!(marker.len(), 32, "{marker}");
    let numbered = "1\t# Login plan\n2\t\n3\t## Task 1: Form\n4\t\n5\tBuild the form.\n6\t\n7\t## Task 2: Check\n8\t\n9\tCheck the password.\n10\t";
    assert!(
        prompt.ends_with(&format!("Document:\n<<<{marker}\n{numbered}\n{marker}>>>")),
        "{prompt}"
    );
    // the file is read at each start: a change on disk shows in the next run
    dx.fx.runs.cancel(view.run).await.unwrap();
    dx.put(PLAN, "# Changed on disk\n");
    dx.start(dx.fx.other.id(), PLAN).await.unwrap();
    let prompt = dx.fx.last_spec().stdin.unwrap();
    assert!(prompt.contains("1\t# Changed on disk\n2\t"), "{prompt}");
    assert!(!prompt.contains("Build the form"), "{prompt}");
}

#[tokio::test]
async fn a_document_over_the_character_cap_is_refused_and_one_at_the_cap_goes() {
    let dx = doc_fixture().await;
    dx.put("docs/adr/big.md", &"\u{e9}".repeat(200_000));
    dx.put("docs/adr/bigger.md", &"\u{e9}".repeat(200_001));
    let error = dx
        .start(dx.fx.board.id(), "docs/adr/bigger.md")
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Invalid, "doc-too-large"));
    assert!(
        dx.fx.runner.specs.lock().unwrap().is_empty(),
        "nothing was started"
    );
    dx.start(dx.fx.board.id(), "docs/adr/big.md").await.unwrap();
    assert_eq!(dx.fx.runner.specs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_path_that_is_no_document_of_the_board_starts_nothing() {
    let dx = doc_fixture().await;
    for path in [
        "docs/superpowers/plans/missing.md",
        "README.md",
        "../outside.md",
        "docs/superpowers/plans/sub/deep.md",
    ] {
        let error = dx.start(dx.fx.board.id(), path).await.unwrap_err();
        assert_eq!(
            code(&error),
            (ErrorKind::NotFound, "doc-not-found"),
            "{path}"
        );
    }
    assert!(dx.fx.runner.specs.lock().unwrap().is_empty());
    // a read-only document can be drafted from
    dx.start(dx.fx.board.id(), "GLOSSARY.md").await.unwrap();
    // a board of another project or a missing one answers as boards do
    let error = dx
        .fx
        .drafts
        .start_document(
            &dx.docs,
            dx.fx.project,
            Id::from_uuid(uuid::Uuid::now_v7()),
            PLAN,
        )
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::NotFound, "board-not-found"));
}

#[tokio::test]
async fn a_second_document_draft_on_a_board_is_refused_like_a_text_draft() {
    let dx = doc_fixture().await;
    dx.start(dx.fx.board.id(), PLAN).await.unwrap();
    let error = dx.start(dx.fx.board.id(), PLAN).await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "ticket-draft-running"));
    let error = dx.fx.start("text").await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "ticket-draft-running"));
    dx.start(dx.fx.other.id(), PLAN).await.unwrap();
}

#[tokio::test]
async fn a_ready_document_draft_shows_its_sources_and_leaves_a_wrong_one_out() {
    let dx = doc_fixture().await;
    let answer = json!([
        {"title": "Build the form", "source": {"heading": "Task 1: Form", "startLine": 3, "endLine": 5}},
        {"title": "Check the password", "source": {"heading": "Task 2: Check", "startLine": 9, "endLine": 7}},
        {"title": "No source"}
    ])
    .to_string();
    let run = dx.ready(&answer).await;
    let read = dx.fx.drafts.read(run).await.unwrap();
    assert_eq!(read.state, DraftState::Ready);
    let sources: Vec<_> = read
        .drafts
        .iter()
        .map(|draft| draft.source.clone())
        .collect();
    assert_eq!(
        sources,
        [
            Some(DraftSource {
                heading: Some(String::from("Task 1: Form")),
                start_line: 3,
                end_line: 5,
            }),
            None,
            None
        ]
    );
    assert_eq!(read.dropped.len(), 1);
    assert_eq!(read.dropped[0].index, 1);
    assert!(read.dropped[0].reason.starts_with("source left out"));
}

#[tokio::test]
async fn accepted_drafts_get_the_document_as_spec_and_a_source_line_clamped_to_its_length() {
    let dx = doc_fixture().await;
    let run = dx.ready("[]").await;
    let mut form = sourced("Build the form", Some("Task 1: Form"), (3, 5));
    form.description = Some(String::from("Why"));
    let drafts = [
        form,
        sourced("Check the password", None, (3, 99)),
        sourced("Past the end", Some("Gone"), (50, 60)),
        input("No source", &[]),
    ];
    let created = dx.accept(run, PLAN, &drafts).await.unwrap();
    let described: Vec<_> = created
        .iter()
        .map(|view| {
            (
                view.ticket.record().spec.clone(),
                view.ticket.record().description.clone(),
            )
        })
        .collect();
    let spec = Some(PLAN.to_owned());
    assert_eq!(
        described,
        [
            (
                spec.clone(),
                format!("Why\n\nSource: {PLAN} > Task 1: Form (lines 3-5)")
            ),
            (spec.clone(), format!("Source: {PLAN} (lines 3-10)")),
            (spec.clone(), format!("Source: {PLAN} > Gone (lines 10-10)")),
            (spec, String::new()),
        ]
    );
    assert_eq!(
        parse_source(&created[0].ticket.record().description),
        Some(DocSource {
            path: PLAN.to_owned(),
            heading: Some(String::from("Task 1: Form")),
            start_line: 3,
            end_line: 5,
        })
    );
}

#[tokio::test]
async fn an_accept_without_a_document_leaves_spec_and_description_alone() {
    let dx = doc_fixture().await;
    let run = dx.ready("[]").await;
    let mut draft = sourced("Build the form", Some("Task 1: Form"), (3, 5));
    draft.description = Some(String::from("Why"));
    let created = dx
        .fx
        .accept(run, std::slice::from_ref(&draft))
        .await
        .unwrap();
    assert_eq!(created[0].ticket.record().spec, None);
    assert_eq!(created[0].ticket.record().description, "Why");
}

#[tokio::test]
async fn an_unlisted_path_refuses_the_accept_and_creates_nothing() {
    let dx = doc_fixture().await;
    let run = dx.ready("[]").await;
    let head = dx.fx.head().await;
    let long = format!("docs/adr/{}.md", "a".repeat(200));
    for path in [
        "docs/superpowers/plans/missing.md",
        "README.md",
        "../outside.md",
        "",
        long.as_str(),
    ] {
        let error = dx
            .accept(run, path, &[sourced("One", None, (1, 2))])
            .await
            .unwrap_err();
        assert_eq!(
            code(&error),
            (ErrorKind::Invalid, "ticket-draft-invalid"),
            "{path}"
        );
        assert_eq!(field_names(&error), ["document.path"], "{path}");
        dx.fx.assert_nothing_written(head).await;
    }
    // the same drafts go through with a listed path
    let created = dx
        .accept(run, PLAN, &[sourced("One", None, (1, 2))])
        .await
        .unwrap();
    assert_eq!(created.len(), 1);
}

#[tokio::test]
async fn a_broken_source_refuses_the_accept_and_names_its_field() {
    let dx = doc_fixture().await;
    let run = dx.ready("[]").await;
    let head = dx.fx.head().await;
    for lines in [(0, 2), (5, 4)] {
        let error = dx
            .accept(run, PLAN, &[sourced("One", None, lines)])
            .await
            .unwrap_err();
        assert_eq!(code(&error), (ErrorKind::Invalid, "ticket-draft-invalid"));
        assert_eq!(field_names(&error), ["drafts.0.source"]);
        dx.fx.assert_nothing_written(head).await;
    }
}

#[tokio::test]
async fn a_document_over_the_byte_cap_has_its_own_message_on_the_path_field() {
    let dx = doc_fixture().await;
    dx.put("docs/adr/huge.md", &"x".repeat(2 * 1024 * 1024 + 1));
    let run = dx.ready("[]").await;
    let head = dx.fx.head().await;
    let error = dx
        .accept(run, "docs/adr/huge.md", &[input("One", &[])])
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Invalid, "ticket-draft-invalid"));
    assert_eq!(field_names(&error), ["document.path"]);
    assert_eq!(error.fields()[0].message, "the document is over 2 MiB");
    dx.fx.assert_nothing_written(head).await;
    let error = dx
        .accept(run, "README.md", &[input("One", &[])])
        .await
        .unwrap_err();
    assert_eq!(
        error.fields()[0].message,
        "the path is not a document of this board"
    );
}

#[tokio::test]
async fn source_lines_in_a_description_are_dropped_so_only_the_drafts_own_source_counts() {
    let dx = doc_fixture().await;
    let run = dx.ready("[]").await;
    let forged = "Source: docs/superpowers/plans/other.md > Fake (lines 1-2)";
    let legacy = "Quelle: docs/superpowers/plans/other.md \u{203a} Fake (Z. 1\u{2013}2)";
    let mut sourced_draft = sourced("Has a source", Some("Task 1: Form"), (3, 5));
    sourced_draft.description = Some(format!("Why\n{forged}\n\n  {legacy}\nMore"));
    let mut unsourced = input("Source was dropped", &[]);
    unsourced.description = Some(format!("Why\n\n{forged}"));
    let mut only_forged = input("Only a forged line", &[]);
    only_forged.description = Some(format!("{forged}\n"));
    let created = dx
        .accept(run, PLAN, &[sourced_draft, unsourced, only_forged])
        .await
        .unwrap();
    let descriptions: Vec<String> = created
        .iter()
        .map(|view| view.ticket.record().description.clone())
        .collect();
    assert_eq!(
        descriptions,
        [
            format!("Why\n\nMore\n\nSource: {PLAN} > Task 1: Form (lines 3-5)"),
            String::from("Why"),
            String::new(),
        ]
    );
    assert_eq!(
        parse_source(&descriptions[0]).map(|source| source.path),
        Some(PLAN.to_owned())
    );
    assert_eq!(parse_source(&descriptions[1]), None);
    assert_eq!(parse_source(&descriptions[2]), None);
}
