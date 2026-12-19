#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use async_trait::async_trait;
use nullradix_app::accounts::{AccountFolders, AccountService};
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::costs::{CostsRequest, CostsService};
use nullradix_app::dispatch::local_time::{LocalTime, UtcTime};
use nullradix_app::projects::ProjectService;
use nullradix_app::secrets::testing::memory_vault;
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{AppError, ChangeSignal, Clock, ErrorKind, UuidV7Generator};
use nullradix_domain::{
    Account, AccountSlug, ConfigDir, CostReport, Id, Project, STATS_MAX_RUNS, Timestamp,
};
use nullradix_store::Store;
use uuid::Uuid;

struct ManualClock(AtomicI64);

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

/// Berlin in 2026: UTC+1, UTC+2 from 2026-03-29 01:00 UTC, UTC+1 again from 2026-10-25 01:00 UTC.
struct Berlin;

#[async_trait]
impl LocalTime for Berlin {
    async fn offset_minutes(&self, moment: Timestamp) -> i32 {
        let summer = at("2026-03-29T01:00:00Z")..at("2026-10-25T01:00:00Z");
        if summer.contains(&moment.as_millis()) {
            120
        } else {
            60
        }
    }
}

struct NoFolders;

#[async_trait]
impl AccountFolders for NoFolders {
    fn root(&self) -> String {
        String::from("/accounts")
    }

    async fn create(&self, slug: &AccountSlug) -> Result<ConfigDir, AppError> {
        Ok(ConfigDir::from_stored(format!("/accounts/{slug}")))
    }

    async fn check(&self, _dir: &ConfigDir) -> Result<(), AppError> {
        Ok(())
    }

    fn key(&self, dir: &ConfigDir) -> String {
        dir.as_str().to_owned()
    }

    fn slug_key(&self, slug: &AccountSlug) -> String {
        format!("/accounts/{slug}")
    }

    fn owns(&self, _dir: &ConfigDir) -> bool {
        true
    }

    async fn remove(&self, _dir: &ConfigDir) -> Result<(), AppError> {
        Ok(())
    }
}

fn at(text: &str) -> i64 {
    Timestamp::parse_rfc3339(text).unwrap().as_millis()
}

/// A run row written beside the store.
#[derive(Default)]
struct Seed<'a> {
    at: &'a str,
    subject: Option<&'a str>,
    account: Option<Uuid>,
    model: Option<&'a str>,
    usage: Option<&'a str>,
    cost: Option<f64>,
    /// Input, output, cache read and cache write tokens.
    tokens: Option<[i64; 4]>,
    plain: bool,
}

struct Raw(sqlx::SqlitePool);

impl Raw {
    async fn open(path: &std::path::Path) -> Self {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .busy_timeout(std::time::Duration::from_mins(1));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        Self(pool)
    }

    async fn run(&self, seed: Seed<'_>) -> Uuid {
        let id = Uuid::now_v7();
        let [input, output, cache_read, cache_write] =
            seed.tokens.map_or([None; 4], |tokens| tokens.map(Some));
        sqlx::query(
            "INSERT INTO runs (id, label, status, created_at, kind, subject_key, account_id, model,
                               model_usage, cost_usd, input_tokens, output_tokens,
                               cache_read_tokens, cache_write_tokens)
             VALUES (?, 'run', 'succeeded', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(at(seed.at))
        .bind((!seed.plain).then_some("work"))
        .bind(seed.subject)
        .bind(seed.account)
        .bind(seed.model)
        .bind(seed.usage)
        .bind(seed.cost)
        .bind(input)
        .bind(output)
        .bind(cache_read)
        .bind(cache_write)
        .execute(&self.0)
        .await
        .unwrap();
        id
    }

    /// A team of the ticket `key`, as a daemon would have written it.
    async fn team(&self, key: &str) -> Uuid {
        let team = Uuid::now_v7();
        let (project, number) = key.split_once('-').unwrap();
        sqlx::query(
            "INSERT INTO teams (id, ticket_id, template, origin, state, created_at, updated_at)
             SELECT ?, t.id, '{}', 'person', 'building', 0, 0
             FROM tickets t JOIN projects p ON p.id = t.project_id
             WHERE p.key = ? AND t.number = ?",
        )
        .bind(team)
        .bind(project)
        .bind(number.parse::<i64>().unwrap())
        .execute(&self.0)
        .await
        .unwrap();
        team
    }

    /// The run `run` becomes a member of the team.
    async fn member(&self, team: Uuid, run: Uuid) {
        sqlx::query(
            "INSERT INTO team_members (run_id, team_id, role, slot, round, step)
             VALUES (?, ?, 'builder', 0, 1, 'build')",
        )
        .bind(run)
        .bind(team)
        .execute(&self.0)
        .await
        .unwrap();
    }

    /// `count` runs without subject, all created at `moment`.
    async fn bulk(&self, count: i64, moment: &str) {
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
             INSERT INTO runs (id, label, status, created_at, kind)
             SELECT randomblob(16), 'bulk', 'succeeded', ?2, 'work' FROM n",
        )
        .bind(count)
        .bind(at(moment))
        .execute(&self.0)
        .await
        .unwrap();
    }
}

