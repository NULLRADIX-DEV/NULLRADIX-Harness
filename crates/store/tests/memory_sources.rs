#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::memory::{
    AreaCount, GraphFilter, GraphLookup, GraphRows, MemoryActor, MemoryFilter, MemoryPage,
    MemoryPatch, MemoryRepository, MemoryService, MemoryView, MemoryWrite, ScopeFilter, ScopeInput,
    SourceFileState, VersionDetail, VersionPage,
};
use nullradix_app::memory_sources::{
    FileListing, FileText, MemorySourceRepository, MemorySourceService, SourceCounts, SourceFiles,
    SourceInput, SourcePatch, SourceProblem, SourceView, SyncOutcome, SyncRecord,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{
    AppError, Change, ChangeSignal, Clock, IdGenerator, SystemClock, UuidV7Generator,
};
use nullradix_domain::{
    Board, FolderRules, Id, MemoryEntry, MemoryKind, MemoryOrigin, MemoryRecord, MemoryScope,
    MemorySource, MemorySourceKind, MemoryState, Project, Revision, SOURCE_FILE_BYTES_MAX,
    SOURCE_FILES_MAX, SOURCE_GONE_NOTE, SOURCE_KEPT_NOTE, Timestamp, Version, source_path,
};
use nullradix_store::Store;
use tokio::sync::Notify;

struct Fixture {
    memory: Arc<MemoryService>,
    sources: Arc<MemorySourceService>,
    store: Arc<Store>,
    project: Id<Project>,
    board: Id<Board>,
    raw: sqlx::SqlitePool,
    signal: ChangeSignal,
    _dir: nullradix_testkit::TestDir,
}

/// Reads through the store, but the first read waits until the test lets it go.
struct Gated {
    inner: Arc<Store>,
    armed: AtomicBool,
    entered: Notify,
    release: Notify,
}

impl Gated {
    fn new(inner: Arc<Store>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            armed: AtomicBool::new(false),
            entered: Notify::new(),
            release: Notify::new(),
        })
    }
}

#[async_trait]
impl SourceFiles for Gated {
    async fn list(
        &self,
        path: &str,
        rules: Option<FolderRules>,
    ) -> Result<FileListing, SourceProblem> {
        SourceFiles::list(self.inner.as_ref(), path, rules).await
    }

    async fn read(
        &self,
        path: &str,
        rules: Option<FolderRules>,
        relative: &str,
    ) -> Result<FileText, AppError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            self.entered.notify_one();
            self.release.notified().await;
        }
        SourceFiles::read(self.inner.as_ref(), path, rules, relative).await
    }
}

/// A point the test can hold the first caller at until it lets go.
struct Gate {
    armed: AtomicBool,
    entered: Notify,
    release: Notify,
}

impl Gate {
    fn new(armed: bool) -> Self {
        Self {
            armed: AtomicBool::new(armed),
            entered: Notify::new(),
            release: Notify::new(),
        }
    }

    async fn pass(&self) {
        if self.armed.swap(false, Ordering::SeqCst) {
            self.entered.notify_one();
            self.release.notified().await;
        }
    }
}

/// Stores through the store, with the first recorded sync held before and after it is written.
struct Held {
    inner: Arc<Store>,
    before: Gate,
    after: Gate,
}

impl Held {
    fn new(inner: Arc<Store>, hold_before: bool, hold_after: bool) -> Arc<Self> {
        Arc::new(Self {
            inner,
            before: Gate::new(hold_before),
            after: Gate::new(hold_after),
        })
    }
}

#[async_trait]
impl MemorySourceRepository for Held {
    async fn list(&self) -> Result<Vec<SourceView>, AppError> {
        MemorySourceRepository::list(self.inner.as_ref()).await
    }

    async fn get(&self, id: Id<MemorySource>) -> Result<Option<SourceView>, AppError> {
        MemorySourceRepository::get(self.inner.as_ref(), id).await
    }

    async fn insert(&self, source: &MemorySource) -> Result<Change, AppError> {
        MemorySourceRepository::insert(self.inner.as_ref(), source).await
    }

    async fn update(&self, source: &MemorySource, previous: Version) -> Result<Change, AppError> {
        MemorySourceRepository::update(self.inner.as_ref(), source, previous).await
    }

    async fn delete(
        &self,
        id: Id<MemorySource>,
        expected: Version,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        MemorySourceRepository::delete(self.inner.as_ref(), id, expected, at).await
    }

    async fn counts(&self) -> Result<HashMap<Id<MemorySource>, SourceCounts>, AppError> {
        MemorySourceRepository::counts(self.inner.as_ref()).await
    }

    async fn record_sync(
        &self,
        id: Id<MemorySource>,
        outcome: &SyncRecord,
    ) -> Result<Option<Change>, AppError> {
        self.before.pass().await;
        let change = MemorySourceRepository::record_sync(self.inner.as_ref(), id, outcome).await;
        self.after.pass().await;
        change
    }
}

fn sources_over(
    store: &Arc<Store>,
    memory: &Arc<MemoryService>,
    signal: &ChangeSignal,
    files: Arc<dyn SourceFiles>,
) -> Arc<MemorySourceService> {
    Arc::new(MemorySourceService::new(
        store.clone(),
        store.clone(),
        files,
        memory.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ))
}

impl Fixture {
    fn over(&self, files: Arc<dyn SourceFiles>) -> Arc<MemorySourceService> {
        sources_over(&self.store, &self.memory, &self.signal, files)
    }
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .busy_timeout(std::time::Duration::from_mins(1)),
        )
        .await
        .unwrap();
    let signal = ChangeSignal::new();
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        common::runners(&store, &signal).await,
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let project = projects.create("ARC", "Arc").await.unwrap();
    let board = boards.create(project.id(), "Main", &person).await.unwrap();
    let memory = Arc::new(MemoryService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    Fixture {
        sources: sources_over(&store, &memory, &signal, store.clone()),
        memory,
        store,
        project: project.id(),
        board: board.board.id(),
        raw,
        signal,
        _dir: dir,
    }
}

const PERSON: MemoryActor = MemoryActor::Person;

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn global() -> ScopeInput {
    ScopeInput {
        scope: String::from("global"),
        ..ScopeInput::default()
    }
}

fn input(kind: &str, path: &Path) -> SourceInput {
    SourceInput {
        kind: kind.to_owned(),
        path: path.to_str().unwrap().to_owned(),
        scope: global(),
    }
}

/// A source stored without the sync that adding one does, so a test syncs when it wants.
async fn add(fx: &Fixture, kind: &str, path: &Path) -> SourceView {
    let source = MemorySource::new(
        Id::from_uuid(UuidV7Generator.next_uuid()),
        MemorySourceKind::parse(kind).unwrap(),
        source_path(path.to_str().unwrap()).unwrap(),
        MemoryScope::Global,
        SystemClock.now(),
    );
    MemorySourceRepository::insert(fx.store.as_ref(), &source)
        .await
        .unwrap();
    MemorySourceRepository::get(fx.store.as_ref(), source.id())
        .await
        .unwrap()
        .unwrap()
}

async fn sync(fx: &Fixture, source: &SourceView) -> SyncOutcome {
    fx.sources
        .sync(&PERSON, &source.source.id().to_string())
        .await
        .unwrap()
}

async fn entry(fx: &Fixture, source: &SourceView, relative: &str) -> MemoryRecord {
    let mut write =
        MemoryRepository::begin(fx.store.as_ref(), &nullradix_domain::Revision::person())
            .await
            .unwrap();
    write
        .source_entry(source.source.id(), relative)
        .await
        .unwrap()
        .unwrap()
        .record()
        .clone()
}

async fn files(fx: &Fixture) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM memory_entries WHERE origin = 'file'")
        .fetch_one(&fx.raw)
        .await
        .unwrap()
}

async fn detached(fx: &Fixture) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM memory_entries WHERE origin = 'file' AND source_id IS NULL",
    )
    .fetch_one(&fx.raw)
    .await
    .unwrap()
}

async fn in_state(fx: &Fixture, state: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM memory_entries WHERE state = ?")
        .bind(state)
        .fetch_one(&fx.raw)
        .await
        .unwrap()
}

async fn patch(fx: &Fixture, record: &MemoryRecord, patch: MemoryPatch) -> MemoryRecord {
    fx.memory
        .update(&PERSON, &record.id.to_string(), &patch, record.version)
        .await
        .unwrap()
        .entry
        .record()
        .clone()
}

