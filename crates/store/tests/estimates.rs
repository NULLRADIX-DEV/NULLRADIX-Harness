#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    reason = "integration tests fail loudly"
)]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::dispatch::estimate_store::{EstimateRepository, EstimateStart};
use nullradix_app::projects::{ProjectRepository, ProjectService};
use nullradix_app::runs::RunRepository;
use nullradix_app::tickets::{NewTicket, TicketPatch, TicketService, WriteOptions};
use nullradix_app::{
    ChangeFeed, ChangeOp, ChangeSignal, Entity, ErrorKind, SystemClock, UuidV7Generator,
};
use nullradix_domain::{
    Actor, Board, EstimateMode, EstimateSource, EstimateState, EstimateValues, Id, Level, Project,
    Run, RunLabel, Ticket, Timestamp, Version,
};
use nullradix_store::Store;
use uuid::Uuid;

const PLAN: &str = "0123456789abcdef";
const OTHER_PLAN: &str = "fedcba9876543210";

struct Fixture {
    dir: nullradix_testkit::TestDir,
    store: Arc<Store>,
    project: Project,
    ticket: Id<Ticket>,
    tickets: TicketService,
    boards: BoardService,
    projects: ProjectService,
    person: Actor,
    board: Id<Board>,
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let signal = ChangeSignal::new();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let runners = common::runners(&store, &signal).await;
    let projects = ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone());
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        runners,
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let tickets = TicketService::new(store.clone(), store.clone(), clock, ids, signal);
    let project = projects.create("ARC", "Arches").await.unwrap();
    let board = boards
        .create(project.id(), "Main", &person)
        .await
        .unwrap()
        .board;
    let view = tickets
        .create(
            project.id(),
            board.id(),
            &NewTicket {
                title: String::from("Estimate me"),
                ..NewTicket::default()
            },
            &person,
            WriteOptions {
                by_person: true,
                force: false,
                allow_duplicate: false,
                from_agent: false,
            },
        )
        .await
        .unwrap();
    Fixture {
        dir,
        store,
        project,
        ticket: view.ticket.id(),
        tickets,
        boards,
        projects,
        person,
        board: board.id(),
    }
}

impl Fixture {
    async fn run(&self, n: u128) -> Id<Run> {
        let run = Run::new(
            Id::from_uuid(Uuid::from_u128(n)),
            RunLabel::parse("estimate ARC-1").unwrap(),
            Timestamp::from_millis(10),
        );
        RunRepository::insert(self.store.as_ref(), &run)
            .await
            .unwrap();
        run.id()
    }

    async fn start(&self, run: Id<Run>, plan_hash: &str, at: i64) -> bool {
        self.store
            .start(&EstimateStart {
                ticket: self.ticket,
                run,
                plan_hash: plan_hash.to_owned(),
                at: Timestamp::from_millis(at),
            })
            .await
            .unwrap()
            .is_some()
    }

    async fn read(&self) -> nullradix_domain::TicketEstimate {
        EstimateRepository::get(self.store.as_ref(), self.ticket)
            .await
            .unwrap()
            .unwrap()
    }

