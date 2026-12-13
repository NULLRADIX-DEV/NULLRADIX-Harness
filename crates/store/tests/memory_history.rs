#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::memory::{
    MemoryActor, MemoryInput, MemoryPatch, MemoryRepository, MemoryService, ScopeInput,
    VersionDetail, VersionSummary,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{ChangeSignal, Clock, ErrorKind, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Actor, ChangeKind, HISTORY_KEEP_DAYS, HISTORY_KEEP_VERSIONS, HISTORY_MAX_VERSIONS, Id,
    MemoryChanges, MemoryDraft, MemoryEntry, MemoryKind, MemoryScope, MemoryState, Revision,
    Timestamp, Validity, Version, VersionActor, Via,
};
use nullradix_store::Store;

const DAY: i64 = 24 * 60 * 60 * 1000;
const START: i64 = 1_800_000_000_000;

struct MovingClock(Arc<AtomicI64>);

impl Clock for MovingClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

struct Fixture {
    memory: MemoryService,
    projects: ProjectService,
    boards: BoardService,
    person: Actor,
    store: Arc<Store>,
    clock: Arc<AtomicI64>,
    dir: nullradix_testkit::TestDir,
}

impl Fixture {
    fn at(&self, millis: i64) {
        self.clock.store(millis, Ordering::SeqCst);
    }
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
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
    boards.create(project.id(), "Main", &person).await.unwrap();
    let clock = Arc::new(AtomicI64::new(START));
    Fixture {
        memory: MemoryService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            Arc::new(MovingClock(clock.clone())),
            Arc::new(UuidV7Generator),
            signal,
        ),
        projects,
        boards,
        person,
        store,
        clock,
        dir,
    }
}

fn input(title: &str) -> MemoryInput {
    MemoryInput {
        scope: ScopeInput {
            scope: String::from("global"),
            ..ScopeInput::default()
        },
        kind: String::from("rule"),
        title: title.to_owned(),
        body: String::from("Line one\nLine two\n"),
        ..MemoryInput::default()
    }
}

fn retitle(title: &str) -> MemoryPatch {
    MemoryPatch {
        title: Some(title.to_owned()),
        ..MemoryPatch::default()
    }
}

async fn create(fx: &Fixture, title: &str) -> (String, Id<MemoryEntry>) {
    let view = fx
        .memory
        .create(&MemoryActor::Person, &input(title))
        .await
        .unwrap();
    (view.entry.id().to_string(), view.entry.id())
}

async fn versions(fx: &Fixture, id: Id<MemoryEntry>) -> Vec<VersionSummary> {
    let mut all = Vec::new();
    let mut before = None;
    loop {
        let page = fx.store.versions(id, before, 100).await.unwrap();
        all.extend(page.items);
        match page.next {
            Some(next) => before = Some(next),
            None => return all,
        }
    }
}

/// A change by `revision` straight through the store, as the sync or an import makes it.
async fn change_as(
    fx: &Fixture,
    id: Id<MemoryEntry>,
    revision: &Revision,
    next: impl FnOnce(&MemoryEntry, Timestamp) -> MemoryEntry,
) {
    let mut write = MemoryRepository::begin(fx.store.as_ref(), revision)
        .await
        .unwrap();
    let current = write.entry(id).await.unwrap().unwrap();
    let updated = next(&current, SystemClock.now());
    write
        .update(&updated, current.record().version)
        .await
        .unwrap();
    write.commit().await.unwrap();
}

fn retitled(entry: &MemoryEntry, title: &str, now: Timestamp) -> MemoryEntry {
    entry
        .edited(
            MemoryChanges {
                title: Some(title.to_owned()),
                ..MemoryChanges::default()
            },
            now,
        )
        .unwrap()
}

#[tokio::test]
async fn a_new_entry_has_no_history() {
    let fx = fixture().await;
    let (_, id) = create(&fx, "First").await;
    assert_eq!(versions(&fx, id).await.len(), 0);
    let agent = fx
        .memory
        .create(
            &MemoryActor::Agent {
                writer: Some(String::from("run:1")),
            },
            &input("From an agent"),
        )
        .await
        .unwrap();
    assert_eq!(versions(&fx, agent.entry.id()).await.len(), 0);
}

