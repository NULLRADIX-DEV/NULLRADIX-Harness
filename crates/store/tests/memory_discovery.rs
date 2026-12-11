#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::memory::{MemoryActor, MemoryService, ScopeInput};
use nullradix_app::memory_sources::{
    Discovery, DiscoveryEdit, DiscoveryEnvironment, DiscoveryFiles, DiscoveryRepository,
    DiscoveryTargets, FileListing, FileText, FoundFiles, MemorySourceService, ProjectRoots,
    SourceFiles, SourceInput, SourcePatch, SourceProblem, SourceState,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{AppError, Change, ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{
    DISCOVERED_PER_AREA_MAX, DiscoveryOrigin, FolderRules, IMPORT_DEPTH_MAX, MemorySourceKind,
    Timestamp, claude_folder_name, path_key, source_path,
};
use nullradix_store::Store;
use tokio::sync::Notify;

const PERSON: MemoryActor = MemoryActor::Person;
const AGENT: MemoryActor = MemoryActor::Agent { writer: None };

/// Projects and their folders as a test names them.
#[derive(Default)]
struct Targets(Mutex<Vec<ProjectRoots>>);

#[async_trait]
impl DiscoveryTargets for Targets {
    async fn projects(&self) -> Result<Vec<ProjectRoots>, AppError> {
        Ok(self.0.lock().unwrap().clone())
    }
}

struct World {
    dir: tempfile::TempDir,
    store: Arc<Store>,
    memory: Arc<MemoryService>,
    sources: Arc<MemorySourceService>,
    targets: Arc<Targets>,
    raw: sqlx::SqlitePool,
    signal: ChangeSignal,
}

impl World {
    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn config(&self) -> PathBuf {
        self.home().join(".claude")
    }

    fn repo(&self) -> PathBuf {
        self.dir.path().join("work").join("arches")
    }

    fn temp_area(&self) -> PathBuf {
        self.dir.path().join("tmp-area")
    }

    fn set_projects(&self, folders: &[&Path]) {
        self.set_areas(&[("ARC", folders)]);
    }

    /// The projects discovery looks at, each with the folders of its repositories.
    fn set_areas(&self, areas: &[(&str, &[&Path])]) {
        *self.targets.0.lock().unwrap() = areas
            .iter()
            .map(|(key, folders)| ProjectRoots {
                key: (*key).to_owned(),
                roots: folders.iter().map(|path| text(path)).collect(),
            })
            .collect();
    }

    fn other_repo(&self) -> PathBuf {
        self.dir.path().join("work").join("bravo")
    }

    async fn entry_scopes(&self) -> Vec<(String, String)> {
        sqlx::query_as(
            "SELECT s.path, e.scope FROM memory_entries e
             JOIN memory_sources s ON s.id = e.source_id ORDER BY s.path",
        )
        .fetch_all(&self.raw)
        .await
        .unwrap()
    }

    /// A service over the same store with the doubles a test needs.
    fn service(
        &self,
        discovery_files: Arc<dyn DiscoveryFiles>,
        records: Arc<dyn DiscoveryRepository>,
        source_files: Arc<dyn SourceFiles>,
    ) -> Arc<MemorySourceService> {
        build(
            self.dir.path(),
            &Parts {
                store: &self.store,
                memory: &self.memory,
                signal: &self.signal,
                targets: &self.targets,
            },
            Doubles {
                discovery_files,
                records,
                source_files,
            },
        )
    }

    async fn states(&self) -> Vec<SourceState> {
        self.sources.list_states(&PERSON).await.unwrap()
    }

    async fn state_of(&self, path: &Path) -> SourceState {
        let key = path_key(&canon(path));
        let found = self
            .states()
            .await
            .into_iter()
            .find(|state| path_key(&state.view.source.record().path) == key);
        assert!(found.is_some(), "no source for {}", path.display());
        found.unwrap()
    }

    async fn has_source(&self, path: &Path) -> bool {
        let key = path_key(&canon(path));
        self.states()
            .await
            .iter()
            .any(|state| path_key(&state.view.source.record().path) == key)
    }

    async fn entries(&self, state: &str) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM memory_entries WHERE state = ?")
            .bind(state)
            .fetch_one(&self.raw)
            .await
            .unwrap()
    }
}

struct Doubles {
    discovery_files: Arc<dyn DiscoveryFiles>,
    records: Arc<dyn DiscoveryRepository>,
    source_files: Arc<dyn SourceFiles>,
}

/// What a service is built over.
struct Parts<'a> {
    store: &'a Arc<Store>,
    memory: &'a Arc<MemoryService>,
    signal: &'a ChangeSignal,
    targets: &'a Arc<Targets>,
}