#[tokio::test]
async fn a_doc_repo_becomes_doc_entries_without_git_and_node_modules() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# Alpha\nText\n");
    write(dir.path(), "sub/b.md", "no heading\n");
    write(dir.path(), ".git/c.md", "git\n");
    write(dir.path(), "node_modules/d.md", "pkg\n");
    write(dir.path(), "notes.txt", "text\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.added, 2);
    assert_eq!(outcome.report.skipped, 0);
    assert_eq!(outcome.source.source.record().last_error, None);
    assert!(outcome.source.source.record().last_synced_at.is_some());
    let a = entry(&fx, &source, "a.md").await;
    assert_eq!(a.title, "Alpha");
    assert_eq!(a.body, "# Alpha\nText\n");
    assert_eq!(a.kind, MemoryKind::Doc);
    assert_eq!(a.origin, MemoryOrigin::File);
    assert_eq!(a.state, MemoryState::Active);
    assert!(!a.always);
    assert_eq!(a.source.as_ref().unwrap().hash.len(), 64);
    assert_eq!(entry(&fx, &source, "sub/b.md").await.title, "b");
    assert_eq!(files(&fx).await, 2);
    let again = sync(&fx, &source).await;
    assert_eq!(again.report.unchanged, 2);
    assert_eq!(again.report.added + again.report.updated, 0);
    assert_eq!(entry(&fx, &source, "a.md").await.version, a.version);
}

#[tokio::test]
async fn a_skills_source_makes_one_doc_per_skill_folder_and_follows_its_file() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(
        dir.path(),
        "review/SKILL.md",
        "---\nname: Code review\ndescription: Use when asked to review a diff\n---\n# Steps\nLong text\n",
    );
    write(dir.path(), "review/references/guide.md", "# Guide\n");
    write(
        dir.path(),
        "review/scripts/run.sh",
        "# not a script entry\n",
    );
    write(
        dir.path(),
        "plain/SKILL.md",
        "# Plain\n\nDoes plain things.\n",
    );
    write(dir.path(), "loose.md", "# Loose\n");
    write(dir.path(), "tool.sh", "# loose script\n");
    write(dir.path(), "node_modules/pkg/SKILL.md", "# Pkg\n");
    let source = add(&fx, "skills", dir.path()).await;
    assert_eq!(source.source.record().kind, MemorySourceKind::Skills);
    let stored: String = sqlx::query_scalar("SELECT kind FROM memory_sources")
        .fetch_one(&fx.raw)
        .await
        .unwrap();
    assert_eq!(stored, "skills");
    let outcome = sync(&fx, &source).await;
    assert_eq!((outcome.report.added, outcome.report.skipped), (2, 0));
    assert_eq!(files(&fx).await, 2);
    let skill = entry(&fx, &source, "review/SKILL.md").await;
    assert_eq!(skill.kind, MemoryKind::Doc);
    assert_eq!(skill.origin, MemoryOrigin::File);
    assert_eq!(skill.title, "Code review");
    assert_eq!(skill.tags, ["skill"]);
    assert_eq!(
        skill.details.description.as_deref(),
        Some("Use when asked to review a diff")
    );
    let root = source.source.record().path.clone();
    assert_eq!(
        skill.body,
        format!(
            "Use when asked to review a diff\n\n- Folder: {root}\n- Skill file: review/SKILL.md"
        )
    );
    assert_eq!(entry(&fx, &source, "plain/SKILL.md").await.title, "plain");
    // the person's tags stay, the file's changes come in
    let edited = patch(
        &fx,
        &skill,
        MemoryPatch {
            tags: Some(vec![String::from("skill"), String::from("mine")]),
            ..MemoryPatch::default()
        },
    )
    .await;
    write(
        dir.path(),
        "review/SKILL.md",
        "---\nname: Code review\ndescription: Use for pull requests\n---\n",
    );
    assert_eq!(sync(&fx, &source).await.report.updated, 1);
    let after = entry(&fx, &source, "review/SKILL.md").await;
    assert_eq!(after.tags, edited.tags);
    assert!(after.body.starts_with("Use for pull requests\n"));
    // a removed folder archives its entry; a returning one makes it active again
    fs::remove_dir_all(dir.path().join("plain")).unwrap();
    let gone = sync(&fx, &source).await;
    assert_eq!(gone.report.archived, 1);
    let archived = entry(&fx, &source, "plain/SKILL.md").await;
    assert_eq!(archived.state, MemoryState::Archived);
    assert_eq!(archived.decision_note.as_deref(), Some(SOURCE_GONE_NOTE));
    write(
        dir.path(),
        "plain/SKILL.md",
        "# Plain\n\nDoes plain things.\n",
    );
    assert_eq!(sync(&fx, &source).await.report.restored, 1);
    assert_eq!(
        entry(&fx, &source, "plain/SKILL.md").await.state,
        MemoryState::Active
    );
}

#[tokio::test]
async fn a_scripts_source_makes_one_doc_per_script_with_its_usage_and_command() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(
        dir.path(),
        "ci/deploy.sh",
        "#!/bin/bash\n# Usage: deploy.sh <env>\n# Ships the build.\nset -e\n",
    );
    write(dir.path(), "clean.ps1", "<#\nRemoves build output\n#>\n");
    write(dir.path(), "tool.py", "print('hi')\n");
    write(dir.path(), "go.cmd", "@echo off\nREM Starts it\n");
    write(dir.path(), "notes.md", "# Notes\n");
    write(dir.path(), "data.txt", "text\n");
    write(dir.path(), "node_modules/dep/x.js", "// dep\n");
    write(dir.path(), ".git/hooks/pre.sh", "# hook\n");
    write(dir.path(), "big.sh", &format!("# {}\n", "x".repeat(70_000)));
    fs::write(dir.path().join("blob.sh"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
    let source = add(&fx, "scripts", dir.path()).await;
    let stored: String = sqlx::query_scalar("SELECT kind FROM memory_sources")
        .fetch_one(&fx.raw)
        .await
        .unwrap();
    assert_eq!(stored, "scripts");
    let outcome = sync(&fx, &source).await;
    // the big one and the binary are skipped and counted
    assert_eq!((outcome.report.added, outcome.report.skipped), (4, 2));
    assert_eq!(files(&fx).await, 4);
    let deploy = entry(&fx, &source, "ci/deploy.sh").await;
    assert_eq!(deploy.kind, MemoryKind::Doc);
    assert_eq!(deploy.title, "ci/deploy.sh");
    assert_eq!(deploy.tags, ["script"]);
    let root = source.source.record().path.clone();
    assert_eq!(
        deploy.body,
        format!(
            "Usage: deploy.sh <env>\nShips the build.\n\n- Folder: {root}\n- Run from the folder: `bash ci/deploy.sh`"
        )
    );
    assert_eq!(
        deploy.details.description.as_deref(),
        Some("Usage: deploy.sh <env>")
    );
    assert!(
        entry(&fx, &source, "tool.py")
            .await
            .body
            .contains("No usage comment in the script.")
    );
    // a removed script archives its entry
    fs::remove_file(dir.path().join("tool.py")).unwrap();
    assert_eq!(sync(&fx, &source).await.report.archived, 1);
    assert_eq!(
        entry(&fx, &source, "tool.py").await.state,
        MemoryState::Archived
    );
}

#[tokio::test]
async fn deleting_a_skills_or_scripts_source_archives_its_entries_kept_ones_too() {
    for (kind, file) in [("skills", "review/SKILL.md"), ("scripts", "deploy.sh")] {
        let fx = fixture().await;
        let dir = nullradix_testkit::tempdir();
        write(
            dir.path(),
            "review/SKILL.md",
            "# Review\n\nChecks a diff.\n",
        );
        write(dir.path(), "deploy.sh", "# Ships it\necho hi\n");
        write(
            dir.path(),
            "other/SKILL.md",
            "# Other\n\nDoes other things.\n",
        );
        let source = add(&fx, kind, dir.path()).await;
        sync(&fx, &source).await;
        let before = files(&fx).await;
        assert!(before > 0);
        // an edit by the person keeps the entry apart from the file
        let kept = entry(&fx, &source, file).await;
        patch(
            &fx,
            &kept,
            MemoryPatch {
                tags: Some(vec![String::from("mine")]),
                ..MemoryPatch::default()
            },
        )
        .await;
        let id = source.source.id().to_string();
        fx.sources
            .delete(&PERSON, &id, source.source.record().version)
            .await
            .unwrap();
        assert_eq!(in_state(&fx, "active").await, 0, "{kind}");
        assert_eq!(in_state(&fx, "archived").await, before, "{kind}");
    }
}

#[tokio::test]
async fn a_script_name_that_is_skipped_is_named_with_its_reason() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "fine.sh", "# fine\n");
    write(dir.path(), "a;b.sh", "# odd name\n");
    let source = add(&fx, "scripts", dir.path()).await;
    let outcome = sync(&fx, &source).await;
    assert_eq!((outcome.report.added, outcome.report.skipped), (1, 1));
    let warning = outcome.source.source.record().last_error.clone().unwrap();
    assert!(warning.contains("a;b.sh"), "{warning}");
    assert!(warning.contains("letters, digits"), "{warning}");
}

