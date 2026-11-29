#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

use async_trait::async_trait;
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::dispatch::suggestions::{
    RunsMark, SuggestionRepository, SuggestionService, WorkRunRow,
};
use nullradix_app::dispatcher_config::DispatcherConfigService;
use nullradix_app::projects::ProjectService;
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{AppError, Change, ChangeSignal, Clock, Entity, UuidV7Generator};
use nullradix_domain::{
    OPTIMIZER_DAYS, OPTIMIZER_MAX_RUNS, PatchTarget, PatchValue, Priority, StartText,
    SuggestionKind, Timestamp, choose_profile, start_comment,
};
use nullradix_store::Store;
use tokio::sync::Notify;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const TICKETS: u32 = 12;

struct ManualClock(AtomicI64);

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

/// The store with a count of the run reads and a gate a test may hold them at.
struct Watched {
    store: Arc<Store>,
    reads: AtomicUsize,
    /// The window and the limit of each read.
    asked: std::sync::Mutex<Vec<(Timestamp, Timestamp, u32)>>,
    gate: std::sync::Mutex<Option<(Arc<Notify>, Arc<Notify>)>>,
}

#[async_trait]
impl SuggestionRepository for Watched {
    async fn runs_mark(&self, from: Timestamp, until: Timestamp) -> Result<RunsMark, AppError> {
        self.store.runs_mark(from, until).await
    }

    async fn work_runs(
        &self,
        from: Timestamp,
        until: Timestamp,
        limit: u32,
    ) -> Result<Vec<WorkRunRow>, AppError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.asked.lock().unwrap().push((from, until, limit));
        let gate = self.gate.lock().unwrap().take();
        if let Some((entered, release)) = gate {
            entered.notify_one();
            release.notified().await;
        }
        self.store.work_runs(from, until, limit).await
    }

    async fn dismissed(&self) -> Result<Vec<String>, AppError> {
        self.store.dismissed().await
    }

    async fn set_dismissed(
        &self,
        id: &str,
        hidden: bool,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.store.set_dismissed(id, hidden, at).await
    }
}

struct Fixture {
    service: Arc<SuggestionService>,
    watched: Arc<Watched>,
    clock: Arc<ManualClock>,
    config: Arc<DispatcherConfigService>,
    store: Arc<Store>,
    signal: ChangeSignal,
    raw: sqlx::SqlitePool,
    author: Uuid,
    _dir: tempfile::TempDir,
}

struct Seed<'a> {
    subject: &'a str,
    profile: &'a str,
    hours_ago: i64,
    outcome: &'a str,
    category: Option<&'a str>,
    start_comment: Option<&'a str>,
}

impl Fixture {
    /// The current limits of a profile.
    async fn limits(&self, profile: &str) -> (i64, i64) {
        let config = self.config.get().await.unwrap().config;
        let found = config.profiles.iter().find(|p| p.name == profile).unwrap();
        (found.max_turns, found.timeout_minutes)
    }

    async fn ticket_id(&self, subject: &str) -> Uuid {
        let number: i64 = subject.rsplit_once('-').unwrap().1.parse().unwrap();
        sqlx::query_scalar("SELECT id FROM tickets WHERE number = ?")
            .bind(number)
            .fetch_one(&self.raw)
            .await
            .unwrap()
    }