fn build(root: &Path, parts: &Parts<'_>, doubles: Doubles) -> Arc<MemorySourceService> {
    let environment = DiscoveryEnvironment {
        config_dir: Some(text(&root.join("home").join(".claude"))),
        home: Some(text(&root.join("home"))),
        temp_dirs: vec![text(&root.join("tmp-area"))],
    };
    Arc::new(
        MemorySourceService::new(
            parts.store.clone(),
            parts.store.clone(),
            doubles.source_files,
            parts.memory.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            parts.signal.clone(),
        )
        .with_discovery(Discovery::new(
            doubles.records,
            doubles.discovery_files,
            parts.targets.clone(),
            environment,
        )),
    )
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

fn canon(path: &Path) -> String {
    source_path(&text(path)).unwrap()
}

fn write(root: &Path, relative: &str, body: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .busy_timeout(Duration::from_mins(1)),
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
    projects.create("ARC", "Arc").await.unwrap();
    projects.create("BRA", "Bravo").await.unwrap();
    let memory = Arc::new(MemoryService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let targets = Arc::new(Targets::default());
    let sources = build(
        dir.path(),
        &Parts {
            store: &store,
            memory: &memory,
            signal: &signal,
            targets: &targets,
        },
        Doubles {
            discovery_files: store.clone(),
            records: store.clone(),
            source_files: store.clone(),
        },
    );
    World {
        dir,
        store,
        memory,
        sources,
        targets,
        raw,
        signal,
    }
}

/// Lays out a repository, Claude Code's folders and the files they import.
fn lay_out(world: &World) {
    let home = world.home();
    let repo = world.repo();
    write(
        &home,
        ".claude/CLAUDE.md",
        "# Global rules\nStyle: @notes/style.md and @~/shared/team.md\n",
    );
    write(&home, ".claude/notes/style.md", "# Style\nBe brief.\n");
    write(&home, "shared/team.md", "# Team\nTalk early.\n");
    write(
        &repo,
        "CLAUDE.md",
        "# Arches\nPrivate rules: @../doc/Rules.md\n",
    );
    write(&repo, "web/CLAUDE.md", "# Web\nUse TypeScript.\n");
    write(&repo, "node_modules/pkg/CLAUDE.md", "# Skipped\n");
    write(&repo, ".git/CLAUDE.md", "# Skipped\n");
    write(&repo, ".remember/day.md", "# Day\nDid things.\n");
    write(&repo, "README.md", "# Not a rule\n");
    write(
        world.dir.path(),
        "work/doc/Rules.md",
        "# Private rules\nKeep secrets.\n",
    );
    let memory = home
        .join(".claude/projects")
        .join(claude_folder_name(&text(&repo)))
        .join("memory");
    write(&memory, "note.md", "# A note\nRemember this.\n");
    write(&memory, "MEMORY.md", "- [A note](note.md)\n");
    world.set_projects(&[&repo]);
}

#[tokio::test]
async fn sources_are_found_for_general_and_the_project_with_their_imports() {
    let world = world().await;
    lay_out(&world);
    let report = world.sources.discover().await.unwrap();
    assert_eq!((report.found, report.added, report.missing), (8, 8, 0));
    let (home, repo) = (world.home(), world.repo());
    let origin = |state: &SourceState| state.discovered.as_ref().unwrap().origin;
    let from = |state: &SourceState| state.discovered.as_ref().unwrap().from.clone();

    let global = world.state_of(&home.join(".claude/CLAUDE.md")).await;
    assert_eq!(origin(&global), DiscoveryOrigin::UserClaudeMd);
    assert_eq!(global.view.source.record().kind, MemorySourceKind::ClaudeMd);
    assert_eq!(global.view.project_key, None);
    assert_eq!(global.counts.active, 1);

    let style = world.state_of(&home.join(".claude/notes/style.md")).await;
    assert_eq!(origin(&style), DiscoveryOrigin::Import);
    assert_eq!(from(&style), Some(canon(&home.join(".claude/CLAUDE.md"))));
    assert_eq!(style.view.project_key, None);
    // ~/ stands for the home folder
    world.state_of(&home.join("shared/team.md")).await;

    let root = world.state_of(&repo.join("CLAUDE.md")).await;
    assert_eq!(origin(&root), DiscoveryOrigin::RepositoryClaudeMd);
    assert_eq!(root.view.project_key.as_deref(), Some("ARC"));
    world.state_of(&repo.join("web/CLAUDE.md")).await;
    // an import may leave the repository
    let outside = world
        .state_of(&world.dir.path().join("work/doc/Rules.md"))
        .await;
    assert_eq!(origin(&outside), DiscoveryOrigin::Import);
    assert_eq!(outside.view.project_key.as_deref(), Some("ARC"));
    // it leaves the repository, so it starts switched off and makes no entry
    let found = outside.discovered.as_ref().unwrap();
    assert!(found.off && found.outside);
    assert_eq!(outside.counts.active, 0);
    let remember = world.state_of(&repo.join(".remember")).await;
    assert_eq!(origin(&remember), DiscoveryOrigin::Remember);
    assert_eq!(
        remember.view.source.record().kind,
        MemorySourceKind::DocRepo
    );
    let memory = home
        .join(".claude/projects")
        .join(claude_folder_name(&text(&repo)))
        .join("memory");
    let notes = world.state_of(&memory).await;
    assert_eq!(origin(&notes), DiscoveryOrigin::ClaudeMemory);
    // the MEMORY.md index is no entry
    assert_eq!(notes.counts.active, 1);

    // folders that are skipped, and other files, are no sources
    assert!(
        !world
            .has_source(&repo.join("node_modules/pkg/CLAUDE.md"))
            .await
    );
    assert!(!world.has_source(&repo.join(".git/CLAUDE.md")).await);
    assert!(!world.has_source(&repo.join("README.md")).await);

    // rules from CLAUDE.md files go into every prompt of their scope
    let always: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM memory_entries WHERE kind = 'rule' AND always = 1",
    )
    .fetch_one(&world.raw)
    .await
    .unwrap();
    assert_eq!(always, 5);
    let global_rules: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM memory_entries WHERE scope = 'global' AND always = 1",
    )
    .fetch_one(&world.raw)
    .await
    .unwrap();
    assert_eq!(global_rules, 3);
}

#[tokio::test]
async fn a_second_search_changes_nothing() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let report = world.sources.discover().await.unwrap();
    assert_eq!((report.found, report.added, report.missing), (8, 0, 0));
    assert_eq!(world.states().await.len(), 8);
    assert_eq!(world.entries("active").await, 7);
}

#[tokio::test]
async fn a_source_the_person_switched_off_stays_off_after_rediscovery() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let root = world.repo().join("CLAUDE.md");
    let id = world.state_of(&root).await.view.source.id().to_string();
    let off = world
        .sources
        .set_enabled(&PERSON, &id, false)
        .await
        .unwrap();
    assert!(off.discovered.as_ref().unwrap().off);
    assert_eq!((off.counts.active, off.counts.archived), (0, 1));
    assert_eq!(world.entries("archived").await, 1);

    // a search, a sync of everything and another search bring nothing back
    world.sources.discover().await.unwrap();
    world.sources.sync_all().await;
    world.sources.discover().await.unwrap();
    let still = world.state_of(&root).await;
    assert!(still.discovered.as_ref().unwrap().off);
    assert_eq!((still.counts.active, still.counts.archived), (0, 1));
    assert_eq!(world.entries("archived").await, 1);

    // the file changes while the source is off: its entry stays archived
    write(
        &world.repo(),
        "CLAUDE.md",
        "# Arches\nChanged @../doc/Rules.md\n",
    );
    world.sources.sync_all().await;
    assert_eq!(world.state_of(&root).await.counts.active, 0);

    let on = world.sources.set_enabled(&PERSON, &id, true).await.unwrap();
    assert_eq!((on.counts.active, on.counts.archived), (1, 0));
    assert!(!on.discovered.unwrap().off);
}

