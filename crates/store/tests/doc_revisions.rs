#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod common;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::accounts::{AccountFolders, AccountPatch, AccountService};
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::budgets::{BudgetPorts, BudgetService};
use nullradix_app::commits::{CommitRequest, CommitsRead};
use nullradix_app::dispatch::accounts::{AccountLimits, AccountPauses, AccountPicker, PickerParts};
use nullradix_app::dispatch::answer_runs::{AnswerParts, AnswerRuns};
use nullradix_app::dispatch::local_time::UtcTime;
use nullradix_app::dispatch::state::DispatcherStateService;
use nullradix_app::dispatcher_config::DispatcherConfigService;
use nullradix_app::docs::{
    DocFiles, DocListing, DocRead, DocRevisions, DocWrite, DocsService, NewRevision, RevisionStart,
    RevisionState, SidecarRead, SidecarScan, SidecarWrite,
};
use nullradix_app::projects::ProjectService;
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
use nullradix_app::worktrees::{
    CreatedWorktree, EnsureWorktree, EnsuredWorktree, NewWorktree, RemoveWorktree, WorktreeRemoval,
};
use nullradix_app::{AppError, ChangeSignal, Clock, ErrorKind, SystemClock, UuidV7Generator};
use nullradix_domain::doc::doc_hash;
use nullradix_domain::{
    Account, AccountSlug, Board, ConfigDir, DispatchRun, DocPath, Id, Project, Run, RunEnd,
    RunKind, RunLabel, RunOutcome, RunProfile, RunStatus, RunTrigger, Version,
};
use nullradix_store::Store;
use serde_json::json;
use tokio::sync::Notify;

