#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::collections::HashMap;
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
    DiscoveryTargets, FileListing, FileText, FoundFiles, MemorySourceRepository,
    MemorySourceService, ProjectRoots, SourceCounts, SourceFiles, SourceInput, SourcePatch,
    SourceProblem, SourceState, SourceView, SyncRecord,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{AppError, Change, ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{
    DISCOVERED_PER_AREA_MAX, DiscoveryOrigin, FolderRules, IMPORT_DEPTH_MAX, MemorySourceKind,
    Timestamp, Version, claude_folder_name, path_key, source_path,
};
use nullradix_store::Store;
use tokio::sync::Notify;

const PERSON: MemoryActor = MemoryActor::Person;
const AGENT: MemoryActor = MemoryActor::Agent { writer: None };

/// Projects and their folders as a test names them.
#[derive(Default)]
struct Targets(
    Mutex<Vec<ProjectRoots>>,
    Mutex<HashMap<String, String>>,
    std::sync::atomic::AtomicUsize,
);

#[async_trait]
impl DiscoveryTargets for Targets {
    async fn projects(&self) -> Result<Vec<ProjectRoots>, AppError> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn remote_of(&self, path: &str) -> Option<String> {
        self.2.fetch_add(1, Ordering::SeqCst);
        self.1.lock().unwrap().get(path).cloned()
    }
}

struct World {
    dir: nullradix_testkit::TestDir,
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
                remote: None,
            })
            .collect();
    }

    /// The normalized remote a project's repository has.
    fn set_remote(&self, key: &str, remote: &str) {
        for project in self.targets.0.lock().unwrap().iter_mut() {
            if project.key == key {
                project.remote = Some(remote.to_owned());
            }
        }
    }

    /// The remote git reports for a folder.
    fn set_folder_remote(&self, folder: &Path, remote: &str) {
        let mut remotes = self.targets.1.lock().unwrap();
        remotes.insert(text(folder), remote.to_owned());
    }

    /// A Claude Code folder for `cwd`: a session naming it, and a memory folder with one note.
    fn claude_folder(&self, name: &str, cwd: Option<&Path>, note: Option<&str>) -> PathBuf {
        let folder = self.config().join("projects").join(name);
        if let Some(cwd) = cwd {
            // the working folder is still there, as git is asked only about folders that are
            fs::create_dir_all(cwd).unwrap();
            let line = serde_json::json!({ "type": "user", "cwd": text(cwd) });
            write(&folder, "session.jsonl", &format!("{line}\n"));
        }
        if let Some(note) = note {
            write(&folder, "memory/note.md", note);
        }
        folder.join("memory")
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
                sources: self.store.clone(),
                discovery_files,
                records,
                source_files,
            },
        )
    }

    /// A service over the same store whose source rows go through `sources`.
    fn service_over_sources(
        &self,
        sources: Arc<dyn MemorySourceRepository>,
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
                sources,
                discovery_files: self.store.clone(),
                records: self.store.clone(),
                source_files: self.store.clone(),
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
    sources: Arc<dyn MemorySourceRepository>,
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
            doubles.sources,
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
    let dir = nullradix_testkit::tempdir();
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
            sources: store.clone(),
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
    assert!(found.off && found.areas.is_empty());
    assert_eq!(found.pending.iter().collect::<Vec<_>>(), ["ARC"]);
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
async fn skill_folders_of_general_and_the_project_are_found_and_empty_ones_are_not() {
    let world = world().await;
    let (home, repo) = (world.home(), world.repo());
    write(
        &home,
        ".claude/skills/review/SKILL.md",
        "# Review\nUse it.\n",
    );
    write(
        &repo,
        ".claude/skills/deploy/SKILL.md",
        "# Deploy\nShip it.\n",
    );
    write(&repo, ".claude/skills/deploy/notes.md", "# Notes\n");
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    world.sources.sync_all().await;
    let origin = |state: &SourceState| state.discovered.as_ref().unwrap().origin;

    let general = world.state_of(&home.join(".claude/skills")).await;
    assert_eq!(origin(&general), DiscoveryOrigin::Skills);
    assert_eq!(general.view.source.record().kind, MemorySourceKind::Skills);
    assert_eq!(general.view.project_key, None);
    assert_eq!(general.counts.active, 1);
    let project = world.state_of(&repo.join(".claude/skills")).await;
    assert_eq!(origin(&project), DiscoveryOrigin::Skills);
    assert_eq!(project.view.project_key.as_deref(), Some("ARC"));
    // a SKILL.md only; the other note of the skill folder is no entry
    assert_eq!(project.counts.active, 1);

    // a skills folder without a skill is no source
    fs::remove_dir_all(home.join(".claude/skills/review")).unwrap();
    write(&home, ".claude/skills/stray/readme.md", "# Not a skill\n");
    world.sources.discover().await.unwrap();
    world.sources.sync_all().await;
    assert_eq!(
        world
            .state_of(&home.join(".claude/skills"))
            .await
            .counts
            .active,
        0
    );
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
        .set_enabled(&PERSON, &id, false, None)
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

    let on = world
        .sources
        .set_enabled(&PERSON, &id, true, None)
        .await
        .unwrap();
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

const REMOTE: &str = "github.com/acme/arches";

#[tokio::test]
async fn a_folder_of_another_path_with_the_same_remote_lands_in_the_project() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    world.set_projects(&[&repo]);
    world.set_remote("ARC", REMOTE);
    // a worktree and a clone of another computer's layout, both of the same repository
    let worktree = world.dir.path().join("work").join("arches-wt");
    let clone = world.dir.path().join("elsewhere").join("Arches");
    world.set_folder_remote(&worktree, REMOTE);
    world.set_folder_remote(&clone, REMOTE);
    let wt_memory = world.claude_folder(
        &claude_folder_name(&text(&worktree)),
        Some(&worktree),
        Some("# Worktree note\n"),
    );
    let clone_memory = world.claude_folder(
        &claude_folder_name(&text(&clone)),
        Some(&clone),
        Some("# Clone note\n"),
    );
    let report = world.sources.discover().await.unwrap();
    assert_eq!(report.found, 3);
    for memory in [&wt_memory, &clone_memory] {
        let found = world.state_of(memory).await;
        assert_eq!(found.view.project_key.as_deref(), Some("ARC"));
        assert_eq!(found.counts.active, 1);
    }
    let again = world.sources.discover().await.unwrap();
    assert_eq!((again.added, again.missing), (0, 0));
}

#[tokio::test]
async fn a_fork_with_another_remote_stays_apart() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    world.set_projects(&[&repo]);
    world.set_remote("ARC", REMOTE);
    let fork = world.dir.path().join("work").join("fork");
    world.set_folder_remote(&fork, "github.com/someone/arches");
    let memory = world.claude_folder(
        &claude_folder_name(&text(&fork)),
        Some(&fork),
        Some("# Fork note\n"),
    );
    world.sources.discover().await.unwrap();
    assert!(!world.has_source(&memory).await);
}