    /// A ticket of the board whose build ended: confirmed at the level, with its real minutes.
    async fn finished(
        &self,
        (project, board): (Id<Project>, Id<Board>),
        n: u128,
        title: &str,
        level: Level,
        minutes: i64,
        at: i64,
    ) {
        let options = WriteOptions {
            by_person: true,
            force: false,
            allow_duplicate: true,
            from_agent: false,
        };
        let input = NewTicket {
            title: title.to_owned(),
            ..NewTicket::default()
        };
        let ticket = self
            .tickets
            .create(project, board, &input, &self.person, options)
            .await
            .unwrap()
            .ticket
            .id();
        let run = Run::new(
            Id::from_uuid(Uuid::from_u128(n)),
            RunLabel::parse("estimate ARC-1").unwrap(),
            Timestamp::from_millis(10),
        );
        RunRepository::insert(self.store.as_ref(), &run)
            .await
            .unwrap();
        let start = EstimateStart {
            ticket,
            run: run.id(),
            plan_hash: PLAN.to_owned(),
            at: Timestamp::from_millis(at),
        };
        self.store.start(&start).await.unwrap().unwrap();
        self.store
            .settle(
                ticket,
                run.id(),
                EstimateState::Proposed,
                &proposal(),
                Timestamp::from_millis(at),
            )
            .await
            .unwrap()
            .unwrap();
        let version = EstimateRepository::get(self.store.as_ref(), ticket)
            .await
            .unwrap()
            .unwrap()
            .version;
        let confirmed = EstimateValues {
            level: Some(level),
            mode: Some(EstimateMode::Single),
            minutes: Some(minutes),
            source: Some(EstimateSource::Person),
            confirmed_by: Some(String::from("anna")),
            ..EstimateValues::default()
        };
        self.store
            .confirm(ticket, version, &confirmed, Timestamp::from_millis(at))
            .await
            .unwrap();
        self.store
            .set_actual_minutes(ticket, minutes, Timestamp::from_millis(at))
            .await
            .unwrap()
            .unwrap();
    }

    async fn ticket_changes(&self) -> usize {
        self.store
            .changes_since(0, 1000)
            .await
            .unwrap()
            .into_iter()
            .filter(|change| {
                change.entity == Entity::Ticket
                    && change.entity_id == self.ticket.as_uuid()
                    && change.op == ChangeOp::Update
            })
            .count()
    }
}