const SPEC: &str = "docs/superpowers/specs/2026-01-02-login-design.md";
const TEXT: &str = "# Login\n\nIntro.\n\n## Flow\n\nStep one.\n\n## Limits\n\nNothing.\n";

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
    async fn status(
        &self,
        accounts: &[Account],
        _fresh: bool,
    ) -> Vec<nullradix_app::usage::AccountStatus> {
        use nullradix_app::usage::{AccountStatus, AccountUsage, UsageWindow};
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

/// Reads and writes the folder `real` whatever root it is asked for.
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

struct Fixture {
    runner: Arc<ScriptedRunner>,
    store: Arc<Store>,
    runs: Arc<RunService>,
    config: Arc<DispatcherConfigService>,
    accounts: Arc<AccountService>,
    revisions: Arc<DocRevisions>,
    project: Id<Project>,
    board: Id<Board>,
    other: Id<Board>,
    folder: PathBuf,
    dir: nullradix_testkit::TestDir,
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
        runners.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let project = projects.create("ARC", "Arches").await.unwrap();
    let mut ids_of = Vec::new();
    for name in ["Main", "Other"] {
        let board = boards
            .create(project.id(), name, &person)
            .await
            .unwrap()
            .board;
        boards
            .set_repository(
                project.id(),
                board.id(),
                runners.local().id(),
                "/work/Arches",
                Version::INITIAL,
            )
            .await
            .unwrap();
        ids_of.push(board.id());
    }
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
    let runs = RunService::new(
        store.clone(),
        runner.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
        Duration::from_millis(20),
    );
    let folder = std::env::temp_dir().join("nullradix-doc-revisions-test");
    let answers = AnswerRuns::new(AnswerParts {
        runs: runs.clone(),
        config: config.clone(),
        accounts: accounts.clone(),
        picker: picker(&store, &accounts, &runs, &signal),
        codex: None,
        memory_plugin: String::from("nullradix"),
        folder: folder.clone(),
    });
    let dir = nullradix_testkit::tempdir();
    let docs = Arc::new(DocsService::new(
        boards,
        runners,
        Arc::new(Mapped {
            inner: store.clone(),
            real: dir.path().to_str().unwrap().to_owned(),
        }),
        store.clone(),
        Arc::new(SystemClock),
        signal,
    ));
    let revisions = Arc::new(DocRevisions::new(docs, answers, runs.clone()));
    let fx = Fixture {
        runner,
        store,
        runs,
        config,
        accounts,
        revisions,
        project: project.id(),
        board: ids_of[0],
        other: ids_of[1],
        folder,
        dir,
    };
    fx.put(SPEC, TEXT);
    fx.put("GLOSSARY.md", "# Glossary\n");
    fx
}

impl Fixture {
    fn put(&self, relative: &str, text: &str) {
        let path = self.dir.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn text(&self) -> String {
        fs::read_to_string(self.dir.path().join(SPEC)).unwrap()
    }

    /// The default account is off and one account with its own folder is the only choice.
    async fn work_account(&self) -> Account {
        self.no_default_account().await;
        self.accounts
            .create("Work", Some("/accounts/work"), None)
            .await
            .unwrap()
    }

    async fn no_default_account(&self) {
        let default = self.accounts.find("default").await.unwrap();
        let patch = AccountPatch {
            enabled: Some(false),
            ..AccountPatch::default()
        };
        self.accounts
            .update(default.id(), patch, default.version())
            .await
            .unwrap();
    }

    async fn start_doc(
        &self,
        path: &str,
        lines: (usize, usize),
        instruction: &str,
        hash: &str,
    ) -> Result<RevisionStart, AppError> {
        self.revisions
            .start(
                self.project,
                self.board,
                &NewRevision {
                    path,
                    start_line: lines.0,
                    end_line: lines.1,
                    instruction,
                    expected_hash: hash,
                },
            )
            .await
    }

    async fn start_on(
        &self,
        board: Id<Board>,
        lines: (usize, usize),
        instruction: &str,
    ) -> Result<RevisionStart, AppError> {
        self.revisions
            .start(
                self.project,
                board,
                &NewRevision {
                    path: SPEC,
                    start_line: lines.0,
                    end_line: lines.1,
                    instruction,
                    expected_hash: &doc_hash(TEXT),
                },
            )
            .await
    }

    async fn start(&self, instruction: &str) -> Result<RevisionStart, AppError> {
        self.start_on(self.board, (5, 7), instruction).await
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

fn stdout(seq: i64, text: &str) -> OutputLine {
    OutputLine {
        seq,
        stream: OutputStream::Stdout,
        text: text.to_owned(),
        continues: false,
        at: None,
    }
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

fn code(error: &AppError) -> (ErrorKind, &'static str) {
    (error.kind(), error.code())
}

fn field(error: &AppError) -> Vec<&str> {
    error
        .fields()
        .iter()
        .map(|problem| problem.field.as_str())
        .collect()
}

#[tokio::test]
async fn a_start_writes_a_plain_run_with_the_draft_call_and_leaves_the_document() {
    let fx = fixture().await;
    fx.work_account().await;
    let started = fx.start("  Make it shorter.  ").await.unwrap();
    assert_eq!(started.board, fx.board);
    assert_eq!(started.path, SPEC);
    assert_eq!((started.start_line, started.end_line), (5, 7));
    assert_eq!(started.hash, doc_hash(TEXT));
    assert_eq!(started.original, "## Flow\n\nStep one.");

    let run = fx.runs.get(started.run).await.unwrap();
    assert_eq!(run.status(), RunStatus::Running);
    assert!(run.dispatch().is_none(), "a plain run has no dispatch row");
    assert_eq!(run.label().as_str(), format!("doc-revision {}", fx.board));
    let spec = fx.last_spec();
    assert_eq!(spec.agent, Some(nullradix_domain::AgentKind::Claude));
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
    assert_eq!(spec.env.set["NULLRADIX_RUN"], started.run.to_string());
    let prompt = spec.stdin.unwrap();
    let marker = marker_of(&prompt);
    assert!(
        prompt.starts_with(&format!(
            "You revise lines of the Markdown document \"{SPEC}\"."
        )),
        "{prompt}"
    );
    assert!(
        prompt.contains(&format!(
            "Context:\n<<<{marker}\n## Flow\n\nStep one.\n\n{marker}>>>"
        )),
        "{prompt}"
    );
    assert!(
        !prompt.contains("Limits") && !prompt.contains("Intro"),
        "only the narrowest section is context: {prompt}"
    );
    assert!(
        prompt.contains(&format!(
            "Lines to replace:\n<<<{marker}\n## Flow\n\nStep one.\n{marker}>>>"
        )),
        "{prompt}"
    );
    assert!(
        prompt.contains(&format!(
            "The person's wish for these lines:\n<<<{marker}\nMake it shorter.\n{marker}>>>"
        )),
        "{prompt}"
    );
    assert_eq!(fx.text(), TEXT, "a start writes nothing");
}

#[tokio::test]
async fn a_second_start_on_a_board_waits_for_the_first_but_another_board_goes() {
    let fx = fixture().await;
    let first = fx.start("one").await.unwrap();
    let error = fx.start("two").await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "doc-revision-running"));
    assert_eq!(fx.runner.specs.lock().unwrap().len(), 1);
    let first_marker = marker_of(&fx.last_spec().stdin.unwrap());
    let other = fx.start_on(fx.other, (5, 7), "three").await.unwrap();
    assert_ne!(other.run, first.run);
    assert_ne!(marker_of(&fx.last_spec().stdin.unwrap()), first_marker);
    assert_eq!(
        fx.runs.get(other.run).await.unwrap().label().as_str(),
        format!("doc-revision {}", fx.other)
    );
    // a finished revision frees the board
    fx.finish(first.run, answered("x"), Some(RunOutcome::Succeeded))
        .await;
    fx.start("four").await.unwrap();
}

#[tokio::test]
async fn two_starts_interleaving_on_one_board_start_one_run() {
    let fx = fixture().await;
    let gate = Arc::new(Notify::new());
    *fx.runner.hold.lock().unwrap() = Some(gate.clone());
    let revisions = fx.revisions.clone();
    let (project, board) = (fx.project, fx.board);
    let first = tokio::spawn(async move {
        revisions
            .start(
                project,
                board,
                &NewRevision {
                    path: SPEC,
                    start_line: 5,
                    end_line: 7,
                    instruction: "one",
                    expected_hash: &doc_hash(TEXT),
                },
            )
            .await
    });
    fx.runner.entered.notified().await;
    let error = fx.start("two").await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "doc-revision-running"));
    gate.notify_one();
    first.await.unwrap().unwrap();
    assert_eq!(fx.runner.specs.lock().unwrap().len(), 1);
    let again = fx.start("three").await.unwrap_err();
    assert_eq!(code(&again), (ErrorKind::Conflict, "doc-revision-running"));
}

#[tokio::test]
async fn no_free_account_is_a_conflict_and_leaves_no_run() {
    let fx = fixture().await;
    fx.no_default_account().await;
    let error = fx.start("one").await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "dispatch-no-account"));
    assert_eq!(fx.runs.list(10).await.unwrap(), Vec::new());
    assert!(fx.runner.specs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_document_the_range_and_the_instruction_are_checked_before_a_run_starts() {
    let fx = fixture().await;
    fx.put("docs/superpowers/plans/2026-01-03-api.md", "# Plan\n");
    let hash = doc_hash(TEXT);
    let error = fx
        .start_doc("GLOSSARY.md", (1, 1), "x", &hash)
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Invalid, "doc-not-editable"));
    for path in [
        "docs/superpowers/specs/none.md",
        "../secret.md",
        "not a path",
    ] {
        let error = fx.start_doc(path, (1, 1), "x", &hash).await.unwrap_err();
        assert_eq!(
            code(&error),
            (ErrorKind::NotFound, "doc-not-found"),
            "{path}"
        );
    }
    let error = fx
        .start_doc(SPEC, (5, 7), "x", &doc_hash("changed"))
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "doc-changed"));
    // the hash is checked before the range
    let error = fx
        .start_doc(SPEC, (0, 99), "x", &doc_hash("changed"))
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "doc-changed"));
    for (lines, name) in [
        ((0, 1), "startLine"),
        ((6, 5), "endLine"),
        ((1, 13), "endLine"),
    ] {
        let error = fx.start_doc(SPEC, lines, "x", &hash).await.unwrap_err();
        assert_eq!(
            code(&error),
            (ErrorKind::Invalid, "doc-range-invalid"),
            "{lines:?}"
        );
        assert_eq!(field(&error), [name], "{lines:?}");
    }
    let too_long = "x".repeat(4001);
    for instruction in ["", " \n\t ", too_long.as_str()] {
        let error = fx
            .start_doc(SPEC, (5, 7), instruction, &hash)
            .await
            .unwrap_err();
        assert_eq!(code(&error), (ErrorKind::Invalid, "doc-revision-invalid"));
        assert_eq!(field(&error), ["instruction"]);
    }
    assert_eq!(fx.runs.list(10).await.unwrap(), Vec::new());
    assert!(fx.runner.specs.lock().unwrap().is_empty());

    // the empty last line and an instruction at the limit are fine
    let long = "x".repeat(4000);
    let last = fx.start_doc(SPEC, (12, 12), &long, &hash).await.unwrap();
    assert_eq!(last.original, "");
    let prompt = fx.last_spec().stdin.unwrap();
    let marker = marker_of(&prompt);
    assert!(prompt.contains(&format!("<<<{marker}\n{long}\n{marker}>>>")));

    let missing = Id::from_uuid(uuid::Uuid::now_v7());
    let error = fx
        .revisions
        .start(
            fx.project,
            missing,
            &NewRevision {
                path: SPEC,
                start_line: 1,
                end_line: 1,
                instruction: "x",
                expected_hash: &hash,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::NotFound, "board-not-found"));
}