    async fn run(&self, seed: Seed<'_>) {
        let (turns, minutes) = self.limits(seed.profile).await;
        let hash = self.config.get().await.unwrap().hash;
        let id = Uuid::now_v7();
        let at = NOW - seed.hours_ago * HOUR;
        sqlx::query(
            "INSERT INTO runs (id, label, status, created_at, started_at, finished_at, kind,
                               subject_key, profile_name, max_turns, timeout_minutes, config_hash,
                               outcome, abort_category, num_turns)
             VALUES (?, ?, 'succeeded', ?, ?, ?, 'work', ?, ?, ?, ?, ?, ?, ?, 5)",
        )
        .bind(id)
        .bind(seed.subject)
        .bind(at)
        .bind(at)
        .bind(at + 1000)
        .bind(seed.subject)
        .bind(seed.profile)
        .bind(turns)
        .bind(minutes)
        .bind(&hash)
        .bind(seed.outcome)
        .bind(seed.category)
        .execute(&self.raw)
        .await
        .unwrap();
        if let Some(body) = seed.start_comment {
            let ticket = self.ticket_id(seed.subject).await;
            sqlx::query(
                "INSERT INTO comments (id, ticket_id, author_id, body, system_marker, run_id,
                                       created_at, updated_at)
                 VALUES (?, ?, ?, ?, 'start', ?, ?, ?)",
            )
            .bind(Uuid::now_v7())
            .bind(ticket)
            .bind(self.author)
            .bind(body)
            .bind(id)
            .bind(at)
            .bind(at)
            .execute(&self.raw)
            .await
            .unwrap();
        }
    }

    /// Ten runs of `small`, three of them stopped by the turn limit.
    async fn tight_turns(&self) {
        for n in 0..10 {
            let subject = format!("ARC-{:04}", n + 1);
            self.run(Seed {
                subject: &subject,
                profile: "small",
                hours_ago: 10 - n,
                outcome: if n < 3 { "abort" } else { "done" },
                category: (n < 3).then_some("max-turns"),
                start_comment: None,
            })
            .await;
        }
    }
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&path)
        .busy_timeout(std::time::Duration::from_mins(1));
    let raw = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let signal = ChangeSignal::new();
    let clock = Arc::new(ManualClock(AtomicI64::new(NOW)));
    let ids = Arc::new(UuidV7Generator);
    let person = local_person(store.as_ref(), "anna", ids.as_ref(), clock.as_ref())
        .await
        .unwrap();
    let project = ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone())
        .create("ARC", "Arches")
        .await
        .unwrap();
    let board = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        common::runners(&store, &signal).await,
        clock.clone(),
        ids.clone(),
        signal.clone(),
    )
    .create(project.id(), "Main", &person)
    .await
    .unwrap()
    .board;
    let tickets = TicketService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    for number in 1..=TICKETS {
        let input = NewTicket {
            title: format!("Work {number}"),
            ..NewTicket::default()
        };
        tickets
            .create(
                board.project(),
                board.id(),
                &input,
                &person,
                WriteOptions::default(),
            )
            .await
            .unwrap();
    }
    let config = Arc::new(DispatcherConfigService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids,
        signal.clone(),
    ));
    config.sync_hash().await.unwrap();
    let watched = Arc::new(Watched {
        store: store.clone(),
        reads: AtomicUsize::new(0),
        asked: std::sync::Mutex::new(Vec::new()),
        gate: std::sync::Mutex::new(None),
    });
    Fixture {
        service: Arc::new(SuggestionService::new(
            watched.clone(),
            config.clone(),
            clock.clone(),
            signal.clone(),
        )),
        clock,
        watched,
        config,
        store,
        signal,
        raw,
        author: person.id().as_uuid(),
        _dir: dir,
    }
}

#[tokio::test]
async fn tight_turns_raise_the_limit_and_applying_saves_the_configuration() {
    let f = fixture().await;
    f.tight_turns().await;
    let list = f.service.list().await.unwrap();
    assert_eq!(list.basis.runs, 10);
    assert_eq!(list.basis.projects, 1);
    let turns = list
        .suggestions
        .iter()
        .find(|s| s.kind == SuggestionKind::TurnsTooLow)
        .unwrap()
        .clone();
    let (before, _) = f.limits("small").await;
    let op = &turns.patch.as_ref().unwrap()[0];
    assert_eq!(op.from, PatchValue::Number(before));
    let PatchValue::Number(raised) = op.to else {
        panic!("a number");
    };
    let stale = f.service.apply(&turns.id, "0000", None).await.unwrap_err();
    assert_eq!(stale.code(), "suggestion-config-changed");
    let applied = f
        .service
        .apply(&turns.id, &list.config_hash, None)
        .await
        .unwrap();
    assert_eq!(f.limits("small").await.0, raised);
    assert_ne!(applied.config.hash, list.config_hash);
    assert!(applied.list.suggestions.iter().all(|s| s.id != turns.id));
    assert!(
        applied
            .list
            .insufficient
            .iter()
            .any(|item| item.profile == "small" && item.runs == 0)
    );
    let again = f
        .service
        .apply(&turns.id, &applied.config.hash, None)
        .await
        .unwrap_err();
    assert_eq!(again.code(), "suggestion-not-found");
}

#[tokio::test]
async fn ids_hints_and_unknown_suggestions_are_refused() {
    let f = fixture().await;
    let hash = f.config.get().await.unwrap().hash;
    let bad = f.service.apply("nope", &hash, None).await.unwrap_err();
    assert_eq!(bad.code(), "suggestion-id-invalid");
    let bad = f
        .service
        .dismiss("ABCDEF0123456789", true)
        .await
        .unwrap_err();
    assert_eq!(bad.code(), "suggestion-id-invalid");
    let unknown = f
        .service
        .apply("0123456789abcdef", &hash, None)
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), "suggestion-not-found");
    for n in 0..10 {
        let subject = format!("ARC-{:04}", n + 1);
        f.run(Seed {
            subject: &subject,
            profile: "small",
            hours_ago: 1,
            outcome: "abort",
            category: Some("context"),
            start_comment: None,
        })
        .await;
    }
    let list = f.service.list().await.unwrap();
    let hint = list
        .suggestions
        .iter()
        .find(|s| s.kind == SuggestionKind::ContextFull)
        .unwrap();
    let refused = f
        .service
        .apply(&hint.id, &list.config_hash, None)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "suggestion-is-hint");
}