#[tokio::test]
async fn a_folder_without_a_known_remote_or_path_is_left_alone() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    world.set_projects(&[&repo]);
    world.set_remote("ARC", REMOTE);
    let strange = world.dir.path().join("work").join("strange");
    let lost = world.claude_folder("C--gone-somewhere", None, Some("# No session\n"));
    let unknown = world.claude_folder(
        &claude_folder_name(&text(&strange)),
        Some(&strange),
        Some("# No remote\n"),
    );
    world.sources.discover().await.unwrap();
    assert!(!world.has_source(&lost).await);
    assert!(!world.has_source(&unknown).await);
}

#[tokio::test]
async fn folders_matching_two_projects_are_general_and_a_remote_beats_a_path() {
    let world = world().await;
    let (arches, bravo) = (world.repo(), world.other_repo());
    world.set_areas(&[("ARC", &[&arches]), ("BRA", &[&bravo])]);
    world.set_remote("ARC", REMOTE);
    world.set_remote("BRA", REMOTE);
    let wt = world.dir.path().join("work").join("shared-wt");
    world.set_folder_remote(&wt, REMOTE);
    let shared = world.claude_folder(&claude_folder_name(&text(&wt)), Some(&wt), Some("# N\n"));
    // below a root of BRA with no remote of its own, so the folder it lies in decides
    let inner = bravo.join("inner");
    let inside = world.claude_folder(
        &claude_folder_name(&text(&inner)),
        Some(&inner),
        Some("# Inner\n"),
    );
    world.sources.discover().await.unwrap();
    assert_eq!(world.state_of(&shared).await.view.project_key, None);
    assert_eq!(
        world.state_of(&inside).await.view.project_key.as_deref(),
        Some("BRA")
    );
}

#[tokio::test]
#[cfg(windows)]
async fn a_folder_matches_a_project_by_path_without_letter_case() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    world.set_projects(&[&repo]);
    let shouted = PathBuf::from(text(&repo).to_uppercase()).join("web");
    // a worktree-like folder below the root, spelled in other letters, with another name
    let below = world.claude_folder("elsewhere-1", Some(&shouted), Some("# Below\n"));
    world.sources.discover().await.unwrap();
    let found = world.state_of(&below).await;
    assert_eq!(found.view.project_key.as_deref(), Some("ARC"));
}