#[tokio::test]
async fn lines_over_the_answer_cap_are_refused_before_a_run_starts() {
    let fx = fixture().await;
    let cap = 256 * 1024;
    let big = format!("# Big\n{}\n", "x".repeat(cap + 1));
    fx.put(SPEC, &big);
    let hash = doc_hash(&big);
    let error = fx.start_doc(SPEC, (2, 2), "x", &hash).await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Invalid, "doc-range-invalid"));
    assert_eq!(field(&error), ["endLine"]);
    assert_eq!(fx.runs.list(10).await.unwrap(), Vec::new());
    assert!(fx.runner.specs.lock().unwrap().is_empty());
    // lines of exactly the cap are fine
    let edge = format!("# Edge\n{}\n", "x".repeat(cap));
    fx.put(SPEC, &edge);
    fx.start_doc(SPEC, (2, 2), "x", &doc_hash(&edge))
        .await
        .unwrap();
}

#[tokio::test]
async fn read_maps_every_run_status() {
    let fx = fixture().await;
    let cases = [
        (None, RevisionState::Running, None),
        (Some(RunOutcome::Cancelled), RevisionState::Cancelled, None),
        (
            Some(RunOutcome::Failed),
            RevisionState::Failed,
            Some("doc-revision-run-failed"),
        ),
        (
            Some(RunOutcome::TimedOut),
            RevisionState::Failed,
            Some("doc-revision-run-failed"),
        ),
    ];
    for (outcome, state, failure) in cases {
        let started = fx.start("text").await.unwrap();
        if let Some(outcome) = outcome {
            fx.finish(started.run, Vec::new(), Some(outcome)).await;
        }
        let read = fx.revisions.read(started.run).await.unwrap();
        assert_eq!(read.state, state, "{outcome:?}");
        assert_eq!(read.board, fx.board);
        assert_eq!(read.failure.as_ref().map(|failure| failure.code), failure);
        assert_eq!(read.proposal, None);
        if outcome.is_none() {
            fx.finish(started.run, Vec::new(), Some(RunOutcome::Cancelled))
                .await;
        }
    }
    // a run the supervisor lost has no report
    let started = fx.start("text").await.unwrap();
    let lost = fx.finish(started.run, Vec::new(), None).await;
    assert_eq!(lost.status(), RunStatus::Lost);
    let read = fx.revisions.read(started.run).await.unwrap();
    assert_eq!(read.state, RevisionState::Failed);
    assert_eq!(read.failure.unwrap().code, "doc-revision-run-failed");
    // a run still starting reads as running
    let id = fx.runs.next_id();
    let label = RunLabel::parse(&format!("doc-revision {}", fx.board)).unwrap();
    let starting = Run::new(id, label, SystemClock.now());
    assert_eq!(starting.status(), RunStatus::Starting);
    fx.store.insert(&starting).await.unwrap();
    let read = fx.revisions.read(id).await.unwrap();
    assert_eq!(read.state, RevisionState::Running);
}