struct Fixture {
    costs: CostsService,
    raw: Raw,
    accounts: AccountService,
    projects: [Project; 2],
    clock: Arc<ManualClock>,
    store: Arc<Store>,
    _dir: nullradix_testkit::TestDir,
}

impl Fixture {
    async fn report(&self, request: CostsRequest<'_>) -> CostReport {
        self.costs.get(request).await.unwrap()
    }

    async fn refused(&self, request: CostsRequest<'_>) -> (ErrorKind, &'static str) {
        let error = self.costs.get(request).await.unwrap_err();
        (error.kind(), error.code())
    }

    async fn account(&self, name: &str) -> Account {
        self.accounts.create(name, None, None).await.unwrap()
    }

    fn costs_with(&self, local: Arc<dyn LocalTime>) -> CostsService {
        CostsService::new(
            self.store.clone(),
            self.store.clone(),
            self.store.clone(),
            self.store.clone(),
            self.clock.clone(),
            local,
        )
    }
}

fn keys(report: &CostReport) -> Vec<&str> {
    report
        .items
        .iter()
        .map(|group| group.key.as_str())
        .collect()
}

fn costs_of(report: &CostReport) -> Vec<f64> {
    report
        .items
        .iter()
        .map(|group| group.totals.cost_usd)
        .collect()
}

/// Projects `ARC` (Arches) and `AR` (Arrows), each with one ticket.
async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = Raw::open(&path).await;
    let signal = ChangeSignal::new();
    let clock = Arc::new(ManualClock(AtomicI64::new(at("2026-11-26T12:00:00Z"))));
    let ids = Arc::new(UuidV7Generator);
    let person = local_person(store.as_ref(), "anna", ids.as_ref(), clock.as_ref())
        .await
        .unwrap();
    let tickets = TicketService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let board_service = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        common::runners(&store, &signal).await,
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let project_service =
        ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone());
    let mut projects = Vec::new();
    for (key, name, title) in [
        ("ARC", "Arches", "Build arches"),
        ("AR", "Arrows", "Fletch"),
    ] {
        let project = project_service.create(key, name).await.unwrap();
        let board = board_service
            .create(project.id(), "Main", &person)
            .await
            .unwrap()
            .board;
        tickets
            .create(
                board.project(),
                board.id(),
                &NewTicket {
                    title: title.to_owned(),
                    ..NewTicket::default()
                },
                &person,
                WriteOptions::default(),
            )
            .await
            .unwrap();
        projects.push(project);
    }
    let accounts = AccountService::new(
        store.clone(),
        memory_vault(store.clone()),
        Arc::new(NoFolders),
        clock.clone(),
        ids,
        signal,
    );
    let mut fixture = Fixture {
        costs: CostsService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            store.clone(),
            clock.clone(),
            Arc::new(UtcTime),
        ),
        raw,
        accounts,
        projects: [projects.remove(0), projects.remove(0)],
        clock,
        store,
        _dir: dir,
    };
    fixture.costs = fixture.costs_with(Arc::new(UtcTime));
    fixture
}

