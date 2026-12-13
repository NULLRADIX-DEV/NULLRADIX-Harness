#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use nullradix_app::memory::{
    MemoryActor, MemoryFilter, MemoryInput, MemoryRepository, MemoryService, MemoryView,
    ScopeInput, VersionPage,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{ChangeSignal, Clock, SystemClock, UuidV7Generator};
use nullradix_domain::{MemoryKind, MemoryQuery, MemoryState, Timestamp, Version};
use nullradix_store::Store;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// 2026-12-12 10:00 UTC.
const NOON: i64 = 1_797_069_600_000;

struct TestClock(Arc<AtomicI64>);

impl Clock for TestClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

struct Fixture {
    memory: MemoryService,
    store: Arc<Store>,
    clock: Arc<AtomicI64>,
    _dir: nullradix_testkit::TestDir,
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
    projects.create("ARC", "Arc").await.unwrap();
    projects.create("BOX", "Box").await.unwrap();
    let clock = Arc::new(AtomicI64::new(NOON));
    Fixture {
        memory: MemoryService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            Arc::new(TestClock(clock.clone())),
            Arc::new(UuidV7Generator),
            signal,
        ),
        store,
        clock,
        _dir: dir,
    }
}

fn agent(writer: &str) -> MemoryActor {
    MemoryActor::Agent {
        writer: Some(writer.to_owned()),
    }
}

async fn versions_of(fx: &Fixture, view: &MemoryView) -> VersionPage {
    fx.store.versions(view.entry.id(), None, 100).await.unwrap()
}

fn filter(query: &str, kind: Option<MemoryKind>) -> MemoryFilter {
    MemoryFilter {
        query: MemoryQuery::parse(query).unwrap(),
        kind,
        limit: 50,
        ..MemoryFilter::default()
    }
}

#[tokio::test]
async fn lines_of_a_day_share_one_entry_and_leave_no_history() {
    let fx = fixture().await;
    let first = fx
        .memory
        .append_journal(&agent("run:r1"), "ARC", "started the port")
        .await
        .unwrap();
    fx.clock.fetch_add(120_000, Ordering::SeqCst);
    let second = fx
        .memory
        .append_journal(&agent("session:s2"), "ARC", "tests pass")
        .await
        .unwrap();
    assert!(first.created && !second.created);
    assert_eq!(first.view.entry.id(), second.view.entry.id());
    let record = second.view.entry.record();
    assert_eq!(record.title, "2026-12-12");
    assert_eq!(
        record.body,
        "- 10:00 run:r1: started the port\n- 10:02 session:s2: tests pass"
    );
    assert_eq!(record.version, Version::INITIAL.next());
    assert_eq!(record.state, MemoryState::Active);
    assert_eq!(record.updated_at.as_millis(), NOON + 120_000);
    assert_eq!(versions_of(&fx, &second.view).await.items.len(), 0);
    // the stored row carries it too, with the key of its project
    let stored = fx
        .memory
        .get(&MemoryActor::Person, &record.id.to_string())
        .await
        .unwrap();
    assert_eq!(stored.entry.record().body, record.body);
    assert_eq!(stored.project_key.as_deref(), Some("ARC"));

    // an edit of the person keeps the state it replaced, appended lines included
    let edited = fx
        .memory
        .update(
            &MemoryActor::Person,
            &record.id.to_string(),
            &nullradix_app::memory::MemoryPatch {
                body: Some(String::from("- 10:00 run:r1: cleaned up")),
                ..Default::default()
            },
            record.version,
        )
        .await
        .unwrap();
    let kept = versions_of(&fx, &edited).await;
    assert_eq!(kept.items.len(), 1);
    // the entry grows again after the edit
    let third = fx
        .memory
        .append_journal(&agent("run:r1"), "ARC", "more")
        .await
        .unwrap();
    assert_eq!(
        third.view.entry.record().body,
        "- 10:00 run:r1: cleaned up\n- 10:02 run:r1: more"
    );
    assert_eq!(versions_of(&fx, &third.view).await.items.len(), 1);
}

#[tokio::test]
async fn every_project_and_every_day_has_an_entry_and_a_deleted_day_starts_again() {
    let fx = fixture().await;
    let arc = fx
        .memory
        .append_journal(&agent("run:r1"), "ARC", "a")
        .await
        .unwrap();
    let boxed = fx
        .memory
        .append_journal(&agent("run:r1"), "box", "b")
        .await
        .unwrap();
    assert_ne!(arc.view.entry.id(), boxed.view.entry.id());
    assert_eq!(boxed.view.project_key.as_deref(), Some("BOX"));
    fx.clock.fetch_add(DAY_MS, Ordering::SeqCst);
    let next = fx
        .memory
        .append_journal(&agent("run:r1"), "ARC", "c")
        .await
        .unwrap();
    assert!(next.created);
    assert_eq!(next.view.entry.record().title, "2026-12-13");
    // the person deletes the day; the next line opens it again
    let record = next.view.entry.record();
    fx.memory
        .delete(&MemoryActor::Person, &record.id.to_string(), record.version)
        .await
        .unwrap();
    let again = fx
        .memory
        .append_journal(&agent("run:r1"), "ARC", "d")
        .await
        .unwrap();
    assert!(again.created);
    assert_ne!(again.view.entry.id(), next.view.entry.id());
}