#[tokio::test]
async fn a_script_comment_with_a_secret_is_skipped_and_counted() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let secret = ["ghp", "_", "R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx"].concat();
    write(
        dir.path(),
        "leak.sh",
        &format!("# token {secret}\necho hi\n"),
    );
    write(dir.path(), "fine.sh", "# fine\n");
    let source = add(&fx, "scripts", dir.path()).await;
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.added, 1);
    assert_eq!(outcome.report.skipped_secrets, 1);
    assert_eq!(files(&fx).await, 1);
}

#[tokio::test]
async fn a_changed_file_replaces_title_and_body_but_keeps_what_the_person_set() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# Old\nold body\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    let before = entry(&fx, &source, "a.md").await;
    let edited = patch(
        &fx,
        &before,
        MemoryPatch {
            tags: Some(vec![String::from("mine")]),
            always: Some(true),
            kind: Some(String::from("rule")),
            scope: Some(ScopeInput {
                scope: String::from("project"),
                project: Some(String::from("ARC")),
                board: None,
            }),
            ..MemoryPatch::default()
        },
    )
    .await;
    write(dir.path(), "a.md", "# New\nnew body\n");
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.updated, 1);
    let after = entry(&fx, &source, "a.md").await;
    assert_eq!(after.title, "New");
    assert_eq!(after.body, "# New\nnew body\n");
    assert_ne!(
        after.source.as_ref().unwrap().hash,
        before.source.unwrap().hash
    );
    assert_eq!(after.tags, ["mine"]);
    assert!(after.always);
    assert_eq!(after.kind, MemoryKind::Rule);
    assert_eq!(after.scope, MemoryScope::Project(fx.project));
    assert_eq!(after.version, edited.version.next());
}

#[tokio::test]
async fn a_vanished_file_archives_its_entry_and_a_returning_file_revives_it() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\nbody\n");
    write(dir.path(), "b.md", "# B\nbody\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    fs::remove_file(dir.path().join("a.md")).unwrap();
    let gone = sync(&fx, &source).await;
    assert_eq!(gone.report.archived, 1);
    assert_eq!(gone.report.unchanged, 1);
    let archived = entry(&fx, &source, "a.md").await;
    assert_eq!(archived.state, MemoryState::Archived);
    assert_eq!(archived.decision_note.as_deref(), Some(SOURCE_GONE_NOTE));
    assert_eq!(entry(&fx, &source, "b.md").await.state, MemoryState::Active);
    let still = sync(&fx, &source).await;
    assert_eq!(still.report.archived, 0);
    write(dir.path(), "a.md", "# A\nbody\n");
    let back = sync(&fx, &source).await;
    assert_eq!(back.report.restored, 1);
    assert_eq!(back.report.updated, 0);
    let revived = entry(&fx, &source, "a.md").await;
    assert_eq!(revived.state, MemoryState::Active);
    assert_eq!(revived.decision_note, None);
}

#[tokio::test]
async fn an_entry_the_person_archived_stays_archived_while_its_file_is_there() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\nbody\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    let record = entry(&fx, &source, "a.md").await;
    fx.memory
        .archive(&PERSON, &record.id.to_string(), record.version)
        .await
        .unwrap();
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.restored + outcome.report.updated, 0);
    assert_eq!(
        entry(&fx, &source, "a.md").await.state,
        MemoryState::Archived
    );
    write(dir.path(), "a.md", "# A\nchanged\n");
    sync(&fx, &source).await;
    let after = entry(&fx, &source, "a.md").await;
    assert_eq!(after.state, MemoryState::Archived);
    assert_eq!(after.body, "# A\nchanged\n");
}

#[tokio::test]
async fn a_claude_md_makes_an_always_rule_that_the_person_may_switch_off() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "CLAUDE.md", "# Project rules\nBe kind.\n");
    let path = dir.path().join("CLAUDE.md");
    let source = add(&fx, "claude-md", &path).await;
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.added, 1);
    let rule = entry(&fx, &source, "CLAUDE.md").await;
    assert_eq!(rule.kind, MemoryKind::Rule);
    assert_eq!(rule.title, "Project rules");
    assert!(rule.always);
    patch(
        &fx,
        &rule,
        MemoryPatch {
            always: Some(false),
            ..MemoryPatch::default()
        },
    )
    .await;
    write(dir.path(), "CLAUDE.md", "# Project rules\nBe kinder.\n");
    sync(&fx, &source).await;
    let after = entry(&fx, &source, "CLAUDE.md").await;
    assert!(!after.always);
    assert_eq!(after.body, "# Project rules\nBe kinder.\n");
    fs::remove_file(&path).unwrap();
    let gone = sync(&fx, &source).await;
    assert_eq!(gone.report.archived, 1);
}

#[tokio::test]
async fn claude_memory_reads_memory_folders_skips_indexes_and_maps_types() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let root = dir.path().join("projects");
    write(&root, "proj1/memory/MEMORY.md", "# Index\n- [a](a.md)\n");
    write(
        &root,
        "proj1/memory/a.md",
        "---\nname: User likes tests\ntype: user\n---\nlikes tests\n",
    );
    write(
        &root,
        "proj1/memory/b.md",
        "---\nname: Be terse\ntype: feedback\n---\nterse\n",
    );
    write(
        &root,
        "proj2/memory/c.md",
        "---\nname: Ticket board\ntype: reference\n---\nsee board\n",
    );
    write(&root, "proj2/session.md", "# not a memory file\n");
    let source = add(&fx, "claude-memory", &root).await;
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.added, 3);
    let kinds = [
        (
            "proj1/memory/a.md",
            MemoryKind::Knowledge,
            "User likes tests",
        ),
        ("proj1/memory/b.md", MemoryKind::Experience, "Be terse"),
        ("proj2/memory/c.md", MemoryKind::Doc, "Ticket board"),
    ];
    for (path, kind, title) in kinds {
        let record = entry(&fx, &source, path).await;
        assert_eq!(record.kind, kind, "{path}");
        assert_eq!(record.title, title);
    }
    let one = root.join("proj1").join("memory");
    let narrow = add(&fx, "claude-memory", &one).await;
    assert_eq!(sync(&fx, &narrow).await.report.added, 2);
}

#[tokio::test]
async fn more_than_the_file_cap_stops_the_sync_and_archives_nothing() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    for n in 0..=SOURCE_FILES_MAX {
        write(dir.path(), &format!("f{n:04}.md"), &format!("text {n}\n"));
    }
    let source = add(&fx, "doc-repo", dir.path()).await;
    let outcome = sync(&fx, &source).await;
    assert!(outcome.report.truncated);
    assert_eq!(outcome.report.added, SOURCE_FILES_MAX as u64);
    assert_eq!(files(&fx).await, i64::try_from(SOURCE_FILES_MAX).unwrap());
    let warning = outcome.source.source.record().last_error.clone().unwrap();
    assert!(warning.contains("2000"), "{warning}");
    // one file fewer than the cap holds: the sync is whole again
    fs::remove_file(dir.path().join("f2000.md")).unwrap();
    let whole = sync(&fx, &source).await;
    assert!(!whole.report.truncated);
    assert_eq!(whole.report.unchanged, SOURCE_FILES_MAX as u64);
    assert_eq!(whole.source.source.record().last_error, None);
}

#[tokio::test]
async fn a_truncated_walk_never_archives_entries() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    for n in 0..SOURCE_FILES_MAX {
        write(dir.path(), &format!("f{n:04}.md"), "x\n");
    }
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    // 2000 files stay, 5 new ones sort first: the last five fall off the end
    for n in 0..5 {
        write(dir.path(), &format!("a{n}.md"), "new\n");
    }
    let outcome = sync(&fx, &source).await;
    assert!(outcome.report.truncated);
    assert_eq!(outcome.report.archived, 0);
    assert_eq!(in_state(&fx, "archived").await, 0);
}