#[tokio::test]
async fn every_change_keeps_the_old_state_with_who_when_and_the_version() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    fx.at(START + 1_000);
    let edited = fx
        .memory
        .update(
            &MemoryActor::Person,
            &text,
            &retitle("Second"),
            Version::INITIAL,
        )
        .await
        .unwrap();
    assert_eq!(edited.entry.record().version.value(), 2);
    let kept = versions(&fx, id).await;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].version.value(), 1);
    assert_eq!(kept[0].title, "First");
    assert_eq!(kept[0].change, ChangeKind::Edit);
    assert_eq!(kept[0].by, VersionActor::Person);
    assert_eq!(kept[0].at, Timestamp::from_millis(START + 1_000));
    let detail = fx
        .store
        .version(id, Version::INITIAL)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.stored.before.title, "First");
    assert_eq!(detail.stored.before.body, "Line one\nLine two\n");
    assert_eq!(detail.after.unwrap().title, "Second");
}

#[tokio::test]
async fn each_kind_of_change_is_kept_with_its_actor() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "Rule").await;
    let person = MemoryActor::Person;
    let edited = fx
        .memory
        .update(&person, &text, &retitle("Rule 2"), Version::INITIAL)
        .await
        .unwrap();
    let archived = fx
        .memory
        .archive(&person, &text, edited.entry.record().version)
        .await
        .unwrap();
    fx.memory
        .restore(&person, &text, archived.entry.record().version)
        .await
        .unwrap();
    change_as(&fx, id, &Revision::sync("source-1"), |entry, now| {
        retitled(entry, "Rule 3", now)
    })
    .await;
    change_as(
        &fx,
        id,
        &Revision::new(VersionActor::Person, Via::Import),
        |entry, now| retitled(entry, "Rule 4", now),
    )
    .await;
    change_as(
        &fx,
        id,
        &Revision::new(VersionActor::Agent(String::from("run:9")), Via::Direct),
        |entry, now| retitled(entry, "Rule 5", now),
    )
    .await;
    change_as(
        &fx,
        id,
        &Revision::new(
            VersionActor::Session(String::from("claude-code:ARC")),
            Via::Direct,
        ),
        |entry, now| retitled(entry, "Rule 6", now),
    )
    .await;
    let mut kept = versions(&fx, id).await;
    kept.reverse();
    let seen: Vec<(i64, ChangeKind, VersionActor)> = kept
        .iter()
        .map(|item| (item.version.value(), item.change, item.by.clone()))
        .collect();
    assert_eq!(
        seen,
        vec![
            (1, ChangeKind::Edit, VersionActor::Person),
            (2, ChangeKind::Archive, VersionActor::Person),
            (3, ChangeKind::Restore, VersionActor::Person),
            (
                4,
                ChangeKind::Sync,
                VersionActor::Agent(String::from("sync:source-1"))
            ),
            (5, ChangeKind::Import, VersionActor::Person),
            (
                6,
                ChangeKind::Edit,
                VersionActor::Agent(String::from("run:9"))
            ),
            (
                7,
                ChangeKind::Edit,
                VersionActor::Session(String::from("claude-code:ARC"))
            ),
        ]
    );
}

#[tokio::test]
async fn confirm_and_reject_of_a_left_over_proposal_are_kept() {
    let fx = fixture().await;
    for (title, reject) in [("To confirm", false), ("To reject", true)] {
        let draft = MemoryDraft::new(
            MemoryScope::Global,
            MemoryKind::Rule,
            title,
            "x",
            &[] as &[&str],
            false,
            Validity::default(),
        )
        .unwrap();
        let id = Id::from_uuid(uuid::Uuid::now_v7());
        let mut record =
            MemoryEntry::by_agent(id, draft, String::from("run:old"), SystemClock.now())
                .record()
                .clone();
        record.state = MemoryState::Proposed;
        let mut write = MemoryRepository::begin(fx.store.as_ref(), &Revision::person())
            .await
            .unwrap();
        write.insert(&MemoryEntry::restore(record)).await.unwrap();
        write.commit().await.unwrap();
        let text = id.to_string();
        if reject {
            fx.memory
                .reject(&MemoryActor::Person, &text, None, Version::INITIAL)
                .await
                .unwrap();
        } else {
            fx.memory
                .confirm(&MemoryActor::Person, &text, None, Version::INITIAL)
                .await
                .unwrap();
        }
        let kept = versions(&fx, id).await;
        let expected = if reject {
            ChangeKind::Reject
        } else {
            ChangeKind::Confirm
        };
        assert_eq!((kept.len(), kept[0].change), (1, expected), "{title}");
        let detail = fx
            .store
            .version(id, Version::INITIAL)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(detail.stored.before.state, MemoryState::Proposed);
    }
}

