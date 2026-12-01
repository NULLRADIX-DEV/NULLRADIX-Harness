#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod common;

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::dependency_graph::{DependencyGraphService, GraphRequest};
use nullradix_app::known_values::KnownValueService;
use nullradix_app::projects::ProjectService;
use nullradix_app::runs::{RunFilter, RunLink, RunRepository};
use nullradix_app::tickets::{
    NewTicket, TicketFilter, TicketPatch, TicketScope, TicketService, WriteOptions,
};
use nullradix_app::{ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{Actor, Id};
use nullradix_store::Store;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, Row, SqliteConnection};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

/// Every statement sqlx runs, as its query log reports it.
#[derive(Clone, Default)]
struct Statements(Arc<Mutex<Vec<String>>>);

impl Statements {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// The process-wide recorder; sqlx logs from its own threads, out of reach of a local subscriber.
fn recorder() -> &'static Statements {
    static RECORDER: OnceLock<Statements> = OnceLock::new();
    RECORDER.get_or_init(|| {
        let statements = Statements::default();
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(statements.clone()),
        )
        .unwrap();
        statements
    })
}

/// Tests recording take turns; tests in one process would see each other's statements otherwise.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Default)]
struct Fields {
    summary: String,
    statement: String,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "summary" => value.clone_into(&mut self.summary),
            "db.statement" => value.clone_into(&mut self.statement),
            _ => {}
        }
    }

    fn record_debug(&mut self, _field: &Field, _value: &dyn std::fmt::Debug) {}
}

impl<S: Subscriber> Layer<S> for Statements {
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        if event.metadata().target() != "sqlx::query" {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        // the log leaves the statement out when its summary already is the whole of it
        let sql = if fields.statement.trim().is_empty() {
            fields.summary
        } else {
            fields.statement.trim().to_owned()
        };
        self.0.lock().unwrap().push(sql);
    }
}

const PERSON: WriteOptions = WriteOptions {
    by_person: true,
    force: false,
    allow_duplicate: false,
    from_agent: false,
};

fn titled(title: &str, depends_on: &[&str], labels: &[&str]) -> NewTicket {
    NewTicket {
        title: title.to_owned(),
        depends_on: depends_on.iter().map(|key| (*key).to_owned()).collect(),
        labels: labels.iter().map(|label| (*label).to_owned()).collect(),
        steps: vec![String::from("Do it")],
        ..NewTicket::default()
    }
}

/// Tables of the schema by the names a statement gives them, so a plan line can be traced back.
fn aliases(sql: &str, tables: &BTreeSet<String>) -> HashMap<String, String> {
    let words: Vec<String> = sql
        .split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect();
    let mut found = HashMap::new();
    for (at, word) in words.iter().enumerate() {
        let keyword = word.to_ascii_uppercase();
        if !matches!(keyword.as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO") {
            continue;
        }
        let Some(table) = words.get(at + 1).filter(|name| tables.contains(*name)) else {
            continue;
        };
        found.insert(table.clone(), table.clone());
        let mut next = at + 2;
        if words
            .get(next)
            .is_some_and(|word| word.eq_ignore_ascii_case("AS"))
        {
            next += 1;
        }
        if let Some(alias) = words.get(next).filter(|word| {
            word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !matches!(
                    word.to_ascii_uppercase().as_str(),
                    "ON" | "WHERE"
                        | "JOIN"
                        | "LEFT"
                        | "INNER"
                        | "SET"
                        | "ORDER"
                        | "GROUP"
                        | "LIMIT"
                        | "VALUES"
                        | "SELECT"
                        | "UNION"
                )
        }) {
            found.insert(alias.clone(), table.clone());
        }
    }
    found
}

/// Plan lines that read a whole table of the schema, also to build an automatic index.
async fn scans(
    connection: &mut SqliteConnection,
    sql: &str,
    tables: &BTreeSet<String>,
) -> Vec<String> {
    let names = aliases(sql, tables);
    let plan = sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
        .fetch_all(connection)
        .await
        .unwrap_or_else(|error| panic!("cannot explain {sql}: {error}"));
    plan.iter()
        .map(|row| row.get::<String, _>("detail"))
        .filter(|detail| {
            // an automatic index is built from the whole table at every run of the statement
            detail.contains("AUTOMATIC")
                || detail
                    .strip_prefix("SCAN ")
                    .and_then(|rest| rest.split_whitespace().next())
                    .is_some_and(|name| names.contains_key(name))
        })
        .collect()
}