#[tokio::test]
async fn a_file_over_256_kib_is_skipped_and_counted_and_one_at_the_limit_is_read() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let filler = |size: usize| format!("# T\n{}", "x".repeat(size - 4));
    write(dir.path(), "fits.md", &filler(SOURCE_FILE_BYTES_MAX));
    write(dir.path(), "big.md", &filler(SOURCE_FILE_BYTES_MAX + 1));
    let source = add(&fx, "doc-repo", dir.path()).await;
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.added, 1);
    assert_eq!(outcome.report.skipped, 1);
    assert_eq!(files(&fx).await, 1);
    let warning = outcome.source.source.record().last_error.clone().unwrap();
    assert!(warning.contains("1 files skipped"), "{warning}");
    // a file that grows past the limit keeps its entry as it was
    let before = entry(&fx, &source, "fits.md").await;
    write(dir.path(), "fits.md", &filler(SOURCE_FILE_BYTES_MAX + 1));
    let grown = sync(&fx, &source).await;
    assert_eq!(grown.report.skipped, 2);
    assert_eq!(grown.report.archived, 0);
    assert_eq!(entry(&fx, &source, "fits.md").await, before);
}

#[tokio::test]
async fn files_failing_the_entry_rules_are_skipped_and_counted() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "ok.md", "# Fine\n");
    write(dir.path(), "control.md", "bell \u{7} inside\n");
    write(dir.path(), "blank.md", "  \n\n");
    fs::write(dir.path().join("binary.md"), [0xff_u8, 0xfe, 0x00]).unwrap();
    let source = add(&fx, "doc-repo", dir.path()).await;
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.added, 1);
    assert_eq!(outcome.report.skipped, 3);
}

#[tokio::test]
async fn a_missing_folder_leaves_an_error_and_archives_nothing() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "docs/a.md", "# A\n");
    let docs = dir.path().join("docs");
    let source = add(&fx, "doc-repo", &docs).await;
    let first = sync(&fx, &source).await;
    let synced_at = first.source.source.record().last_synced_at;
    assert!(synced_at.is_some());
    fs::remove_dir_all(&docs).unwrap();
    let failed = sync(&fx, &source).await;
    assert_eq!(failed.report.archived, 0);
    let record = failed.source.source.record();
    assert!(
        record
            .last_error
            .as_deref()
            .unwrap()
            .contains("does not exist")
    );
    assert_eq!(record.last_synced_at, synced_at);
    assert_eq!(entry(&fx, &source, "a.md").await.state, MemoryState::Active);
    write(dir.path(), "docs/a.md", "# A\n");
    let healed = sync(&fx, &source).await;
    assert_eq!(healed.source.source.record().last_error, None);
}

#[tokio::test]
async fn a_folder_given_as_the_one_file_and_a_file_given_as_a_folder_say_so() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    let as_file = add(&fx, "claude-md", dir.path()).await;
    let outcome = sync(&fx, &as_file).await;
    let error = outcome.source.source.record().last_error.clone().unwrap();
    assert!(error.contains("not a file"), "{error}");
    let as_folder = add(&fx, "doc-repo", &dir.path().join("a.md")).await;
    let outcome = sync(&fx, &as_folder).await;
    let error = outcome.source.source.record().last_error.clone().unwrap();
    assert!(error.contains("not a folder"), "{error}");
}

#[tokio::test]
async fn sources_validate_their_input_and_refuse_a_second_one_for_a_path() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    for (kind, path, field, code) in [
        (
            "doc-repo",
            "relative/docs",
            "path",
            "memory-source-path-invalid",
        ),
        (
            "doc-repo",
            "\\\\server\\share\\docs",
            "path",
            "memory-source-path-invalid",
        ),
        (
            "doc-repo",
            "//server/share/docs",
            "path",
            "memory-source-path-invalid",
        ),
        ("doc-repo", "", "path", "memory-source-path-invalid"),
        ("zip", "/srv/docs", "kind", "memory-source-kind-invalid"),
    ] {
        let error = fx
            .sources
            .create(
                &PERSON,
                &SourceInput {
                    kind: kind.to_owned(),
                    path: path.to_owned(),
                    scope: global(),
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), code, "{path}");
        assert_eq!(error.fields()[0].field, field);
    }
    let long = format!("/{}", "a".repeat(4096));
    let error = fx
        .sources
        .create(
            &PERSON,
            &SourceInput {
                kind: String::from("doc-repo"),
                path: long,
                scope: global(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-source-path-invalid");
    let first = add(&fx, "doc-repo", dir.path()).await;
    let twice = fx
        .sources
        .create(&PERSON, &input("claude-memory", dir.path()))
        .await
        .unwrap_err();
    assert_eq!(twice.code(), "memory-source-exists");
    assert_eq!(first.source.record().version, Version::INITIAL);
    assert_eq!(fx.sources.list(&PERSON).await.unwrap().len(), 1);
}

#[tokio::test]
async fn sources_take_project_and_board_scopes_by_key_and_id() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let mut project = input("doc-repo", &dir.path().join("p"));
    project.scope = ScopeInput {
        scope: String::from("project"),
        project: Some(String::from("arc")),
        board: None,
    };
    let scoped = fx.sources.create(&PERSON, &project).await.unwrap();
    assert_eq!(
        scoped.source.record().scope,
        MemoryScope::Project(fx.project)
    );
    assert_eq!(scoped.project_key.as_deref(), Some("ARC"));
    let mut board = input("doc-repo", &dir.path().join("b"));
    board.scope = ScopeInput {
        scope: String::from("board"),
        project: None,
        board: Some(fx.board.to_string()),
    };
    let on_board = fx.sources.create(&PERSON, &board).await.unwrap();
    assert_eq!(
        on_board.source.record().scope,
        MemoryScope::Board {
            project: fx.project,
            board: fx.board
        }
    );
    let mut unknown = input("doc-repo", &dir.path().join("u"));
    unknown.scope = ScopeInput {
        scope: String::from("project"),
        project: Some(String::from("NOPE")),
        board: None,
    };
    assert_eq!(
        fx.sources
            .create(&PERSON, &unknown)
            .await
            .unwrap_err()
            .code(),
        "memory-scope-invalid"
    );
    assert_eq!(fx.sources.list(&PERSON).await.unwrap().len(), 2);
}

#[tokio::test]
async fn new_entries_of_a_source_take_its_scope() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    let mut scoped = input("doc-repo", dir.path());
    scoped.scope = ScopeInput {
        scope: String::from("project"),
        project: Some(String::from("ARC")),
        board: None,
    };
    let source = fx.sources.create(&PERSON, &scoped).await.unwrap();
    sync(&fx, &source).await;
    assert_eq!(
        entry(&fx, &source, "a.md").await.scope,
        MemoryScope::Project(fx.project)
    );
}

#[tokio::test]
async fn editing_and_deleting_a_source_are_guarded_by_its_version() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    let id = source.source.id().to_string();
    let version = source.source.record().version;
    sync(&fx, &source).await;
    // the sync's own bookkeeping never makes the person's version stale
    let moved = fx
        .sources
        .update(
            &PERSON,
            &id,
            &SourcePatch {
                kind: Some(String::from("claude-memory")),
                ..SourcePatch::default()
            },
            version,
        )
        .await
        .unwrap();
    assert_eq!(moved.source.record().kind.as_str(), "claude-memory");
    assert_eq!(moved.source.record().version, version.next());
    let stale = fx
        .sources
        .update(&PERSON, &id, &SourcePatch::default(), version)
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    let stale_delete = fx.sources.delete(&PERSON, &id, version).await.unwrap_err();
    assert_eq!(stale_delete.code(), "version-conflict");
    let other = nullradix_testkit::tempdir();
    let second = add(&fx, "doc-repo", other.path()).await;
    let clash = fx
        .sources
        .update(
            &PERSON,
            &second.source.id().to_string(),
            &SourcePatch {
                path: Some(dir.path().to_str().unwrap().to_owned()),
                ..SourcePatch::default()
            },
            second.source.record().version,
        )
        .await
        .unwrap_err();
    assert_eq!(clash.code(), "memory-source-exists");
    let missing = fx
        .sources
        .sync(&PERSON, "00000000-0000-0000-0000-000000000099")
        .await
        .unwrap_err();
    assert_eq!(missing.code(), "memory-source-not-found");
}

#[tokio::test]
async fn deleting_a_source_keeps_its_entries_as_plain_entries() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\nbody\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    let id = source.source.id().to_string();
    fx.sources
        .delete(&PERSON, &id, source.source.record().version)
        .await
        .unwrap();
    assert_eq!(detached(&fx).await, 1);
    assert_eq!(fx.sources.list(&PERSON).await.unwrap().len(), 0);
    let again = fx.sources.delete(&PERSON, &id, Version::INITIAL).await;
    assert_eq!(again.unwrap_err().code(), "memory-source-not-found");
    // a new source for the same folder starts over
    let fresh = add(&fx, "doc-repo", dir.path()).await;
    assert_eq!(sync(&fx, &fresh).await.report.added, 1);
}