#[tokio::test]
async fn a_conflicting_update_keeps_no_version() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    let stale = fx
        .memory
        .update(
            &MemoryActor::Person,
            &text,
            &retitle("Second"),
            Version::from_stored(7),
        )
        .await
        .unwrap_err();
    assert_eq!(stale.kind(), ErrorKind::Conflict);
    assert_eq!(versions(&fx, id).await.len(), 0);
}

#[tokio::test]
async fn deleting_an_entry_takes_its_history_with_it() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    fx.memory
        .update(
            &MemoryActor::Person,
            &text,
            &retitle("Second"),
            Version::INITIAL,
        )
        .await
        .unwrap();
    assert_eq!(versions(&fx, id).await.len(), 1);
    fx.memory
        .delete(&MemoryActor::Person, &text, Version::from_stored(2))
        .await
        .unwrap();
    assert_eq!(versions(&fx, id).await.len(), 0);
    let gone = fx
        .memory
        .versions(&MemoryActor::Person, &text, None, None)
        .await;
    assert_eq!(gone.unwrap_err().code(), "memory-not-found");
}

/// Changes the title of the entry `count` times, one minute apart, from the clock on.
async fn churn(fx: &Fixture, text: &str, count: usize, first: i64) {
    let mut version = fx
        .memory
        .get(&MemoryActor::Person, text)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    for n in 0..count {
        fx.at(first + i64::try_from(n).unwrap() * 60_000);
        let view = fx
            .memory
            .update(
                &MemoryActor::Person,
                text,
                &retitle(&format!("Title {first} {n}")),
                version,
            )
            .await
            .unwrap();
        version = view.entry.record().version;
    }
}

#[tokio::test]
async fn young_versions_are_kept_beyond_the_newest_fifty() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    churn(&fx, &text, HISTORY_KEEP_VERSIONS + 10, START).await;
    assert_eq!(versions(&fx, id).await.len(), HISTORY_KEEP_VERSIONS + 10);
}

#[tokio::test]
async fn old_versions_go_except_the_newest_fifty() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    churn(&fx, &text, 70, START).await;
    // a quiet entry: the next change comes after the keep days
    let later = START + (HISTORY_KEEP_DAYS + 1) * DAY;
    churn(&fx, &text, 1, later).await;
    let kept = versions(&fx, id).await;
    // 71 changes in all: the newest 50 stay, the 21 older ones are past the keep days
    assert_eq!(kept.len(), HISTORY_KEEP_VERSIONS);
    assert_eq!(kept[0].version.value(), 71);
    assert_eq!(kept[HISTORY_KEEP_VERSIONS - 1].version.value(), 22);
}

#[tokio::test]
async fn versions_within_the_keep_days_survive_the_age_cut() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    churn(&fx, &text, 60, START).await;
    // 89 days later: still inside the keep days
    churn(&fx, &text, 1, START + (HISTORY_KEEP_DAYS - 1) * DAY).await;
    assert_eq!(versions(&fx, id).await.len(), 61);
}

#[tokio::test]
async fn no_entry_keeps_more_than_the_cap_whatever_their_age() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    churn(&fx, &text, HISTORY_MAX_VERSIONS + 5, START).await;
    let kept = versions(&fx, id).await;
    assert_eq!(kept.len(), HISTORY_MAX_VERSIONS);
    assert_eq!(
        kept[0].version.value(),
        i64::try_from(HISTORY_MAX_VERSIONS + 5).unwrap()
    );
}

#[tokio::test]
async fn the_periodic_prune_drops_old_versions_of_idle_entries() {
    let fx = fixture().await;
    let (idle_text, idle) = create(&fx, "Idle").await;
    let (busy_text, busy) = create(&fx, "Busy").await;
    churn(&fx, &idle_text, 60, START).await;
    churn(&fx, &busy_text, 3, START).await;
    assert_eq!(versions(&fx, idle).await.len(), 60);
    let now = Timestamp::from_millis(START + (HISTORY_KEEP_DAYS + 1) * DAY);
    let pruned = fx.store.prune_history(now).await.unwrap();
    assert_eq!(pruned, 10);
    assert_eq!(versions(&fx, idle).await.len(), HISTORY_KEEP_VERSIONS);
    // few versions are all among the newest fifty, however old
    assert_eq!(versions(&fx, busy).await.len(), 3);
    // a second pass finds nothing
    assert_eq!(fx.store.prune_history(now).await.unwrap(), 0);
}