fn priced<'a>(moment: &'a str, subject: &'a str, cost: f64) -> Seed<'a> {
    Seed {
        at: moment,
        subject: Some(subject),
        cost: Some(cost),
        tokens: Some([1, 2, 3, 4]),
        ..Seed::default()
    }
}

#[tokio::test]
async fn the_project_filter_matches_its_own_key_and_not_a_longer_one() {
    let f = fixture().await;
    f.raw
        .run(priced("2026-11-20T10:00:00Z", "AR-0001", 1.0))
        .await;
    f.raw
        .run(priced("2026-11-20T11:00:00Z", "ARC-0001", 2.0))
        .await;
    f.raw
        .run(priced("2026-11-20T12:00:00Z", "ARC-Q0001", 4.0))
        .await;
    let [arches, arrows] = &f.projects;
    let ticket = |project: &Project| CostsRequest {
        project: Some(project.id()),
        group_by: Some("ticket"),
        ..CostsRequest::default()
    };
    let report = f.report(ticket(arrows)).await;
    assert_eq!(keys(&report), ["AR-0001"]);
    assert_eq!(report.items[0].label, "Fletch");
    assert_eq!((report.total.runs, report.total.cost_usd), (1, 1.0));
    let report = f.report(ticket(arches)).await;
    assert_eq!(keys(&report), ["ARC-Q0001", "ARC-0001"]);
    // a question without a row keeps its key as its name
    assert_eq!(report.items[0].label, "ARC-Q0001");
    assert_eq!(report.items[1].label, "Build arches");
    assert_eq!((report.total.runs, report.total.cost_usd), (2, 6.0));
    let all = f
        .report(CostsRequest {
            group_by: Some("project"),
            ..CostsRequest::default()
        })
        .await;
    assert_eq!(keys(&all), ["ARC", "AR"]);
    assert_eq!(all.items[0].label, "Arches");
    assert_eq!(all.items[1].label, "Arrows");
}

#[tokio::test]
async fn the_start_of_the_range_counts_and_its_end_does_not() {
    let f = fixture().await;
    for (moment, cost) in [
        ("2026-11-24T23:59:59.999Z", 4.0),
        ("2026-11-25T00:00:00.000Z", 1.0),
        ("2026-11-26T23:59:59.999Z", 2.0),
        ("2026-11-27T00:00:00.000Z", 8.0),
    ] {
        f.raw.run(priced(moment, "ARC-0001", cost)).await;
    }
    let report = f
        .report(CostsRequest {
            from: Some("2026-11-25"),
            to: Some("2026-11-26"),
            ..CostsRequest::default()
        })
        .await;
    assert_eq!(keys(&report), ["2026-11-25", "2026-11-26"]);
    assert_eq!(costs_of(&report), [1.0, 2.0]);
    assert_eq!((report.total.runs, report.total.cost_usd), (2, 3.0));
}

#[tokio::test]
async fn days_follow_the_local_clock_across_a_clock_change() {
    let f = fixture().await;
    f.clock
        .0
        .store(at("2026-04-02T12:00:00Z"), Ordering::SeqCst);
    let costs = f.costs_with(Arc::new(Berlin));
    for (moment, cost) in [
        // 23:30 on the 28th, then 00:30 on the 29th, 23:30 on the 29th and 00:30 on the 30th
        ("2026-03-28T22:30:00Z", 1.0),
        ("2026-03-28T23:30:00Z", 2.0),
        ("2026-03-29T21:30:00Z", 4.0),
        ("2026-03-29T22:30:00Z", 8.0),
    ] {
        f.raw.run(priced(moment, "ARC-0001", cost)).await;
    }
    let day = |from, to| CostsRequest {
        from: Some(from),
        to: Some(to),
        ..CostsRequest::default()
    };
    let report = costs.get(day("2026-03-29", "2026-03-29")).await.unwrap();
    assert_eq!((report.total.runs, report.total.cost_usd), (2, 6.0));
    let report = costs.get(day("2026-03-28", "2026-03-30")).await.unwrap();
    assert_eq!(keys(&report), ["2026-03-28", "2026-03-29", "2026-03-30"]);
    assert_eq!(costs_of(&report), [1.0, 6.0, 8.0]);
}