#[tokio::test]
async fn temp_folders_and_empty_memory_folders_are_reported_as_skipped() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    world.set_projects(&[&repo]);
    world.set_remote("ARC", REMOTE);
    let scratch = world.temp_area().join("remember-abc");
    world.set_folder_remote(&scratch, REMOTE);
    // named for a temp folder, and naming one in its session
    let by_name = world.claude_folder(
        &claude_folder_name(&text(&scratch)),
        None,
        Some("# Temp note\n"),
    );
    let by_cwd = world.claude_folder("odd-name", Some(&scratch), Some("# Temp note\n"));
    // a lookalike that only starts with the same letters is no temp folder
    let lookalike = world.dir.path().join("tmp-area-not");
    world.set_folder_remote(&lookalike, REMOTE);
    let kept = world.claude_folder(
        &claude_folder_name(&text(&lookalike)),
        Some(&lookalike),
        Some("# Kept\n"),
    );
    // an empty memory folder of a matching project, and one that holds only an index
    let empty = world.claude_folder("empty-1", Some(&repo), None);
    fs::create_dir_all(&empty).unwrap();
    let index = world.claude_folder("index-1", Some(&repo), None);
    write(&index, "MEMORY.md", "- nothing\n");
    let report = world.sources.discover().await.unwrap();
    let skipped = |memory: &Path, reason: &str| {
        report
            .skipped
            .iter()
            .any(|left| path_key(&left.path) == path_key(&canon(memory)) && left.reason == reason)
    };
    for memory in [&by_name, &by_cwd] {
        assert!(!world.has_source(memory).await);
        assert!(skipped(memory, "temp"), "{:?}", report.skipped);
    }
    assert!(world.has_source(&kept).await);
    for memory in [&empty, &index] {
        assert!(!world.has_source(memory).await);
        assert!(skipped(memory, "empty"), "{:?}", report.skipped);
    }
    // a repository below a temp folder is reported too, and each place only once
    let again = world.sources.discover().await.unwrap();
    assert_eq!(again.skipped.len(), report.skipped.len());
    let mut places: Vec<_> = again
        .skipped
        .iter()
        .map(|left| (&left.path, left.reason))
        .collect();
    places.sort();
    places.dedup();
    assert_eq!(places.len(), again.skipped.len());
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
        .set_enabled(&PERSON, &id, false, None)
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
            .set_enabled(&AGENT, &id, false, None)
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
    let off = service
        .set_enabled(&PERSON, &id, false, None)
        .await
        .unwrap();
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
async fn a_project_that_shares_an_import_widens_it_only_once_the_person_approved_it() {
    let world = world().await;
    let (arches, bravo) = (world.repo(), world.other_repo());
    let shared = world.dir.path().join("work/shared/Rules.md");
    let deep = world.dir.path().join("work/shared/Deep.md");
    write(&arches, "CLAUDE.md", "# Arches\n@../shared/Rules.md\n");
    write(&bravo, "CLAUDE.md", "# Bravo\nNo import yet.\n");
    write(
        world.dir.path(),
        "work/shared/Rules.md",
        "# Shared\nBe kind. @Deep.md\n",
    );
    write(world.dir.path(), "work/shared/Deep.md", "# Deep\nDown.\n");
    world.set_areas(&[("ARC", &[&arches]), ("BRA", &[&bravo])]);
    world.sources.discover().await.unwrap();
    // it leaves the folders of the one project that wants it: it waits for the person
    let first = world.state_of(&shared).await;
    assert_eq!(first.view.project_key.as_deref(), Some("ARC"));
    assert!(first.discovered.as_ref().unwrap().off);
    assert_eq!(first.counts.active, 0);
    let id = first.view.source.id().to_string();
    world
        .sources
        .set_enabled(&PERSON, &id, true, None)
        .await
        .unwrap();
    let on = world.state_of(&shared).await;
    assert_eq!(on.counts.active, 1);
    assert!(on.discovered.as_ref().unwrap().pending.is_empty());

    // the second project imports it too: that waits, and nothing of the first changes
    write(&bravo, "CLAUDE.md", "# Bravo\n@../shared/Rules.md\n");
    for _ in 0..2 {
        world.sources.discover().await.unwrap();
        let state = world.state_of(&shared).await;
        let found = state.discovered.as_ref().unwrap();
        assert_eq!(found.pending.iter().collect::<Vec<_>>(), ["BRA"]);
        assert!(!found.off);
        assert_eq!(state.view.project_key.as_deref(), Some("ARC"));
        assert_eq!(state.counts.active, 1);
    }
    // what the shared file imports was never approved: it waits for both projects
    let waiting = world.state_of(&deep).await;
    let found = waiting.discovered.as_ref().unwrap();
    assert!(found.off && found.areas.is_empty());
    assert_eq!(found.pending.len(), 2);

    // switching it on approves the second project: it widens once and the next search keeps it
    world
        .sources
        .set_enabled(&PERSON, &id, true, None)
        .await
        .unwrap();
    let both = world.state_of(&shared).await;
    assert_eq!(both.view.project_key, None);
    assert!(!both.discovered.as_ref().unwrap().off);
    assert_eq!(both.counts.active, 1);
    let version = both.view.source.record().version;
    let scopes = world.entry_scopes().await;
    assert!(
        scopes
            .iter()
            .any(|(path, scope)| path.ends_with("Rules.md") && scope == "global"),
        "{scopes:?}"
    );
    world.sources.discover().await.unwrap();
    let kept = world.state_of(&shared).await;
    assert_eq!(kept.view.project_key, None);
    assert!(!kept.discovered.as_ref().unwrap().off);
    assert_eq!(kept.view.source.record().version, version, "widened once");

    // the first project stops importing it: it moves to the one that still does
    write(&arches, "CLAUDE.md", "# Arches\nNo import any more.\n");
    world.sources.discover().await.unwrap();
    let moved = world.state_of(&shared).await;
    assert_eq!(moved.view.project_key.as_deref(), Some("BRA"));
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
            found.off && found.pending.contains("ARC"),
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
    world
        .sources
        .set_enabled(&PERSON, &id, true, None)
        .await
        .unwrap();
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
    // the person's own CLAUDE.md was added by hand before any search
    let mine = world.config().join("CLAUDE.md");
    let by_hand = world
        .sources
        .create(
            &PERSON,
            &SourceInput {
                kind: String::from("claude-md"),
                path: text(&mine),
                scope: ScopeInput {
                    scope: String::from("global"),
                    ..ScopeInput::default()
                },
            },
        )
        .await
        .unwrap();
    world.sources.discover().await.unwrap();
    let root = world.repo().join("CLAUDE.md");
    let id = world.state_of(&root).await.view.source.id().to_string();
    world
        .sources
        .set_enabled(&PERSON, &id, false, None)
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
        .set_enabled(&PERSON, &id, true, None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-discovery-damaged");
    // a sync would count the files of a switched-off source, so it refuses too
    let error = world.sources.sync(&PERSON, &id).await.unwrap_err();
    assert_eq!(error.code(), "memory-discovery-damaged");
    // listing goes on: the sources count as plain rows, and the list says so
    let overview = world.sources.list_overview(&PERSON).await.unwrap();
    assert!(overview.discovery_damaged);
    assert!(
        overview
            .states
            .iter()
            .all(|state| state.discovered.is_none())
    );
    assert_eq!(
        world.entries("archived").await,
        1,
        "no sync touched the entries"
    );
    let kept: String =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'memory-discovery'")
            .fetch_one(&world.raw)
            .await
            .unwrap();
    assert_eq!(kept, "[1]", "the damaged row was written over");

    // only the person resets it; without the row nobody knows which sources were found
    let error = world.sources.reset_discovery(&AGENT).await.unwrap_err();
    assert_eq!(error.code(), "decision-needs-person");
    world.sources.reset_discovery(&PERSON).await.unwrap();
    let overview = world.sources.list_overview(&PERSON).await.unwrap();
    assert!(!overview.discovery_damaged);
    assert_eq!(overview.states.len(), 8, "no source was deleted");
    assert!(
        overview
            .states
            .iter()
            .any(|state| state.view.source.id() == by_hand.source.id())
    );
    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM settings WHERE key = 'memory-discovery'")
            .fetch_one(&world.raw)
            .await
            .unwrap();
    assert_eq!(rows, 0);
    world.sources.reset_discovery(&PERSON).await.unwrap();
    // the sources stay as ones added by hand: a search adds none
    assert_eq!(world.sources.discover().await.unwrap().added, 0);
}

#[tokio::test]
async fn a_reset_removes_found_sources_archives_their_entries_and_keeps_hand_made_ones() {
    let world = world().await;
    lay_out(&world);
    write(world.dir.path(), "extra/CLAUDE.md", "# Extra\nBy hand.\n");
    let extra = world.dir.path().join("extra/CLAUDE.md");
    world.sources.discover().await.unwrap();
    let by_hand = world
        .sources
        .create(
            &PERSON,
            &SourceInput {
                kind: String::from("claude-md"),
                path: text(&extra),
                scope: ScopeInput {
                    scope: String::from("global"),
                    ..ScopeInput::default()
                },
            },
        )
        .await
        .unwrap();
    let id = by_hand.source.id().to_string();
    world.sources.sync(&PERSON, &id).await.unwrap();
    assert_eq!(world.entries("active").await, 8);
    // the person restored the entry of a file that is gone: it is kept
    let web = world.repo().join("web/CLAUDE.md");
    fs::remove_file(&web).unwrap();
    world.sources.discover().await.unwrap();
    let (entry, version): (String, i64) = sqlx::query_as(
        "SELECT lower(hex(id)), version FROM memory_entries WHERE state = 'archived'",
    )
    .fetch_one(&world.raw)
    .await
    .unwrap();
    let entry = format!(
        "{}-{}-{}-{}-{}",
        &entry[..8],
        &entry[8..12],
        &entry[12..16],
        &entry[16..20],
        &entry[20..]
    );
    world
        .memory
        .restore(&PERSON, &entry, Version::parse(version).unwrap())
        .await
        .unwrap();
    assert_eq!(world.entries("active").await, 8);
    world.sources.reset_discovery(&PERSON).await.unwrap();
    let left = world.states().await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].view.source.id(), by_hand.source.id());
    // the entries of the found sources left, the kept one too; the one by hand stays active
    assert_eq!(world.entries("active").await, 1);
    assert_eq!(world.entries("archived").await, 7);
    // the next search finds everything fresh, and the import from outside waits again
    let report = world.sources.discover().await.unwrap();
    assert_eq!(report.added, 7);
    let rules = world
        .state_of(&world.dir.path().join("work/doc/Rules.md"))
        .await;
    let found = rules.discovered.as_ref().unwrap();
    assert!(found.off && found.pending.contains("ARC"));
    assert_eq!(rules.counts.active, 0);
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
async fn an_import_from_outside_a_project_waits_for_it_and_changes_nothing_meanwhile() {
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

    // the other project imports it from outside its own folders: that waits for the person
    write(&bravo, "CLAUDE.md", "# Bravo\n@../arches/private.md\n");
    for _ in 0..2 {
        world.sources.discover().await.unwrap();
        let state = world.state_of(&private).await;
        let found = state.discovered.as_ref().unwrap();
        assert!(!found.off, "the file of the first project stays on");
        assert_eq!(found.pending.iter().collect::<Vec<_>>(), ["BRA"]);
        assert_eq!(state.view.project_key.as_deref(), Some("ARC"));
        assert_eq!(state.counts.active, 1);
    }
    // the person approves it for the second project: switching on is enough, even when it is on
    let id = world.state_of(&private).await.view.source.id().to_string();
    world
        .sources
        .set_enabled(&PERSON, &id, true, None)
        .await
        .unwrap();
    let wide = world.state_of(&private).await;
    assert_eq!(wide.view.project_key, None);
    assert!(wide.discovered.as_ref().unwrap().pending.is_empty());
    assert_eq!(wide.counts.active, 1);
    let version = wide.view.source.record().version;
    for _ in 0..2 {
        world.sources.discover().await.unwrap();
        let state = world.state_of(&private).await;
        assert!(
            !state.discovered.as_ref().unwrap().off,
            "the approval stays"
        );
        assert_eq!(state.view.source.record().version, version);
        assert_eq!(state.counts.active, 1);
    }
    let scopes = world.entry_scopes().await;
    assert!(
        scopes
            .iter()
            .any(|(path, scope)| path.ends_with("private.md") && scope == "global"),
        "{scopes:?}"
    );
}