#[tokio::test]
async fn the_history_pages_newest_first() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    churn(&fx, &text, 5, START).await;
    let first = fx.store.versions(id, None, 2).await.unwrap();
    let numbers: Vec<i64> = first
        .items
        .iter()
        .map(|item| item.version.value())
        .collect();
    assert_eq!(numbers, [5, 4]);
    assert_eq!(first.next, Some(Version::from_stored(4)));
    let second = fx.store.versions(id, first.next, 2).await.unwrap();
    let numbers: Vec<i64> = second
        .items
        .iter()
        .map(|item| item.version.value())
        .collect();
    assert_eq!(numbers, [3, 2]);
    let last = fx.store.versions(id, second.next, 2).await.unwrap();
    assert_eq!(last.items.len(), 1);
    assert_eq!(last.next, None);
}

#[tokio::test]
async fn restoring_a_version_brings_its_content_back_as_a_new_change() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "Original").await;
    let person = MemoryActor::Person;
    fx.at(START + 1_000);
    let v2 = fx
        .memory
        .update(
            &person,
            &text,
            &MemoryPatch {
                title: Some(String::from("Changed")),
                body: Some(String::from("New body")),
                tags: Some(vec![String::from("a")]),
                always: Some(true),
                ..MemoryPatch::default()
            },
            Version::INITIAL,
        )
        .await
        .unwrap();
    fx.at(START + 2_000);
    let restored = fx
        .memory
        .restore_version(&person, &text, Version::INITIAL, v2.entry.record().version)
        .await
        .unwrap();
    let record = restored.entry.record();
    assert_eq!(record.title, "Original");
    assert_eq!(record.body, "Line one\nLine two\n");
    assert_eq!(record.tags.len(), 0);
    assert!(!record.always);
    assert_eq!(record.version.value(), 3);
    assert_eq!(record.state, MemoryState::Active);
    let kept = versions(&fx, id).await;
    assert_eq!(kept[0].version.value(), 2);
    assert_eq!(kept[0].change, ChangeKind::Rollback);
    assert_eq!(kept[0].by, VersionActor::Person);
    assert_eq!(kept[0].title, "Changed");
    // and the restore itself can be taken back
    let back = fx
        .memory
        .restore_version(
            &person,
            &text,
            Version::from_stored(2),
            restored.entry.record().version,
        )
        .await
        .unwrap();
    assert_eq!(back.entry.record().title, "Changed");
    assert_eq!(back.entry.record().body, "New body");
    assert!(back.entry.record().always);
}

#[tokio::test]
async fn a_restore_leaves_the_state_alone() {
    let fx = fixture().await;
    let (text, _) = create(&fx, "Original").await;
    let person = MemoryActor::Person;
    let v2 = fx
        .memory
        .update(&person, &text, &retitle("Changed"), Version::INITIAL)
        .await
        .unwrap();
    let archived = fx
        .memory
        .archive(&person, &text, v2.entry.record().version)
        .await
        .unwrap();
    let restored = fx
        .memory
        .restore_version(
            &person,
            &text,
            Version::INITIAL,
            archived.entry.record().version,
        )
        .await
        .unwrap();
    assert_eq!(restored.entry.record().title, "Original");
    assert_eq!(restored.entry.record().state, MemoryState::Archived);
}

#[tokio::test]
async fn restoring_the_current_content_writes_nothing() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "Original").await;
    let person = MemoryActor::Person;
    let v2 = fx
        .memory
        .update(&person, &text, &retitle("Changed"), Version::INITIAL)
        .await
        .unwrap();
    let v3 = fx
        .memory
        .update(
            &person,
            &text,
            &retitle("Original"),
            v2.entry.record().version,
        )
        .await
        .unwrap();
    let same = fx
        .memory
        .restore_version(&person, &text, Version::INITIAL, v3.entry.record().version)
        .await
        .unwrap();
    assert_eq!(same.entry.record().version, v3.entry.record().version);
    assert_eq!(versions(&fx, id).await.len(), 2);
}