#[tokio::test]
async fn agents_may_not_touch_sources_sync_export_or_import() {
    let fx = fixture().await;
    let agent = MemoryActor::Agent {
        writer: Some(String::from("run:r1")),
    };
    let dir = nullradix_testkit::tempdir();
    let id = "00000000-0000-0000-0000-000000000001";
    let denied = [
        fx.sources.list(&agent).await.map(|_| ()),
        fx.sources
            .create(&agent, &input("doc-repo", dir.path()))
            .await
            .map(|_| ()),
        fx.sources
            .update(&agent, id, &SourcePatch::default(), Version::INITIAL)
            .await
            .map(|_| ()),
        fx.sources.delete(&agent, id, Version::INITIAL).await,
        fx.sources.sync(&agent, id).await.map(|_| ()),
        fx.memory.export(&agent, ScopeFilter::Any).await.map(|_| ()),
        fx.memory.import(&agent, Vec::new()).await.map(|_| ()),
    ];
    for result in denied {
        assert_eq!(result.unwrap_err().code(), "decision-needs-person");
    }
    assert_eq!(fx.sources.list(&PERSON).await.unwrap().len(), 0);
}

#[tokio::test]
async fn an_edit_during_a_sync_keeps_the_persons_fields_and_the_files_text() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# Old\nold\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    let before = entry(&fx, &source, "a.md").await;
    write(dir.path(), "a.md", "# New\nnew\n");
    let gate = Gated::new(fx.store.clone());
    let slow = fx.over(gate.clone());
    gate.armed.store(true, Ordering::SeqCst);
    let id = source.source.id().to_string();
    let running = {
        let slow = slow.clone();
        let id = id.clone();
        tokio::spawn(async move { slow.sync(&PERSON, &id).await })
    };
    gate.entered.notified().await;
    // the sync has listed the file and holds its snapshot; the person edits now
    let edited = patch(
        &fx,
        &before,
        MemoryPatch {
            tags: Some(vec![String::from("mine")]),
            always: Some(true),
            ..MemoryPatch::default()
        },
    )
    .await;
    let busy = slow.sync(&PERSON, &id).await.unwrap_err();
    assert_eq!(busy.code(), "memory-sync-running");
    gate.release.notify_one();
    let outcome = running.await.unwrap().unwrap();
    assert_eq!(outcome.report.updated, 1);
    let after = entry(&fx, &source, "a.md").await;
    assert_eq!(after.title, "New");
    assert_eq!(after.body, "# New\nnew\n");
    assert_eq!(after.tags, ["mine"]);
    assert!(after.always);
    assert_eq!(after.version, edited.version.next());
    // the run is over: the source may be synced again
    assert_eq!(slow.sync(&PERSON, &id).await.unwrap().report.unchanged, 1);
}

#[tokio::test]
async fn an_archive_during_a_sync_survives_a_changed_file() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# Old\nold\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    let before = entry(&fx, &source, "a.md").await;
    write(dir.path(), "a.md", "# New\nnew\n");
    let gate = Gated::new(fx.store.clone());
    let slow = fx.over(gate.clone());
    gate.armed.store(true, Ordering::SeqCst);
    let id = source.source.id().to_string();
    let running = {
        let slow = slow.clone();
        tokio::spawn(async move { slow.sync(&PERSON, &id).await })
    };
    gate.entered.notified().await;
    fx.memory
        .archive(&PERSON, &before.id.to_string(), before.version)
        .await
        .unwrap();
    gate.release.notify_one();
    running.await.unwrap().unwrap();
    let after = entry(&fx, &source, "a.md").await;
    assert_eq!(after.state, MemoryState::Archived);
    assert_eq!(after.decision_note, None);
    assert_eq!(after.body, "# New\nnew\n");
}

#[tokio::test]
async fn an_edit_during_a_sync_survives_the_archiving_of_a_vanished_file() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    write(dir.path(), "b.md", "# B\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    let a = entry(&fx, &source, "a.md").await;
    fs::remove_file(dir.path().join("a.md")).unwrap();
    write(dir.path(), "b.md", "# B changed\n");
    let gate = Gated::new(fx.store.clone());
    let slow = fx.over(gate.clone());
    gate.armed.store(true, Ordering::SeqCst);
    let id = source.source.id().to_string();
    let running = {
        let slow = slow.clone();
        tokio::spawn(async move { slow.sync(&PERSON, &id).await })
    };
    gate.entered.notified().await;
    patch(
        &fx,
        &a,
        MemoryPatch {
            tags: Some(vec![String::from("kept")]),
            ..MemoryPatch::default()
        },
    )
    .await;
    gate.release.notify_one();
    let outcome = running.await.unwrap().unwrap();
    assert_eq!(outcome.report.archived, 1);
    let after = entry(&fx, &source, "a.md").await;
    assert_eq!(after.state, MemoryState::Archived);
    assert_eq!(after.tags, ["kept"]);
    assert_eq!(after.version, a.version.next().next());
}

#[tokio::test]
async fn a_person_archiving_before_the_sync_archives_leaves_no_marker() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    write(dir.path(), "b.md", "# B\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    let a = entry(&fx, &source, "a.md").await;
    fs::remove_file(dir.path().join("a.md")).unwrap();
    write(dir.path(), "b.md", "# B changed\n");
    let gate = Gated::new(fx.store.clone());
    let slow = fx.over(gate.clone());
    gate.armed.store(true, Ordering::SeqCst);
    let id = source.source.id().to_string();
    let running = {
        let slow = slow.clone();
        tokio::spawn(async move { slow.sync(&PERSON, &id).await })
    };
    gate.entered.notified().await;
    fx.memory
        .archive(&PERSON, &a.id.to_string(), a.version)
        .await
        .unwrap();
    gate.release.notify_one();
    let outcome = running.await.unwrap().unwrap();
    assert_eq!(outcome.report.archived, 0);
    let after = entry(&fx, &source, "a.md").await;
    assert_eq!(after.state, MemoryState::Archived);
    assert_eq!(after.decision_note, None);
    // the file comes back: the person's archive holds
    write(dir.path(), "a.md", "# A\n");
    let back = sync(&fx, &source).await;
    assert_eq!(back.report.restored, 0);
    assert_eq!(
        entry(&fx, &source, "a.md").await.state,
        MemoryState::Archived
    );
}

#[tokio::test]
async fn deleting_the_source_during_a_sync_stops_it_without_writing_entries() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    let gate = Gated::new(fx.store.clone());
    let slow = fx.over(gate.clone());
    gate.armed.store(true, Ordering::SeqCst);
    let id = source.source.id().to_string();
    let running = {
        let slow = slow.clone();
        let id = id.clone();
        tokio::spawn(async move { slow.sync(&PERSON, &id).await })
    };
    gate.entered.notified().await;
    fx.sources
        .delete(&PERSON, &id, source.source.record().version)
        .await
        .unwrap();
    gate.release.notify_one();
    let error = running.await.unwrap().unwrap_err();
    assert_eq!(error.code(), "memory-source-not-found");
    assert_eq!(files(&fx).await, 0);
}

#[tokio::test]
async fn sync_all_syncs_every_source_and_skips_none_that_fail() {
    let fx = fixture().await;
    let good = nullradix_testkit::tempdir();
    write(good.path(), "a.md", "# A\n");
    let gone = nullradix_testkit::tempdir();
    let missing = gone.path().join("missing");
    add(&fx, "doc-repo", &missing).await;
    let source = add(&fx, "doc-repo", good.path()).await;
    fx.sources.sync_all().await;
    assert_eq!(entry(&fx, &source, "a.md").await.state, MemoryState::Active);
    let sources = fx.sources.list(&PERSON).await.unwrap();
    assert!(
        sources
            .iter()
            .any(|view| view.source.record().last_error.is_some())
    );
}

#[tokio::test]
async fn the_store_lists_what_it_holds_of_a_sources_files() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    let files: Vec<SourceFileState> =
        MemoryRepository::source_files(fx.store.as_ref(), source.source.id())
            .await
            .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "a.md");
    assert_eq!(files[0].state, MemoryState::Active);
}

