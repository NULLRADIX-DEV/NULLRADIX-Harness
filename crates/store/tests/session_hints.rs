#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::commits::{CommitRequest, CommitsRead};
use nullradix_app::hooks::{HookService, SESSION_VAR, SessionHints};
use nullradix_app::projects::ProjectService;
use nullradix_app::repositories::{BranchCreation, Located, RunnerService};
use nullradix_app::review::{BranchChanges, BranchFile, FilePatch, ReviewRequest};
use nullradix_app::runs::{RunProgress, RunSpec, RunnerPort};
use nullradix_app::session_detail::{
    ChangeRequest, DiffRequest, FileDiff, SessionChanges, TranscriptChunk, TranscriptRead,
    TranscriptSource, TranscriptSummary,
};
use nullradix_app::sessions::SessionService;
use nullradix_app::worktrees::{
    CreatedWorktree, EnsureWorktree, EnsuredWorktree, NewWorktree, RemoveWorktree, WorktreeRemoval,
};
use nullradix_app::{AppError, ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{
    HookDetails, HookEvent, HookKind, Id, Repository, Run, SessionRef, Timestamp, Version,
};
use nullradix_store::Store;

/// Answers as `FolderRunner` does, but finding a repository never ends, as when git is slow.
struct SlowLocate;

#[async_trait]
impl RunnerPort for SlowLocate {
    async fn check(&self, spec: &RunSpec) -> Result<(), AppError> {
        common::FolderRunner.check(spec).await
    }

    async fn start(&self, run: Id<Run>, spec: &RunSpec) -> Result<u32, AppError> {
        common::FolderRunner.start(run, spec).await
    }

    async fn cancel(&self, run: Id<Run>) -> Result<(), AppError> {
        common::FolderRunner.cancel(run).await
    }

    async fn progress(
        &self,
        run: Id<Run>,
        after: i64,
        limit: u32,
    ) -> Result<RunProgress, AppError> {
        common::FolderRunner.progress(run, after, limit).await
    }

    async fn locate(&self, _path: &str) -> Result<Located, AppError> {
        std::future::pending().await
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

/// Keeps the repositories it was asked about and tells each the same.
#[derive(Default)]
struct Told(Mutex<Vec<Id<Repository>>>);

#[async_trait]
impl SessionHints for Told {
    async fn hint(&self, repository: Id<Repository>) -> Option<String> {
        self.0.lock().unwrap().push(repository);
        Some(String::from("the code is mapped"))
    }
}

struct Fixture {
    hooks: HookService,
    sessions: Arc<SessionService>,
    runners: Arc<RunnerService>,
    store: Arc<Store>,
    told: Arc<Told>,
    signal: ChangeSignal,
}

async fn fixture(port: Option<Arc<dyn RunnerPort>>) -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let runners = match port {
        Some(port) => Arc::new(
            RunnerService::start(
                store.clone(),
                store.clone(),
                port,
                Arc::new(SystemClock),
                Arc::new(UuidV7Generator),
                signal.clone(),
            )
            .await
            .unwrap(),
        ),
        None => common::runners(&store, &signal).await,
    };
    let sessions = Arc::new(SessionService::new(
        store.clone(),
        runners.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let told = Arc::new(Told::default());
    let hooks = HookService::new(store.clone(), Arc::new(SystemClock))
        .with_sessions(sessions.clone())
        .with_hints(told.clone());
    Fixture {
        hooks,
        sessions,
        runners,
        store,
        told,
        signal,
    }
}

fn start(serial: u128, session: &str, cwd: &str) -> HookEvent {
    HookEvent::new(
        Id::from_uuid(uuid::Uuid::from_u128(serial)),
        HookKind::SessionStart,
        SessionRef::parse(session).unwrap(),
        cwd,
        Timestamp::from_millis(1_791_626_400_000),
        HookDetails::default(),
    )
    .unwrap()
}

/// Points a board to `/work/arches`, so the repository is recorded.
async fn bind_arches(f: &Fixture) -> Id<Repository> {
    let ids = Arc::new(UuidV7Generator);
    let person = local_person(f.store.as_ref(), "anna", ids.as_ref(), &SystemClock)
        .await
        .unwrap();
    let projects = ProjectService::new(
        f.store.clone(),
        Arc::new(SystemClock),
        ids.clone(),
        f.signal.clone(),
    );
    let boards = BoardService::new(
        f.store.clone(),
        f.store.clone(),
        f.store.clone(),
        f.runners.clone(),
        Arc::new(SystemClock),
        ids,
        f.signal.clone(),
    );
    let project = projects.create("ARC", "Arches").await.unwrap();
    let board = boards.create(project.id(), "Main", &person).await.unwrap();
    boards
        .set_repository(
            project.id(),
            board.board.id(),
            f.runners.local().id(),
            "/work/arches",
            Version::INITIAL,
        )
        .await
        .unwrap()
        .board
        .repository()
        .unwrap()
}

#[tokio::test]
async fn a_session_start_never_waits_for_the_folder_to_be_found() {
    let f = fixture(Some(Arc::new(SlowLocate))).await;
    // the lookup of the folder never ends, and the answer comes all the same, with its variables
    let reply = tokio::time::timeout(
        Duration::from_secs(10),
        f.hooks.receive(&start(1, "slow", "/work/arches")),
    )
    .await
    .expect("the hook answer waited for the folder lookup")
    .unwrap();
    assert_eq!(reply.env.get(SESSION_VAR).map(String::as_str), Some("slow"));
    assert_eq!(reply.additional_context, None);
    assert!(
        f.told.0.lock().unwrap().is_empty(),
        "no repository, no hint"
    );
}

#[tokio::test]
async fn a_session_is_told_once_it_is_placed_in_its_repository() {
    let f = fixture(None).await;
    let repository = bind_arches(&f).await;
    // the first start finds no repository yet: the lookup runs behind it
    let first = f
        .hooks
        .receive(&start(1, "first", "/work/arches/web"))
        .await
        .unwrap();
    assert_eq!(first.additional_context, None);
    f.sessions.settled().await;
    let second = f
        .hooks
        .receive(&start(2, "second", "/work/arches/web"))
        .await
        .unwrap();
    assert_eq!(
        second.additional_context.as_deref(),
        Some("NULLRADIX code map: the code is mapped")
    );
    assert_eq!(
        second.env.get(SESSION_VAR).map(String::as_str),
        Some("second")
    );
    assert_eq!(*f.told.0.lock().unwrap(), vec![repository]);
    // a start outside any repository is never told
    let outside = f
        .hooks
        .receive(&start(3, "third", "/outside"))
        .await
        .unwrap();
    assert_eq!(outside.additional_context, None);
    assert_eq!(f.told.0.lock().unwrap().len(), 1);
}
