#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use nullradix_app::memory::{MemoryActor, MemoryInput, MemoryService, ScopeInput};
use nullradix_app::{ChangeSignal, Clock, ErrorKind, UuidV7Generator};
use nullradix_domain::{Id, MemoryEntry, Timestamp, VersionActor};
use nullradix_store::Store;

const DAY: i64 = 24 * 60 * 60 * 1000;
// 08:00 UTC of a day, after the quiet hour
const START: i64 = 1_800_000_000_000;

struct MovingClock(Arc<AtomicI64>);

impl Clock for MovingClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

struct Fixture {
    memory: MemoryService,
    clock: Arc<AtomicI64>,
    _dir: nullradix_testkit::TestDir,
}

impl Fixture {
    fn at(&self, millis: i64) {
        self.clock.store(millis, Ordering::SeqCst);
    }
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let clock = Arc::new(AtomicI64::new(START));
    let memory = MemoryService::new(
        store.clone(),
        store.clone(),
        store,
        Arc::new(MovingClock(clock.clone())),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    Fixture {
        memory,
        clock,
        _dir: dir,
    }
}

fn agent() -> MemoryActor {
    MemoryActor::Agent {
        writer: Some(String::from("run:1")),
    }
}

async fn create(
    fx: &Fixture,
    title: &str,
    body: &str,
    description: Option<&str>,
) -> Id<MemoryEntry> {
    let input = MemoryInput {
        scope: ScopeInput {
            scope: String::from("global"),
            ..ScopeInput::default()
        },
        kind: String::from("knowledge"),
        title: title.to_owned(),
        body: body.to_owned(),
        description: description.map(str::to_owned),
        ..MemoryInput::default()
    };
    let view = fx
        .memory
        .create(&MemoryActor::Person, &input)
        .await
        .unwrap();
    view.entry.id()
}

async fn description_of(fx: &Fixture, id: Id<MemoryEntry>) -> Option<String> {
    let view = fx
        .memory
        .get(&MemoryActor::Person, &id.to_string())
        .await
        .unwrap();
    view.entry.record().details.description.clone()
}

#[tokio::test]
async fn a_run_fills_missing_descriptions_and_keeps_the_ones_a_person_wrote() {
    let fx = fixture().await;
    let bare = create(
        &fx,
        "Bare",
        "# Head\n\nUse WAL for stores. More text.\n",
        None,
    )
    .await;
    let written = create(&fx, "Written", "Body text here.", Some("Mine")).await;
    let nothing = create(&fx, "Nothing", "# Only a heading\n", None).await;
    let report = fx
        .memory
        .run_consolidation(&MemoryActor::Person)
        .await
        .unwrap();
    assert_eq!(report.descriptions_filled, 1);
    assert!(report.manual);
    assert_eq!(
        description_of(&fx, bare).await.as_deref(),
        Some("Use WAL for stores.")
    );
    assert_eq!(description_of(&fx, written).await.as_deref(), Some("Mine"));
    assert_eq!(description_of(&fx, nothing).await, None);
    let versions = fx
        .memory
        .versions(&MemoryActor::Person, &bare.to_string(), None, None)
        .await
        .unwrap();
    assert_eq!(versions.items.len(), 1);
    assert_eq!(
        versions.items[0].by,
        VersionActor::Agent(String::from("consolidation"))
    );
    let again = fx
        .memory
        .run_consolidation(&MemoryActor::Person)
        .await
        .unwrap();
    assert_eq!(again.descriptions_filled, 0);
}

#[tokio::test]
async fn a_review_date_that_passed_makes_an_entry_stale_until_it_is_reviewed() {
    let fx = fixture().await;
    let id = create(&fx, "State", "Resume at step 4.", Some("d")).await;
    let version = fx
        .memory
        .get(&MemoryActor::Person, &id.to_string())
        .await
        .unwrap();
    let version = version.entry.record().version;
    let past = fx
        .memory
        .review(
            &MemoryActor::Person,
            &id.to_string(),
            Some(START - 1),
            version,
        )
        .await
        .unwrap_err();
    assert_eq!(past.code(), "memory-review-invalid");
    let set = fx
        .memory
        .review(
            &MemoryActor::Person,
            &id.to_string(),
            Some(START + DAY),
            version,
        )
        .await
        .unwrap();
    let report = fx
        .memory
        .run_consolidation(&MemoryActor::Person)
        .await
        .unwrap();
    assert_eq!(report.stale, 0);
    fx.at(START + 2 * DAY);
    let status = fx.memory.consolidation(&MemoryActor::Person).await.unwrap();
    assert_eq!(status.stale.total, 1);
    assert_eq!(status.stale.items[0].id, id);
    let reviewed = fx
        .memory
        .review(
            &MemoryActor::Person,
            &id.to_string(),
            None,
            set.entry.record().version,
        )
        .await
        .unwrap();
    assert_eq!(reviewed.entry.record().details.review_at, None);
    let status = fx.memory.consolidation(&MemoryActor::Person).await.unwrap();
    assert_eq!(status.stale.total, 0);
}

#[tokio::test]
async fn an_entry_nobody_used_for_ninety_days_is_a_candidate_until_an_agent_uses_it() {
    let fx = fixture().await;
    let old = create(&fx, "Old", "Never read.", Some("d")).await;
    let read = create(&fx, "Read", "Read once.", Some("d")).await;
    fx.at(START + 89 * DAY);
    let status = fx.memory.consolidation(&MemoryActor::Person).await.unwrap();
    assert_eq!(status.unused.total, 0);
    fx.at(START + 91 * DAY);
    fx.memory.get(&agent(), &read.to_string()).await.unwrap();
    let status = fx.memory.consolidation(&MemoryActor::Person).await.unwrap();
    assert_eq!(status.unused.total, 1);
    assert_eq!(status.unused.items[0].id, old);
}

#[tokio::test]
async fn the_schedule_runs_once_a_day_when_switched_on_and_agents_cannot_start_it() {
    let fx = fixture().await;
    assert!(fx.memory.consolidate_if_due().await.unwrap().is_some());
    assert!(fx.memory.consolidate_if_due().await.unwrap().is_none());
    fx.at(START + DAY);
    let next = fx.memory.consolidate_if_due().await.unwrap().unwrap();
    assert!(!next.manual);
    fx.at(START + 2 * DAY);
    let off = fx
        .memory
        .set_consolidation_enabled(&MemoryActor::Person, false)
        .await
        .unwrap();
    assert!(!off.enabled);
    assert!(fx.memory.consolidate_if_due().await.unwrap().is_none());
    // before the quiet hour a due day waits
    fx.memory
        .set_consolidation_enabled(&MemoryActor::Person, true)
        .await
        .unwrap();
    fx.at(START + 3 * DAY - 6 * 60 * 60 * 1000);
    assert!(fx.memory.consolidate_if_due().await.unwrap().is_none());
    let refused = fx.memory.run_consolidation(&agent()).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Forbidden);
    assert!(fx.memory.consolidation(&agent()).await.is_err());
    assert!(
        fx.memory
            .set_consolidation_enabled(&agent(), false)
            .await
            .is_err()
    );
    let status = fx.memory.consolidation(&MemoryActor::Person).await.unwrap();
    assert!(status.state.enabled);
    assert_eq!(status.state.last.unwrap().day.len(), 10);
}
