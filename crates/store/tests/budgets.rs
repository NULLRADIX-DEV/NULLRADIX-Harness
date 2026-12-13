#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::sync::Arc;

use nullradix_app::budgets::{BudgetInsert, BudgetRepository, BudgetSpend, BudgetWrite};
use nullradix_app::projects::ProjectService;
use nullradix_app::{ChangeFeed, ChangeOp, ChangeSignal, Entity, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Account, Budget, BudgetLimits, BudgetPeriod, BudgetScope, Id, Project, Timestamp, Version,
};
use nullradix_store::Store;
use uuid::Uuid;

const DAY: i64 = 86_400_000;
const FROM: i64 = 1_800_000_000_000;

struct Fixture {
    store: Arc<Store>,
    raw: sqlx::SqlitePool,
    arc: Id<Project>,
    ar: Id<Project>,
    account: Id<Account>,
    other: Id<Account>,
    _dir: nullradix_testkit::TestDir,
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&path)
        .foreign_keys(true)
        .busy_timeout(std::time::Duration::from_mins(1));
    let raw = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    let arc = projects.create("ARC", "Arches").await.unwrap().id();
    let ar = projects.create("AR", "Short").await.unwrap().id();
    let account = account_of(&raw, "work").await;
    let other = account_of(&raw, "home").await;
    Fixture {
        store,
        raw,
        arc,
        ar,
        account,
        other,
        _dir: dir,
    }
}

async fn account_of(raw: &sqlx::SqlitePool, slug: &str) -> Id<Account> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO claude_accounts (id, slug, name, position, created_at, updated_at)
         VALUES (?, ?, ?, 1, 1, 1)",
    )
    .bind(id)
    .bind(slug)
    .bind(slug)
    .execute(raw)
    .await
    .unwrap();
    Id::from_uuid(id)
}

struct Run<'a> {
    subject: &'a str,
    account: Option<Id<Account>>,
    created: i64,
    cost: Option<f64>,
    input: Option<i64>,
    output: Option<i64>,
    cache_write: Option<i64>,
    cache_read: Option<i64>,
}

impl<'a> Run<'a> {
    fn new(subject: &'a str, created: i64) -> Self {
        Self {
            subject,
            account: None,
            created,
            cost: None,
            input: None,
            output: None,
            cache_write: None,
            cache_read: None,
        }
    }

    fn priced(mut self, cost: f64, input: i64, output: i64) -> Self {
        self.cost = Some(cost);
        self.input = Some(input);
        self.output = Some(output);
        self
    }

    fn on(mut self, account: Id<Account>) -> Self {
        self.account = Some(account);
        self
    }
}

async fn insert_run(raw: &sqlx::SqlitePool, run: Run<'_>) {
    sqlx::query(
        "INSERT INTO runs (id, label, status, created_at, kind, subject_key, account_id,
                           cost_usd, input_tokens, output_tokens, cache_write_tokens,
                           cache_read_tokens)
         VALUES (?, ?, 'succeeded', ?, 'work', ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Uuid::now_v7())
    .bind(run.subject)
    .bind(run.created)
    .bind(run.subject)
    .bind(run.account.map(|account| account.as_uuid()))
    .bind(run.cost)
    .bind(run.input)
    .bind(run.output)
    .bind(run.cache_write)
    .bind(run.cache_read)
    .execute(raw)
    .await
    .unwrap();
}

fn budget(
    scope: BudgetScope,
    period: BudgetPeriod,
    cents: Option<i32>,
    tokens: Option<i64>,
) -> Budget {
    let usd = cents.map(|cents| f64::from(cents) / 100.0);
    Budget::create(
        Id::from_uuid(Uuid::now_v7()),
        scope,
        period,
        BudgetLimits::parse(usd, tokens).unwrap(),
        Timestamp::from_millis(FROM),
    )
}

fn at(millis: i64) -> Timestamp {
    Timestamp::from_millis(millis)
}