#[tokio::test]
async fn a_switch_made_while_a_search_runs_survives_it() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let root = world.repo().join("CLAUDE.md");
    let hooked = Arc::new(SwitchesBeforeWriting {
        inner: world.store.clone(),
        path: path_key(&canon(&root)),
        armed: AtomicBool::new(true),
    });
    let service = world.service(world.store.clone(), hooked, world.store.clone());
    service.discover().await.unwrap();
    let state = world.state_of(&root).await;
    assert!(
        state.discovered.as_ref().unwrap().off,
        "the search wrote over the switch"
    );
    // the next regular sync archives the entry of the switched source
    service.sync_all().await;
    assert_eq!(world.state_of(&root).await.counts.active, 0);
}

/// Lets a person's switch land after a search read the row and before it writes.
struct SwitchesBeforeWriting {
    inner: Arc<Store>,
    path: String,
    armed: AtomicBool,
}

#[async_trait]
impl DiscoveryRepository for SwitchesBeforeWriting {
    async fn read(&self) -> Result<Option<String>, AppError> {
        DiscoveryRepository::read(self.inner.as_ref()).await
    }

    async fn edit(
        &self,
        edit: &DiscoveryEdit<'_>,
        at: Timestamp,
    ) -> Result<(String, Option<Change>), AppError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            let path = self.path.clone();
            let flip = move |text: Option<&str>| -> Result<String, AppError> {
                let mut value: serde_json::Value = serde_json::from_str(text.unwrap()).unwrap();
                value["sources"][&path]["off"] = serde_json::Value::Bool(true);
                Ok(value.to_string())
            };
            DiscoveryRepository::edit(self.inner.as_ref(), &flip, at).await?;
        }
        DiscoveryRepository::edit(self.inner.as_ref(), edit, at).await
    }

    async fn reset(&self, at: Timestamp) -> Result<Option<Change>, AppError> {
        DiscoveryRepository::reset(self.inner.as_ref(), at).await
    }
}

#[tokio::test]
async fn an_import_cycle_ends_and_every_file_is_one_source() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Root\n@a.md\n");
    write(&repo, "a.md", "# A\n@b.md and @CLAUDE.md\n");
    write(&repo, "b.md", "# B\n@a.md @b.md @c.md\n");
    write(&repo, "c.md", "# C\n@CLAUDE.md\n");
    world.set_projects(&[&repo]);
    let report = tokio::time::timeout(Duration::from_secs(30), world.sources.discover())
        .await
        .expect("a discovery ends")
        .unwrap();
    assert_eq!(report.found, 4);
    assert_eq!(world.states().await.len(), 4);
}

#[tokio::test]
async fn imports_are_followed_a_few_hops_only_and_missing_files_are_left_out() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Root\n@missing.md @i1.md\n");
    for hop in 1..=IMPORT_DEPTH_MAX + 2 {
        write(
            &repo,
            &format!("i{hop}.md"),
            &format!("# {hop}\n@i{}.md\n", hop + 1),
        );
    }
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    // the root and its first five hops
    assert_eq!(world.states().await.len(), 1 + IMPORT_DEPTH_MAX);
    assert!(
        world
            .has_source(&repo.join(format!("i{IMPORT_DEPTH_MAX}.md")))
            .await
    );
    assert!(
        !world
            .has_source(&repo.join(format!("i{}.md", IMPORT_DEPTH_MAX + 1)))
            .await
    );
    assert!(!world.has_source(&repo.join("missing.md")).await);
}

#[tokio::test]
async fn the_sources_of_one_area_are_bounded() {
    let world = world().await;
    let repo = world.repo();
    // four indexes of 64 imports each are 256 files: more than an area takes
    let mut root = String::from("# Root\n");
    for index in 0..4 {
        writeln!(root, "@idx{index}.md").unwrap();
        let mut leaves = format!("# Index {index}\n");
        for leaf in 0..64 {
            writeln!(leaves, "@leaf-{index}-{leaf}.md").unwrap();
            write(&repo, &format!("leaf-{index}-{leaf}.md"), "# Leaf\n");
        }
        write(&repo, &format!("idx{index}.md"), &leaves);
    }
    write(&repo, "CLAUDE.md", &root);
    world.set_projects(&[&repo]);
    let report = world.sources.discover().await.unwrap();
    assert_eq!(
        usize::try_from(report.found).unwrap(),
        DISCOVERED_PER_AREA_MAX
    );
    assert_eq!(world.states().await.len(), DISCOVERED_PER_AREA_MAX);
    // a search that stopped at a limit does not call what it did not reach lost
    let again = world.sources.discover().await.unwrap();
    assert_eq!(again.missing, 0);
}

#[tokio::test]
async fn temporary_repositories_and_empty_memory_folders_are_skipped() {
    let world = world().await;
    let home = world.home();
    let temp_repo = world.temp_area().join("scratch");
    write(&temp_repo, "CLAUDE.md", "# Temporary\n");
    write(&temp_repo, ".remember/day.md", "# Day\n");
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    // a memory folder holding only the index, and an empty .remember folder
    let memory = home
        .join(".claude/projects")
        .join(claude_folder_name(&text(&repo)))
        .join("memory");
    write(&memory, "MEMORY.md", "- nothing\n");
    fs::create_dir_all(repo.join(".remember")).unwrap();
    let temp_memory = home
        .join(".claude/projects")
        .join(claude_folder_name(&text(&temp_repo)))
        .join("memory");
    write(&temp_memory, "note.md", "# Temporary note\n");
    world.set_projects(&[&temp_repo, &repo]);
    let report = world.sources.discover().await.unwrap();
    assert_eq!(report.found, 1);
    assert!(world.has_source(&repo.join("CLAUDE.md")).await);
    assert!(!world.has_source(&temp_repo.join("CLAUDE.md")).await);
    assert!(!world.has_source(&temp_repo.join(".remember")).await);
    assert!(!world.has_source(&temp_memory).await);
    assert!(!world.has_source(&memory).await);
    assert!(!world.has_source(&repo.join(".remember")).await);

    // a memory folder that gains a note is found by the next search
    write(&memory, "note.md", "# Now there is one\n");
    world.sources.discover().await.unwrap();
    assert_eq!(world.state_of(&memory).await.counts.active, 1);
}