#[tokio::test]
async fn hiding_writes_once_records_a_setting_change_and_keeps_the_list() {
    let f = fixture().await;
    f.tight_turns().await;
    let list = f.service.list().await.unwrap();
    let id = list.suggestions[0].id.clone();
    let events = f.signal.subscribe();
    let before = *events.borrow();
    let hidden = f.service.dismiss(&id, true).await.unwrap();
    assert!(hidden.suggestions.iter().all(|s| s.id != id));
    assert!(hidden.dismissed.iter().any(|s| s.id == id));
    assert!(*events.borrow() > before, "a second tab hears of it");
    let at = Timestamp::from_millis(NOW);
    let unchanged = f.store.set_dismissed(&id, true, at).await.unwrap();
    assert_eq!(unchanged, None, "hiding twice changes nothing");
    let shown = f
        .store
        .set_dismissed(&id, false, at)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(shown.entity, Entity::Setting);
    assert_eq!(f.store.dismissed().await.unwrap().len(), 0);
    let list = f.service.dismiss(&id, false).await.unwrap();
    assert!(list.suggestions.iter().any(|s| s.id == id));
}

#[tokio::test]
async fn two_hides_at_once_both_land() {
    let f = fixture().await;
    let at = Timestamp::from_millis(NOW);
    let (left, right) = tokio::join!(
        f.store.set_dismissed("aaaaaaaaaaaaaaaa", true, at),
        f.store.set_dismissed("bbbbbbbbbbbbbbbb", true, at),
    );
    assert!(left.unwrap().is_some() && right.unwrap().is_some());
    let mut stored = f.store.dismissed().await.unwrap();
    stored.sort();
    assert_eq!(stored, ["aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb"]);
}

#[tokio::test]
async fn a_rule_whose_starts_fail_points_it_to_the_next_step() {
    let f = fixture().await;
    let config = f.config.get().await.unwrap().config;
    let labels = config.rules[0].when.labels.clone().unwrap();
    let choice = choose_profile(&config, &labels, Priority::Normal, "");
    assert_eq!(choice.rule, Some(1));
    let note = start_comment(&StartText {
        agent: "worker-ARC-0001",
        branch: "worker/arc-0001",
        profile: &choice.profile,
        model: None,
        effort: None,
        max_turns: 1,
        timeout_minutes: 1,
        why: &choice.why,
        account: "default",
        account_why: "free",
        notes: &[],
    });
    for n in 0..5 {
        let subject = format!("ARC-{:04}", n + 1);
        f.run(Seed {
            subject: &subject,
            profile: &choice.profile,
            hours_ago: 2,
            outcome: if n < 3 { "abort-final" } else { "done" },
            category: None,
            start_comment: Some(&note),
        })
        .await;
    }
    let list = f.service.list().await.unwrap();
    let fails = list
        .suggestions
        .iter()
        .find(|s| s.kind == SuggestionKind::RuleFails)
        .unwrap();
    assert_eq!(fails.rule, Some(1));
    assert_eq!(fails.evidence.map(|e| (e.runs, e.hits)), Some((5, 3)));
    let op = &fails.patch.as_ref().unwrap()[0];
    assert_eq!(op.target, PatchTarget::RuleProfile(0));
    let applied = f
        .service
        .apply(&fails.id, &list.config_hash, None)
        .await
        .unwrap();
    assert_eq!(
        PatchValue::Text(applied.config.config.rules[0].profile.clone()),
        op.to
    );
}

#[tokio::test]
async fn runs_older_than_the_window_do_not_count() {
    let f = fixture().await;
    f.run(Seed {
        subject: "ARC-0001",
        profile: "small",
        hours_ago: 181 * 24,
        outcome: "done",
        category: None,
        start_comment: None,
    })
    .await;
    f.run(Seed {
        subject: "ARC-0002",
        profile: "small",
        hours_ago: 1,
        outcome: "done",
        category: None,
        start_comment: None,
    })
    .await;
    assert_eq!(f.service.list().await.unwrap().basis.runs, 1);
}

#[tokio::test]
async fn the_newest_runs_are_read_up_to_the_limit_oldest_first() {
    let f = fixture().await;
    for n in 0..5 {
        let subject = format!("ARC-{:04}", n + 1);
        f.run(Seed {
            subject: &subject,
            profile: "small",
            hours_ago: 10 - n,
            outcome: "done",
            category: None,
            start_comment: None,
        })
        .await;
    }
    let (from, until) = (
        Timestamp::from_millis(0),
        Timestamp::from_millis(NOW + HOUR),
    );
    let rows = f.store.work_runs(from, until, 3).await.unwrap();
    let subjects: Vec<&str> = rows.iter().map(|row| row.run.subject.as_str()).collect();
    assert_eq!(subjects, ["ARC-0003", "ARC-0004", "ARC-0005"]);
}