async fn spend(fx: &Fixture, scope: BudgetScope, from: i64, until: i64) -> (f64, i64) {
    let key = match scope {
        BudgetScope::Project(id) if id == fx.arc => Some("ARC"),
        BudgetScope::Project(id) if id == fx.ar => Some("AR"),
        _ => None,
    };
    let spend = fx
        .store
        .spend(scope, key, at(from), at(until))
        .await
        .unwrap();
    (spend.cost_usd, spend.tokens)
}

#[tokio::test]
async fn spend_counts_only_runs_inside_the_period_of_the_scope() {
    let fx = fixture().await;
    let raw = &fx.raw;
    insert_run(
        raw,
        Run::new("ARC-0001", FROM).priced(1.0, 10, 5).on(fx.account),
    )
    .await;
    insert_run(raw, Run::new("ARC-0002", FROM + DAY - 1).priced(2.0, 20, 5)).await;
    insert_run(raw, Run::new("ARC-0003", FROM + DAY).priced(4.0, 40, 5)).await;
    insert_run(raw, Run::new("ARC-0004", FROM - 1).priced(8.0, 80, 5)).await;
    insert_run(
        raw,
        Run::new("AR-0001", FROM + 5)
            .priced(16.0, 160, 5)
            .on(fx.account),
    )
    .await;
    insert_run(
        raw,
        Run::new("ARC-0005", FROM + 6)
            .priced(32.0, 320, 5)
            .on(fx.other),
    )
    .await;

    assert_eq!(
        spend(&fx, BudgetScope::All, FROM, FROM + DAY).await,
        (51.0, 10 + 5 + 20 + 5 + 160 + 5 + 320 + 5),
        "every run inside [from, until)"
    );
    assert_eq!(
        spend(&fx, BudgetScope::Project(fx.arc), FROM, FROM + DAY).await,
        (35.0, 10 + 5 + 20 + 5 + 320 + 5),
        "ARC- runs only, the AR project stays out"
    );
    assert_eq!(
        spend(&fx, BudgetScope::Project(fx.ar), FROM, FROM + DAY).await,
        (16.0, 160 + 5),
        "AR- runs only, ARC- stays out"
    );
    assert_eq!(
        spend(&fx, BudgetScope::Account(fx.account), FROM, FROM + DAY).await,
        (17.0, 10 + 5 + 160 + 5)
    );
    assert_eq!(
        spend(&fx, BudgetScope::Account(fx.other), FROM, FROM + DAY).await,
        (32.0, 320 + 5)
    );
    assert_eq!(
        spend(&fx, BudgetScope::All, FROM + DAY, FROM + 2 * DAY).await,
        (4.0, 45),
        "the start is included and the end is not"
    );
}

#[tokio::test]
async fn spend_counts_cache_writes_but_not_cache_reads_and_treats_no_cost_as_zero() {
    let fx = fixture().await;
    let mut cached = Run::new("ARC-0001", FROM).priced(1.5, 100, 50);
    cached.cache_write = Some(25);
    cached.cache_read = Some(900_000);
    insert_run(&fx.raw, cached).await;
    let mut unpriced = Run::new("ARC-0002", FROM + 1);
    unpriced.input = Some(7);
    insert_run(&fx.raw, unpriced).await;
    insert_run(&fx.raw, Run::new("ARC-0003", FROM + 2)).await;

    assert_eq!(
        spend(&fx, BudgetScope::All, FROM, FROM + DAY).await,
        (1.5, 100 + 50 + 25 + 7)
    );
    assert_eq!(
        spend(&fx, BudgetScope::All, FROM + DAY, FROM + 2 * DAY).await,
        (0.0, 0),
        "no runs add up to nothing"
    );
}

#[tokio::test]
async fn spend_of_a_missing_project_is_nothing() {
    let fx = fixture().await;
    insert_run(&fx.raw, Run::new("ARC-0001", FROM).priced(1.0, 1, 1)).await;
    let missing = Id::from_uuid(Uuid::from_u128(9));
    assert_eq!(
        spend(&fx, BudgetScope::Project(missing), FROM, FROM + DAY).await,
        (0.0, 0)
    );
}