#[tokio::test]
async fn a_restored_gone_entry_stays_until_its_file_returns_and_goes_again() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\nbody\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    sync(&fx, &source).await;
    fs::remove_file(dir.path().join("a.md")).unwrap();
    assert_eq!(sync(&fx, &source).await.report.archived, 1);
    let gone = entry(&fx, &source, "a.md").await;
    assert_eq!(gone.decision_note.as_deref(), Some(SOURCE_GONE_NOTE));
    fx.memory
        .restore(&PERSON, &gone.id.to_string(), gone.version)
        .await
        .unwrap();
    // the file is still missing: the person's restore holds
    let again = sync(&fx, &source).await;
    assert_eq!(again.report.archived, 0);
    let kept = entry(&fx, &source, "a.md").await;
    assert_eq!(kept.state, MemoryState::Active);
    assert_eq!(kept.decision_note.as_deref(), Some(SOURCE_KEPT_NOTE));
    assert_eq!(sync(&fx, &source).await.report.archived, 0);
    // the file returns: the entry follows it again
    write(dir.path(), "a.md", "# A\nbody\n");
    sync(&fx, &source).await;
    let back = entry(&fx, &source, "a.md").await;
    assert_eq!(back.state, MemoryState::Active);
    assert_eq!(back.decision_note, None);
    fs::remove_file(dir.path().join("a.md")).unwrap();
    assert_eq!(sync(&fx, &source).await.report.archived, 1);
    assert_eq!(
        entry(&fx, &source, "a.md").await.decision_note.as_deref(),
        Some(SOURCE_GONE_NOTE)
    );
}

/// Lists through the store, but can show a walk that could not read everything.
struct Partial {
    inner: Arc<Store>,
    unread: AtomicBool,
    fail: AtomicBool,
    vanish: AtomicBool,
}

#[async_trait]
impl SourceFiles for Partial {
    async fn list(
        &self,
        path: &str,
        rules: Option<FolderRules>,
    ) -> Result<FileListing, SourceProblem> {
        let mut listing = SourceFiles::list(self.inner.as_ref(), path, rules).await?;
        if self.unread.load(Ordering::SeqCst) {
            listing.files.clear();
            listing.problems = 2;
        }
        Ok(listing)
    }

    async fn read(
        &self,
        path: &str,
        rules: Option<FolderRules>,
        relative: &str,
    ) -> Result<FileText, AppError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(AppError::internal(std::io::Error::other("disk on fire")));
        }
        if self.vanish.load(Ordering::SeqCst) {
            return Ok(FileText::Gone);
        }
        SourceFiles::read(self.inner.as_ref(), path, rules, relative).await
    }
}

fn partial(fx: &Fixture) -> (Arc<Partial>, Arc<MemorySourceService>) {
    let files = Arc::new(Partial {
        inner: fx.store.clone(),
        unread: AtomicBool::new(false),
        fail: AtomicBool::new(false),
        vanish: AtomicBool::new(false),
    });
    let service = fx.over(files.clone());
    (files, service)
}

#[tokio::test]
async fn a_walk_that_could_not_read_everything_archives_nothing_and_says_so() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    let (files, service) = partial(&fx);
    let id = source.source.id().to_string();
    service.sync(&PERSON, &id).await.unwrap();
    fs::remove_file(dir.path().join("a.md")).unwrap();
    files.unread.store(true, Ordering::SeqCst);
    let outcome = service.sync(&PERSON, &id).await.unwrap();
    assert_eq!(outcome.report.archived, 0);
    assert!(outcome.report.truncated);
    let warning = outcome.source.source.record().last_error.clone().unwrap();
    assert!(
        warning.contains("2 folders or files could not be read"),
        "{warning}"
    );
    assert_eq!(entry(&fx, &source, "a.md").await.state, MemoryState::Active);
    files.unread.store(false, Ordering::SeqCst);
    let whole = service.sync(&PERSON, &id).await.unwrap();
    assert_eq!(whole.report.archived, 1);
    assert_eq!(whole.source.source.record().last_error, None);
}

#[tokio::test]
async fn a_sync_failing_inside_leaves_its_error_on_the_source() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    let (files, service) = partial(&fx);
    files.fail.store(true, Ordering::SeqCst);
    let error = service
        .sync(&PERSON, &source.source.id().to_string())
        .await
        .unwrap_err();
    assert_eq!(error.code(), "internal");
    let stored = fx.sources.list(&PERSON).await.unwrap();
    let message = stored[0].source.record().last_error.clone().unwrap();
    assert!(message.contains("The sync failed"), "{message}");
}

fn held_service(fx: &Fixture, held: &Arc<Held>) -> Arc<MemorySourceService> {
    Arc::new(MemorySourceService::new(
        held.clone(),
        fx.store.clone(),
        fx.store.clone(),
        fx.memory.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        fx.signal.clone(),
    ))
}

fn spawn_sync(
    service: &Arc<MemorySourceService>,
    id: &str,
) -> tokio::task::JoinHandle<Result<SyncOutcome, AppError>> {
    let service = service.clone();
    let id = id.to_owned();
    tokio::spawn(async move { service.sync(&PERSON, &id).await })
}

#[tokio::test]
async fn a_source_that_shows_as_synced_takes_the_next_sync() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(
        dir.path(),
        "a.md",
        "# A
",
    );
    let source = add(&fx, "doc-repo", dir.path()).await;
    let held = Held::new(fx.store.clone(), false, true);
    let service = held_service(&fx, &held);
    let id = source.source.id().to_string();
    let first = spawn_sync(&service, &id);
    held.after.entered.notified().await;
    // the first sync shows in the store and has not returned yet
    let shown = MemorySourceRepository::get(fx.store.as_ref(), source.source.id())
        .await
        .unwrap()
        .unwrap();
    assert!(shown.source.record().last_synced_at.is_some());
    let next = spawn_sync(&service, &id);
    // the current-thread runtime lets the next sync start before the first one goes on
    tokio::task::yield_now().await;
    held.after.release.notify_one();
    assert_eq!(first.await.unwrap().unwrap().report.added, 1);
    assert_eq!(next.await.unwrap().unwrap().report.unchanged, 1);
}

#[tokio::test]
async fn a_sync_late_to_record_never_overwrites_the_record_of_a_later_one() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(
        dir.path(),
        "a.md",
        "# A
",
    );
    write(dir.path(), "big.md", &"x".repeat(SOURCE_FILE_BYTES_MAX + 1));
    let source = add(&fx, "doc-repo", dir.path()).await;
    let held = Held::new(fx.store.clone(), true, false);
    let service = held_service(&fx, &held);
    let id = source.source.id().to_string();
    // the first sync has read the folder with the big file and is about to record its warning
    let first = spawn_sync(&service, &id);
    held.before.entered.notified().await;
    fs::remove_file(dir.path().join("big.md")).unwrap();
    let mut second = spawn_sync(&service, &id);
    // the second sync must not record ahead of the first, so it is still waiting for its turn
    let ahead = tokio::time::timeout(Duration::from_millis(300), &mut second).await;
    assert!(
        ahead.is_err(),
        "the second sync recorded while the first was held"
    );
    held.before.release.notify_one();
    let first = first.await.unwrap().unwrap();
    assert_eq!(first.report.skipped, 1);
    second.await.unwrap().unwrap();
    let last = MemorySourceRepository::get(fx.store.as_ref(), source.source.id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(last.source.record().last_error, None);
}

#[tokio::test]
async fn a_new_source_is_added_at_once_and_synced_on_its_own() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(
        dir.path(),
        "a.md",
        "# A
",
    );
    write(
        dir.path(),
        "b.md",
        "# B
",
    );
    let mut changes = fx.signal.subscribe();
    let added = fx
        .sources
        .create(&PERSON, &input("doc-repo", dir.path()))
        .await
        .unwrap();
    // the answer does not wait for the files
    assert_eq!(added.source.record().last_synced_at, None);
    let synced = synced_source(&fx, &mut changes, added.source.id()).await;
    assert_eq!(synced.source.record().last_error, None);
    assert_eq!(files(&fx).await, 2);
    assert_eq!(sync(&fx, &added).await.report.unchanged, 2);
    let missing = fx
        .sources
        .create(&PERSON, &input("doc-repo", &dir.path().join("nowhere")))
        .await
        .unwrap();
    let failed = synced_source(&fx, &mut changes, missing.source.id()).await;
    let error = failed.source.record().last_error.clone().unwrap();
    assert!(error.contains("does not exist"), "{error}");
}