fn proposal() -> EstimateValues {
    EstimateValues {
        minutes: Some(25),
        proposed_level: Some(Level::Medium),
        level: None,
        proposed_mode: Some(EstimateMode::Team),
        mode: None,
        reason: Some(String::from("Touches the store and the api.")),
        split: Some(String::from(r#"[{"title":"Part one"}]"#)),
        similar_count: Some(7),
        similar_minutes: Some(40),
        budget_minutes: Some(50),
        source: Some(EstimateSource::Model),
        failure: None,
        confirmed_by: None,
    }
}

#[tokio::test]
async fn a_new_ticket_has_no_estimate() {
    let fx = fixture().await;
    assert_eq!(
        EstimateRepository::get(fx.store.as_ref(), fx.ticket)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn every_column_survives_start_settle_confirm_and_the_later_writes() {
    let fx = fixture().await;
    let run = fx.run(1).await;
    assert!(fx.start(run, PLAN, 100).await);
    let running = fx.read().await;
    assert_eq!(running.state, EstimateState::Running);
    assert_eq!(running.run, Some(run));
    assert_eq!(running.plan_hash, PLAN);
    assert_eq!(running.values, EstimateValues::default());
    assert_eq!(running.version, Version::INITIAL);
    assert_eq!(running.created_at, Timestamp::from_millis(100));

    let settled = fx
        .store
        .settle(
            fx.ticket,
            run,
            EstimateState::Proposed,
            &proposal(),
            Timestamp::from_millis(200),
        )
        .await
        .unwrap();
    assert!(settled.is_some());
    let proposed = fx.read().await;
    assert_eq!(proposed.state, EstimateState::Proposed);
    assert_eq!(proposed.values, proposal());
    assert_eq!(proposed.confirmed_at, None);
    assert_eq!(proposed.version, Version::from_stored(2));
    assert_eq!(proposed.updated_at, Timestamp::from_millis(200));
    assert_eq!(proposed.created_at, Timestamp::from_millis(100));

    let confirmed = EstimateValues {
        minutes: Some(30),
        level: Some(Level::Strong),
        mode: Some(EstimateMode::Single),
        similar_count: Some(8),
        similar_minutes: Some(45),
        budget_minutes: Some(60),
        source: Some(EstimateSource::Person),
        confirmed_by: Some(String::from("anna")),
        ..EstimateValues::default()
    };
    fx.store
        .confirm(
            fx.ticket,
            proposed.version,
            &confirmed,
            Timestamp::from_millis(300),
        )
        .await
        .unwrap();
    let read = fx.read().await;
    assert_eq!(read.state, EstimateState::Confirmed);
    assert_eq!(read.confirmed_at, Some(Timestamp::from_millis(300)));
    assert_eq!(read.version, Version::from_stored(3));
    // the confirmation keeps what the model proposed
    let expected = EstimateValues {
        proposed_level: proposal().proposed_level,
        proposed_mode: proposal().proposed_mode,
        reason: proposal().reason,
        split: proposal().split,
        ..confirmed
    };
    assert_eq!(read.values, expected);

    let over = fx
        .store
        .mark_over_budget(fx.ticket, Timestamp::from_millis(400))
        .await
        .unwrap();
    assert!(over.is_some());
    let again = fx
        .store
        .mark_over_budget(fx.ticket, Timestamp::from_millis(500))
        .await
        .unwrap();
    assert!(again.is_none());
    fx.store
        .set_actual_minutes(fx.ticket, 31, Timestamp::from_millis(600))
        .await
        .unwrap()
        .unwrap();
    let read = fx.read().await;
    assert_eq!(read.over_budget_at, Some(Timestamp::from_millis(400)));
    assert_eq!(read.actual_minutes, Some(31));
    assert_eq!(read.version, Version::from_stored(5));
    assert_eq!(read.updated_at, Timestamp::from_millis(600));
    // the same minutes again are no write: no version, no change
    let same = fx
        .store
        .set_actual_minutes(fx.ticket, 31, Timestamp::from_millis(700))
        .await
        .unwrap();
    assert!(same.is_none());
    assert_eq!(fx.read().await, read);
    let more = fx
        .store
        .set_actual_minutes(fx.ticket, 40, Timestamp::from_millis(800))
        .await
        .unwrap();
    assert!(more.is_some());
    assert_eq!(fx.read().await.actual_minutes, Some(40));
}

#[tokio::test]
async fn a_failed_or_labelled_settle_keeps_its_own_columns() {
    let fx = fixture().await;
    let run = fx.run(1).await;
    assert!(fx.start(run, PLAN, 100).await);
    let failed = EstimateValues {
        failure: Some(String::from("estimate-answer-invalid")),
        source: Some(EstimateSource::Fallback),
        ..EstimateValues::default()
    };
    fx.store
        .settle(
            fx.ticket,
            run,
            EstimateState::Failed,
            &failed,
            Timestamp::from_millis(200),
        )
        .await
        .unwrap()
        .unwrap();
    let read = fx.read().await;
    assert_eq!((read.state, read.values), (EstimateState::Failed, failed));

    let second = fx.run(2).await;
    assert!(fx.start(second, PLAN, 300).await);
    let labelled = EstimateValues {
        level: Some(Level::Light),
        source: Some(EstimateSource::Label),
        confirmed_by: Some(String::from("dispatcher")),
        ..proposal()
    };
    fx.store
        .settle(
            fx.ticket,
            second,
            EstimateState::Confirmed,
            &labelled,
            Timestamp::from_millis(400),
        )
        .await
        .unwrap()
        .unwrap();
    let read = fx.read().await;
    assert_eq!(read.state, EstimateState::Confirmed);
    assert_eq!(read.confirmed_at, Some(Timestamp::from_millis(400)));
    assert_eq!(read.values, labelled);
}

#[tokio::test]
async fn a_run_settles_its_estimate_once_and_a_second_start_waits() {
    let fx = fixture().await;
    let first = fx.run(1).await;
    let other = fx.run(2).await;
    assert!(fx.start(first, PLAN, 100).await);
    assert!(!fx.start(other, PLAN, 110).await);
    assert_eq!(fx.read().await.run, Some(first));

    let settle = |run, at| {
        let fx = &fx;
        async move {
            fx.store
                .settle(
                    fx.ticket,
                    run,
                    EstimateState::Proposed,
                    &proposal(),
                    Timestamp::from_millis(at),
                )
                .await
                .unwrap()
        }
    };
    assert!(settle(other, 200).await.is_none());
    assert!(settle(first, 210).await.is_some());
    assert!(settle(first, 220).await.is_none());
    let read = fx.read().await;
    assert_eq!(read.version, Version::from_stored(2));
    assert_eq!(read.updated_at, Timestamp::from_millis(210));

    let error = fx
        .store
        .settle(
            fx.ticket,
            first,
            EstimateState::Stale,
            &proposal(),
            Timestamp::from_millis(230),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "estimate-state-invalid");
}

#[tokio::test]
async fn a_new_start_after_a_result_clears_the_old_one() {
    let fx = fixture().await;
    let first = fx.run(1).await;
    assert!(fx.start(first, PLAN, 100).await);
    fx.store
        .settle(
            fx.ticket,
            first,
            EstimateState::Confirmed,
            &EstimateValues {
                level: Some(Level::Light),
                confirmed_by: Some(String::from("anna")),
                ..proposal()
            },
            Timestamp::from_millis(200),
        )
        .await
        .unwrap();
    fx.store
        .set_actual_minutes(fx.ticket, 12, Timestamp::from_millis(250))
        .await
        .unwrap();
    let second = fx.run(2).await;
    assert!(fx.start(second, OTHER_PLAN, 300).await);
    let read = fx.read().await;
    assert_eq!(read.state, EstimateState::Running);
    assert_eq!(read.run, Some(second));
    assert_eq!(read.plan_hash, OTHER_PLAN);
    assert_eq!(read.values, EstimateValues::default());
    assert_eq!(
        (read.confirmed_at, read.over_budget_at, read.actual_minutes),
        (None, None, None)
    );
    assert_eq!(read.created_at, Timestamp::from_millis(100));
    assert_eq!(read.version, Version::from_stored(4));
}

#[tokio::test]
async fn a_confirmation_with_a_stale_version_fails_and_changes_nothing() {
    let fx = fixture().await;
    let run = fx.run(1).await;
    assert!(fx.start(run, PLAN, 100).await);
    fx.store
        .settle(
            fx.ticket,
            run,
            EstimateState::Proposed,
            &proposal(),
            Timestamp::from_millis(200),
        )
        .await
        .unwrap();
    let values = EstimateValues {
        level: Some(Level::Light),
        confirmed_by: Some(String::from("anna")),
        ..EstimateValues::default()
    };
    let before = fx.read().await;
    let error = fx
        .store
        .confirm(
            fx.ticket,
            Version::INITIAL,
            &values,
            Timestamp::from_millis(300),
        )
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::Conflict, "version-conflict")
    );
    assert_eq!(fx.read().await, before);

    fx.store
        .confirm(
            fx.ticket,
            before.version,
            &values,
            Timestamp::from_millis(310),
        )
        .await
        .unwrap();
    // the same version cannot confirm twice
    let error = fx
        .store
        .confirm(
            fx.ticket,
            before.version,
            &values,
            Timestamp::from_millis(320),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
}

#[tokio::test]
async fn a_confirmation_needs_a_finished_estimate() {
    let fx = fixture().await;
    let values = EstimateValues::default();
    let error = fx
        .store
        .confirm(
            fx.ticket,
            Version::INITIAL,
            &values,
            Timestamp::from_millis(1),
        )
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::NotFound, "estimate-not-found")
    );

    let run = fx.run(1).await;
    assert!(fx.start(run, PLAN, 100).await);
    let error = fx
        .store
        .confirm(
            fx.ticket,
            Version::INITIAL,
            &values,
            Timestamp::from_millis(2),
        )
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::Conflict, "estimate-not-ready")
    );
    assert_eq!(fx.read().await.state, EstimateState::Running);
}