#[tokio::test]
async fn inserts_read_back_and_write_the_change_feed() {
    let fx = fixture().await;
    let all = budget(BudgetScope::All, BudgetPeriod::Day, Some(1_000), None);
    let project = budget(
        BudgetScope::Project(fx.arc),
        BudgetPeriod::Month,
        Some(2_500),
        Some(1_000_000),
    );
    let account = budget(
        BudgetScope::Account(fx.account),
        BudgetPeriod::Day,
        None,
        Some(500),
    );
    for stored in [&all, &project, &account] {
        let outcome = fx.store.insert(stored, 100).await.unwrap();
        assert!(matches!(outcome, BudgetInsert::Inserted(_)), "{outcome:?}");
    }

    assert_eq!(
        fx.store.get(all.record().id).await.unwrap(),
        Some(all.clone())
    );
    assert_eq!(
        fx.store.get(project.record().id).await.unwrap(),
        Some(project.clone())
    );
    assert_eq!(
        fx.store.get(account.record().id).await.unwrap(),
        Some(account.clone())
    );
    assert_eq!(
        fx.store
            .get(Id::from_uuid(Uuid::from_u128(9)))
            .await
            .unwrap(),
        None
    );
    let listed = fx.store.list().await.unwrap();
    let ids: Vec<_> = listed.iter().map(|stored| stored.record().id).collect();
    assert_eq!(
        ids,
        vec![all.record().id, project.record().id, account.record().id]
    );

    let changes: Vec<_> = fx
        .store
        .changes_since(0, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|change| change.entity == Entity::Budget)
        .map(|change| (change.entity_id, change.op))
        .collect();
    assert_eq!(
        changes,
        vec![
            (all.record().id.as_uuid(), ChangeOp::Insert),
            (project.record().id.as_uuid(), ChangeOp::Insert),
            (account.record().id.as_uuid(), ChangeOp::Insert),
        ]
    );
}

#[tokio::test]
async fn a_second_budget_of_the_same_scope_and_period_is_a_duplicate() {
    let fx = fixture().await;
    let kinds = [
        BudgetScope::All,
        BudgetScope::Project(fx.arc),
        BudgetScope::Account(fx.account),
    ];
    for scope in kinds {
        let first = budget(scope, BudgetPeriod::Day, Some(100), None);
        assert!(matches!(
            fx.store.insert(&first, 100).await.unwrap(),
            BudgetInsert::Inserted(_)
        ));
        let again = budget(scope, BudgetPeriod::Day, None, Some(5));
        assert!(matches!(
            fx.store.insert(&again, 100).await.unwrap(),
            BudgetInsert::Duplicate
        ));
        let other_period = budget(scope, BudgetPeriod::Month, Some(100), None);
        assert!(matches!(
            fx.store.insert(&other_period, 100).await.unwrap(),
            BudgetInsert::Inserted(_)
        ));
    }
    assert_eq!(fx.store.list().await.unwrap().len(), 6);
    let duplicates = fx
        .store
        .changes_since(0, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|change| change.entity == Entity::Budget)
        .count();
    assert_eq!(duplicates, 6, "a refused insert leaves no change behind");
}