/// A file database with two projects, two boards each, and a dependency across projects.
struct Board {
    path: std::path::PathBuf,
    store: Arc<Store>,
    tickets: TicketService,
    person: Actor,
    main: nullradix_domain::Board,
}

async fn board(dir: &std::path::Path) -> Board {
    let path = dir.join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let signal = ChangeSignal::new();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let tickets = TicketService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        common::runners(&store, &signal).await,
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let projects = ProjectService::new(store.clone(), clock, ids, signal);
    let mut placed = Vec::new();
    for key in ["ARC", "WEB"] {
        let project = projects.create(key, key).await.unwrap();
        for name in ["Main", "Side"] {
            let created = boards.create(project.id(), name, &person).await.unwrap();
            placed.push(created.board);
        }
    }
    let (main, other) = (placed[0].clone(), placed[3].clone());
    for (at, input) in [
        (&main, titled("Base", &[], &["ui"])),
        (&other, titled("Elsewhere", &["ARC-1"], &[])),
    ] {
        tickets
            .create(at.project(), at.id(), &input, &person, PERSON)
            .await
            .unwrap();
    }
    Board {
        path,
        store,
        tickets,
        person,
        main,
    }
}

/// Ticket reads and writes, dependencies, graphs, run lists and known values.
async fn use_the_board(board: &Board) {
    let Board {
        store,
        tickets,
        person,
        main,
        ..
    } = board;
    let top = titled("Top", &["ARC-1", "WEB-1"], &["api"]);
    tickets
        .create(main.project(), main.id(), &top, person, PERSON)
        .await
        .unwrap();
    let detail = tickets.get("ARC-2").await.unwrap();
    let scope = TicketScope {
        project: None,
        board: Some(main.id()),
    };
    tickets.cards(scope).await.unwrap();
    tickets
        .list(&TicketFilter {
            scope,
            ..TicketFilter::default()
        })
        .await
        .unwrap();
    let moved = tickets
        .move_to("ARC-1", Some("in-progress"), None, person, None, PERSON)
        .await
        .unwrap();
    let saved = TicketPatch {
        description: Some(String::from("Changed.")),
        status: Some(String::from("planned")),
        ..TicketPatch::default()
    };
    let version = moved.ticket.record().version;
    tickets
        .update("ARC-1", &saved, person, version, PERSON)
        .await
        .unwrap();
    let rewired = TicketPatch {
        depends_on: Some(vec![String::from("WEB-1")]),
        ..TicketPatch::default()
    };
    let version = detail.view.ticket.record().version;
    tickets
        .update("ARC-2", &rewired, person, version, PERSON)
        .await
        .unwrap();
    let project = TicketScope {
        project: Some(main.project()),
        board: None,
    };
    tickets
        .list(&TicketFilter {
            scope: project,
            ..TicketFilter::default()
        })
        .await
        .unwrap();
    let graphs = DependencyGraphService::new(store.clone());
    for request in [
        GraphRequest {
            board: Some(main.id()),
            ..GraphRequest::default()
        },
        GraphRequest {
            spec: Some(String::from("001-login")),
            ..GraphRequest::default()
        },
        GraphRequest {
            ticket: Some(String::from("ARC-2")),
            ..GraphRequest::default()
        },
    ] {
        graphs.graph(main.project(), request).await.unwrap();
    }
    let link = RunLink {
        claude_session: String::from("session-1"),
        run: Some(Id::from_uuid(uuid::Uuid::nil())),
    };
    for filter in [
        RunFilter {
            subject_key: Some(String::from("ARC-2")),
            ..RunFilter::default()
        },
        RunFilter {
            link: Some(link),
            ..RunFilter::default()
        },
    ] {
        RunRepository::find(store.as_ref(), &filter, 50)
            .await
            .unwrap();
    }
    let values = KnownValueService::new(store.clone(), store.clone(), store.clone(), store.clone());
    values.board(main.project(), main.id()).await.unwrap();
    values.project(main.project()).await.unwrap();
}

/// Plan lines of the recorded statements that read a whole table, each with its statement.
async fn table_scans(path: &std::path::Path, seen: &BTreeSet<String>) -> Vec<String> {
    let mut connection = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    let tables: BTreeSet<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )
    .fetch_all(&mut connection)
    .await
    .unwrap()
    .into_iter()
    .collect();
    let mut found = Vec::new();
    for sql in seen {
        let word = sql
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if !matches!(
            word.as_str(),
            "SELECT" | "WITH" | "UPDATE" | "DELETE" | "INSERT"
        ) {
            continue;
        }
        for line in scans(&mut connection, sql, &tables).await {
            found.push(format!("{line}\n    in {sql}"));
        }
    }
    connection.close().await.unwrap();
    found
}