#[tokio::test]
async fn a_failed_run_says_why() {
    let fx = fixture().await;
    let started = fx.start("text").await.unwrap();
    fx.runner.end(
        started.run,
        Vec::new(),
        Some(RunOutcome::Failed),
        "claude crashed",
    );
    wait_until_finished(&fx.runs, started.run).await;
    let failure = fx
        .revisions
        .read(started.run)
        .await
        .unwrap()
        .failure
        .unwrap();
    assert_eq!(failure.message, "claude crashed");
}

#[tokio::test]
async fn a_succeeded_run_gives_its_proposal_without_fence_and_writes_nothing() {
    let fx = fixture().await;
    let started = fx.start("text").await.unwrap();
    let run = fx
        .finish(
            started.run,
            answered("\n\n```markdown\n## Flow\n\nOne step.\n```\n"),
            Some(RunOutcome::Succeeded),
        )
        .await;
    let read = fx.revisions.read(started.run).await.unwrap();
    assert_eq!(read.state, RevisionState::Ready);
    assert_eq!(read.proposal.as_deref(), Some("## Flow\n\nOne step."));
    assert!(read.failure.is_none());
    // reading again changes nothing, and neither the run nor the document
    assert_eq!(
        fx.runs.get(started.run).await.unwrap().version(),
        run.version()
    );
    assert_eq!(fx.revisions.read(started.run).await.unwrap(), read);
    assert_eq!(fx.text(), TEXT);
}