#[tokio::test]
async fn a_day_of_twenty_five_hours_counts_every_run_of_its_local_day() {
    let f = fixture().await;
    f.clock
        .0
        .store(at("2026-10-28T12:00:00Z"), Ordering::SeqCst);
    let costs = f.costs_with(Arc::new(Berlin));
    for (moment, cost) in [
        // 23:30 on the 24th, then 00:30 on the 25th, 23:30 on the 25th and 00:30 on the 26th
        ("2026-10-24T21:30:00Z", 1.0),
        ("2026-10-24T22:30:00Z", 2.0),
        ("2026-10-25T22:30:00Z", 4.0),
        ("2026-10-25T23:30:00Z", 8.0),
    ] {
        f.raw.run(priced(moment, "ARC-0001", cost)).await;
    }
    let day = |from, to| CostsRequest {
        from: Some(from),
        to: Some(to),
        ..CostsRequest::default()
    };
    let report = costs.get(day("2026-10-25", "2026-10-25")).await.unwrap();
    assert_eq!((report.total.runs, report.total.cost_usd), (2, 6.0));
    let report = costs.get(day("2026-10-24", "2026-10-26")).await.unwrap();
    assert_eq!(keys(&report), ["2026-10-24", "2026-10-25", "2026-10-26"]);
    assert_eq!(costs_of(&report), [1.0, 6.0, 8.0]);
}

#[tokio::test]
async fn accounts_are_named_and_filtered_and_runs_without_one_are_none() {
    let f = fixture().await;
    let (max, pro) = (f.account("Max").await, f.account("Pro").await);
    for (account, cost) in [(Some(max.id()), 1.0), (Some(pro.id()), 2.0), (None, 4.0)] {
        f.raw
            .run(Seed {
                account: account.map(|id| id.as_uuid()),
                ..priced("2026-11-20T10:00:00Z", "ARC-0001", cost)
            })
            .await;
    }
    let report = f
        .report(CostsRequest {
            group_by: Some("account"),
            ..CostsRequest::default()
        })
        .await;
    assert_eq!(
        keys(&report),
        ["none", &pro.id().to_string(), &max.id().to_string()]
    );
    let labels: Vec<&str> = report
        .items
        .iter()
        .map(|group| group.label.as_str())
        .collect();
    assert_eq!(labels, ["No account", "Pro", "Max"]);
    let report = f
        .report(CostsRequest {
            account: Some(max.id()),
            ..CostsRequest::default()
        })
        .await;
    assert_eq!((report.total.runs, report.total.cost_usd), (1, 1.0));
    let unknown = Id::<Account>::from_uuid(Uuid::from_u128(1));
    assert_eq!(
        f.refused(CostsRequest {
            account: Some(unknown),
            ..CostsRequest::default()
        })
        .await,
        (ErrorKind::NotFound, "account-not-found")
    );
}