#[tokio::test]
async fn a_memory_folder_is_found_under_another_letter_case_of_its_name() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    let name = claude_folder_name(&text(&repo));
    let other = name.to_uppercase();
    let memory = world.config().join("projects").join(&other).join("memory");
    write(&memory, "note.md", "# Note\n");
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    assert_eq!(world.state_of(&memory).await.counts.active, 1);
}

#[tokio::test]
async fn a_linked_folder_is_not_entered() {
    let world = world().await;
    let repo = world.repo();
    let outside = world.dir.path().join("outside");
    write(&outside, "CLAUDE.md", "# Outside\n");
    write(&repo, "CLAUDE.md", "# Real\n");
    make_dir_link(&outside, &repo.join("linked"));
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    assert_eq!(world.states().await.len(), 1);
    assert!(!world.has_source(&outside.join("CLAUDE.md")).await);
    assert!(!world.has_source(&repo.join("linked/CLAUDE.md")).await);
}

#[tokio::test]
#[cfg_attr(
    windows,
    ignore = "creating a file symlink needs the symlink privilege of Windows"
)]
async fn a_linked_file_is_neither_found_nor_imported() {
    let world = world().await;
    let repo = world.repo();
    let outside = world.dir.path().join("outside");
    write(&outside, "secret.md", "# Secret\n");
    write(&outside, "CLAUDE.md", "# Outside rules\n");
    write(&repo, "plain.md", "# Plain\n");
    make_file_link(
        &outside.join("CLAUDE.md"),
        &repo.join("sub").join("CLAUDE.md"),
    );
    make_file_link(&outside.join("secret.md"), &repo.join("secret.md"));
    write(&repo, "CLAUDE.md", "# Real\n@secret.md @plain.md\n");
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    assert!(world.has_source(&repo.join("CLAUDE.md")).await);
    assert!(world.has_source(&repo.join("plain.md")).await);
    assert!(!world.has_source(&repo.join("secret.md")).await);
    assert!(!world.has_source(&repo.join("sub/CLAUDE.md")).await);
    assert_eq!(world.states().await.len(), 2);
}