#[tokio::test]
async fn an_answer_that_is_no_usable_proposal_fails_the_revision() {
    let fx = fixture().await;
    let error_result =
        json!({"type":"result","subtype":"error_max_turns","is_error":true,"result":"x"})
            .to_string();
    let huge = "x".repeat(256 * 1024 + 1);
    let cases: Vec<(&str, Vec<OutputLine>)> = vec![
        ("an empty answer", answered("")),
        ("blank lines", answered("\n  \n")),
        ("an empty fence", answered("```\n\n```")),
        ("an answer over the cap", answered(&huge)),
        (
            "an error result",
            vec![stdout(1, &init()), stdout(2, &error_result)],
        ),
        ("no result", vec![stdout(1, &init())]),
        ("no output", Vec::new()),
    ];
    for (name, lines) in cases {
        let started = fx.start("text").await.unwrap();
        fx.finish(started.run, lines, Some(RunOutcome::Succeeded))
            .await;
        let read = fx.revisions.read(started.run).await.unwrap();
        assert_eq!(read.state, RevisionState::Failed, "{name}");
        assert_eq!(
            read.failure.unwrap().code,
            "doc-revision-answer-invalid",
            "{name}"
        );
        assert_eq!(read.proposal, None, "{name}");
    }
    // the cap itself is fine
    let started = fx.start("text").await.unwrap();
    let edge = "x".repeat(256 * 1024);
    fx.finish(started.run, answered(&edge), Some(RunOutcome::Succeeded))
        .await;
    let read = fx.revisions.read(started.run).await.unwrap();
    assert_eq!(read.state, RevisionState::Ready);
}

#[tokio::test]
async fn runs_that_are_no_revisions_are_not_found_and_their_label_is_kept() {
    let fx = fixture().await;
    let not_found = (ErrorKind::NotFound, "doc-revision-not-found");
    let unknown = Id::from_uuid(uuid::Uuid::now_v7());
    let error = fx.revisions.read(unknown).await.unwrap_err();
    assert_eq!(code(&error), not_found);
    let error = fx.revisions.cancel(unknown).await.unwrap_err();
    assert_eq!(code(&error), not_found);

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
    let label = format!("doc-revision {}", fx.board);
    // the label of a revision on a run of the dispatcher is not enough
    let dispatch = DispatchRun {
        kind: RunKind::Plan,
        trigger: RunTrigger::Manual,
        subject_key: None,
        profile: RunProfile {
            id: None,
            name: String::from("medium"),
            agent: nullradix_domain::AgentKind::Claude,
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
    let planned = fx
        .runs
        .start_planned(fx.runs.next_id(), &label, &spec, Some(dispatch))
        .await
        .unwrap();
    // a ticket draft is no revision either
    let draft = fx
        .runs
        .start_planned(
            fx.runs.next_id(),
            &format!("ticket-draft {}", fx.board),
            &spec,
            None,
        )
        .await
        .unwrap();
    let started = fx.runner.specs.lock().unwrap().len();
    let padded = format!(" \t{label}");
    for reserved in [
        label.as_str(),
        padded.as_str(),
        "doc-revision nope",
        "doc-revision ",
    ] {
        let error = fx.runs.start(reserved, &spec).await.unwrap_err();
        assert_eq!(code(&error), (ErrorKind::Invalid, "run-label-reserved"));
    }
    assert_eq!(fx.runner.specs.lock().unwrap().len(), started);
    let other_label = fx.runs.start("doc-revisions", &spec).await.unwrap();
    for run in [plain.id(), planned.id(), draft.id(), other_label.id()] {
        let error = fx.revisions.read(run).await.unwrap_err();
        assert_eq!(code(&error), not_found);
        let error = fx.revisions.cancel(run).await.unwrap_err();
        assert_eq!(code(&error), not_found);
    }
    assert!(fx.runner.cancels.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_cancel_stops_a_running_revision_and_a_finished_one_is_a_conflict() {
    let fx = fixture().await;
    let started = fx.start("text").await.unwrap();
    fx.revisions.cancel(started.run).await.unwrap();
    assert_eq!(*fx.runner.cancels.lock().unwrap(), [started.run]);
    fx.finish(started.run, Vec::new(), Some(RunOutcome::Cancelled))
        .await;
    assert_eq!(
        fx.revisions.read(started.run).await.unwrap().state,
        RevisionState::Cancelled
    );
    let error = fx.revisions.cancel(started.run).await.unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "run-finished"));
    assert_eq!(fx.runner.cancels.lock().unwrap().len(), 1);
}