#[tokio::test]
async fn a_ticket_without_a_range_reads_its_whole_history() {
    let f = fixture().await;
    for (moment, subject, cost) in [
        ("2025-01-10T10:00:00Z", "ARC-0001", 1.0),
        ("2026-03-01T10:00:00Z", "ARC-0001", 2.0),
        ("2026-11-25T10:00:00Z", "ARC-0001", 4.0),
        ("2026-11-25T11:00:00Z", "AR-0001", 8.0),
    ] {
        f.raw.run(priced(moment, subject, cost)).await;
    }
    let ticket = |from, to| CostsRequest {
        from,
        to,
        ticket: Some("arc-1"),
        ..CostsRequest::default()
    };
    let report = f.report(ticket(None, None)).await;
    let items = &report.items;
    assert_eq!(
        items.first().map(|day| day.key.as_str()),
        Some("2025-01-10")
    );
    assert_eq!(items.last().map(|day| day.key.as_str()), Some("2026-11-26"));
    // from 2025-01-10 to 2026-11-26, both included
    assert_eq!(items.len(), 686);
    assert_eq!((report.total.runs, report.total.cost_usd), (3, 7.0));
    let in_range = f.report(ticket(None, Some("2026-11-26"))).await;
    assert_eq!((in_range.total.runs, in_range.total.cost_usd), (1, 4.0));
    let year = f
        .report(ticket(Some("2025-01-01"), Some("2025-12-31")))
        .await;
    assert_eq!((year.total.runs, year.total.cost_usd), (1, 1.0));
    let none = f
        .report(CostsRequest {
            ticket: Some("ARC-0001"),
            project: Some(f.projects[1].id()),
            ..CostsRequest::default()
        })
        .await;
    assert_eq!(none.total.runs, 0);
}

#[tokio::test]
async fn a_ticket_that_does_not_exist_is_refused() {
    let f = fixture().await;
    let ticket = |key| CostsRequest {
        ticket: Some(key),
        ..CostsRequest::default()
    };
    assert_eq!(
        f.refused(ticket("ARC-0099")).await,
        (ErrorKind::NotFound, "ticket-not-found")
    );
    assert_eq!(
        f.refused(ticket("nonsense")).await,
        (ErrorKind::Invalid, "ticket-id-invalid")
    );
    let gone = Id::<Project>::from_uuid(Uuid::from_u128(1));
    assert_eq!(
        f.refused(CostsRequest {
            project: Some(gone),
            ..CostsRequest::default()
        })
        .await,
        (ErrorKind::NotFound, "project-not-found")
    );
}

#[tokio::test]
async fn models_come_from_the_model_usage_of_a_run_or_from_the_run_itself() {
    let f = fixture().await;
    f.raw
        .run(Seed {
            usage: Some(
                r#"{"fake-haiku":{"costUsd":0.01,"cacheWriteTokens":5},"fake-opus":{"inputTokens":1190,"costUsd":0.4221}}"#,
            ),
            model: Some("fake-opus"),
            tokens: Some([1200, 340, 9000, 150]),
            ..priced("2026-11-20T10:00:00Z", "ARC-0001", 0.4321)
        })
        .await;
    f.raw
        .run(Seed {
            model: Some("fake-sonnet"),
            ..priced("2026-11-20T11:00:00Z", "ARC-0001", 0.1)
        })
        .await;
    f.raw
        .run(priced("2026-11-20T12:00:00Z", "ARC-0001", 0.05))
        .await;
    let report = f
        .report(CostsRequest {
            group_by: Some("model"),
            ..CostsRequest::default()
        })
        .await;
    assert_eq!(
        keys(&report),
        ["fake-opus", "fake-sonnet", "unknown", "fake-haiku"]
    );
    let opus = &report.items[0].totals;
    assert_eq!(
        (opus.cost_usd, opus.input_tokens, opus.output_tokens),
        (0.4221, 1190, 0)
    );
    let haiku = &report.items[3].totals;
    assert_eq!((haiku.cost_usd, haiku.cache_write_tokens), (0.01, 5));
    assert_eq!(report.items[1].totals.input_tokens, 1);
    // a run split over two models still counts once in the total
    assert_eq!(report.total.runs, 3);
    assert_eq!(report.total.input_tokens, 1202);
}

#[tokio::test]
async fn runs_without_a_result_count_as_without_cost_and_plain_runs_not_at_all() {
    let f = fixture().await;
    f.raw
        .run(Seed {
            at: "2026-11-20T10:00:00Z",
            subject: Some("ARC-0001"),
            ..Seed::default()
        })
        .await;
    f.raw
        .run(priced("2026-11-20T11:00:00Z", "ARC-0001", 0.5))
        .await;
    f.raw
        .run(Seed {
            plain: true,
            ..priced("2026-11-20T12:00:00Z", "ARC-0001", 99.0)
        })
        .await;
    let report = f.report(CostsRequest::default()).await;
    assert_eq!(report.total.runs, 2);
    assert_eq!(report.total.runs_without_cost, 1);
    assert_eq!(report.total.cost_usd, 0.5);
}