#[tokio::test]
async fn a_restore_refuses_stale_versions_and_unknown_ones() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "Original").await;
    let person = MemoryActor::Person;
    fx.memory
        .update(&person, &text, &retitle("Changed"), Version::INITIAL)
        .await
        .unwrap();
    let stale = fx
        .memory
        .restore_version(&person, &text, Version::INITIAL, Version::INITIAL)
        .await
        .unwrap_err();
    assert_eq!(stale.kind(), ErrorKind::Conflict);
    let unknown = fx
        .memory
        .restore_version(
            &person,
            &text,
            Version::from_stored(9),
            Version::from_stored(2),
        )
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), "memory-version-not-found");
    let stranger = fx
        .memory
        .restore_version(
            &person,
            &Id::<MemoryEntry>::from_uuid(uuid::Uuid::now_v7()).to_string(),
            Version::INITIAL,
            Version::INITIAL,
        )
        .await
        .unwrap_err();
    assert_eq!(stranger.kind(), ErrorKind::NotFound);
    assert_eq!(
        fx.memory
            .get(&person, &text)
            .await
            .unwrap()
            .entry
            .record()
            .title,
        "Changed"
    );
    assert_eq!(versions(&fx, id).await.len(), 1);
}

#[tokio::test]
async fn a_restore_refuses_a_scope_whose_project_is_gone() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    // a project without boards, so that it can go
    let temporary = fx.projects.create("TMP", "Temporary").await.unwrap();
    let scoped = MemoryInput {
        scope: ScopeInput {
            scope: String::from("project"),
            project: Some(String::from("TMP")),
            board: None,
        },
        ..input("In the project")
    };
    let view = fx.memory.create(&person, &scoped).await.unwrap();
    let text = view.entry.id().to_string();
    let moved = fx
        .memory
        .update(
            &person,
            &text,
            &MemoryPatch {
                scope: Some(ScopeInput {
                    scope: String::from("global"),
                    ..ScopeInput::default()
                }),
                ..MemoryPatch::default()
            },
            Version::INITIAL,
        )
        .await
        .unwrap();
    fx.projects
        .delete(temporary.id(), temporary.version())
        .await
        .unwrap();
    let refused = fx
        .memory
        .restore_version(
            &person,
            &text,
            Version::INITIAL,
            moved.entry.record().version,
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "memory-version-scope-gone");
}

/// An entry on a new board of ARC, moved to global at once.
async fn moved_off_a_board(fx: &Fixture) -> (String, nullradix_app::boards::BoardSummary, Version) {
    let arc = fx.projects.list().await.unwrap().remove(0);
    let board = fx
        .boards
        .create(arc.id(), "Extra", &fx.person)
        .await
        .unwrap();
    let person = MemoryActor::Person;
    let scoped = MemoryInput {
        scope: ScopeInput {
            scope: String::from("board"),
            project: None,
            board: Some(board.board.id().to_string()),
        },
        ..input("On the board")
    };
    let text = fx
        .memory
        .create(&person, &scoped)
        .await
        .unwrap()
        .entry
        .id()
        .to_string();
    let moved = fx
        .memory
        .update(
            &person,
            &text,
            &MemoryPatch {
                scope: Some(ScopeInput {
                    scope: String::from("global"),
                    ..ScopeInput::default()
                }),
                ..MemoryPatch::default()
            },
            Version::INITIAL,
        )
        .await
        .unwrap();
    (text, board, moved.entry.record().version)
}

#[tokio::test]
async fn a_restore_refuses_a_scope_whose_board_is_gone() {
    let fx = fixture().await;
    let (text, board, version) = moved_off_a_board(&fx).await;
    let arc = fx.projects.list().await.unwrap().remove(0);
    fx.boards
        .delete(
            arc.id(),
            board.board.id(),
            board.board.version(),
            false,
            &fx.person,
            false,
        )
        .await
        .unwrap();
    let refused = fx
        .memory
        .restore_version(&MemoryActor::Person, &text, Version::INITIAL, version)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "memory-version-scope-gone");
}

#[tokio::test]
async fn a_restore_refuses_a_board_that_now_belongs_to_another_project() {
    let fx = fixture().await;
    let (text, _, version) = moved_off_a_board(&fx).await;
    let other = fx.projects.create("OTH", "Other").await.unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(fx.dir.path().join("nullradix.db")),
        )
        .await
        .unwrap();
    // the kept state names the board under another project
    sqlx::query(
        "UPDATE memory_versions SET state_json = json_set(state_json, '$.entry.project', ?)",
    )
    .bind(other.id().to_string())
    .execute(&pool)
    .await
    .unwrap();
    let refused = fx
        .memory
        .restore_version(&MemoryActor::Person, &text, Version::INITIAL, version)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "memory-version-scope-gone");
}