#[tokio::test]
async fn board_reads_and_writes_find_their_rows_through_indexes() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let statements = recorder();
    statements.take();
    use_the_board(&board).await;
    let seen: BTreeSet<String> = statements.take().into_iter().collect();
    board.store.close().await;

    let found = table_scans(&board.path, &seen).await;
    assert!(found.is_empty(), "table scans:\n{}", found.join("\n"));
    // the steps above must have read the dependency index, or the check proves little
    assert!(
        seen.iter().any(|sql| sql.contains("WITH RECURSIVE")),
        "the dependency index was not read: {seen:#?}"
    );
}

#[tokio::test]
async fn the_newest_keys_of_every_project_are_read_without_sorting_the_whole_table() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let statements = recorder();
    statements.take();
    KnownValueService::new(
        board.store.clone(),
        board.store.clone(),
        board.store.clone(),
        board.store.clone(),
    )
    .keys()
    .await
    .unwrap();
    let seen = statements.take();
    board.store.close().await;

    let mut connection = SqliteConnectOptions::new()
        .filename(&board.path)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    let reads: Vec<&String> = seen.iter().filter(|sql| sql.contains("LIMIT")).collect();
    assert_eq!(reads.len(), 2, "{seen:#?}");
    for sql in reads {
        let plan: Vec<String> =
            sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
                .fetch_all(&mut connection)
                .await
                .unwrap()
                .iter()
                .map(|row| row.get::<String, _>("detail"))
                .collect();
        // the row id order is the newest first; the limit stops the walk without a sort
        assert!(
            plan.iter().all(|line| !line.contains("TEMP B-TREE")),
            "{sql}: {plan:?}"
        );
        assert!(
            plan.iter()
                .any(|line| line.contains("SEARCH p USING INDEX")),
            "{sql}: {plan:?}"
        );
    }
    connection.close().await.unwrap();
}

#[tokio::test]
async fn creating_a_ticket_seeks_open_titles_by_board_and_folded_title() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let statements = recorder();
    statements.take();
    board
        .tickets
        .create(
            board.main.project(),
            board.main.id(),
            &titled("Fresh title", &[], &[]),
            &board.person,
            PERSON,
        )
        .await
        .unwrap();
    let seen = statements.take();
    let sql = seen
        .iter()
        .find(|sql| sql.contains("status NOT IN ('done', 'not-needed')"))
        .unwrap_or_else(|| panic!("the open title lookup was not seen: {seen:#?}"));
    let mut connection = SqliteConnectOptions::new()
        .filename(&board.path)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    let plan = sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
        .fetch_all(&mut connection)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("detail"))
        .collect::<Vec<_>>();
    assert!(
        plan.iter()
            .any(|line| line.contains("ix_tickets_open_title (board_id=? AND title_folded=?)")),
        "{sql}: {plan:?}"
    );
    connection.close().await.unwrap();
    board.store.close().await;
}

#[tokio::test]
async fn opening_the_store_finds_unfolded_titles_without_a_table_scan() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    board.store.close().await;
    let statements = recorder();
    statements.take();
    Store::open(&board.path).await.unwrap().close().await;
    let seen: BTreeSet<String> = statements
        .take()
        .into_iter()
        .filter(|sql| sql.contains("title_folded IS NULL"))
        .collect();
    assert!(!seen.is_empty(), "the unfolded title check was not seen");
    let found = table_scans(&board.path, &seen).await;
    assert!(found.is_empty(), "table scans:\n{}", found.join("\n"));
}

#[tokio::test]
async fn the_labels_of_every_board_are_read_from_the_label_index_alone() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let statements = recorder();
    statements.take();
    KnownValueService::new(
        board.store.clone(),
        board.store.clone(),
        board.store.clone(),
        board.store.clone(),
    )
    .ticket_labels()
    .await
    .unwrap();
    let seen = statements.take();
    board.store.close().await;

    let mut connection = SqliteConnectOptions::new()
        .filename(&board.path)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    let sql = seen
        .iter()
        .find(|sql| sql.contains("FROM ticket_labels"))
        .unwrap_or_else(|| panic!("the label read was not seen: {seen:#?}"));
    let plan: Vec<String> = sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
        .fetch_all(&mut connection)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("detail"))
        .collect();
    connection.close().await.unwrap();
    // every label has to be read; the covering index keeps the ticket rows out of it
    assert_eq!(
        plan,
        vec![String::from(
            "SCAN ticket_labels USING COVERING INDEX ix_ticket_labels_label"
        )],
        "{sql}"
    );
}
