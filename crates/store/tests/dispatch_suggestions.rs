#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::dispatch::suggestions::{SuggestionRepository, SuggestionService};
use nullradix_app::dispatcher_config::DispatcherConfigService;
use nullradix_app::projects::ProjectService;
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{ChangeSignal, Clock, UuidV7Generator};
use nullradix_domain::{PatchTarget, PatchValue, SuggestionKind, Timestamp};
use nullradix_store::Store;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;

struct ManualClock(AtomicI64);

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

struct Fixture {
    service: SuggestionService,
    config: Arc<DispatcherConfigService>,
    store: Arc<Store>,
    raw: sqlx::SqlitePool,
    ticket: Uuid,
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
            sqlx::query(
                "INSERT INTO comments (id, ticket_id, author_id, body, system_marker, run_id,
                                       created_at, updated_at)
                 VALUES (?, ?, ?, ?, 'start', ?, ?, ?)",
            )
            .bind(Uuid::now_v7())
            .bind(self.ticket)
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
    let ticket = TicketService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    )
    .create(
        board.project(),
        board.id(),
        &NewTicket {
            title: String::from("Work"),
            ..NewTicket::default()
        },
        &person,
        WriteOptions::default(),
    )
    .await
    .unwrap()
    .ticket
    .id()
    .as_uuid();
    let config = Arc::new(DispatcherConfigService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids,
        signal,
    ));
    config.sync_hash().await.unwrap();
    Fixture {
        service: SuggestionService::new(store.clone(), config.clone(), clock),
        config,
        store,
        raw,
        ticket,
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
async fn dismissing_hides_until_restored_and_a_stale_write_is_refused() {
    let f = fixture().await;
    f.tight_turns().await;
    let list = f.service.list().await.unwrap();
    let id = list.suggestions[0].id.clone();
    let hidden = f.service.dismiss(&id, true).await.unwrap();
    assert!(hidden.suggestions.iter().all(|s| s.id != id));
    assert!(hidden.dismissed.iter().any(|s| s.id == id));
    let twice = f.service.dismiss(&id, true).await.unwrap();
    assert_eq!(twice.dismissed.len(), hidden.dismissed.len());
    let shown = f.service.dismiss(&id, false).await.unwrap();
    assert_eq!(shown.dismissed.len(), 0);
    assert!(shown.suggestions.iter().any(|s| s.id == id));
    let stored = f.store.dismissed().await.unwrap();
    let at = Timestamp::from_millis(NOW);
    assert!(
        f.store
            .save_dismissed(std::slice::from_ref(&id), stored.version, at)
            .await
            .unwrap()
    );
    assert!(
        !f.store
            .save_dismissed(&[], stored.version, at)
            .await
            .unwrap()
    );
    assert!(!f.store.save_dismissed(&[], None, at).await.unwrap());
    assert_eq!(f.store.dismissed().await.unwrap().ids, [id]);
}

#[tokio::test]
async fn a_rule_whose_starts_fail_points_it_to_the_next_step() {
    let f = fixture().await;
    let config = f.config.get().await.unwrap().config;
    let rule = config.rules[0].profile.clone();
    let note = format!(
        "[dispatch] start: handed to w. Branch b, profile {rule} (model m, effort e, max 1 turns, 1 min). Reason: rule 1 -> {rule}.\nAccount: a (free)."
    );
    for n in 0..5 {
        let subject = format!("ARC-{:04}", n + 1);
        f.run(Seed {
            subject: &subject,
            profile: &rule,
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