#[tokio::test]
async fn what_a_file_is_to_each_project_does_not_depend_on_the_order_of_the_projects() {
    for order in [["ARC", "BRA"], ["BRA", "ARC"]] {
        let world = world().await;
        let (arches, bravo) = (world.repo(), world.other_repo());
        write(
            &bravo,
            "CLAUDE.md",
            "# Bravo\n@../arches/CLAUDE.md @../shared/R.md\n",
        );
        write(&arches, "docs/A.md", "# A\nTake.\n");
        write(world.dir.path(), "work/shared/R.md", "# R\nShared.\n");
        write(
            &arches,
            "CLAUDE.md",
            "# Arches\n@../shared/R.md @docs/A.md\n",
        );
        let folder = |key: &str| {
            if key == "ARC" {
                arches.clone()
            } else {
                bravo.clone()
            }
        };
        let (first, second) = (folder(order[0]), folder(order[1]));
        world.set_areas(&[
            (order[0], &[first.as_path()]),
            (order[1], &[second.as_path()]),
        ]);
        world.sources.discover().await.unwrap();
        let note = format!("order {order:?}");
        // A's own CLAUDE.md is A's and on; B imports it from outside and waits
        let own = world.state_of(&arches.join("CLAUDE.md")).await;
        let found = own.discovered.as_ref().unwrap();
        assert_eq!(own.view.project_key.as_deref(), Some("ARC"), "{note}");
        assert!(!found.off && own.counts.active == 1, "{note}");
        assert_eq!(found.origin, DiscoveryOrigin::RepositoryClaudeMd, "{note}");
        assert_eq!(found.pending.iter().collect::<Vec<_>>(), ["BRA"], "{note}");
        // a file in A that A imports is A's; the shared file outside both waits for both
        let doc = world.state_of(&arches.join("docs/A.md")).await;
        assert!(!doc.discovered.as_ref().unwrap().off, "{note}");
        assert_eq!(doc.view.project_key.as_deref(), Some("ARC"), "{note}");
        let shared = world
            .state_of(&world.dir.path().join("work/shared/R.md"))
            .await;
        let found = shared.discovered.as_ref().unwrap();
        assert!(found.off && found.areas.is_empty(), "{note}");
        assert_eq!(found.pending.len(), 2, "{note}");
        assert_eq!(shared.view.project_key, None, "{note}");
        // approving it puts it in both and keeps the scope
        let id = shared.view.source.id().to_string();
        world
            .sources
            .set_enabled(&PERSON, &id, true, None)
            .await
            .unwrap();
        let shared = world
            .state_of(&world.dir.path().join("work/shared/R.md"))
            .await;
        assert_eq!(shared.view.project_key, None, "{note}");
        assert_eq!(shared.counts.active, 1, "{note}");
    }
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
    let off = service
        .set_enabled(&PERSON, &id, false, None)
        .await
        .unwrap();
    assert_eq!((off.counts.active, off.counts.archived), (0, 1));
    running.await.unwrap().unwrap();
}