#[tokio::test]
async fn a_restore_of_a_missing_entry_is_not_found() {
    let fx = fixture().await;
    let refused = fx
        .memory
        .restore_version(
            &MemoryActor::Person,
            &Id::<MemoryEntry>::from_uuid(uuid::Uuid::from_u128(7)).to_string(),
            Version::INITIAL,
            Version::INITIAL,
        )
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::NotFound);
    assert_eq!(
        refused.code(),
        fx.memory
            .versions(
                &MemoryActor::Person,
                &Id::<MemoryEntry>::from_uuid(uuid::Uuid::from_u128(7)).to_string(),
                None,
                None,
            )
            .await
            .unwrap_err()
            .code()
    );
}

#[tokio::test]
async fn the_state_after_a_change_is_unknown_when_the_next_version_is_gone() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    churn(&fx, &text, 3, START).await;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(fx.dir.path().join("nullradix.db")),
        )
        .await
        .unwrap();
    sqlx::query("DELETE FROM memory_versions WHERE version = 2")
        .execute(&pool)
        .await
        .unwrap();
    let gap = fx
        .store
        .version(id, Version::INITIAL)
        .await
        .unwrap()
        .unwrap();
    assert!(gap.after.is_none());
    let next = fx
        .store
        .version(id, Version::from_stored(3))
        .await
        .unwrap()
        .unwrap();
    assert!(next.after.is_some());
}

#[tokio::test]
async fn a_restore_scans_the_old_version_for_secrets_and_leaves_the_entry_alone() {
    let fx = fixture().await;
    let (text, _) = create(&fx, "First").await;
    let edited = fx
        .memory
        .update(
            &MemoryActor::Person,
            &text,
            &retitle("Second"),
            Version::INITIAL,
        )
        .await
        .unwrap();
    let now = edited.entry.record().version;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(fx.dir.path().join("nullradix.db")),
        )
        .await
        .unwrap();
    let secret = ["ghp", "_", "R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx"].concat();
    let clean: String = sqlx::query_scalar("SELECT state_json FROM memory_versions")
        .fetch_one(&pool)
        .await
        .unwrap();
    for field in ["title", "body", "why", "howToApply", "description"] {
        sqlx::query("UPDATE memory_versions SET state_json = json_set(?, ?, ?)")
            .bind(&clean)
            .bind(format!("$.entry.{field}"))
            .bind(format!("the token is {secret}"))
            .execute(&pool)
            .await
            .unwrap();
        let refused = fx
            .memory
            .restore_version(&MemoryActor::Person, &text, Version::INITIAL, now)
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "memory-secret", "{field}");
        assert_eq!(refused.fields()[0].field, field);
    }
    let kept = fx.memory.get(&MemoryActor::Person, &text).await.unwrap();
    assert_eq!(kept.entry.record().version, now);
    assert_eq!(kept.entry.record().title, "Second");
}

#[tokio::test]
async fn agents_neither_read_nor_restore_history() {
    let fx = fixture().await;
    let (text, _) = create(&fx, "First").await;
    fx.memory
        .update(
            &MemoryActor::Person,
            &text,
            &retitle("Second"),
            Version::INITIAL,
        )
        .await
        .unwrap();
    let agent = MemoryActor::Agent {
        writer: Some(String::from("run:1")),
    };
    let refusals = [
        fx.memory.versions(&agent, &text, None, None).await.err(),
        fx.memory
            .version(&agent, &text, Version::INITIAL)
            .await
            .err(),
        fx.memory
            .restore_version(&agent, &text, Version::INITIAL, Version::from_stored(2))
            .await
            .err(),
    ];
    for refusal in refusals {
        assert_eq!(refusal.unwrap().code(), "decision-needs-person");
    }
}

#[tokio::test]
async fn the_detail_of_the_newest_version_ends_in_the_entry_as_it_is() {
    let fx = fixture().await;
    let (text, id) = create(&fx, "First").await;
    churn(&fx, &text, 3, START).await;
    let VersionDetail { stored, after } = fx
        .store
        .version(id, Version::from_stored(3))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.before.title, format!("Title {START} 1"));
    assert_eq!(after.unwrap().title, format!("Title {START} 2"));
    let middle = fx
        .store
        .version(id, Version::from_stored(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(middle.after.unwrap().title, format!("Title {START} 1"));
    assert!(
        fx.store
            .version(id, Version::from_stored(9))
            .await
            .unwrap()
            .is_none()
    );
}