#[tokio::test]
async fn windows_spellings_of_one_path_are_one_source() {
    let fx = fixture().await;
    let create = |path: &'static str| {
        let sources = fx.sources.clone();
        async move {
            sources
                .create(
                    &PERSON,
                    &SourceInput {
                        kind: String::from("doc-repo"),
                        path: path.to_owned(),
                        scope: global(),
                    },
                )
                .await
        }
    };
    let first = create("C:\\Docs").await.unwrap();
    assert_eq!(first.source.record().path, "C:\\Docs");
    for same in ["c:\\docs", "C:/docs/", "c:/Docs//"] {
        assert_eq!(
            create(same).await.unwrap_err().code(),
            "memory-source-exists"
        );
    }
    let other = create("C:\\Docs\\sub").await.unwrap();
    let clash = fx
        .sources
        .update(
            &PERSON,
            &other.source.id().to_string(),
            &SourcePatch {
                path: Some(String::from("c:/DOCS")),
                ..SourcePatch::default()
            },
            other.source.record().version,
        )
        .await
        .unwrap_err();
    assert_eq!(clash.code(), "memory-source-exists");
    // moving a source onto its own path in another spelling is no clash
    let same = fx
        .sources
        .update(
            &PERSON,
            &first.source.id().to_string(),
            &SourcePatch {
                path: Some(String::from("c:/docs")),
                ..SourcePatch::default()
            },
            first.source.record().version,
        )
        .await
        .unwrap();
    assert_eq!(same.source.record().path, "C:\\docs");
}

/// The source once a sync has left its mark on it, by time or by error.
async fn synced_source(
    fx: &Fixture,
    changes: &mut tokio::sync::watch::Receiver<i64>,
    id: Id<MemorySource>,
) -> SourceView {
    loop {
        let view = MemorySourceRepository::get(fx.store.as_ref(), id)
            .await
            .unwrap()
            .unwrap();
        let record = view.source.record();
        if record.last_synced_at.is_some() || record.last_error.is_some() {
            return view;
        }
        changes.changed().await.unwrap();
    }
}

/// A kept entry: synced, its file removed, archived by the sync and restored by the person.
async fn kept_entry(fx: &Fixture, dir: &Path) -> (SourceView, MemoryRecord) {
    write(dir, "a.md", "# A\nbody\n");
    let source = add(fx, "doc-repo", dir).await;
    sync(fx, &source).await;
    fs::remove_file(dir.join("a.md")).unwrap();
    sync(fx, &source).await;
    let gone = entry(fx, &source, "a.md").await;
    fx.memory
        .restore(&PERSON, &gone.id.to_string(), gone.version)
        .await
        .unwrap();
    let kept = entry(fx, &source, "a.md").await;
    assert_eq!(kept.decision_note.as_deref(), Some(SOURCE_KEPT_NOTE));
    (source, kept)
}

#[tokio::test]
async fn a_kept_entry_whose_file_is_back_but_too_large_follows_the_file_again() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let (source, _) = kept_entry(&fx, dir.path()).await;
    write(
        dir.path(),
        "a.md",
        &format!("# A\n{}", "x".repeat(SOURCE_FILE_BYTES_MAX)),
    );
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.skipped, 1);
    let followed = entry(&fx, &source, "a.md").await;
    assert_eq!(followed.decision_note, None);
    assert_eq!(followed.state, MemoryState::Active);
    fs::remove_file(dir.path().join("a.md")).unwrap();
    assert_eq!(sync(&fx, &source).await.report.archived, 1);
}

#[tokio::test]
async fn a_kept_entry_whose_file_is_back_but_not_a_valid_entry_follows_the_file_again() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let (source, _) = kept_entry(&fx, dir.path()).await;
    write(dir.path(), "a.md", "bell \u{7} inside\n");
    assert_eq!(sync(&fx, &source).await.report.skipped, 1);
    assert_eq!(entry(&fx, &source, "a.md").await.decision_note, None);
    fs::remove_file(dir.path().join("a.md")).unwrap();
    assert_eq!(sync(&fx, &source).await.report.archived, 1);
}

#[tokio::test]
async fn a_listed_file_that_is_gone_when_read_leaves_the_sync_incomplete() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "a.md", "# A\n");
    write(dir.path(), "b.md", "# B\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    let (files, service) = partial(&fx);
    let id = source.source.id().to_string();
    service.sync(&PERSON, &id).await.unwrap();
    fs::remove_file(dir.path().join("b.md")).unwrap();
    files.vanish.store(true, Ordering::SeqCst);
    let outcome = service.sync(&PERSON, &id).await.unwrap();
    assert_eq!(outcome.report.archived, 0);
    assert!(outcome.report.truncated);
    let warning = outcome.source.source.record().last_error.clone().unwrap();
    assert!(
        warning.contains("1 folders or files could not be read"),
        "{warning}"
    );
    assert_eq!(entry(&fx, &source, "b.md").await.state, MemoryState::Active);
    files.vanish.store(false, Ordering::SeqCst);
    assert_eq!(service.sync(&PERSON, &id).await.unwrap().report.archived, 1);
}

/// The store, counting the writes it is asked to begin.
struct Counting {
    inner: Arc<Store>,
    begins: AtomicUsize,
}

#[async_trait]
impl MemoryRepository for Counting {
    async fn begin(&self, revision: &Revision) -> Result<Box<dyn MemoryWrite>, AppError> {
        self.begins.fetch_add(1, Ordering::SeqCst);
        MemoryRepository::begin(self.inner.as_ref(), revision).await
    }

    async fn versions(
        &self,
        id: Id<MemoryEntry>,
        before: Option<Version>,
        limit: u32,
    ) -> Result<VersionPage, AppError> {
        MemoryRepository::versions(self.inner.as_ref(), id, before, limit).await
    }

    async fn version(
        &self,
        id: Id<MemoryEntry>,
        version: Version,
    ) -> Result<Option<VersionDetail>, AppError> {
        MemoryRepository::version(self.inner.as_ref(), id, version).await
    }

    async fn prune_history(&self, now: Timestamp) -> Result<u64, AppError> {
        MemoryRepository::prune_history(self.inner.as_ref(), now).await
    }

    async fn get(&self, id: Id<MemoryEntry>) -> Result<Option<MemoryView>, AppError> {
        MemoryRepository::get(self.inner.as_ref(), id).await
    }

    async fn list(&self, filter: &MemoryFilter) -> Result<MemoryPage, AppError> {
        MemoryRepository::list(self.inner.as_ref(), filter).await
    }

    async fn count_by_area(&self, filter: &MemoryFilter) -> Result<Vec<AreaCount>, AppError> {
        MemoryRepository::count_by_area(self.inner.as_ref(), filter).await
    }

    async fn prompt_entries(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        now: Timestamp,
    ) -> Result<Vec<MemoryView>, AppError> {
        MemoryRepository::prompt_entries(self.inner.as_ref(), project, board, now).await
    }

    async fn prompt_unlisted(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        now: Timestamp,
    ) -> Result<usize, AppError> {
        MemoryRepository::prompt_unlisted(self.inner.as_ref(), project, board, now).await
    }

    async fn context_budget(&self, project: Id<Project>) -> Result<Option<usize>, AppError> {
        MemoryRepository::context_budget(self.inner.as_ref(), project).await
    }

    async fn set_context_budget(
        &self,
        project: Id<Project>,
        budget: Option<usize>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        MemoryRepository::set_context_budget(self.inner.as_ref(), project, budget, at).await
    }

    async fn source_files(
        &self,
        source: Id<MemorySource>,
    ) -> Result<Vec<SourceFileState>, AppError> {
        MemoryRepository::source_files(self.inner.as_ref(), source).await
    }

    async fn export_entries(&self, scope: ScopeFilter) -> Result<Vec<MemoryView>, AppError> {
        MemoryRepository::export_entries(self.inner.as_ref(), scope).await
    }

    async fn graph_nodes(&self, filter: &GraphFilter, limit: usize) -> Result<GraphRows, AppError> {
        MemoryRepository::graph_nodes(self.inner.as_ref(), filter, limit).await
    }

    async fn graph_lookup(
        &self,
        filter: &GraphFilter,
        limit: usize,
    ) -> Result<GraphLookup, AppError> {
        MemoryRepository::graph_lookup(self.inner.as_ref(), filter, limit).await
    }

    async fn bodies(
        &self,
        ids: &[Id<MemoryEntry>],
    ) -> Result<Vec<(Id<MemoryEntry>, String)>, AppError> {
        MemoryRepository::bodies(self.inner.as_ref(), ids).await
    }
}