#[tokio::test]
async fn the_range_defaults_to_the_month_so_far() {
    let f = fixture().await;
    f.raw
        .run(priced("2026-10-31T23:00:00Z", "ARC-0001", 1.0))
        .await;
    f.raw
        .run(priced("2026-11-01T00:00:00Z", "ARC-0001", 2.0))
        .await;
    let report = f.report(CostsRequest::default()).await;
    assert_eq!(report.items.len(), 26);
    assert_eq!(report.items[0].key, "2026-11-01");
    assert_eq!(report.items[25].key, "2026-11-26");
    assert_eq!((report.total.runs, report.total.cost_usd), (1, 2.0));
}

#[tokio::test]
async fn refusals_carry_their_codes() {
    let f = fixture().await;
    let range = |from, to| CostsRequest {
        from: Some(from),
        to,
        ..CostsRequest::default()
    };
    for request in [
        range("2026-11-27", Some("2026-11-26")),
        range("2025-11-01", Some("2026-11-26")),
        range("2026-02-30", None),
        range("config", None),
    ] {
        assert_eq!(
            f.refused(request).await,
            (ErrorKind::Invalid, "costs-range-invalid")
        );
    }
    // exactly 366 days is fine
    f.report(range("2025-11-26", Some("2026-11-26"))).await;
    assert_eq!(
        f.refused(CostsRequest {
            group_by: Some("crew"),
            ..CostsRequest::default()
        })
        .await,
        (ErrorKind::Invalid, "costs-group-invalid")
    );
}

#[tokio::test]
async fn more_runs_than_a_statistic_reads_ask_for_a_narrower_range() {
    let f = fixture().await;
    f.raw
        .bulk(
            i64::try_from(STATS_MAX_RUNS).unwrap(),
            "2026-11-20T10:00:00Z",
        )
        .await;
    let report = f.report(CostsRequest::default()).await;
    assert_eq!(usize::try_from(report.total.runs).unwrap(), STATS_MAX_RUNS);
    f.raw.bulk(1, "2026-11-20T10:00:00Z").await;
    assert_eq!(
        f.refused(CostsRequest::default()).await,
        (ErrorKind::Invalid, "costs-range-too-busy")
    );
    // a narrower range holds fewer runs
    let narrow = f
        .report(CostsRequest {
            from: Some("2026-11-21"),
            ..CostsRequest::default()
        })
        .await;
    assert_eq!(narrow.total.runs, 0);
}

#[tokio::test]
async fn the_team_group_adds_the_member_runs_of_each_team_and_names_its_ticket() {
    let f = fixture().await;
    let team = f.raw.team("ARC-0001").await;
    for (moment, cost) in [("2026-11-20T10:00:00Z", 1.0), ("2026-11-21T10:00:00Z", 2.0)] {
        let run = f.raw.run(priced(moment, "ARC-0001", cost)).await;
        f.raw.member(team, run).await;
    }
    // a run of the same ticket that belongs to no team, and one of another ticket
    f.raw
        .run(priced("2026-11-22T10:00:00Z", "ARC-0001", 4.0))
        .await;
    f.raw
        .run(priced("2026-11-22T11:00:00Z", "AR-0001", 8.0))
        .await;
    let report = f
        .report(CostsRequest {
            group_by: Some("team"),
            ..CostsRequest::default()
        })
        .await;
    assert_eq!((report.total.runs, report.total.cost_usd), (4, 15.0));
    let found: Vec<(String, String, u32, f64)> = report
        .items
        .iter()
        .map(|item| {
            (
                item.key.clone(),
                item.label.clone(),
                item.totals.runs,
                item.totals.cost_usd,
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (String::from("none"), String::from("No team"), 2, 12.0),
            (team.to_string(), String::from("ARC-0001"), 2, 3.0),
        ]
    );
}
