#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read as one story"
)]

mod common;

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::projects::ProjectService;
use nullradix_app::tickets::{NewTicket, TicketPatch, TicketScope, TicketService, WriteOptions};
use nullradix_app::{ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{Actor, Board, Timestamp, Version};
use nullradix_store::Store;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

const MIGRATION: i64 = 20_261_207_000_000;

struct Fixture {
    tickets: TicketService,
    person: Actor,
    board: Board,
    raw: SqlitePool,
    _dir: nullradix_testkit::TestDir,
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .busy_timeout(Duration::from_mins(1)),
        )
        .await
        .unwrap();
    let signal = ChangeSignal::new();
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let projects = ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone());
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        common::runners(&store, &signal).await,
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let project = projects.create("ARC", "Arches").await.unwrap();
    let board = boards
        .create(project.id(), "Main", &person)
        .await
        .unwrap()
        .board;
    Fixture {
        tickets: TicketService::new(store.clone(), store, clock, ids, signal),
        person,
        board,
        raw,
        _dir: dir,
    }
}

const PERSON: WriteOptions = WriteOptions {
    by_person: true,
    force: false,
    allow_duplicate: false,
    from_agent: false,
};

impl Fixture {
    async fn create(&self, title: &str, status: Option<&str>) -> String {
        let input = NewTicket {
            title: title.to_owned(),
            acceptance: Some(String::from("It works")),
            status: status.map(str::to_owned),
            ..NewTicket::default()
        };
        self.tickets
            .create(
                self.board.project(),
                self.board.id(),
                &input,
                &self.person,
                PERSON,
            )
            .await
            .unwrap()
            .ticket
            .key()
            .to_string()
    }

    async fn move_to(&self, key: &str, status: &str) {
        self.tickets
            .move_to(
                key,
                Some(status),
                Some("It works"),
                &self.person,
                None,
                PERSON,
            )
            .await
            .unwrap();
        // The next write gets a later millisecond, so the stamps tell the writes apart.
        tokio::time::sleep(Duration::from_millis(3)).await;
    }

    /// Done time and last update of the ticket.
    async fn stamps(&self, key: &str) -> (Option<i64>, i64) {
        let number: i64 = key.rsplit('-').next().unwrap().parse().unwrap();
        let row = sqlx::query("SELECT done_at, updated_at FROM tickets WHERE number = ?")
            .bind(number)
            .fetch_one(&self.raw)
            .await
            .unwrap();
        (row.get(0), row.get(1))
    }