#[tokio::test]
async fn a_sync_opens_no_write_for_a_kept_entry_whose_file_is_still_missing() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let (source, _) = kept_entry(&fx, dir.path()).await;
    let counting = Arc::new(Counting {
        inner: fx.store.clone(),
        begins: AtomicUsize::new(0),
    });
    let service = Arc::new(MemorySourceService::new(
        fx.store.clone(),
        counting.clone(),
        fx.store.clone(),
        fx.memory.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        fx.signal.clone(),
    ));
    let outcome = service
        .sync(&PERSON, &source.source.id().to_string())
        .await
        .unwrap();
    assert_eq!(outcome.report.archived, 0);
    assert_eq!(counting.begins.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_source_answers_with_the_counts_of_its_creation_not_of_its_first_sync() {
    let fx = fixture().await;
    for round in 0..20 {
        let dir = nullradix_testkit::tempdir();
        for name in ["a", "b", "c"] {
            write(
                dir.path(),
                &format!("{name}.md"),
                &format!("# {name}\nbody\n"),
            );
        }
        let created = fx
            .sources
            .create_described(&PERSON, &input("doc-repo", dir.path()))
            .await
            .unwrap();
        assert_eq!(
            (created.counts.active, created.counts.archived),
            (0, 0),
            "round {round}"
        );
        // the first sync still runs on its own
        let id = created.view.source.id();
        let mut active = 0;
        for _ in 0..200 {
            let listed = fx.sources.list_states(&PERSON).await.unwrap();
            active = listed
                .iter()
                .find(|state| state.view.source.id() == id)
                .map_or(0, |state| state.counts.active);
            if active == 3 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(active, 3, "round {round}");
    }
}

#[tokio::test]
async fn a_file_with_a_secret_is_skipped_counted_and_its_entry_stays_as_it_was() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let secret = ["ghp", "_", "R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx"].concat();
    write(dir.path(), "a.md", "# Alpha\nSafe text\n");
    write(dir.path(), "b.md", "# Beta\nAlso safe\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    assert_eq!(sync(&fx, &source).await.report.added, 2);
    let before = entry(&fx, &source, "a.md").await;
    write(dir.path(), "a.md", &format!("# Alpha\nnow with {secret}\n"));
    write(
        dir.path(),
        "c.md",
        "# Gamma\ndb_password = \"Tr0ub4dor&3xKq\"\n",
    );
    let outcome = sync(&fx, &source).await;
    let report = outcome.report;
    assert_eq!(report.skipped_secrets, 2);
    assert_eq!((report.added, report.updated, report.skipped), (0, 0, 0));
    assert_eq!(report.unchanged, 1);
    let kept = entry(&fx, &source, "a.md").await;
    assert_eq!(
        (kept.body.as_str(), kept.version),
        ("# Alpha\nSafe text\n", before.version)
    );
    assert_eq!(files(&fx).await, 2);
    let warning = outcome.source.source.record().last_error.clone().unwrap();
    assert!(
        warning.contains("2 files skipped, they look like they hold a secret: a.md, c.md."),
        "{warning}"
    );
    assert!(
        !warning.contains("R7kP2mXq9") && !warning.contains("Tr0ub4dor"),
        "{warning}"
    );
    // nothing of the secrets reached the table or the search index
    for text in ["R7kP2mXq9", "Tr0ub4dor"] {
        let found: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM memory_entries WHERE body LIKE ?")
                .bind(format!("%{text}%"))
                .fetch_one(&fx.raw)
                .await
                .unwrap();
        assert_eq!(found, 0, "{text}");
    }
    // the file is looked at again on every sync, and takes over once it is clean
    assert_eq!(sync(&fx, &source).await.report.skipped_secrets, 2);
    write(dir.path(), "a.md", "# Alpha\nRewritten\n");
    write(dir.path(), "c.md", "# Gamma\nclean\n");
    let fixed = sync(&fx, &source).await.report;
    assert_eq!(
        (fixed.updated, fixed.added, fixed.skipped_secrets),
        (1, 1, 0)
    );
    assert_eq!(
        entry(&fx, &source, "a.md").await.body,
        "# Alpha\nRewritten\n"
    );
}

#[tokio::test]
async fn a_sync_reads_why_how_description_and_origin_and_a_changed_file_replaces_them() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let first = "---\nname: Heredocs\ndescription: Escapes go through files\ntype: feedback\n\
                 originSessionId: 7f3e-aa\n---\nUse Edit for backslashes.\n\n**Why:** shells \
                 unescape them.\n\n**How to apply:** any edit with a backslash.\n";
    write(dir.path(), "memory/h.md", first);
    let source = add(&fx, "claude-memory", dir.path()).await;
    sync(&fx, &source).await;
    let stored = entry(&fx, &source, "memory/h.md").await;
    let details = &stored.details;
    assert_eq!(details.why.as_deref(), Some("shells unescape them."));
    assert_eq!(
        details.how_to_apply.as_deref(),
        Some("any edit with a backslash.")
    );
    assert_eq!(
        details.description.as_deref(),
        Some("Escapes go through files")
    );
    assert_eq!(
        details.origin_ref.as_ref().map(ToString::to_string),
        Some(String::from("claude-session:7f3e-aa"))
    );
    assert!(!stored.body.contains("**Why:**"), "{}", stored.body);
    // the same file again changes nothing
    let again = sync(&fx, &source).await;
    assert_eq!((again.report.unchanged, again.report.updated), (1, 0));
    // a changed file without the lines clears what it no longer says
    write(
        dir.path(),
        "memory/h.md",
        "---\nname: Heredocs\ntype: feedback\n---\nUse Edit.\n\n**Why:** new reason.\n",
    );
    assert_eq!(sync(&fx, &source).await.report.updated, 1);
    let after = entry(&fx, &source, "memory/h.md").await.details;
    assert_eq!(after.why.as_deref(), Some("new reason."));
    assert_eq!(after.how_to_apply, None);
    assert_eq!(after.description, None);
    assert_eq!(after.origin_ref, None);
}

#[tokio::test]
async fn a_file_with_a_secret_in_its_why_is_skipped_and_counted() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    let secret = ["ghp", "_", "R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx"].concat();
    write(
        dir.path(),
        "a.md",
        &format!("# A\nFine text.\n\n**Why:** use {secret} for it\n"),
    );
    write(dir.path(), "b.md", "# B\nFine.\n");
    let source = add(&fx, "doc-repo", dir.path()).await;
    let outcome = sync(&fx, &source).await;
    assert_eq!(outcome.report.added, 1);
    assert_eq!(outcome.report.skipped_secrets, 1);
}

#[tokio::test]
async fn skill_and_script_entries_stay_out_of_prompts_even_marked_always_or_retagged() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "review/SKILL.md", "# Review\n\nUse it.\n");
    let skills = add(&fx, "skills", dir.path()).await;
    let scripts_dir = nullradix_testkit::tempdir();
    write(scripts_dir.path(), "run.sh", "# Runs\n");
    let scripts = add(&fx, "scripts", scripts_dir.path()).await;
    let docs_dir = nullradix_testkit::tempdir();
    write(docs_dir.path(), "a.md", "# Alpha\nText\n");
    let docs = add(&fx, "doc-repo", docs_dir.path()).await;
    for source in [&skills, &scripts, &docs] {
        sync(&fx, source).await;
    }
    let skill = entry(&fx, &skills, "review/SKILL.md").await;
    patch(
        &fx,
        &skill,
        MemoryPatch {
            always: Some(true),
            tags: Some(vec![String::from("mine")]),
            ..MemoryPatch::default()
        },
    )
    .await;
    let titles: Vec<String> =
        MemoryRepository::prompt_entries(fx.store.as_ref(), None, None, SystemClock.now())
            .await
            .unwrap()
            .iter()
            .map(|view| view.entry.record().title.clone())
            .collect();
    assert_eq!(titles, ["Alpha"]);
    // still found by search and read
    assert_eq!(files(&fx).await, 3);
}

#[tokio::test]
async fn an_unchanged_second_sync_writes_nothing() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(dir.path(), "review/SKILL.md", "# Review\n\nUse it.\n");
    let source = add(&fx, "skills", dir.path()).await;
    sync(&fx, &source).await;
    let before = entry(&fx, &source, "review/SKILL.md").await;
    let versions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memory_versions")
        .fetch_one(&fx.raw)
        .await
        .unwrap();
    let again = sync(&fx, &source).await;
    assert_eq!(
        (
            again.report.added,
            again.report.updated,
            again.report.unchanged
        ),
        (0, 0, 1)
    );
    let after = entry(&fx, &source, "review/SKILL.md").await;
    assert_eq!(
        (after.version, after.updated_at),
        (before.version, before.updated_at)
    );
    let now: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memory_versions")
        .fetch_one(&fx.raw)
        .await
        .unwrap();
    assert_eq!(now, versions);
}
