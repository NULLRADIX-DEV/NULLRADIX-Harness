#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::memory::{
    BackupBranch, BackupFile, BackupFolder, BackupParts, BackupSettings, IMPORT_FIRST, MemoryActor,
    MemoryBackupService, MemoryInput, MemoryService, PUSH_REJECTED, Pushed, ScopeInput, Synced,
    Timing,
};
use nullradix_app::memory_sources::{MemorySourceRepository, MemorySourceService, SourceInput};
use nullradix_app::projects::ProjectService;
use nullradix_app::{AppError, ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_store::Store;
use std::sync::Mutex;

const PERSON: MemoryActor = MemoryActor::Person;

/// A folder in memory: the files of the last sync and the calls it saw.
#[derive(Default)]
struct Fake {
    files: Mutex<BTreeMap<String, String>>,
    syncs: Mutex<u64>,
    pushes: Mutex<Vec<String>>,
    checked: Mutex<Vec<String>>,
    fail_sync: Mutex<Option<String>>,
    fail_push: Mutex<bool>,
    reject_push: Mutex<bool>,
    import_first: Mutex<bool>,
    /// The ids the last sync was told the memory holds; none when the check was skipped.
    known: Mutex<Option<HashSet<String>>>,
    merged: Mutex<Option<String>>,
    commits: Mutex<u64>,
    /// How long a sync takes, and how many ones ended.
    delay: Mutex<Duration>,
    finished: Mutex<u64>,
    /// The branches the backup wrote, and the ones of other computers.
    written: Mutex<Vec<String>>,
    others: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
}

#[async_trait]
impl BackupFolder for Fake {
    async fn check(&self, folder: &str) -> Result<(), AppError> {
        self.checked.lock().unwrap().push(folder.to_owned());
        if folder.contains("refused") {
            return Err(AppError::invalid("memory-backup-invalid", "not a folder"));
        }
        Ok(())
    }

    async fn sync(
        &self,
        _folder: &str,
        branch: &str,
        _remote: Option<&str>,
        known: Option<&HashSet<String>>,
        files: Vec<BackupFile>,
    ) -> Result<Synced, AppError> {
        *self.syncs.lock().unwrap() += 1;
        *self.known.lock().unwrap() = known.cloned();
        if *self.import_first.lock().unwrap() {
            return Err(AppError::invalid(
                IMPORT_FIRST,
                "import the own branch first",
            ));
        }
        self.written.lock().unwrap().push(branch.to_owned());
        let delay = *self.delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        *self.finished.lock().unwrap() += 1;
        if let Some(message) = self.fail_sync.lock().unwrap().clone() {
            return Err(AppError::invalid("git-failed", message));
        }
        let next: BTreeMap<String, String> = files
            .into_iter()
            .map(|file| (file.path, file.text))
            .collect();
        let mut stored = self.files.lock().unwrap();
        let committed = *stored != next;
        *stored = next;
        let mut commits = self.commits.lock().unwrap();
        if committed {
            *commits += 1;
        }
        Ok(Synced {
            committed,
            commit: (*commits > 0).then(|| format!("{:040x}", *commits)),
        })
    }

    async fn push(
        &self,
        _folder: &str,
        remote: &str,
        branch: &str,
        _known: Option<&HashSet<String>>,
    ) -> Result<Pushed, AppError> {
        assert!(branch.starts_with("nullradix-memory/"), "{branch}");
        self.pushes.lock().unwrap().push(remote.to_owned());
        if *self.reject_push.lock().unwrap() {
            return Err(AppError::bad_gateway(PUSH_REJECTED, "the remote is ahead"));
        }
        if *self.fail_push.lock().unwrap() {
            self.pushes.lock().unwrap().pop();
            return Err(AppError::invalid("git-failed", "no such remote"));
        }
        Ok(Pushed {
            commit: format!("{:040x}", *self.commits.lock().unwrap()),
            merged: self.merged.lock().unwrap().take(),
        })
    }

    async fn branches(&self, _folder: &str, _remote: &str) -> Result<Vec<BackupBranch>, AppError> {
        let mut found = Vec::new();
        if let Some(own) = self.written.lock().unwrap().last() {
            let files = self.files.lock().unwrap();
            found.push(BackupBranch {
                name: own.trim_start_matches("nullradix-memory/").to_owned(),
                reference: own.clone(),
                commit: format!("{:040x}", *self.commits.lock().unwrap()),
                committed_at: 1_000,
                entries: files.len() as u64,
            });
        }
        for (name, files) in self.others.lock().unwrap().iter() {
            found.push(BackupBranch {
                name: name.clone(),
                reference: format!("nullradix-memory/{name}"),
                commit: String::from("f"),
                committed_at: if name.starts_with("new") {
                    3_000
                } else {
                    2_000
                },
                entries: files.len() as u64,
            });
        }
        Ok(found)
    }

    async fn branch(
        &self,
        folder: &str,
        remote: &str,
        name: &str,
    ) -> Result<Option<BackupBranch>, AppError> {
        let all = self.branches(folder, remote).await?;
        Ok(all.into_iter().find(|branch| branch.name == name))
    }

    async fn read(&self, _folder: &str, reference: &str) -> Result<Vec<BackupFile>, AppError> {
        let others = self.others.lock().unwrap();
        let files = match others.get(reference.trim_start_matches("nullradix-memory/")) {
            Some(files) => files.clone(),
            None => self.files.lock().unwrap().clone(),
        };
        Ok(files
            .into_iter()
            .map(|(path, text)| BackupFile { path, text })
            .collect())
    }
}

struct Fixture {
    memory: Arc<MemoryService>,
    sources: Arc<MemorySourceService>,
    store: Arc<Store>,
    backup: Arc<MemoryBackupService>,
    fake: Arc<Fake>,
    dir: nullradix_testkit::TestDir,
}

async fn fixture(timing: Timing) -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let signal = ChangeSignal::new();
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    projects.create("ARC", "Arc").await.unwrap();
    let memory = Arc::new(MemoryService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let sources = Arc::new(MemorySourceService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        memory.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let fake = Arc::new(Fake::default());
    let backup = Arc::new(
        MemoryBackupService::new(BackupParts {
            memory: memory.clone(),
            sources: store.clone(),
            folder: fake.clone(),
            store: store.clone(),
            feed: store.clone(),
            clock: Arc::new(SystemClock),
            signal,
            data_dir: dir.path().to_string_lossy().into_owned(),
            host: String::from("Test PC_1"),
            ids: Arc::new(UuidV7Generator),
        })
        .with_timing(timing),
    );
    Fixture {
        memory,
        sources,
        store,
        backup,
        fake,
        dir,
    }
}

fn folder() -> String {
    std::env::temp_dir()
        .join("nullradix-backup-test")
        .to_string_lossy()
        .into_owned()
}

fn settings(enabled: bool) -> BackupSettings {
    BackupSettings {
        path: Some(folder()),
        enabled,
        ..BackupSettings::default()
    }
}

fn input(scope: &str, title: &str, body: &str) -> MemoryInput {
    MemoryInput {
        scope: ScopeInput {
            scope: scope.to_owned(),
            project: (scope == "project").then(|| String::from("ARC")),
            board: None,
        },
        kind: String::from("knowledge"),
        title: title.to_owned(),
        body: body.to_owned(),
        ..MemoryInput::default()
    }
}

async fn add(fx: &Fixture, scope: &str, title: &str, body: &str) -> String {
    fx.memory
        .create(&PERSON, &input(scope, title, body))
        .await
        .unwrap()
        .entry
        .record()
        .id
        .to_string()
}

fn slow() -> Timing {
    Timing::default()
}

#[tokio::test]
async fn a_backup_holds_the_active_entries_of_general_and_each_project() {
    let fx = fixture(slow()).await;
    let general = add(&fx, "global", "Be kind", "text").await;
    add(&fx, "project", "Use tabs", "text").await;
    let old = add(&fx, "project", "Old", "text").await;
    let version = fx
        .memory
        .get(&PERSON, &old)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    fx.memory.archive(&PERSON, &old, version).await.unwrap();
    fx.memory
        .append_journal(&PERSON, "ARC", "did a thing")
        .await
        .unwrap();
    fx.backup
        .set_settings(&PERSON, settings(false))
        .await
        .unwrap();
    let state = fx.backup.run_now(&PERSON, false).await.unwrap();
    let files: Vec<String> = fx.fake.files.lock().unwrap().keys().cloned().collect();
    assert_eq!(files.len(), 3, "{files:?}");
    assert!(
        files
            .iter()
            .any(|path| path.starts_with("General/be-kind-") && path.contains(&general))
    );
    assert!(files.iter().any(|path| path.starts_with("ARC/use-tabs-")));
    assert!(files.iter().any(|path| path.starts_with("ARC/journal/")));
    assert_eq!(state.status.stored.entries, 3);
    assert_eq!(state.status.stored.last_error, None);
    assert!(state.status.stored.last_run_at.is_some());
    assert_eq!(
        state.status.stored.last_commit.as_deref().map(str::len),
        Some(40)
    );
    assert!(
        fx.fake.pushes.lock().unwrap().is_empty(),
        "no push unless turned on"
    );
}

#[tokio::test]
async fn secrets_and_skills_stay_out_and_a_deleted_entry_loses_its_file() {
    let fx = fixture(slow()).await;
    let doomed = add(&fx, "global", "Doomed", "text").await;
    add(&fx, "global", "Fine", "text").await;
    let dir = nullradix_testkit::tempdir();
    std::fs::create_dir_all(dir.path().join("review")).unwrap();
    std::fs::write(
        dir.path().join("review").join("SKILL.md"),
        "---\nname: review\ndescription: Reviews code\n---\nbody",
    )
    .unwrap();
    let source = fx
        .sources
        .create(
            &PERSON,
            &SourceInput {
                kind: String::from("skills"),
                path: dir.path().to_string_lossy().into_owned(),
                scope: ScopeInput {
                    scope: String::from("global"),
                    ..ScopeInput::default()
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(
        MemorySourceRepository::list(fx.store.as_ref())
            .await
            .unwrap()
            .len(),
        1
    );
    drop(source);
    fx.backup
        .set_settings(&PERSON, settings(false))
        .await
        .unwrap();
    fx.backup.run_now(&PERSON, false).await.unwrap();
    let files: Vec<String> = fx.fake.files.lock().unwrap().keys().cloned().collect();
    assert_eq!(files.len(), 2, "{files:?}");
    let version = fx
        .memory
        .get(&PERSON, &doomed)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    fx.memory.delete(&PERSON, &doomed, version).await.unwrap();
    let state = fx.backup.run_now(&PERSON, false).await.unwrap();
    assert_eq!(fx.fake.files.lock().unwrap().len(), 1);
    assert_eq!(state.status.stored.entries, 1);
}

#[tokio::test]
async fn the_settings_refuse_a_missing_folder_the_data_folder_and_agents() {
    let fx = fixture(slow()).await;
    let nowhere = BackupSettings {
        enabled: true,
        ..BackupSettings::default()
    };
    let error = fx.backup.set_settings(&PERSON, nowhere).await.unwrap_err();
    assert_eq!(error.code(), "memory-backup-invalid");
    let data = fx.dir.path().join("inside");
    let inside = BackupSettings {
        path: Some(data.to_string_lossy().into_owned()),
        ..BackupSettings::default()
    };
    let error = fx.backup.set_settings(&PERSON, inside).await.unwrap_err();
    assert_eq!(error.code(), "memory-backup-invalid");
    let around = BackupSettings {
        path: Some(
            fx.dir
                .path()
                .parent()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        ),
        ..BackupSettings::default()
    };
    assert!(fx.backup.set_settings(&PERSON, around).await.is_err());
    assert!(fx.fake.checked.lock().unwrap().is_empty());
    let refused = BackupSettings {
        path: Some(folder().replace("nullradix-backup-test", "refused")),
        ..BackupSettings::default()
    };
    let error = fx.backup.set_settings(&PERSON, refused).await.unwrap_err();
    assert_eq!(error.message(), "not a folder");
    let agent = MemoryActor::Agent { writer: None };
    for result in [
        fx.backup.set_settings(&agent, settings(false)).await.err(),
        fx.backup.state(&agent).await.err(),
        fx.backup.run_now(&agent, false).await.err(),
        fx.backup.import(&agent, None).await.err(),
        fx.backup.branches(&agent).await.err(),
    ] {
        assert_eq!(result.unwrap().code(), "decision-needs-person");
    }
    let state = fx
        .backup
        .set_settings(&PERSON, settings(false))
        .await
        .unwrap();
    assert_eq!(state.settings.remote, "origin");
    assert!(!state.settings.push);
    assert_eq!(fx.fake.checked.lock().unwrap().len(), 2);
    // the same folder is not checked again
    fx.backup
        .set_settings(&PERSON, settings(true))
        .await
        .unwrap();
    assert_eq!(fx.fake.checked.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_failed_backup_is_reported_in_the_status_and_a_push_failure_keeps_the_commit() {
    let fx = fixture(slow()).await;
    add(&fx, "global", "Fine", "text").await;
    let backup = BackupSettings {
        push: true,
        ..settings(false)
    };
    fx.backup.set_settings(&PERSON, backup).await.unwrap();
    *fx.fake.fail_sync.lock().unwrap() = Some(String::from("disk full"));
    let error = fx.backup.run_now(&PERSON, false).await.unwrap_err();
    assert!(error.message().contains("disk full"));
    let state = fx.backup.state(&PERSON).await.unwrap();
    assert!(
        state
            .status
            .stored
            .last_error
            .unwrap()
            .contains("disk full")
    );
    assert!(state.status.pending, "a failed backup waits for its retry");
    *fx.fake.fail_sync.lock().unwrap() = None;
    *fx.fake.fail_push.lock().unwrap() = true;
    let error = fx.backup.run_now(&PERSON, false).await.unwrap_err();
    assert_eq!(error.code(), "memory-backup-push-failed");
    let state = fx.backup.state(&PERSON).await.unwrap();
    assert!(state.status.stored.last_commit.is_some());
    assert!(state.status.stored.last_push_at.is_none());
    assert!(
        state
            .status
            .stored
            .last_error
            .unwrap()
            .contains("push failed")
    );
    *fx.fake.fail_push.lock().unwrap() = false;
    let state = fx.backup.run_now(&PERSON, false).await.unwrap();
    assert_eq!(state.status.stored.last_error, None);
    assert!(state.status.stored.last_push_at.is_some());
    assert_eq!(fx.fake.pushes.lock().unwrap().as_slice(), ["origin"]);
}

#[tokio::test]
async fn an_import_from_the_backup_restores_entries_and_a_second_one_changes_nothing() {
    let fx = fixture(slow()).await;
    let one = add(&fx, "global", "Rule one", "text one").await;
    add(&fx, "project", "Rule two", "text two").await;
    fx.backup
        .set_settings(&PERSON, settings(false))
        .await
        .unwrap();
    fx.backup.run_now(&PERSON, false).await.unwrap();
    // a stray Markdown file is not an entry
    fx.fake
        .files
        .lock()
        .unwrap()
        .insert(String::from("notes.md"), String::from("# hello"));
    // nobody else has a branch: the default import never takes this computer's own
    let error = fx.backup.import(&PERSON, None).await.unwrap_err();
    assert_eq!(error.code(), "memory-backup-invalid");
    let own = fx.backup.state(&PERSON).await.unwrap().branch;
    let name = own.trim_start_matches("nullradix-memory/").to_owned();
    assert!(name.starts_with("test-pc-1-"), "{name}");
    let held = fx.fake.files.lock().unwrap().clone();
    let stale: BTreeMap<String, String> = held
        .iter()
        .filter(|(path, _)| path.as_str() != "notes.md")
        .map(|(path, text)| (path.clone(), text.clone()))
        .collect();
    // the files of two other computers: the newer one holds the entries, the older one nothing
    fx.fake
        .others
        .lock()
        .unwrap()
        .insert(String::from("old-0000aaaa"), BTreeMap::new());
    fx.fake
        .others
        .lock()
        .unwrap()
        .insert(String::from("new-0000bbbb"), held);
    let listed = fx.backup.branches(&PERSON).await.unwrap();
    assert_eq!(listed.own, name);
    assert_eq!(listed.items.len(), 3);
    assert_eq!(listed.items[0].name, "new-0000bbbb", "newest first");
    let same = fx.backup.import(&PERSON, None).await.unwrap();
    assert_eq!((same.added, same.updated, same.unchanged), (0, 0, 2));
    assert_eq!(same.skipped, 1);
    // a chosen branch is the one that is read, an empty one imports nothing
    let nothing = fx
        .backup
        .import(&PERSON, Some("old-0000aaaa"))
        .await
        .unwrap();
    assert_eq!(
        (nothing.added, nothing.updated, nothing.unchanged),
        (0, 0, 0)
    );
    let unknown = fx.backup.import(&PERSON, Some("gone-1")).await.unwrap_err();
    assert_eq!(unknown.code(), "memory-backup-invalid");
    let bad = fx.backup.import(&PERSON, Some("../x")).await.unwrap_err();
    assert_eq!(bad.code(), "memory-backup-invalid");
    let version = fx
        .memory
        .get(&PERSON, &one)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    fx.memory.delete(&PERSON, &one, version).await.unwrap();
    // the own branch is read only when it is asked for
    *fx.fake.files.lock().unwrap() = stale;
    let back = fx.backup.import(&PERSON, Some(&name)).await.unwrap();
    assert_eq!((back.added, back.updated, back.unchanged), (1, 0, 1));
    let restored = fx.memory.get(&PERSON, &one).await.unwrap();
    assert_eq!(restored.entry.record().title, "Rule one");
}

#[tokio::test]
async fn changes_start_one_debounced_backup_and_nothing_else_does() {
    let timing = Timing {
        debounce: Duration::from_millis(300),
        debounce_max: Duration::from_secs(5),
        min_gap: Duration::from_millis(900),
        retry_after: Duration::from_secs(60),
    };
    let fx = fixture(timing).await;
    fx.backup
        .set_settings(&PERSON, settings(true))
        .await
        .unwrap();
    let stop = tokio_util::sync::CancellationToken::new();
    let task = fx.backup.spawn(stop.clone());
    // turning it on made one backup wait; it runs after the quiet time
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(*fx.fake.syncs.lock().unwrap(), 0);
    assert!(wait_for(|| *fx.fake.syncs.lock().unwrap() == 1).await);
    // a burst of changes makes one backup, after the last of them
    for n in 0..4 {
        add(&fx, "global", &format!("Entry {n}"), "text").await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        *fx.fake.syncs.lock().unwrap(),
        1,
        "still within the quiet time"
    );
    assert!(wait_for(|| *fx.fake.syncs.lock().unwrap() == 2).await);
    // the fake counts a sync before it stores the files, so wait for those too
    assert!(wait_for(|| fx.fake.files.lock().unwrap().len() == 4).await);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(*fx.fake.syncs.lock().unwrap(), 2, "no change, no backup");
    // a change outside memory starts nothing
    fx.backup
        .set_settings(&PERSON, settings(true))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(*fx.fake.syncs.lock().unwrap(), 2);
    // turned off, a change starts nothing either
    fx.backup
        .set_settings(&PERSON, settings(false))
        .await
        .unwrap();
    add(&fx, "global", "After off", "text").await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(*fx.fake.syncs.lock().unwrap(), 2);
    stop.cancel();
    task.await.unwrap();
}

async fn wait_for(done: impl Fn() -> bool) -> bool {
    for _ in 0..100 {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn a_running_backup_finishes_when_the_daemon_stops() {
    let timing = Timing {
        debounce: Duration::from_millis(100),
        debounce_max: Duration::from_secs(5),
        min_gap: Duration::from_millis(100),
        retry_after: Duration::from_secs(60),
    };
    let fx = fixture(timing).await;
    *fx.fake.delay.lock().unwrap() = Duration::from_millis(600);
    fx.backup
        .set_settings(&PERSON, settings(true))
        .await
        .unwrap();
    let stop = tokio_util::sync::CancellationToken::new();
    let task = fx.backup.spawn(stop.clone());
    assert!(wait_for(|| *fx.fake.syncs.lock().unwrap() == 1).await);
    stop.cancel();
    task.await.unwrap();
    assert_eq!(
        *fx.fake.finished.lock().unwrap(),
        1,
        "the run was not cut off"
    );
}

#[tokio::test]
async fn a_push_the_remote_rejected_is_not_tried_again_by_the_clock_and_always_writes_the_same_branch()
 {
    let timing = Timing {
        debounce: Duration::from_millis(100),
        debounce_max: Duration::from_secs(5),
        min_gap: Duration::from_millis(100),
        retry_after: Duration::from_millis(200),
    };
    let fx = fixture(timing).await;
    let pushing = BackupSettings {
        push: true,
        ..settings(true)
    };
    add(&fx, "global", "First", "text").await;
    fx.backup.set_settings(&PERSON, pushing).await.unwrap();
    *fx.fake.reject_push.lock().unwrap() = true;
    let stop = tokio_util::sync::CancellationToken::new();
    let task = fx.backup.spawn(stop.clone());
    assert!(wait_for(|| fx.fake.pushes.lock().unwrap().len() == 1).await);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(
        fx.fake.pushes.lock().unwrap().len(),
        1,
        "no retry by the clock"
    );
    let state = fx.backup.state(&PERSON).await.unwrap();
    assert!(!state.status.pending);
    assert!(
        state
            .status
            .stored
            .last_error
            .unwrap()
            .contains("push failed")
    );
    // a failure of another kind does come back
    *fx.fake.reject_push.lock().unwrap() = false;
    *fx.fake.fail_push.lock().unwrap() = true;
    add(&fx, "global", "Changed", "text").await;
    assert!(wait_for(|| *fx.fake.syncs.lock().unwrap() >= 3).await);
    stop.cancel();
    task.await.unwrap();
    let written = fx.fake.written.lock().unwrap().clone();
    // every backup went to the same branch of this computer
    assert!(written.windows(2).all(|pair| pair[0] == pair[1]));
    assert!(written[0].starts_with("nullradix-memory/test-pc-1-"));
}

fn service_on(fx: &Fixture, host: &str) -> MemoryBackupService {
    MemoryBackupService::new(BackupParts {
        memory: fx.memory.clone(),
        sources: fx.store.clone(),
        folder: fx.fake.clone(),
        store: fx.store.clone(),
        feed: fx.store.clone(),
        clock: Arc::new(SystemClock),
        signal: ChangeSignal::new(),
        data_dir: fx.dir.path().to_string_lossy().into_owned(),
        host: host.to_owned(),
        ids: Arc::new(UuidV7Generator),
    })
}

#[tokio::test]
async fn a_restored_database_on_another_host_starts_a_new_branch_and_leaves_the_old_one() {
    let fx = fixture(slow()).await;
    add(&fx, "global", "Rule", "text").await;
    fx.backup
        .set_settings(&PERSON, settings(false))
        .await
        .unwrap();
    fx.backup.run_now(&PERSON, false).await.unwrap();
    let first = fx.backup.state(&PERSON).await.unwrap().branch;
    // the same host in other letters is the same computer
    let same = service_on(&fx, " TEST PC_1 ");
    assert_eq!(same.state(&PERSON).await.unwrap().branch, first);
    // another host means the database was restored or copied: a new branch, the old one stays
    let moved = service_on(&fx, "New Laptop");
    moved.run_now(&PERSON, false).await.unwrap();
    let second = moved.state(&PERSON).await.unwrap().branch;
    assert_ne!(second, first);
    assert!(
        second.starts_with("nullradix-memory/new-laptop-"),
        "{second}"
    );
    let written = fx.fake.written.lock().unwrap().clone();
    assert_eq!(written, [first.clone(), second.clone()]);
    assert_eq!(moved.state(&PERSON).await.unwrap().branch, second);
    // coming back to the old host does not take the old branch back by itself
    let back = service_on(&fx, "Test PC_1")
        .state(&PERSON)
        .await
        .unwrap()
        .branch;
    assert_ne!(back, second);
    assert_ne!(back, first);
}

#[tokio::test]
async fn an_unknown_host_name_keeps_the_name_of_the_branch() {
    let fx = fixture(slow()).await;
    fx.backup
        .set_settings(&PERSON, settings(false))
        .await
        .unwrap();
    let first = fx.backup.state(&PERSON).await.unwrap().branch;
    // a system that says nothing about the host names it no other computer
    let silent = service_on(&fx, "");
    assert_eq!(silent.state(&PERSON).await.unwrap().branch, first);
    assert_eq!(
        service_on(&fx, "TEST PC_1")
            .state(&PERSON)
            .await
            .unwrap()
            .branch,
        first
    );
    // and the host named later is still the one stored
    assert_eq!(silent.state(&PERSON).await.unwrap().branch, first);
    let other = service_on(&fx, "elsewhere")
        .state(&PERSON)
        .await
        .unwrap()
        .branch;
    assert_ne!(other, first);
}

#[tokio::test]
async fn a_backup_that_needs_an_import_first_says_so_and_a_merge_of_a_writer_warns() {
    let fx = fixture(slow()).await;
    add(&fx, "global", "Rule", "text").await;
    let pushing = BackupSettings {
        push: true,
        ..settings(false)
    };
    fx.backup.set_settings(&PERSON, pushing).await.unwrap();
    *fx.fake.import_first.lock().unwrap() = true;
    assert!(fx.backup.run_now(&PERSON, false).await.is_err());
    let status = fx.backup.state(&PERSON).await.unwrap().status.stored;
    assert!(status.import_first);
    assert!(status.last_error.unwrap().contains("import"));
    *fx.fake.import_first.lock().unwrap() = false;
    fx.backup.run_now(&PERSON, false).await.unwrap();
    let status = fx.backup.state(&PERSON).await.unwrap().status.stored;
    assert!(!status.import_first);
    assert_eq!(status.warning, None);
    // a remote tip that is not the one this computer pushed last: somebody else writes there
    *fx.fake.merged.lock().unwrap() = Some(String::from("f"));
    fx.backup.run_now(&PERSON, false).await.unwrap();
    let status = fx.backup.state(&PERSON).await.unwrap().status.stored;
    assert!(status.warning.unwrap().contains("Another computer"));
    fx.backup.run_now(&PERSON, false).await.unwrap();
    let status = fx.backup.state(&PERSON).await.unwrap().status.stored;
    assert_eq!(status.warning, None);
}

#[tokio::test]
async fn the_backup_names_every_entry_id_of_the_memory_and_anyway_names_none() {
    let fx = fixture(slow()).await;
    let active = add(&fx, "global", "Active", "text").await;
    let archived = add(&fx, "global", "Archived", "text").await;
    let version = || AppError::client_version(1).unwrap();
    fx.memory
        .archive(&PERSON, &archived, version())
        .await
        .unwrap();
    fx.backup
        .set_settings(&PERSON, settings(false))
        .await
        .unwrap();
    fx.backup.run_now(&PERSON, false).await.unwrap();
    let told = fx.fake.known.lock().unwrap().clone().unwrap();
    let all: HashSet<String> = [active, archived].into_iter().collect();
    assert_eq!(told, all);
    fx.backup.run_now(&PERSON, true).await.unwrap();
    assert_eq!(*fx.fake.known.lock().unwrap(), None);
    // the next run checks again
    fx.backup.run_now(&PERSON, false).await.unwrap();
    assert!(fx.fake.known.lock().unwrap().is_some());
}