#[cfg(unix)]
fn make_dir_link(target: &Path, link: &Path) {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn make_dir_link(target: &Path, link: &Path) {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let made = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[cfg(unix)]
fn make_file_link(target: &Path, link: &Path) {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn make_file_link(target: &Path, link: &Path) {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::windows::fs::symlink_file(target, link).unwrap();
}

#[tokio::test]
async fn a_source_added_by_hand_stays_the_persons() {
    let world = world().await;
    lay_out(&world);
    let root = world.repo().join("CLAUDE.md");
    let own = world
        .sources
        .create(
            &PERSON,
            &SourceInput {
                kind: String::from("claude-md"),
                path: text(&root),
                scope: ScopeInput {
                    scope: String::from("global"),
                    ..ScopeInput::default()
                },
            },
        )
        .await
        .unwrap();
    world.sources.discover().await.unwrap();
    let state = world.state_of(&root).await;
    assert!(state.discovered.is_none());
    assert_eq!(state.view.source.record().scope, own.source.record().scope);
    // it can be changed and removed as before, and cannot be switched
    let id = own.source.id().to_string();
    let error = world
        .sources
        .set_enabled(&PERSON, &id, false)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-source-not-discovered");
    world
        .sources
        .update(
            &PERSON,
            &id,
            &SourcePatch {
                kind: Some(String::from("doc-repo")),
                ..SourcePatch::default()
            },
            own.source.record().version,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_discovered_source_is_switched_not_edited_or_deleted_and_never_by_an_agent() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let state = world.state_of(&world.repo().join("CLAUDE.md")).await;
    let id = state.view.source.id().to_string();
    let version = state.view.source.record().version;
    let edit = world
        .sources
        .update(
            &PERSON,
            &id,
            &SourcePatch {
                path: Some(text(&world.repo().join("web/CLAUDE.md"))),
                ..SourcePatch::default()
            },
            version,
        )
        .await
        .unwrap_err();
    assert_eq!(edit.code(), "memory-source-discovered");
    let delete = world
        .sources
        .delete(&PERSON, &id, version)
        .await
        .unwrap_err();
    assert_eq!(delete.code(), "memory-source-discovered");
    for refused in [
        world
            .sources
            .set_enabled(&AGENT, &id, false)
            .await
            .map(drop),
        world.sources.discover_now(&AGENT).await.map(drop),
        world.sources.list_states(&AGENT).await.map(drop),
    ] {
        assert_eq!(refused.unwrap_err().code(), "decision-needs-person");
    }
    let kept = world.state_of(&world.repo().join("CLAUDE.md")).await;
    assert!(!kept.discovered.unwrap().off);
}

#[tokio::test]
async fn a_lost_file_archives_its_entry_and_a_returning_one_restores_it() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let web = world.repo().join("web/CLAUDE.md");
    let before = world.state_of(&web).await;
    assert_eq!(before.counts.active, 1);
    fs::remove_file(&web).unwrap();
    let report = world.sources.discover().await.unwrap();
    assert_eq!(report.missing, 1);
    let lost = world.state_of(&web).await;
    assert!(!lost.discovered.as_ref().unwrap().found);
    assert_eq!((lost.counts.active, lost.counts.archived), (0, 1));
    // a source that is gone may be removed
    let id = lost.view.source.id().to_string();
    // it comes back with its file, entry and all
    write(&world.repo(), "web/CLAUDE.md", "# Web\nUse TypeScript.\n");
    world.sources.discover().await.unwrap();
    let back = world.state_of(&web).await;
    assert!(back.discovered.as_ref().unwrap().found);
    assert_eq!((back.counts.active, back.counts.archived), (1, 0));
    // and is no longer removable
    let refused = world
        .sources
        .delete(&PERSON, &id, back.view.source.record().version)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "memory-source-discovered");
    // gone again, it may be removed
    fs::remove_file(&web).unwrap();
    world.sources.discover().await.unwrap();
    let gone = world.state_of(&web).await;
    world
        .sources
        .delete(&PERSON, &id, gone.view.source.record().version)
        .await
        .unwrap();
    assert!(!world.has_source(&web).await);
}

/// Finds nothing in the repository, as when its folder cannot be read right now.
struct Blind(Arc<Store>);

#[async_trait]
impl DiscoveryFiles for Blind {
    async fn claude_md_files(&self, _root: &str) -> Result<FoundFiles, SourceProblem> {
        Err(SourceProblem::Unreadable(String::from("the drive is away")))
    }

    async fn read_text(&self, path: &str) -> FileText {
        DiscoveryFiles::read_text(self.0.as_ref(), path).await
    }

    async fn has_markdown(&self, path: &str, rules: FolderRules) -> Result<bool, SourceProblem> {
        DiscoveryFiles::has_markdown(self.0.as_ref(), path, rules).await
    }

    async fn is_link(&self, path: &str) -> bool {
        DiscoveryFiles::is_link(self.0.as_ref(), path).await
    }

    async fn folder_named(
        &self,
        parent: &str,
        name: &str,
    ) -> Result<Option<String>, SourceProblem> {
        DiscoveryFiles::folder_named(self.0.as_ref(), parent, name).await
    }
}

#[tokio::test]
async fn an_area_that_could_not_be_read_loses_nothing() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let blind = world.service(
        Arc::new(Blind(world.store.clone())),
        world.store.clone(),
        world.store.clone(),
    );
    let report = blind.discover().await.unwrap();
    assert_eq!(report.missing, 0);
    let root = world.state_of(&world.repo().join("CLAUDE.md")).await;
    assert!(root.discovered.as_ref().unwrap().found);
    assert_eq!(root.counts.active, 1);
}

#[tokio::test]
async fn the_regular_sync_finds_sources_first() {
    let world = world().await;
    lay_out(&world);
    world.sources.sync_all().await;
    assert_eq!(world.states().await.len(), 8);
    assert_eq!(world.entries("active").await, 7);
}

#[tokio::test]
async fn a_search_that_runs_already_is_a_conflict() {
    let world = world().await;
    lay_out(&world);
    let gate = Arc::new(Gate::default());
    let held = world.service(
        Arc::new(Held {
            inner: world.store.clone(),
            gate: gate.clone(),
        }),
        world.store.clone(),
        world.store.clone(),
    );
    let first = {
        let held = held.clone();
        tokio::spawn(async move { held.discover().await })
    };
    gate.entered.notified().await;
    let second = held.discover().await.unwrap_err();
    assert_eq!(second.code(), "memory-discovery-running");
    gate.release.notify_one();
    first.await.unwrap().unwrap();
    held.discover().await.unwrap();
}

#[derive(Default)]
struct Gate {
    armed: AtomicBool,
    entered: Notify,
    release: Notify,
}

/// Holds the first search at its first look at a folder.
struct Held {
    inner: Arc<Store>,
    gate: Arc<Gate>,
}

#[async_trait]
impl DiscoveryFiles for Held {
    async fn claude_md_files(&self, root: &str) -> Result<FoundFiles, SourceProblem> {
        if !self.gate.armed.swap(true, Ordering::SeqCst) {
            self.gate.entered.notify_one();
            self.gate.release.notified().await;
        }
        DiscoveryFiles::claude_md_files(self.inner.as_ref(), root).await
    }

    async fn read_text(&self, path: &str) -> FileText {
        DiscoveryFiles::read_text(self.inner.as_ref(), path).await
    }

    async fn has_markdown(&self, path: &str, rules: FolderRules) -> Result<bool, SourceProblem> {
        DiscoveryFiles::has_markdown(self.inner.as_ref(), path, rules).await
    }

    async fn is_link(&self, path: &str) -> bool {
        DiscoveryFiles::is_link(self.inner.as_ref(), path).await
    }

    async fn folder_named(
        &self,
        parent: &str,
        name: &str,
    ) -> Result<Option<String>, SourceProblem> {
        DiscoveryFiles::folder_named(self.inner.as_ref(), parent, name).await
    }
}

/// Reads through the store, but the first read of a file waits until the test lets it go.
struct Gated {
    inner: Arc<Store>,
    gate: Arc<Gate>,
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
        if self.gate.armed.swap(false, Ordering::SeqCst) {
            self.gate.entered.notify_one();
            self.gate.release.notified().await;
        }
        SourceFiles::read(self.inner.as_ref(), path, rules, relative).await
    }
}

#[tokio::test]
async fn a_switch_flipped_while_the_source_syncs_is_applied_when_that_sync_ends() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let root = world.repo().join("CLAUDE.md");
    let id = world.state_of(&root).await.view.source.id().to_string();
    let gate = Arc::new(Gate::default());
    let service = world.service(
        world.store.clone(),
        world.store.clone(),
        Arc::new(Gated {
            inner: world.store.clone(),
            gate: gate.clone(),
        }),
    );
    // a sync reads the file as it counts; the person switches it off meanwhile
    gate.armed.store(true, Ordering::SeqCst);
    let running = {
        let (service, id) = (service.clone(), id.clone());
        tokio::spawn(async move { service.sync(&PERSON, &id).await })
    };
    gate.entered.notified().await;
    let off = service.set_enabled(&PERSON, &id, false).await.unwrap();
    // the running sync still holds the source, so the switch could not sync it itself
    assert_eq!(off.counts.active, 1);
    gate.release.notify_one();
    running.await.unwrap().unwrap();
    let after = world.state_of(&root).await;
    assert_eq!((after.counts.active, after.counts.archived), (0, 1));
    assert!(after.discovered.unwrap().off);
}

/// Reads like the store, but a path the test names cannot be read: it is there, as text is not.
struct Unreadable {
    inner: Arc<Store>,
    path: String,
}