/// Reads and writes like the store, but the first update of a source row fails.
struct FailsOnce {
    inner: Arc<Store>,
    armed: AtomicBool,
    /// The first delete finds the row at another version.
    conflicts_on_delete: AtomicBool,
}

#[async_trait]
impl MemorySourceRepository for FailsOnce {
    async fn list(&self) -> Result<Vec<SourceView>, AppError> {
        MemorySourceRepository::list(self.inner.as_ref()).await
    }

    async fn get(
        &self,
        id: nullradix_domain::Id<nullradix_domain::MemorySource>,
    ) -> Result<Option<SourceView>, AppError> {
        MemorySourceRepository::get(self.inner.as_ref(), id).await
    }

    async fn insert(&self, source: &nullradix_domain::MemorySource) -> Result<Change, AppError> {
        MemorySourceRepository::insert(self.inner.as_ref(), source).await
    }

    async fn update(
        &self,
        source: &nullradix_domain::MemorySource,
        previous: nullradix_domain::Version,
    ) -> Result<Change, AppError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            return Err(AppError::unavailable(
                "memory-test-failure",
                "the row cannot be written",
            ));
        }
        MemorySourceRepository::update(self.inner.as_ref(), source, previous).await
    }

    async fn delete(
        &self,
        id: nullradix_domain::Id<nullradix_domain::MemorySource>,
        expected: nullradix_domain::Version,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        if self.conflicts_on_delete.swap(false, Ordering::SeqCst) {
            return Err(AppError::version_conflict("memory source", id));
        }
        MemorySourceRepository::delete(self.inner.as_ref(), id, expected, at).await
    }

    async fn counts(
        &self,
    ) -> Result<
        std::collections::HashMap<
            nullradix_domain::Id<nullradix_domain::MemorySource>,
            SourceCounts,
        >,
        AppError,
    > {
        MemorySourceRepository::counts(self.inner.as_ref()).await
    }

    async fn record_sync(
        &self,
        id: nullradix_domain::Id<nullradix_domain::MemorySource>,
        outcome: &SyncRecord,
    ) -> Result<Option<Change>, AppError> {
        MemorySourceRepository::record_sync(self.inner.as_ref(), id, outcome).await
    }
}