#[tokio::test]
async fn a_new_plan_marks_a_finished_estimate_stale_once() {
    let fx = fixture().await;
    let run = fx.run(1).await;
    assert!(fx.start(run, PLAN, 100).await);
    let at = Timestamp::from_millis(150);
    // a running estimate is left to its run
    assert!(
        fx.store
            .mark_stale(fx.ticket, OTHER_PLAN, at)
            .await
            .unwrap()
            .is_none()
    );
    fx.store
        .settle(fx.ticket, run, EstimateState::Proposed, &proposal(), at)
        .await
        .unwrap();
    assert!(
        fx.store
            .mark_stale(fx.ticket, PLAN, at)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        fx.store
            .mark_stale(fx.ticket, OTHER_PLAN, Timestamp::from_millis(300))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        fx.store
            .mark_stale(fx.ticket, OTHER_PLAN, Timestamp::from_millis(310))
            .await
            .unwrap()
            .is_none()
    );
    let read = fx.read().await;
    assert_eq!(read.state, EstimateState::Stale);
    assert_eq!(read.updated_at, Timestamp::from_millis(300));
    // a stale estimate takes no confirmation, no notice and no real minutes
    let error = fx
        .store
        .confirm(
            fx.ticket,
            fx.read().await.version,
            &EstimateValues::default(),
            at,
        )
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::Conflict, "estimate-not-ready")
    );
    assert!(
        fx.store
            .mark_over_budget(fx.ticket, at)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        fx.store
            .set_actual_minutes(fx.ticket, 5, at)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_running_row_whose_run_is_gone_can_start_again() {
    let fx = fixture().await;
    let first = fx.run(1).await;
    assert!(fx.start(first, PLAN, 100).await);
    let second = fx.run(2).await;
    assert!(!fx.start(second, PLAN, 110).await);

    // the run row is deleted behind the store's back, which leaves the estimate without a run
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(fx.dir.path().join("nullradix.db"))
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::query("DELETE FROM runs WHERE id = ?")
        .bind(first.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert_eq!(fx.read().await.run, None);

    assert!(fx.start(second, OTHER_PLAN, 120).await);
    let read = fx.read().await;
    assert_eq!(read.run, Some(second));
    assert_eq!(read.plan_hash, OTHER_PLAN);
    assert_eq!(read.state, EstimateState::Running);
}

#[tokio::test]
async fn every_write_announces_the_ticket() {
    let fx = fixture().await;
    let before = fx.ticket_changes().await;
    let run = fx.run(1).await;
    assert!(fx.start(run, PLAN, 100).await);
    let at = Timestamp::from_millis(200);
    fx.store
        .settle(fx.ticket, run, EstimateState::Proposed, &proposal(), at)
        .await
        .unwrap();
    let values = EstimateValues {
        level: Some(Level::Medium),
        ..EstimateValues::default()
    };
    fx.store
        .confirm(fx.ticket, Version::from_stored(2), &values, at)
        .await
        .unwrap();
    fx.store.mark_over_budget(fx.ticket, at).await.unwrap();
    fx.store.set_actual_minutes(fx.ticket, 9, at).await.unwrap();
    fx.store.mark_over_budget(fx.ticket, at).await.unwrap();
    assert_eq!(fx.ticket_changes().await - before, 5);
}

#[tokio::test]
async fn the_project_switch_round_trips_with_its_version_guard() {
    let fx = fixture().await;
    assert!(fx.project.estimate_confirm());
    let read = ProjectRepository::get(fx.store.as_ref(), fx.project.id())
        .await
        .unwrap()
        .unwrap();
    assert!(read.estimate_confirm());

    let off = read
        .estimate_confirm_set(false, Timestamp::from_millis(5_000_000_000_000))
        .unwrap();
    ProjectRepository::update(fx.store.as_ref(), &off, read.version())
        .await
        .unwrap();
    let stored = ProjectRepository::get(fx.store.as_ref(), fx.project.id())
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.estimate_confirm());
    assert_eq!(stored.version(), read.version().next());
    let listed = ProjectRepository::list(fx.store.as_ref()).await.unwrap();
    assert!(!listed[0].estimate_confirm());

    // a write based on the old version fails
    let on = off
        .estimate_confirm_set(true, Timestamp::from_millis(5_000_000_000_001))
        .unwrap();
    let error = ProjectRepository::update(fx.store.as_ref(), &on, read.version())
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    assert!(
        !ProjectRepository::get(fx.store.as_ref(), fx.project.id())
            .await
            .unwrap()
            .unwrap()
            .estimate_confirm()
    );
    ProjectRepository::update(fx.store.as_ref(), &on, off.version())
        .await
        .unwrap();
    assert!(
        ProjectRepository::get(fx.store.as_ref(), fx.project.id())
            .await
            .unwrap()
            .unwrap()
            .estimate_confirm()
    );
}

#[tokio::test]
async fn running_rows_come_oldest_first_and_only_while_they_run() {
    let fx = fixture().await;
    assert!(
        EstimateRepository::running(fx.store.as_ref())
            .await
            .unwrap()
            .is_empty()
    );
    let run = fx.run(1).await;
    assert!(fx.start(run, PLAN, 100).await);
    let rows = EstimateRepository::running(fx.store.as_ref())
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].estimate.run, Some(run));
    assert_eq!(
        (rows[0].key.as_str(), rows[0].project.as_str()),
        ("ARC-0001", "ARC")
    );
    fx.store
        .settle(
            fx.ticket,
            run,
            EstimateState::Proposed,
            &proposal(),
            Timestamp::from_millis(200),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(
        EstimateRepository::running(fx.store.as_ref())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn similar_minutes_are_the_newest_finished_tickets_of_that_project_and_level() {
    let fx = fixture().await;
    let here = (fx.project.id(), fx.board);
    fx.finished(here, 10, "Old", Level::Light, 5, 100).await;
    fx.finished(here, 11, "One", Level::Light, 10, 1_000).await;
    fx.finished(here, 12, "Two", Level::Light, 20, 2_000).await;
    fx.finished(here, 13, "Three", Level::Light, 30, 3_000)
        .await;
    fx.finished(here, 14, "Heavy", Level::Strong, 90, 4_000)
        .await;
    // another project never counts
    let other = fx.projects.create("OTH", "Other").await.unwrap();
    let board = fx
        .boards
        .create(other.id(), "Main", &fx.person)
        .await
        .unwrap()
        .board;
    fx.finished(
        (other.id(), board.id()),
        15,
        "Away",
        Level::Light,
        99,
        5_000,
    )
    .await;

    let store = fx.store.as_ref();
    let since = Timestamp::from_millis(500);
    let light = EstimateRepository::similar_minutes(store, "ARC", Level::Light, since, 10)
        .await
        .unwrap();
    assert_eq!(light, vec![30, 20, 10]);
    let limited = EstimateRepository::similar_minutes(store, "ARC", Level::Light, since, 2)
        .await
        .unwrap();
    assert_eq!(limited, vec![30, 20]);
    let strong = EstimateRepository::similar_minutes(store, "ARC", Level::Strong, since, 10)
        .await
        .unwrap();
    assert_eq!(strong, vec![90]);
    let medium = EstimateRepository::similar_minutes(store, "ARC", Level::Medium, since, 10)
        .await
        .unwrap();
    assert!(medium.is_empty());
}

#[tokio::test]
async fn recent_tickets_name_key_title_level_and_real_minutes() {
    let fx = fixture().await;
    let here = (fx.project.id(), fx.board);
    fx.finished(here, 10, "First", Level::Light, 12, 1_000)
        .await;
    fx.finished(here, 11, "Second", Level::Strong, 80, 2_000)
        .await;
    let store = fx.store.as_ref();
    let past = EstimateRepository::recent(store, "ARC", Timestamp::from_millis(0), 10)
        .await
        .unwrap();
    let seen: Vec<_> = past
        .iter()
        .map(|ticket| (ticket.title.as_str(), ticket.level, ticket.minutes))
        .collect();
    assert_eq!(
        seen,
        vec![("Second", Level::Strong, 80), ("First", Level::Light, 12)]
    );
    assert!(past[0].key.starts_with("ARC-"));
    let one = EstimateRepository::recent(store, "ARC", Timestamp::from_millis(0), 1)
        .await
        .unwrap();
    assert_eq!(one.len(), 1);
    let none = EstimateRepository::recent(store, "ARC", Timestamp::from_millis(5_000), 10)
        .await
        .unwrap();
    assert!(none.is_empty());
}

impl Fixture {
    /// The fixture ticket becomes a planned one with a plan.
    async fn plan(&self) {
        let key = "ARC-0001";
        let version = self
            .tickets
            .get(key)
            .await
            .unwrap()
            .view
            .ticket
            .record()
            .version;
        let patch = TicketPatch {
            plan: Some(String::from("Do it.")),
            handbook: Some(String::from("cargo test")),
            status: Some(String::from("planned")),
            needs_planning: Some(false),
            ..TicketPatch::default()
        };
        let options = WriteOptions {
            by_person: false,
            force: true,
            allow_duplicate: true,
            from_agent: false,
        };
        self.tickets
            .update(key, &patch, &self.person, version, options)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn planned_tickets_show_their_estimate_state_and_finished_ones_their_texts() {
    let fx = fixture().await;
    let store = fx.store.as_ref();
    let run = fx.run(1).await;
    assert!(fx.start(run, PLAN, 100).await);
    // the ticket is no planned one yet
    assert!(
        EstimateRepository::planned_states(store)
            .await
            .unwrap()
            .is_empty()
    );
    fx.plan().await;
    let states = EstimateRepository::planned_states(store).await.unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(
        (states[0].ticket, states[0].state),
        (fx.ticket, EstimateState::Running)
    );
    // a running estimate is not finished
    assert!(
        EstimateRepository::finished_of_planned(store)
            .await
            .unwrap()
            .is_empty()
    );
    fx.store
        .settle(
            fx.ticket,
            run,
            EstimateState::Proposed,
            &proposal(),
            Timestamp::from_millis(200),
        )
        .await
        .unwrap()
        .unwrap();
    let finished = EstimateRepository::finished_of_planned(store)
        .await
        .unwrap();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].ticket, fx.ticket);
    assert_eq!(finished[0].plan_hash, PLAN);
    assert_eq!(finished[0].plan, "Do it.");
    assert_eq!(finished[0].title, "Estimate me");
}

#[tokio::test]
async fn a_running_estimate_without_a_run_is_failed_once() {
    let fx = fixture().await;
    let store = fx.store.as_ref();
    let run = fx.run(1).await;
    assert!(fx.start(run, PLAN, 100).await);
    let failure = EstimateValues {
        failure: Some(String::from("estimate-run-failed: the run is gone")),
        source: Some(EstimateSource::Fallback),
        ..EstimateValues::default()
    };
    let at = Timestamp::from_millis(300);
    // a row that still has its run is left alone
    assert!(
        EstimateRepository::fail_runless(store, &failure, at)
            .await
            .unwrap()
            .is_empty()
    );
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(fx.dir.path().join("nullradix.db"))
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::query("DELETE FROM runs WHERE id = ?")
        .bind(run.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let changes = EstimateRepository::fail_runless(store, &failure, at)
        .await
        .unwrap();
    assert_eq!(changes.len(), 1);
    let read = fx.read().await;
    assert_eq!(read.state, EstimateState::Failed);
    assert_eq!(read.values.failure, failure.failure);
    assert_eq!(read.values.source, Some(EstimateSource::Fallback));
    assert!(
        EstimateRepository::fail_runless(store, &failure, at)
            .await
            .unwrap()
            .is_empty()
    );
}

impl Fixture {
    /// The fixture ticket is planned and holds an estimate in `state`, with the minutes and budget.
    async fn estimated(&self, state: EstimateState) {
        self.plan().await;
        let run = self.run(1).await;
        assert!(self.start(run, PLAN, 100).await);
        self.store
            .settle(
                self.ticket,
                run,
                EstimateState::Proposed,
                &proposal(),
                Timestamp::from_millis(200),
            )
            .await
            .unwrap()
            .unwrap();
        if state == EstimateState::Confirmed {
            let confirmed = EstimateValues {
                level: Some(Level::Strong),
                mode: Some(EstimateMode::Single),
                minutes: Some(25),
                budget_minutes: Some(50),
                source: Some(EstimateSource::Person),
                confirmed_by: Some(String::from("anna")),
                ..EstimateValues::default()
            };
            let version = self.read().await.version;
            self.store
                .confirm(
                    self.ticket,
                    version,
                    &confirmed,
                    Timestamp::from_millis(300),
                )
                .await
                .unwrap();
        }
    }

    async fn move_to(&self, status: &str) {
        let version = self
            .tickets
            .get("ARC-0001")
            .await
            .unwrap()
            .view
            .ticket
            .record()
            .version;
        let patch = TicketPatch {
            status: Some(status.to_owned()),
            ..TicketPatch::default()
        };
        let options = WriteOptions {
            by_person: false,
            force: true,
            allow_duplicate: true,
            from_agent: false,
        };
        self.tickets
            .update("ARC-0001", &patch, &self.person, version, options)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn planned_states_carry_the_level_minutes_and_budget_a_build_starts_from() {
    let fx = fixture().await;
    let store = fx.store.as_ref();
    fx.estimated(EstimateState::Proposed).await;
    let proposed = EstimateRepository::planned_states(store).await.unwrap();
    assert_eq!(proposed.len(), 1);
    // a proposal offers its proposed level
    assert_eq!(proposed[0].level, Some(Level::Medium));
    assert_eq!(proposed[0].minutes, Some(25));
    assert_eq!(proposed[0].budget_minutes, Some(50));
    let run = fx.run(2).await;
    assert!(fx.start(run, PLAN, 400).await);
    // a new run drops the old result, level and budget with it
    let again = EstimateRepository::planned_states(store).await.unwrap();
    assert_eq!(
        (again[0].level, again[0].minutes, again[0].budget_minutes),
        (None, None, None)
    );
}

#[tokio::test]
async fn the_confirmed_level_wins_over_the_proposed_one() {
    let fx = fixture().await;
    fx.estimated(EstimateState::Confirmed).await;
    let states = EstimateRepository::planned_states(fx.store.as_ref())
        .await
        .unwrap();
    assert_eq!(states[0].state, EstimateState::Confirmed);
    assert_eq!(states[0].level, Some(Level::Strong));
}

#[tokio::test]
async fn the_budget_watch_names_confirmed_unflagged_estimates_of_tickets_in_progress() {
    let fx = fixture().await;
    let store = fx.store.as_ref();
    fx.estimated(EstimateState::Confirmed).await;
    // a planned ticket is not built yet
    assert!(
        EstimateRepository::budget_watch(store)
            .await
            .unwrap()
            .is_empty()
    );
    fx.move_to("in-progress").await;
    let watch = EstimateRepository::budget_watch(store).await.unwrap();
    assert_eq!(watch.len(), 1);
    assert_eq!(watch[0].ticket, fx.ticket);
    assert_eq!(watch[0].key.to_string(), "ARC-0001");
    assert_eq!(watch[0].confirmed_at, Timestamp::from_millis(300));
    assert_eq!(watch[0].budget_minutes, 50);
    // once noted it is watched no more
    store
        .mark_over_budget(fx.ticket, Timestamp::from_millis(900))
        .await
        .unwrap()
        .unwrap();
    assert!(
        EstimateRepository::budget_watch(store)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_proposal_is_not_watched_even_while_the_ticket_is_in_progress() {
    let fx = fixture().await;
    fx.estimated(EstimateState::Proposed).await;
    fx.move_to("in-progress").await;
    assert!(
        EstimateRepository::budget_watch(fx.store.as_ref())
            .await
            .unwrap()
            .is_empty()
    );
}