#[async_trait]
impl DiscoveryFiles for Unreadable {
    async fn claude_md_files(&self, root: &str) -> Result<FoundFiles, SourceProblem> {
        DiscoveryFiles::claude_md_files(self.inner.as_ref(), root).await
    }

    async fn read_text(&self, path: &str) -> FileText {
        if path_key(path) == path_key(&self.path) {
            return FileText::Skipped;
        }
        DiscoveryFiles::read_text(self.inner.as_ref(), path).await
    }

    async fn has_markdown(&self, path: &str, rules: FolderRules) -> Result<bool, SourceProblem> {
        DiscoveryFiles::has_markdown(self.inner.as_ref(), path, rules).await
    }

    async fn is_link(&self, path: &str) -> bool {
        DiscoveryFiles::is_link(self.inner.as_ref(), path).await
    }

    async fn folder_named(
        &self,
        parent: &str,
        name: &str,
    ) -> Result<Option<String>, SourceProblem> {
        DiscoveryFiles::folder_named(self.inner.as_ref(), parent, name).await
    }
}

#[tokio::test]
async fn an_importer_that_cannot_be_read_loses_nothing() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Root\n@a.md\n");
    write(&repo, "a.md", "# A\n@b.md\n");
    write(&repo, "b.md", "# B\nLeaf.\n");
    world.set_projects(&[&repo]);
    assert_eq!(world.sources.discover().await.unwrap().found, 3);
    // a.md is locked, too big or not UTF-8 now: what it imports is not known
    let blind = world.service(
        Arc::new(Unreadable {
            inner: world.store.clone(),
            path: canon(&repo.join("a.md")),
        }),
        world.store.clone(),
        world.store.clone(),
    );
    let report = blind.discover().await.unwrap();
    assert_eq!(report.missing, 0);
    let leaf = world.state_of(&repo.join("b.md")).await;
    assert!(leaf.discovered.as_ref().unwrap().found);
    assert_eq!(leaf.counts.active, 1);
    // read again, the files are seen in full and a real loss counts
    fs::remove_file(repo.join("b.md")).unwrap();
    assert_eq!(world.sources.discover().await.unwrap().missing, 1);
}

#[tokio::test]
async fn a_project_that_shares_an_import_with_another_hands_it_to_general() {
    let world = world().await;
    let (arches, bravo) = (world.repo(), world.other_repo());
    let shared = world.dir.path().join("work/shared/Rules.md");
    write(&arches, "CLAUDE.md", "# Arches\n@../shared/Rules.md\n");
    write(&bravo, "CLAUDE.md", "# Bravo\nNo import yet.\n");
    write(
        world.dir.path(),
        "work/shared/Rules.md",
        "# Shared\nBe kind. @Deep.md\n",
    );
    let deep = world.dir.path().join("work/shared/Deep.md");
    write(world.dir.path(), "work/shared/Deep.md", "# Deep\nDown.\n");
    world.set_areas(&[("ARC", &[&arches]), ("BRA", &[&bravo])]);
    world.sources.discover().await.unwrap();
    // one project wants it: the source is that project's
    let first = world.state_of(&shared).await;
    assert_eq!(first.view.project_key.as_deref(), Some("ARC"));
    assert_eq!(
        world.state_of(&deep).await.view.project_key.as_deref(),
        Some("ARC")
    );
    // an import from outside the repository starts off; the person wants it
    let id = first.view.source.id().to_string();
    world.sources.set_enabled(&PERSON, &id, true).await.unwrap();
    assert_eq!(
        world
            .entry_scopes()
            .await
            .iter()
            .filter(|(path, scope)| path.ends_with("Rules.md") && scope == "project")
            .count(),
        1
    );

    // the second project imports it too: it is General's now, and so are its entries
    write(&bravo, "CLAUDE.md", "# Bravo\n@../shared/Rules.md\n");
    world.sources.discover().await.unwrap();
    let both = world.state_of(&shared).await;
    assert_eq!(both.view.project_key, None);
    // what the shared file imports was never taken on, so it stays as narrow as it is
    assert_eq!(
        world.state_of(&deep).await.view.project_key.as_deref(),
        Some("ARC")
    );
    // it leaves the folders of its projects, so the wider scope needs the person's yes again
    assert!(
        both.discovered.as_ref().unwrap().off,
        "the switch did not widen"
    );
    assert_eq!(both.counts.active, 0);
    let scopes = world.entry_scopes().await;
    assert!(
        scopes
            .iter()
            .any(|(path, scope)| path.ends_with("Rules.md") && scope == "global"),
        "{scopes:?}"
    );

    world.sources.set_enabled(&PERSON, &id, true).await.unwrap();
    assert_eq!(world.state_of(&shared).await.counts.active, 1);

    // the first project stops importing it: it moves to the one that still does
    write(&arches, "CLAUDE.md", "# Arches\nNo import any more.\n");
    world.sources.discover().await.unwrap();
    let moved = world.state_of(&shared).await;
    assert_eq!(moved.view.project_key.as_deref(), Some("BRA"));
    assert_eq!(
        world.state_of(&deep).await.view.project_key.as_deref(),
        Some("BRA")
    );
    assert_eq!(moved.counts.active, 1);
    let scopes = world.entry_scopes().await;
    assert!(
        scopes
            .iter()
            .any(|(path, scope)| path.ends_with("Rules.md") && scope == "project"),
        "{scopes:?}"
    );
}

#[tokio::test]
async fn an_import_wanted_by_general_and_a_project_is_general() {
    let world = world().await;
    let repo = world.repo();
    let shared = world.home().join("shared/team.md");
    write(
        &world.home(),
        ".claude/CLAUDE.md",
        "# Mine\n@~/shared/team.md\n",
    );
    write(&repo, "CLAUDE.md", "# Arches\n@~/shared/team.md\n");
    write(&world.home(), "shared/team.md", "# Team\nTalk.\n");
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    let team = world.state_of(&shared).await;
    assert_eq!(team.view.project_key, None);
    // General's own import stays on
    assert!(!team.discovered.unwrap().off);
    assert_eq!(team.counts.active, 1);
}