#[tokio::test]
async fn a_scope_move_that_fails_midway_is_finished_by_the_next_search() {
    let world = world().await;
    let repo = world.repo();
    let doc = repo.join("docs/x.md");
    write(&repo, "CLAUDE.md", "# Root\n@docs/x.md\n");
    write(&repo, "docs/x.md", "# X\nInside.\n");
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    assert_eq!(
        world.state_of(&doc).await.view.project_key.as_deref(),
        Some("ARC")
    );
    // the person's CLAUDE.md imports it too: it belongs to General now
    write(
        &world.home(),
        ".claude/CLAUDE.md",
        "# Mine\n@../../work/arches/docs/x.md\n",
    );
    let failing = world.service_over_sources(Arc::new(FailsOnce {
        inner: world.store.clone(),
        armed: AtomicBool::new(true),
        conflicts_on_delete: AtomicBool::new(false),
    }));
    failing.discover().await.unwrap();
    // the entries moved first; the row still says project
    assert_eq!(
        world.state_of(&doc).await.view.project_key.as_deref(),
        Some("ARC")
    );
    let scopes = world.entry_scopes().await;
    assert!(
        scopes
            .iter()
            .any(|(path, scope)| path.ends_with("x.md") && scope == "global"),
        "{scopes:?}"
    );
    world.sources.discover().await.unwrap();
    assert_eq!(world.state_of(&doc).await.view.project_key, None);
    assert_eq!(world.state_of(&doc).await.counts.active, 1);
}

#[tokio::test]
async fn a_scope_move_by_discovery_is_kept_under_the_sync_not_the_person() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Root\n@docs/x.md\n");
    write(&repo, "docs/x.md", "# X\nInside.\n");
    world.set_projects(&[&repo]);
    world.sources.discover().await.unwrap();
    write(
        &world.home(),
        ".claude/CLAUDE.md",
        "# Mine\n@../../work/arches/docs/x.md\n",
    );
    world.sources.discover().await.unwrap();
    let scopes = world.entry_scopes().await;
    assert!(
        scopes
            .iter()
            .any(|(path, scope)| path.ends_with("x.md") && scope == "global"),
        "{scopes:?}"
    );
    let actors: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT v.by_kind, v.by_id FROM memory_versions v
         JOIN memory_entries e ON e.id = v.entry_id
         JOIN memory_sources s ON s.id = e.source_id
         WHERE s.path LIKE '%x.md'",
    )
    .fetch_all(&world.raw)
    .await
    .unwrap();
    assert_ne!(actors.len(), 0);
    assert!(
        actors
            .iter()
            .all(|(kind, id)| kind == "agent"
                && id.as_deref().is_some_and(|id| id.starts_with("sync:"))),
        "{actors:?}"
    );
}

#[tokio::test]
async fn a_source_only_waiting_projects_want_counts_for_nobody_until_one_is_approved() {
    let world = world().await;
    let (arches, bravo) = (world.repo(), world.other_repo());
    let doc = arches.join("docs/x.md");
    write(&arches, "CLAUDE.md", "# Arches\n@docs/x.md\n");
    write(&arches, "docs/x.md", "# X\nOnly here.\n");
    write(&bravo, "CLAUDE.md", "# Bravo\n@../arches/docs/x.md\n");
    world.set_areas(&[("ARC", &[&arches]), ("BRA", &[&bravo])]);
    world.sources.discover().await.unwrap();
    let first = world.state_of(&doc).await;
    assert_eq!(first.counts.active, 1);
    assert_eq!(first.discovered.as_ref().unwrap().pending.len(), 1);

    // the project that counted it drops the import; the other still waits for approval
    write(&arches, "CLAUDE.md", "# Arches\nNo import any more.\n");
    for _ in 0..2 {
        world.sources.discover().await.unwrap();
        let idle = world.state_of(&doc).await;
        let found = idle.discovered.as_ref().unwrap();
        assert!(!found.off && found.areas.is_empty(), "nobody counts it");
        assert_eq!(found.pending.iter().collect::<Vec<_>>(), ["BRA"]);
        assert_eq!((idle.counts.active, idle.counts.archived), (0, 1));
    }
    // the approval hands it to the project that waited
    let id = world.state_of(&doc).await.view.source.id().to_string();
    world
        .sources
        .set_enabled(&PERSON, &id, true, None)
        .await
        .unwrap();
    let mine = world.state_of(&doc).await;
    assert_eq!(mine.view.project_key.as_deref(), Some("BRA"));
    assert_eq!((mine.counts.active, mine.counts.archived), (1, 0));
    assert!(mine.discovered.as_ref().unwrap().pending.is_empty());
    let version = mine.view.source.record().version;
    world.sources.discover().await.unwrap();
    let kept = world.state_of(&doc).await;
    assert_eq!(kept.view.source.record().version, version);
    assert_eq!(kept.counts.active, 1);
}