#[tokio::test]
async fn the_runs_are_read_again_only_once_they_change() {
    let f = fixture().await;
    f.tight_turns().await;
    f.service.list().await.unwrap();
    f.service.list().await.unwrap();
    assert_eq!(f.watched.reads.load(Ordering::SeqCst), 1);
    sqlx::query("UPDATE runs SET outcome = 'abort', version = version + 1 WHERE subject_key = ?")
        .bind("ARC-0010")
        .execute(&f.raw)
        .await
        .unwrap();
    f.service.list().await.unwrap();
    assert_eq!(f.watched.reads.load(Ordering::SeqCst), 2);
    f.run(Seed {
        subject: "ARC-0011",
        profile: "small",
        hours_ago: 1,
        outcome: "done",
        category: None,
        start_comment: None,
    })
    .await;
    assert_eq!(f.service.list().await.unwrap().basis.runs, 11);
    assert_eq!(f.watched.reads.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn the_service_reads_the_runs_of_the_last_180_days_up_to_the_limit() {
    let f = fixture().await;
    f.service.list().await.unwrap();
    let day = NOW.div_euclid(DAY);
    let asked = f.watched.asked.lock().unwrap().clone();
    assert_eq!(
        asked,
        [(
            Timestamp::from_millis((day + 1 - OPTIMIZER_DAYS) * DAY),
            Timestamp::from_millis((day + 1) * DAY),
            OPTIMIZER_MAX_RUNS
        )]
    );
}

#[tokio::test]
async fn a_new_day_alone_reads_the_runs_again() {
    let f = fixture().await;
    f.tight_turns().await;
    f.service.list().await.unwrap();
    let day = NOW.div_euclid(DAY);
    // later the same day: the cached advice holds
    f.clock.0.store((day + 1) * DAY - 1, Ordering::SeqCst);
    f.service.list().await.unwrap();
    assert_eq!(f.watched.reads.load(Ordering::SeqCst), 1);
    f.clock.0.store((day + 1) * DAY, Ordering::SeqCst);
    f.service.list().await.unwrap();
    assert_eq!(f.watched.reads.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_configuration_change_alone_reads_the_runs_again() {
    let f = fixture().await;
    f.tight_turns().await;
    let before = f.service.list().await.unwrap().config_hash;
    let view = f.config.get().await.unwrap();
    let mut other = view.config.clone();
    let large = other
        .profiles
        .iter_mut()
        .find(|p| p.name == "large")
        .unwrap();
    large.timeout_minutes += 1;
    f.config.update(other, view.version, None).await.unwrap();
    let after = f.service.list().await.unwrap().config_hash;
    assert_ne!(before, after);
    assert_eq!(f.watched.reads.load(Ordering::SeqCst), 2);
}

// The apply saves against the configuration it read before the runs: a save that lands while
// it reads them makes it fail with a version conflict instead of overwriting that save.
#[tokio::test]
async fn a_configuration_saved_while_applying_wins_and_the_apply_is_refused() {
    let f = fixture().await;
    f.tight_turns().await;
    let list = f.service.list().await.unwrap();
    let turns = list
        .suggestions
        .iter()
        .find(|s| s.kind == SuggestionKind::TurnsTooLow)
        .unwrap()
        .clone();
    // a fresh mark makes the apply read the runs, where the gate holds it
    sqlx::query("UPDATE runs SET version = version + 1 WHERE subject_key = 'ARC-0001'")
        .execute(&f.raw)
        .await
        .unwrap();
    let (entered, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    *f.watched.gate.lock().unwrap() = Some((entered.clone(), release.clone()));
    let service = f.service.clone();
    let hash = list.config_hash.clone();
    let id = turns.id.clone();
    let applying = tokio::spawn(async move { service.apply(&id, &hash, None).await });
    entered.notified().await;
    let view = f.config.get().await.unwrap();
    let mut other = view.config.clone();
    other.wip += 1;
    f.config.update(other, view.version, None).await.unwrap();
    release.notify_one();
    let refused = applying.await.unwrap().unwrap_err();
    assert_eq!(refused.code(), "version-conflict");
    let now = f.config.get().await.unwrap().config;
    assert_eq!(now.wip, view.config.wip + 1);
    let small = now.profiles.iter().find(|p| p.name == "small").unwrap();
    assert_eq!(
        PatchValue::Number(small.max_turns),
        turns.patch.unwrap()[0].from
    );
}