#[tokio::test]
async fn an_import_that_leaves_its_project_starts_off_and_one_inside_or_from_general_does_not() {
    let world = world().await;
    let repo = world.repo();
    write(
        &repo,
        "CLAUDE.md",
        "# Arches\n@docs/in.md @../doc/Rules.md @~/shared/team.md @../../up.md\n",
    );
    write(&repo, "docs/in.md", "# In\nInside.\n");
    write(world.dir.path(), "work/doc/Rules.md", "# Rules\nOutside.\n");
    write(&world.home(), "shared/team.md", "# Team\nHome.\n");
    write(world.dir.path(), "up.md", "# Up\nHigher.\n");
    write(&world.home(), ".claude/CLAUDE.md", "# Mine\n@style.md\n");
    write(&world.home(), ".claude/style.md", "# Style\nShort.\n");
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    for outside in [
        world.dir.path().join("work/doc/Rules.md"),
        world.home().join("shared/team.md"),
        world.dir.path().join("up.md"),
    ] {
        let state = world.state_of(&outside).await;
        let found = state.discovered.as_ref().unwrap();
        assert!(
            found.off && found.outside,
            "{} starts on",
            outside.display()
        );
        assert_eq!(state.counts.active, 0);
    }
    for on in [
        repo.join("docs/in.md"),
        world.home().join(".claude/style.md"),
    ] {
        let state = world.state_of(&on).await;
        assert!(
            !state.discovered.as_ref().unwrap().off,
            "{} starts off",
            on.display()
        );
        assert_eq!(state.counts.active, 1);
    }
    // the person switches one on; a later search leaves the choice alone
    let rules = world
        .state_of(&world.dir.path().join("work/doc/Rules.md"))
        .await;
    let id = rules.view.source.id().to_string();
    world.sources.set_enabled(&PERSON, &id, true).await.unwrap();
    world.sources.discover().await.unwrap();
    let rules = world
        .state_of(&world.dir.path().join("work/doc/Rules.md"))
        .await;
    assert!(!rules.discovered.as_ref().unwrap().off);
    assert_eq!(rules.counts.active, 1);
}

#[tokio::test]
async fn worktree_folders_of_a_repository_are_not_searched() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Root\n");
    write(&repo, ".claude/worktrees/w1/CLAUDE.md", "# Copy\n");
    write(&repo, ".claude/CLAUDE.md", "# Project settings\n");
    write(&repo, ".worktrees/w2/CLAUDE.md", "# Copy\n");
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    assert!(world.has_source(&repo.join("CLAUDE.md")).await);
    assert!(world.has_source(&repo.join(".claude/CLAUDE.md")).await);
    assert!(
        !world
            .has_source(&repo.join(".claude/worktrees/w1/CLAUDE.md"))
            .await
    );
    assert!(
        !world
            .has_source(&repo.join(".worktrees/w2/CLAUDE.md"))
            .await
    );
}

#[tokio::test]
async fn a_repository_that_is_a_link_is_reported_as_skipped() {
    let world = world().await;
    let outside = world.dir.path().join("outside");
    write(&outside, "CLAUDE.md", "# Outside\n");
    let link = world.repo();
    make_dir_link(&outside, &link);
    world.set_projects(&[&link]);
    let report = world.sources.discover().await.unwrap();
    assert_eq!(report.found, 0);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].reason, "link");
    assert_eq!(path_key(&report.skipped[0].path), path_key(&canon(&link)));
}

#[tokio::test]
#[cfg_attr(
    windows,
    ignore = "creating a file symlink needs the symlink privilege of Windows"
)]
async fn a_linked_claude_md_of_the_person_is_reported_as_skipped() {
    let world = world().await;
    let real = world.dir.path().join("elsewhere/CLAUDE.md");
    write(world.dir.path(), "elsewhere/CLAUDE.md", "# Mine\n");
    make_file_link(&real, &world.config().join("CLAUDE.md"));
    let report = world.sources.discover().await.unwrap();
    assert_eq!(report.found, 0);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].reason, "link");
}

#[tokio::test]
async fn a_damaged_row_of_choices_is_refused_and_left_as_it_is() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let root = world.repo().join("CLAUDE.md");
    let id = world.state_of(&root).await.view.source.id().to_string();
    world
        .sources
        .set_enabled(&PERSON, &id, false)
        .await
        .unwrap();
    sqlx::query("UPDATE settings SET value = '[1]' WHERE key = 'memory-discovery'")
        .execute(&world.raw)
        .await
        .unwrap();
    let error = world.sources.discover().await.unwrap_err();
    assert_eq!(error.code(), "memory-discovery-damaged");
    let error = world
        .sources
        .set_enabled(&PERSON, &id, true)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-discovery-damaged");
    // reading goes on: the sources count as plain rows, and the list says the switches are damaged
    let listed = world.sources.list_states(&PERSON).await.unwrap();
    assert!(listed.iter().all(|state| state.discovered.is_none()));
    assert!(world.sources.discovery_damaged(&PERSON).await.unwrap());
    world.sources.sync(&PERSON, &id).await.unwrap();
    let kept: String =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'memory-discovery'")
            .fetch_one(&world.raw)
            .await
            .unwrap();
    assert_eq!(kept, "[1]", "the damaged row was written over");

    // only the person resets it, and every switch is lost
    let error = world.sources.reset_discovery(&AGENT).await.unwrap_err();
    assert_eq!(error.code(), "decision-needs-person");
    world.sources.reset_discovery(&PERSON).await.unwrap();
    assert!(!world.sources.discovery_damaged(&PERSON).await.unwrap());
    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM settings WHERE key = 'memory-discovery'")
            .fetch_one(&world.raw)
            .await
            .unwrap();
    assert_eq!(rows, 0);
    // a second reset has nothing to delete, and a search works again
    world.sources.reset_discovery(&PERSON).await.unwrap();
    world.sources.discover().await.unwrap();
}