#[tokio::test]
async fn a_second_project_that_finds_the_same_memory_folder_counts_it_as_its_own() {
    let world = world().await;
    let repo = world.repo();
    let memory = world
        .config()
        .join("projects")
        .join(claude_folder_name(&text(&repo)))
        .join("memory");
    write(&memory, "note.md", "# A note\nRemember this.\n");
    world.set_areas(&[("ARC", &[&repo]), ("BRA", &[&repo])]);
    world.sources.discover().await.unwrap();
    let state = world.state_of(&memory).await;
    let found = state.discovered.as_ref().unwrap();
    assert!(found.pending.is_empty(), "{found:?}");
    assert_eq!(found.areas.len(), 2);
    assert!(!found.off);
    assert_eq!(state.view.project_key, None);
    assert_eq!(state.counts.active, 1);
}

#[tokio::test]
async fn a_switch_on_approves_only_the_projects_it_names() {
    let world = world().await;
    let (arches, bravo) = (world.repo(), world.other_repo());
    let shared = world.dir.path().join("work/shared/R.md");
    write(&arches, "CLAUDE.md", "# Arches\n@../shared/R.md\n");
    write(&bravo, "CLAUDE.md", "# Bravo\n@../shared/R.md\n");
    write(world.dir.path(), "work/shared/R.md", "# R\nShared.\n");
    world.set_areas(&[("ARC", &[&arches]), ("BRA", &[&bravo])]);
    world.sources.discover().await.unwrap();
    let id = world.state_of(&shared).await.view.source.id().to_string();
    // naming nobody switches it on and approves nothing
    let none: Vec<String> = Vec::new();
    world
        .sources
        .set_enabled(&PERSON, &id, true, Some(&none))
        .await
        .unwrap();
    let idle = world.state_of(&shared).await;
    let found = idle.discovered.as_ref().unwrap();
    assert!(!found.off && found.areas.is_empty());
    assert_eq!(found.pending.len(), 2);
    assert_eq!(idle.counts.active, 0);
    // one project named: the other still waits, and the source follows the first
    let only = vec![String::from("ARC")];
    world
        .sources
        .set_enabled(&PERSON, &id, true, Some(&only))
        .await
        .unwrap();
    let one = world.state_of(&shared).await;
    let found = one.discovered.as_ref().unwrap();
    assert_eq!(found.pending.iter().collect::<Vec<_>>(), ["BRA"]);
    assert_eq!(one.view.project_key.as_deref(), Some("ARC"));
    assert_eq!(one.counts.active, 1);
    // without a list every waiting project is approved
    world
        .sources
        .set_enabled(&PERSON, &id, true, None)
        .await
        .unwrap();
    let both = world.state_of(&shared).await;
    assert!(both.discovered.as_ref().unwrap().pending.is_empty());
    assert_eq!(both.view.project_key, None);
}

#[tokio::test]
async fn a_reset_with_a_busy_source_deletes_nothing() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let before = world.states().await.len();
    let last = world.states().await.pop().unwrap();
    let id = last.view.source.id().to_string();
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
    let busy = service.reset_discovery(&PERSON).await.unwrap_err();
    assert_eq!(busy.code(), "memory-sync-running");
    assert_eq!(world.states().await.len(), before);
    assert!(
        world
            .states()
            .await
            .iter()
            .all(|state| state.discovered.is_some())
    );
    gate.release.notify_one();
    running.await.unwrap().unwrap();
    // once nothing is busy the reset goes through
    service.reset_discovery(&PERSON).await.unwrap();
    assert_eq!(world.states().await.len(), 0);
}

#[tokio::test]
async fn a_reset_skips_a_source_that_changed_and_goes_on() {
    let world = world().await;
    lay_out(&world);
    world.sources.discover().await.unwrap();
    let before = world.states().await.len();
    let service = world.service_over_sources(Arc::new(FailsOnce {
        inner: world.store.clone(),
        armed: AtomicBool::new(false),
        conflicts_on_delete: AtomicBool::new(true),
    }));
    service.reset_discovery(&PERSON).await.unwrap();
    // one source stays, the others went, and the switches are gone
    assert_eq!(world.states().await.len(), 1);
    assert!(before > 1);
    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM settings WHERE key = 'memory-discovery'")
            .fetch_one(&world.raw)
            .await
            .unwrap();
    assert_eq!(rows, 0);
}