    async fn integrity(&self) {
        sqlx::query("INSERT INTO ticket_search (ticket_search) VALUES ('integrity-check')")
            .execute(&self.raw)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_ticket_created_as_done_is_done_at_its_creation() {
    let f = fixture().await;
    let done = f.create("Born done", Some("done")).await;
    let open = f.create("Still open", None).await;
    let (done_at, updated_at) = f.stamps(&done).await;
    assert_eq!(done_at, Some(updated_at));
    assert_eq!(f.stamps(&open).await.0, None);
}

#[tokio::test]
async fn entering_done_stamps_it_leaving_clears_it_and_entering_again_stamps_anew() {
    let f = fixture().await;
    let key = f.create("Walks the board", None).await;
    assert_eq!(f.stamps(&key).await.0, None);

    f.move_to(&key, "in-progress").await;
    assert_eq!(f.stamps(&key).await.0, None, "a move between open columns");

    f.move_to(&key, "done").await;
    let (first, updated) = f.stamps(&key).await;
    assert_eq!(first, Some(updated), "entering done takes the update time");

    f.move_to(&key, "blocked").await;
    assert_eq!(f.stamps(&key).await.0, None, "leaving done clears it");

    f.move_to(&key, "done").await;
    let (second, updated) = f.stamps(&key).await;
    assert_eq!(second, Some(updated));
    assert!(second > first, "a card that is done again is done now");

    f.move_to(&key, "not-needed").await;
    assert_eq!(f.stamps(&key).await.0, None, "not needed is not done");
    f.integrity().await;
}

#[tokio::test]
async fn a_change_that_keeps_the_status_keeps_the_done_time() {
    let f = fixture().await;
    let key = f.create("Stays done", None).await;
    f.move_to(&key, "done").await;
    let (done_at, updated_before) = f.stamps(&key).await;
    let patch = TicketPatch {
        title: Some(String::from("Stays done, renamed")),
        ..TicketPatch::default()
    };
    f.tickets
        .update(&key, &patch, &f.person, Version::INITIAL.next(), PERSON)
        .await
        .unwrap();
    let (after, updated_after) = f.stamps(&key).await;
    assert!(updated_after > updated_before, "the write was seen");
    assert_eq!(
        after, done_at,
        "the done time does not follow the update time"
    );
    f.integrity().await;
}

async fn pool() -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .in_memory(true)
        .foreign_keys(true);
    SqlitePoolOptions::new()
        .min_connections(1)
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await
        .unwrap()
}

fn before_migration() -> Migrator {
    let all = sqlx::migrate!("./migrations");
    let kept = all
        .migrations
        .iter()
        .filter(|migration| migration.version < MIGRATION)
        .cloned()
        .collect::<Vec<_>>();
    Migrator {
        migrations: Cow::Owned(kept),
        ..Migrator::DEFAULT
    }
}

async fn insert_ticket(pool: &SqlitePool, number: i64, status: &str, updated_at: i64) {
    sqlx::query(
        "INSERT INTO tickets (id, project_id, board_id, number, title, description, acceptance, \
         plan, handbook, diagram, status, priority, needs_planning, created_by, \
         created_at, updated_at) \
         SELECT ?, p.id, b.id, ?, 'Ticket', '', '', '', '', '', ?, 'normal', 0, a.id, 1, ? \
         FROM projects p, boards b, actors a WHERE a.id = ?",
    )
    .bind(vec![u8::try_from(number).unwrap(); 16])
    .bind(number)
    .bind(status)
    .bind(updated_at)
    .bind(vec![9_u8; 16])
    .execute(pool)
    .await
    .unwrap();
}

async fn status_activity(pool: &SqlitePool, number: i64, at: i64, from: Option<&str>, to: &str) {
    sqlx::query(
        "INSERT INTO activity (id, ticket_id, actor_id, at, field, from_value, to_value) \
         SELECT ?, t.id, a.id, ?, 'status', ?, ? FROM tickets t, actors a \
         WHERE t.number = ? AND a.id = ?",
    )
    .bind(vec![u8::try_from(at / 10).unwrap(); 16])
    .bind(at)
    .bind(from)
    .bind(to)
    .bind(number)
    .bind(vec![9_u8; 16])
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn the_migration_fills_done_tickets_from_their_newest_move_to_done() {
    let pool = pool().await;
    before_migration().run(&pool).await.unwrap();
    sqlx::query("INSERT INTO actors (id, kind, name, created_at) VALUES (?, 'human', 'anna', 1)")
        .bind(vec![9_u8; 16])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO projects (id, key, name, created_at, updated_at) \
         VALUES (?, 'ARC', 'Arches', 1, 1)",
    )
    .bind(vec![8_u8; 16])
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO boards (id, project_id, name, owner_id, created_at, updated_at) \
         VALUES (?, ?, 'Main', ?, 1, 1)",
    )
    .bind(vec![7_u8; 16])
    .bind(vec![8_u8; 16])
    .bind(vec![9_u8; 16])
    .execute(&pool)
    .await
    .unwrap();
    // 1 done twice, 2 done w/o activity, 3 not done any more, 4 newest move is not the last write
    insert_ticket(&pool, 1, "done", 900).await;
    status_activity(&pool, 1, 100, Some("planned"), "done").await;
    status_activity(&pool, 1, 200, Some("done"), "blocked").await;
    status_activity(&pool, 1, 300, Some("blocked"), "done").await;
    insert_ticket(&pool, 2, "done", 500).await;
    insert_ticket(&pool, 3, "planned", 600).await;
    status_activity(&pool, 3, 400, Some("planned"), "done").await;
    status_activity(&pool, 3, 450, Some("done"), "planned").await;
    insert_ticket(&pool, 4, "done", 800).await;
    status_activity(&pool, 4, 150, None, "done").await;

    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    let rows = sqlx::query("SELECT number, done_at FROM tickets ORDER BY number")
        .fetch_all(&pool)
        .await
        .unwrap();
    let filled: Vec<(i64, Option<i64>)> = rows.iter().map(|row| (row.get(0), row.get(1))).collect();
    assert_eq!(
        filled,
        [(1, Some(300)), (2, Some(500)), (3, None), (4, Some(150))]
    );
}

