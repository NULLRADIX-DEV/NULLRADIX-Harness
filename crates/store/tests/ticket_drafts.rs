#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod common;

use std::collections::HashMap;
use std::path::PathBuf;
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
use nullradix_app::projects::ProjectService;
use nullradix_app::repositories::{BranchCreation, Located};
use nullradix_app::review::{BranchChanges, BranchFile, FilePatch, ReviewRequest};
use nullradix_app::runs::{
    OutputLine, OutputStream, RunEnv, RunProgress, RunReport, RunRepository, RunService, RunSpec,
    RunnerPort,
};
use nullradix_app::secrets::MemorySecretStore;
use nullradix_app::secrets::testing::memory_vault;
use nullradix_app::session_detail::{
    ChangeRequest, DiffRequest, FileDiff, SessionChanges, TranscriptChunk, TranscriptRead,
    TranscriptSource, TranscriptSummary,
};
use nullradix_app::usage::{AccountStatus, AccountUsage, UsageWindow};
use nullradix_app::worktrees::{
    CreatedWorktree, EnsureWorktree, EnsuredWorktree, NewWorktree, RemoveWorktree, WorktreeRemoval,
};
use nullradix_app::{AppError, ChangeSignal, ErrorKind, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Account, AccountSlug, Actor, Board, ConfigDir, DispatchRun, Id, Project, Run, RunEnd, RunKind,
    RunLabel, RunOutcome, RunProfile, RunStatus, RunTrigger,
};
use nullradix_store::Store;
use serde_json::json;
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

fn drafts_over(
    store: &Arc<Store>,
    config: &Arc<DispatcherConfigService>,
    accounts: &Arc<AccountService>,
    runs: &Arc<RunService>,
    signal: &ChangeSignal,
    folder: &std::path::Path,
) -> Arc<TicketDrafts> {
    TicketDrafts::new(DraftParts {
        runs: runs.clone(),
        config: config.clone(),
        accounts: accounts.clone(),
        picker: picker(store, accounts, runs, signal),
        boards: store.clone(),
        projects: store.clone(),
        memory_plugin: String::from("nullradix"),
        folder: folder.to_path_buf(),
    })
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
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
        runners,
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
        Arc::new(MemorySecretStore::new()),
        memory_vault(store.clone()),
        Arc::new(NoFolders),
        clock,
        ids,
        signal.clone(),
    ));
    let runs = run_service(&store, &runner, &signal);
    let folder = std::env::temp_dir().join("nullradix-ticket-drafts-test");
    let drafts = drafts_over(&store, &config, &accounts, &runs, &signal, &folder);
    Fixture {
        runner,
        store,
        signal,
        runs,
        config,
        accounts,
        boards,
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
    assert!(spec.claude);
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
    assert!(
        prompt.contains("Build a login.\n>>> not the end <<<\n>>>"),
        "{prompt}"
    );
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

    // eight MiB of output in all is too much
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
    assert_eq!(read.state, DraftState::Failed);
    assert_eq!(read.failure.unwrap().code, "ticket-draft-answer-invalid");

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
        claude: false,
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