/// Lets the person approve a project after a search read the row and before it writes.
struct ApprovesBeforeWriting {
    inner: Arc<Store>,
    path: String,
    project: String,
    armed: AtomicBool,
}

#[async_trait]
impl DiscoveryRepository for ApprovesBeforeWriting {
    async fn read(&self) -> Result<Option<String>, AppError> {
        DiscoveryRepository::read(self.inner.as_ref()).await
    }

    async fn edit(
        &self,
        edit: &DiscoveryEdit<'_>,
        at: Timestamp,
    ) -> Result<(String, Option<Change>), AppError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            let (path, project) = (self.path.clone(), self.project.clone());
            let approve = move |text: Option<&str>| -> Result<String, AppError> {
                let mut value: serde_json::Value = serde_json::from_str(text.unwrap()).unwrap();
                value["sources"][&path]["approved"] = serde_json::json!([project]);
                value["sources"][&path]["pending"] = serde_json::json!([]);
                Ok(value.to_string())
            };
            DiscoveryRepository::edit(self.inner.as_ref(), &approve, at).await?;
        }
        DiscoveryRepository::edit(self.inner.as_ref(), edit, at).await
    }

    async fn reset(&self, at: Timestamp) -> Result<Option<Change>, AppError> {
        DiscoveryRepository::reset(self.inner.as_ref(), at).await
    }
}

#[tokio::test]
async fn an_approval_made_while_a_search_runs_restores_the_entries_when_that_search_writes() {
    let world = world().await;
    let (arches, bravo) = (world.repo(), world.other_repo());
    let doc = arches.join("docs/x.md");
    write(&arches, "CLAUDE.md", "# Arches\n@docs/x.md\n");
    write(&arches, "docs/x.md", "# X\nOnly here.\n");
    write(&bravo, "CLAUDE.md", "# Bravo\n@../arches/docs/x.md\n");
    world.set_areas(&[("ARC", &[&arches]), ("BRA", &[&bravo])]);
    world.sources.discover().await.unwrap();
    // the project that counted it drops the import: its entry is archived, BRA still waits
    write(&arches, "CLAUDE.md", "# Arches\nNo import any more.\n");
    world.sources.discover().await.unwrap();
    let idle = world.state_of(&doc).await;
    assert_eq!((idle.counts.active, idle.counts.archived), (0, 1));
    // the person approves BRA after the next search read the row; its write turns the source on
    let hooked = Arc::new(ApprovesBeforeWriting {
        inner: world.store.clone(),
        path: path_key(&canon(&doc)),
        project: String::from("BRA"),
        armed: AtomicBool::new(true),
    });
    let service = world.service(world.store.clone(), hooked, world.store.clone());
    service.discover().await.unwrap();
    let after = world.state_of(&doc).await;
    assert!(after.discovered.as_ref().unwrap().pending.is_empty());
    assert_eq!((after.counts.active, after.counts.archived), (1, 0));
}

#[tokio::test]
async fn folders_without_notes_or_a_working_folder_cost_no_git_call() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    world.set_projects(&[&repo]);
    world.set_remote("ARC", REMOTE);
    // run worktrees without a memory folder, and notes of a working folder that is gone
    for at in 0..400 {
        let cwd = world.dir.path().join("runs").join(format!("w{at}"));
        world.claude_folder(&format!("run-{at}"), Some(&cwd), None);
    }
    let gone = world.dir.path().join("deleted");
    world.set_folder_remote(&gone, REMOTE);
    let notes = world.claude_folder("deleted-1", Some(&gone), Some("# Gone\n"));
    fs::remove_dir_all(&gone).unwrap();
    world.sources.discover().await.unwrap();
    assert_eq!(world.targets.2.load(Ordering::SeqCst), 0);
    assert!(!world.has_source(&notes).await);
}

#[tokio::test]
async fn a_remote_asked_once_is_not_asked_again_on_the_next_pass() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    world.set_projects(&[&repo]);
    world.set_remote("ARC", REMOTE);
    let clone = world.dir.path().join("elsewhere").join("arches");
    world.set_folder_remote(&clone, REMOTE);
    let memory = world.claude_folder("clone-1", Some(&clone), Some("# Note\n"));
    world.sources.discover().await.unwrap();
    world.sources.discover().await.unwrap();
    assert_eq!(world.targets.2.load(Ordering::SeqCst), 1);
    assert!(world.has_source(&memory).await);
}

#[tokio::test]
async fn a_clone_inside_a_project_folder_with_another_remote_is_not_its_own() {
    let world = world().await;
    let repo = world.repo();
    write(&repo, "CLAUDE.md", "# Real\n");
    world.set_projects(&[&repo]);
    world.set_remote("ARC", REMOTE);
    let nested = repo.join("vendor").join("lib");
    world.set_folder_remote(&nested, "github.com/other/lib");
    let foreign = world.claude_folder("nested-1", Some(&nested), Some("# Foreign\n"));
    // a nested folder whose remote is unknown still goes with the folder it lies in
    let plain = repo.join("web");
    let kept = world.claude_folder("nested-2", Some(&plain), Some("# Plain\n"));
    world.sources.discover().await.unwrap();
    assert!(!world.has_source(&foreign).await);
    assert!(world.has_source(&kept).await);
}