#[tokio::test]
async fn the_cap_refuses_more_budgets_than_allowed() {
    let fx = fixture().await;
    let first = budget(BudgetScope::All, BudgetPeriod::Day, Some(100), None);
    let second = budget(BudgetScope::All, BudgetPeriod::Month, Some(100), None);
    let third = budget(
        BudgetScope::Project(fx.arc),
        BudgetPeriod::Day,
        Some(100),
        None,
    );
    assert!(matches!(
        fx.store.insert(&first, 2).await.unwrap(),
        BudgetInsert::Inserted(_)
    ));
    assert!(matches!(
        fx.store.insert(&second, 2).await.unwrap(),
        BudgetInsert::Inserted(_)
    ));
    assert!(matches!(
        fx.store.insert(&third, 2).await.unwrap(),
        BudgetInsert::TooMany
    ));
    assert_eq!(fx.store.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_stale_update_changes_nothing_and_a_fresh_one_bumps_the_version() {
    let fx = fixture().await;
    let stored = budget(BudgetScope::All, BudgetPeriod::Day, Some(1_000), Some(10));
    fx.store.insert(&stored, 100).await.unwrap();
    let id = stored.record().id;
    let next = stored
        .limits_changed(
            BudgetLimits::parse(Some(20.0), None).unwrap(),
            at(FROM + 10),
        )
        .unwrap();

    let stale = fx
        .store
        .update(&next, Version::from_stored(7))
        .await
        .unwrap();
    assert!(matches!(stale, BudgetWrite::Stale), "{stale:?}");
    assert_eq!(fx.store.get(id).await.unwrap(), Some(stored.clone()));

    let written = fx
        .store
        .update(&next, stored.record().version)
        .await
        .unwrap();
    assert!(matches!(written, BudgetWrite::Written(_)), "{written:?}");
    let reread = fx.store.get(id).await.unwrap().unwrap();
    assert_eq!(reread, next);
    assert_eq!(reread.record().version, Version::from_stored(2));
    assert_eq!(reread.record().limits.tokens(), None);

    let repeated = fx
        .store
        .update(&next, stored.record().version)
        .await
        .unwrap();
    assert!(
        matches!(repeated, BudgetWrite::Stale),
        "the old version is stale after the write"
    );

    let gone = budget(BudgetScope::All, BudgetPeriod::Month, Some(100), None);
    let missing = fx.store.update(&gone, Version::INITIAL).await.unwrap();
    assert!(matches!(missing, BudgetWrite::Missing), "{missing:?}");

    let changes: Vec<ChangeOp> = fx
        .store
        .changes_since(0, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|change| change.entity == Entity::Budget)
        .map(|change| change.op)
        .collect();
    assert_eq!(changes, vec![ChangeOp::Insert, ChangeOp::Update]);
}

#[tokio::test]
async fn a_stale_delete_changes_nothing_and_a_fresh_one_removes_the_budget() {
    let fx = fixture().await;
    let stored = budget(BudgetScope::All, BudgetPeriod::Day, Some(1_000), None);
    fx.store.insert(&stored, 100).await.unwrap();
    let id = stored.record().id;

    let stale = fx
        .store
        .delete(id, Version::from_stored(3), at(FROM + 1))
        .await
        .unwrap();
    assert!(matches!(stale, BudgetWrite::Stale), "{stale:?}");
    assert_eq!(fx.store.get(id).await.unwrap(), Some(stored.clone()));

    let deleted = fx
        .store
        .delete(id, stored.record().version, at(FROM + 2))
        .await
        .unwrap();
    assert!(matches!(deleted, BudgetWrite::Written(_)), "{deleted:?}");
    assert_eq!(fx.store.get(id).await.unwrap(), None);

    let again = fx
        .store
        .delete(id, stored.record().version, at(FROM + 3))
        .await
        .unwrap();
    assert!(matches!(again, BudgetWrite::Missing), "{again:?}");

    let changes: Vec<ChangeOp> = fx
        .store
        .changes_since(0, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|change| change.entity == Entity::Budget)
        .map(|change| change.op)
        .collect();
    assert_eq!(changes, vec![ChangeOp::Insert, ChangeOp::Delete]);
}

#[tokio::test]
async fn deleting_an_account_deletes_its_budgets() {
    let fx = fixture().await;
    let of_account = budget(
        BudgetScope::Account(fx.account),
        BudgetPeriod::Day,
        Some(100),
        None,
    );
    let of_other = budget(
        BudgetScope::Account(fx.other),
        BudgetPeriod::Day,
        Some(100),
        None,
    );
    let of_all = budget(BudgetScope::All, BudgetPeriod::Day, Some(100), None);
    for stored in [&of_account, &of_other, &of_all] {
        fx.store.insert(stored, 100).await.unwrap();
    }
    let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(&fx.raw)
        .await
        .unwrap();
    assert_eq!(foreign_keys, 1);

    nullradix_app::accounts::AccountRepository::delete(
        fx.store.as_ref(),
        fx.account,
        Version::INITIAL,
        at(FROM + 5),
    )
    .await
    .unwrap();

    assert_eq!(fx.store.get(of_account.record().id).await.unwrap(), None);
    assert!(fx.store.get(of_other.record().id).await.unwrap().is_some());
    assert!(fx.store.get(of_all.record().id).await.unwrap().is_some());
}

#[tokio::test]
async fn the_table_refuses_what_the_domain_would_not_build() {
    let fx = fixture().await;
    let insert =
        |project: Option<Uuid>, account: Option<Uuid>, cents: Option<i64>, tokens: Option<i64>| {
            let raw = fx.raw.clone();
            async move {
                sqlx::query(
                    "INSERT INTO budgets (id, project_id, account_id, period, limit_cents,
                                      limit_tokens, created_at, updated_at)
                 VALUES (?, ?, ?, 'day', ?, ?, 1, 1)",
                )
                .bind(Uuid::now_v7())
                .bind(project)
                .bind(account)
                .bind(cents)
                .bind(tokens)
                .execute(&raw)
                .await
            }
        };
    let project = Some(fx.arc.as_uuid());
    let account = Some(fx.account.as_uuid());
    assert!(
        insert(project, account, Some(100), None).await.is_err(),
        "two scopes"
    );
    assert!(insert(None, None, None, None).await.is_err(), "no limit");
    assert!(insert(None, None, Some(0), None).await.is_err(), "no cents");
    assert!(
        insert(None, None, Some(10_000_001), None).await.is_err(),
        "too many cents"
    );
    assert!(
        insert(None, None, None, Some(0)).await.is_err(),
        "no tokens"
    );
    assert!(insert(None, None, Some(1), None).await.is_ok());
}

#[tokio::test]
async fn deleting_a_project_deletes_its_budgets() {
    let fx = fixture().await;
    let of_project = budget(
        BudgetScope::Project(fx.arc),
        BudgetPeriod::Day,
        Some(100),
        None,
    );
    let of_other = budget(
        BudgetScope::Project(fx.ar),
        BudgetPeriod::Day,
        Some(100),
        None,
    );
    let of_all = budget(BudgetScope::All, BudgetPeriod::Day, Some(100), None);
    for stored in [&of_project, &of_other, &of_all] {
        fx.store.insert(stored, 100).await.unwrap();
    }

    nullradix_app::projects::ProjectRepository::delete(
        fx.store.as_ref(),
        fx.arc,
        Version::INITIAL,
        at(FROM + 5),
    )
    .await
    .unwrap();

    assert_eq!(
        BudgetRepository::get(fx.store.as_ref(), of_project.record().id)
            .await
            .unwrap(),
        None
    );
    assert!(
        BudgetRepository::get(fx.store.as_ref(), of_other.record().id)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        BudgetRepository::get(fx.store.as_ref(), of_all.record().id)
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn a_budget_of_a_project_or_account_that_is_gone_is_a_missing_target() {
    let fx = fixture().await;
    let gone_project = Id::from_uuid(Uuid::from_u128(7));
    let gone_account = Id::from_uuid(Uuid::from_u128(8));
    for scope in [
        BudgetScope::Project(gone_project),
        BudgetScope::Account(gone_account),
    ] {
        let outcome = fx
            .store
            .insert(&budget(scope, BudgetPeriod::Day, Some(100), None), 100)
            .await
            .unwrap();
        assert!(
            matches!(outcome, BudgetInsert::MissingTarget),
            "{outcome:?}"
        );
    }
    assert_eq!(fx.store.list().await.unwrap().len(), 0);
}