#[tokio::test]
async fn an_importer_that_cannot_be_read_does_not_keep_other_areas_from_losing_imports() {
    let world = world().await;
    let repo = world.repo();
    write(&world.home(), ".claude/CLAUDE.md", "# Mine\n@style.md\n");
    write(&world.home(), ".claude/style.md", "# Style\nShort.\n");
    write(&repo, "CLAUDE.md", "# Root\n@a.md\n");
    write(&repo, "a.md", "# A\nLeaf.\n");
    world.set_projects(&[&repo]);
    assert_eq!(world.sources.discover().await.unwrap().found, 4);
    // the project cannot be read in full now, but the import of the person was dropped
    write(&world.home(), ".claude/CLAUDE.md", "# Mine\nNo import.\n");
    let blind = world.service(
        Arc::new(Unreadable {
            inner: world.store.clone(),
            path: canon(&repo.join("CLAUDE.md")),
        }),
        world.store.clone(),
        world.store.clone(),
    );
    let report = blind.discover().await.unwrap();
    assert_eq!(report.missing, 1);
    let style = world.state_of(&world.home().join(".claude/style.md")).await;
    assert!(!style.discovered.as_ref().unwrap().found);
    let leaf = world.state_of(&repo.join("a.md")).await;
    assert!(
        leaf.discovered.as_ref().unwrap().found,
        "the project's own file stays"
    );
}

#[tokio::test]
async fn a_shared_file_is_lost_only_when_every_area_that_wanted_it_was_seen_in_full() {
    let world = world().await;
    let (arches, bravo) = (world.repo(), world.other_repo());
    write(&arches, "CLAUDE.md", "# Arches\n@../shared/R.md\n");
    write(&bravo, "CLAUDE.md", "# Bravo\n@../shared/R.md\n");
    write(world.dir.path(), "work/shared/R.md", "# R\nShared.\n");
    world.set_areas(&[("ARC", &[&arches]), ("BRA", &[&bravo])]);
    world.sources.discover().await.unwrap();
    // nobody imports it any more, but one of its areas cannot be read in full
    write(&arches, "CLAUDE.md", "# Arches\nNone.\n");
    write(&bravo, "CLAUDE.md", "# Bravo\nNone.\n");
    let blind = world.service(
        Arc::new(Unreadable {
            inner: world.store.clone(),
            path: canon(&bravo.join("CLAUDE.md")),
        }),
        world.store.clone(),
        world.store.clone(),
    );
    assert_eq!(blind.discover().await.unwrap().missing, 0);
    // seen in full, it is lost
    assert_eq!(world.sources.discover().await.unwrap().missing, 1);
}

#[tokio::test]
async fn an_import_that_leaves_one_of_its_projects_is_switched_off_and_keeps_its_scope() {
    let world = world().await;
    let (arches, bravo) = (world.repo(), world.other_repo());
    let private = arches.join("private.md");
    write(&arches, "CLAUDE.md", "# Arches\n@private.md\n");
    write(&arches, "private.md", "# Private\nOnly here.\n");
    write(&bravo, "CLAUDE.md", "# Bravo\nNo import yet.\n");
    world.set_areas(&[("ARC", &[&arches]), ("BRA", &[&bravo])]);
    world.sources.discover().await.unwrap();
    let first = world.state_of(&private).await;
    assert_eq!(first.view.project_key.as_deref(), Some("ARC"));
    assert!(!first.discovered.as_ref().unwrap().off);
    assert_eq!(first.counts.active, 1);

    // the other project imports it from outside its own folders
    write(&bravo, "CLAUDE.md", "# Bravo\n@../arches/private.md\n");
    for _ in 0..2 {
        world.sources.discover().await.unwrap();
        let state = world.state_of(&private).await;
        let found = state.discovered.as_ref().unwrap();
        assert!(found.off && found.outside, "it asks the person again");
        assert_eq!(
            state.view.project_key.as_deref(),
            Some("ARC"),
            "it did not widen"
        );
        assert_eq!(state.counts.active, 0);
    }
    let scopes = world.entry_scopes().await;
    assert!(
        scopes
            .iter()
            .any(|(path, scope)| path.ends_with("private.md") && scope == "project"),
        "{scopes:?}"
    );
}

#[tokio::test]
async fn a_switch_that_lands_before_the_row_is_forgotten_keeps_its_source() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Root\n@gone.md\n");
    write(&repo, "gone.md", "# Gone\n");
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    // the file goes and the person removes the source that lost it
    fs::remove_file(repo.join("gone.md")).unwrap();
    world.sources.discover().await.unwrap();
    let lost = world.state_of(&repo.join("gone.md")).await;
    let version = lost.view.source.record().version;
    world
        .sources
        .delete(&PERSON, &lost.view.source.id().to_string(), version)
        .await
        .unwrap();
    // a switch lands between the read of the state and its write
    let hooked = Arc::new(SwitchesBeforeWriting {
        inner: world.store.clone(),
        path: path_key(&canon(&repo.join("gone.md"))),
        armed: AtomicBool::new(true),
    });
    let service = world.service(world.store.clone(), hooked, world.store.clone());
    service.discover().await.unwrap();
    let stored: String =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'memory-discovery'")
            .fetch_one(&world.raw)
            .await
            .unwrap();
    let state: serde_json::Value = serde_json::from_str(&stored).unwrap();
    let key = path_key(&canon(&repo.join("gone.md")));
    assert_eq!(state["sources"][key]["off"], true, "{stored}");
}

#[tokio::test]
async fn a_switch_waits_once_for_a_sync_that_runs_and_then_applies() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let root = world.repo().join("CLAUDE.md");
    let id = world.state_of(&root).await.view.source.id().to_string();
    let gate = Arc::new(Gate::default());
    let service = world.service(
        world.store.clone(),
        world.store.clone(),
        Arc::new(Gated {
            inner: world.store.clone(),
            gate: gate.clone(),
        }),
    );
    gate.armed.store(true, Ordering::SeqCst);
    let running = {
        let (service, id) = (service.clone(), id.clone());
        tokio::spawn(async move { service.sync(&PERSON, &id).await })
    };
    gate.entered.notified().await;
    let release = gate.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        release.release.notify_one();
    });
    // the sync that runs ends within the wait: the switch applies before it answers
    let off = service.set_enabled(&PERSON, &id, false).await.unwrap();
    assert_eq!((off.counts.active, off.counts.archived), (0, 1));
    running.await.unwrap().unwrap();
}