#[tokio::test]
async fn the_journal_shows_only_when_asked_for_by_kind() {
    let fx = fixture().await;
    fx.memory
        .append_journal(&agent("run:r1"), "ARC", "found the zebra bug")
        .await
        .unwrap();
    fx.memory
        .create(
            &MemoryActor::Person,
            &nullradix_app::memory::MemoryInput {
                scope: nullradix_app::memory::ScopeInput {
                    scope: String::from("global"),
                    ..Default::default()
                },
                kind: String::from("knowledge"),
                title: String::from("Zebra notes"),
                body: String::from("The zebra lives in the store."),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    for actor in [MemoryActor::Person, agent("run:r1")] {
        let plain = fx
            .memory
            .list(&actor, &filter("zebra", None))
            .await
            .unwrap();
        let titles: Vec<&str> = plain.items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["Zebra notes"]);
        let nothing = fx.memory.list(&actor, &filter("", None)).await.unwrap();
        assert_eq!(nothing.items.len(), 1);
        let asked = fx
            .memory
            .list(&actor, &filter("zebra", Some(MemoryKind::Journal)))
            .await
            .unwrap();
        assert_eq!(asked.items.len(), 1);
        assert_eq!(asked.items[0].title, "2026-12-12");
        assert_eq!(asked.items[0].kind, MemoryKind::Journal);
        let snippet = asked.items[0].snippet.as_deref().unwrap_or_default();
        assert!(snippet.contains('\u{2}'), "{snippet:?}");
    }
    // the counts of the areas leave it out as well
    let counts = fx
        .memory
        .counts(&MemoryActor::Person, MemoryState::Active)
        .await
        .unwrap();
    assert_eq!(counts.iter().map(|area| area.count).sum::<u64>(), 1);
}

#[tokio::test]
async fn a_journal_never_reaches_prompts_even_marked_always() {
    let fx = fixture().await;
    let appended = fx
        .memory
        .append_journal(&agent("run:r1"), "ARC", "secret plans")
        .await
        .unwrap();
    let project = fx.memory.project("ARC").await.unwrap();
    assert_eq!(
        fx.memory.prompt_section(Some(project), None).await.unwrap(),
        None
    );
    let record = appended.view.entry.record();
    fx.memory
        .update(
            &MemoryActor::Person,
            &record.id.to_string(),
            &nullradix_app::memory::MemoryPatch {
                always: Some(true),
                ..Default::default()
            },
            record.version,
        )
        .await
        .unwrap();
    assert_eq!(
        fx.memory.prompt_section(Some(project), None).await.unwrap(),
        None
    );
    let always = fx
        .store
        .prompt_entries(Some(project), None, Timestamp::from_millis(NOON))
        .await
        .unwrap();
    assert!(
        always
            .iter()
            .all(|view| view.entry.record().kind.in_prompts()),
        "{always:?}"
    );
}

#[tokio::test]
async fn a_line_goes_to_the_active_day_when_an_archived_one_has_the_same_title() {
    let fx = fixture().await;
    let first = fx
        .memory
        .append_journal(&agent("run:r1"), "ARC", "a")
        .await
        .unwrap();
    let record = first.view.entry.record();
    fx.memory
        .archive(&MemoryActor::Person, &record.id.to_string(), record.version)
        .await
        .unwrap();
    // an archived day alone takes no lines
    assert!(
        fx.memory
            .append_journal(&agent("run:r1"), "ARC", "b")
            .await
            .is_err()
    );
    // the person writes the day again; it is the active one now
    let input = MemoryInput {
        scope: ScopeInput {
            scope: String::from("project"),
            project: Some(String::from("ARC")),
            board: None,
        },
        kind: String::from("journal"),
        title: record.title.clone(),
        body: String::from("- 09:00 person: start"),
        tags: Vec::new(),
        always: false,
        valid_from: None,
        valid_until: None,
        why: None,
        how_to_apply: None,
        description: None,
    };
    let active = fx
        .memory
        .create(&MemoryActor::Person, &input)
        .await
        .unwrap();
    let next = fx
        .memory
        .append_journal(&agent("run:r1"), "ARC", "c")
        .await
        .unwrap();
    assert!(!next.created);
    assert_eq!(next.view.entry.id(), active.entry.id());
    assert_ne!(next.view.entry.id(), first.view.entry.id());
}