#[tokio::test]
async fn the_done_time_is_in_no_search_index() {
    let f = fixture().await;
    let columns: Vec<String> =
        sqlx::query("SELECT name FROM pragma_table_info('ticket_search') WHERE name LIKE '%done%'")
            .fetch_all(&f.raw)
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
    assert!(columns.is_empty(), "{columns:?}");
}

impl Fixture {
    async fn card(&self, key: &str) -> nullradix_app::tickets::CardView {
        let scope = TicketScope {
            project: None,
            board: Some(self.board.id()),
        };
        self.tickets
            .cards(scope)
            .await
            .unwrap()
            .into_iter()
            .find(|view| view.card.key.to_string() == key)
            .unwrap()
    }

    /// A worktree linked to the ticket, in the given state.
    async fn worktree(&self, key: &str, purpose: &str, desired: &str, actual: &str) {
        sqlx::query(
            "INSERT OR IGNORE INTO runners (id, name, os, created_at, updated_at) \
             VALUES (?, 'box', 'linux', 1, 1)",
        )
        .bind(vec![5_u8; 16])
        .execute(&self.raw)
        .await
        .unwrap();
        sqlx::query(
            "INSERT OR IGNORE INTO repositories (id, name, created_at, updated_at) \
             VALUES (?, 'repo', 1, 1)",
        )
        .bind(vec![6_u8; 16])
        .execute(&self.raw)
        .await
        .unwrap();
        let id = vec![4_u8; 16];
        sqlx::query(
            "INSERT INTO worktrees (id, repository_id, runner_id, branch, path, purpose, \
             desired_state, actual_state, created_at, updated_at) \
             VALUES (?, ?, ?, 'work/one', '/w/one', ?, ?, ?, 1, 1)",
        )
        .bind(&id)
        .bind(vec![6_u8; 16])
        .bind(vec![5_u8; 16])
        .bind(purpose)
        .bind(desired)
        .bind(actual)
        .execute(&self.raw)
        .await
        .unwrap();
        let number: i64 = key.rsplit('-').next().unwrap().parse().unwrap();
        sqlx::query(
            "INSERT INTO worktree_tickets (worktree_id, ticket_id, position, joined_at) \
             SELECT ?, id, 0, 1 FROM tickets WHERE number = ?",
        )
        .bind(&id)
        .bind(number)
        .execute(&self.raw)
        .await
        .unwrap();
    }

    async fn drop_worktree(&self) {
        sqlx::query("DELETE FROM worktrees")
            .execute(&self.raw)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_card_carries_its_done_time_its_spec_and_whether_a_work_worktree_awaits_the_merge() {
    let f = fixture().await;
    let key = f.create("Waits for the merge", None).await;
    let open = f.card(&key).await.card;
    assert_eq!(
        (open.done_at, open.spec.clone(), open.awaiting_merge),
        (None, None, false)
    );

    f.move_to(&key, "done").await;
    f.worktree(&key, "work", "present", "present").await;
    let done = f.card(&key).await.card;
    let (stamped, _) = f.stamps(&key).await;
    assert_eq!(done.done_at.map(Timestamp::as_millis), stamped);
    assert!(done.awaiting_merge, "done with a live work worktree");

    // a ticket that is open again no longer waits for a merge, whatever its worktree does
    f.move_to(&key, "in-progress").await;
    let reopened = f.card(&key).await.card;
    assert_eq!((reopened.done_at, reopened.awaiting_merge), (None, false));
    f.move_to(&key, "done").await;
    assert!(f.card(&key).await.card.awaiting_merge);

    for (purpose, desired, actual) in [
        ("research", "present", "present"),
        ("work", "absent", "removed"),
        ("work", "present", "removed"),
    ] {
        f.drop_worktree().await;
        f.worktree(&key, purpose, desired, actual).await;
        assert!(
            !f.card(&key).await.card.awaiting_merge,
            "{purpose} {desired} {actual}"
        );
    }
    f.drop_worktree().await;
    assert!(!f.card(&key).await.card.awaiting_merge, "no worktree");
}

#[tokio::test]
async fn a_card_names_the_spec_of_its_ticket() {
    let f = fixture().await;
    let input = NewTicket {
        title: String::from("Part of a spec"),
        spec: Some(String::from("search")),
        ..NewTicket::default()
    };
    let key = f
        .tickets
        .create(f.board.project(), f.board.id(), &input, &f.person, PERSON)
        .await
        .unwrap()
        .ticket
        .key()
        .to_string();
    assert_eq!(f.card(&key).await.card.spec.as_deref(), Some("search"));
}
