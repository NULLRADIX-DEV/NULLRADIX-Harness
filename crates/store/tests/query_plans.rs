#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod common;

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use nullradix_app::boards::{BoardRepository, BoardService, local_person};
use nullradix_app::budgets::BudgetSpend;
use nullradix_app::code_map::CodeIndexRepository;
use nullradix_app::code_query::CodeViewRepository;
use nullradix_app::comments::Author;
use nullradix_app::costs::{CostsQuery, CostsRepository};
use nullradix_app::customizations::CustomizationRepository;
use nullradix_app::dependency_graph::{DependencyGraphService, GraphRequest};
use nullradix_app::favorites::{FavoriteRepository, FavoriteService};
use nullradix_app::hooks::HookService;
use nullradix_app::known_values::KnownValueService;
use nullradix_app::notes::{NewNote, NoteRepository, NoteService};
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::{NewQuestion, QuestionRepository, QuestionService};
use nullradix_app::runs::{RunFilter, RunLink, RunRepository};
use nullradix_app::sessions::{SessionRepository, SessionScope, SessionService};
use nullradix_app::snippets::SnippetRepository;
use nullradix_app::themes::ThemeRepository;
use nullradix_app::tickets::{
    NewTicket, TicketFilter, TicketPatch, TicketScope, TicketService, WriteOptions,
};
use nullradix_app::{ChangeSignal, Clock, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Actor, BudgetScope, CodeIndex, CodeIndexId, ExtensionPoint, HookDetails, HookEvent, HookKind,
    Id, NoteState, OptionDraft, OverlayName, Repository, SessionRef, SnippetId, ThemeId, TicketKey,
    Timestamp, Version,
};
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
    explain(connection, sql)
        .await
        .into_iter()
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
        let plan = explain(&mut connection, sql).await;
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
    let plan = explain(&mut connection, sql).await;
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
    let plan = explain(&mut connection, sql).await;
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

/// Plan lines of `sql` on `connection`.
async fn explain(connection: &mut SqliteConnection, sql: &str) -> Vec<String> {
    sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
        .fetch_all(connection)
        .await
        .unwrap_or_else(|error| panic!("cannot explain {sql}: {error}"))
        .iter()
        .map(|row| row.get::<String, _>("detail"))
        .collect()
}

/// No statement scans a table and each one holding a `reads` text searches an index.
async fn assert_indexed(path: &std::path::Path, seen: Vec<String>, reads: &[&str]) {
    let seen: BTreeSet<String> = seen.into_iter().collect();
    let found = table_scans(path, &seen).await;
    assert!(found.is_empty(), "table scans:\n{}", found.join("\n"));
    let mut connection = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    for read in reads {
        let statements: Vec<&String> = seen.iter().filter(|sql| sql.contains(read)).collect();
        assert!(!statements.is_empty(), "nothing ran {read}: {seen:#?}");
        for sql in statements {
            let plan = explain(&mut connection, sql).await;
            assert!(
                plan.iter()
                    .any(|line| line.starts_with("SEARCH") && line.contains(" USING ")),
                "{sql}: {plan:?}"
            );
        }
    }
    connection.close().await.unwrap();
}

#[tokio::test]
async fn questions_are_read_by_project_and_by_id_through_indexes() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let questions = QuestionService::new(
        board.store.clone(),
        board.store.clone(),
        board.store.clone(),
        board.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    let asked = NewQuestion {
        title: String::from("Which store?"),
        tags: vec![String::from("storage")],
        tickets: vec![String::from("ARC-1")],
        options: vec![OptionDraft {
            title: String::from("Files"),
            text: String::from("Plain files"),
            ..OptionDraft::default()
        }],
        ..NewQuestion::default()
    };
    let person = Author {
        by_person: true,
        name: None,
        session: None,
    };
    let key = questions
        .create(board.main.project(), &asked, person, false, &board.person)
        .await
        .unwrap()
        .view
        .row
        .question
        .key()
        .clone();
    let statements = recorder();
    statements.take();
    let store = board.store.as_ref();
    QuestionRepository::list(store, board.main.project())
        .await
        .unwrap();
    QuestionRepository::get(store, &key).await.unwrap().unwrap();
    let seen = statements.take();
    board.store.close().await;

    assert_indexed(
        &board.path,
        seen.clone(),
        &[
            "FROM questions WHERE project_id = ?",
            "FROM questions WHERE id = ?",
            "FROM questions q",
            "FROM question_tags g",
            "FROM question_tickets l",
            "FROM question_dependencies d",
            "FROM question_research r",
            "FROM question_options o",
        ],
    )
    .await;
    let mut connection = SqliteConnectOptions::new()
        .filename(&board.path)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    let sql = seen
        .iter()
        .find(|sql| sql.contains("FROM question_dependencies d"))
        .unwrap();
    let plan = explain(&mut connection, sql).await.join("\n");
    connection.close().await.unwrap();
    // each branch searches its partial index
    for index in [
        "ux_question_dependencies_question",
        "ux_question_dependencies_ticket",
    ] {
        assert!(
            plan.contains(&format!("SEARCH d USING INDEX {index}")),
            "{plan}"
        );
    }
}

#[tokio::test]
async fn deleting_a_ticket_reads_the_questions_naming_it_in_one_query_through_indexes() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let questions = QuestionService::new(
        board.store.clone(),
        board.store.clone(),
        board.store.clone(),
        board.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    board
        .tickets
        .create(
            board.main.project(),
            board.main.id(),
            &titled("Gone", &[], &[]),
            &board.person,
            PERSON,
        )
        .await
        .unwrap();
    let person = Author {
        by_person: true,
        name: None,
        session: None,
    };
    let named = [String::from("ARC-2")];
    for (title, tickets, depends_on) in [
        ("One", named.to_vec(), Vec::new()),
        ("Two", named.to_vec(), Vec::new()),
        ("Three", Vec::new(), named.to_vec()),
    ] {
        let asked = NewQuestion {
            title: title.to_owned(),
            tickets,
            depends_on,
            ..NewQuestion::default()
        };
        questions
            .create(board.main.project(), &asked, person, false, &board.person)
            .await
            .unwrap();
    }
    let statements = recorder();
    statements.take();
    board
        .tickets
        .delete("ARC-2", &board.person, None, false)
        .await
        .unwrap();
    let seen = statements.take();
    board.store.close().await;

    assert_indexed(
        &board.path,
        seen.clone(),
        &["FROM question_tickets l", "FROM question_dependencies d"],
    )
    .await;
    let reads = seen
        .iter()
        .filter(|sql| sql.contains("JOIN actors o ON o.id = q.origin_actor_id"))
        .count();
    assert_eq!(reads, 1, "{seen:#?}");
}

/// A repository bound board with two sessions, one linked to `ARC-1` and running a subagent.
struct Sessions {
    repository: Id<nullradix_domain::Repository>,
    ticket: Id<nullradix_domain::Ticket>,
}

async fn seed_sessions(board: &Board) -> Sessions {
    let store = board.store.clone();
    let signal = ChangeSignal::new();
    let runners = common::runners(&store, &signal).await;
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        runners.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let bound = boards
        .set_repository(
            board.main.project(),
            board.main.id(),
            runners.local().id(),
            "/work/arches",
            Version::INITIAL,
        )
        .await
        .unwrap();
    let repository = bound.board.repository().unwrap();
    let sessions = Arc::new(SessionService::new(
        store.clone(),
        runners.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    let hooks = HookService::new(store.clone(), clock.clone()).with_sessions(sessions.clone());
    let at = clock.now().as_millis();
    let named = HookDetails {
        ticket: Some(String::from("ARC-1")),
        ..HookDetails::default()
    };
    let agent = HookDetails {
        agent_id: Some(String::from("a1")),
        agent_type: Some(String::from("Explore")),
        ..HookDetails::default()
    };
    let events = [
        (HookKind::SessionStart, "s1", named),
        (HookKind::SubagentStart, "s1", agent),
        (HookKind::SessionStart, "s2", HookDetails::default()),
    ];
    for (serial, (kind, session, details)) in (1_u64..).zip(events) {
        let event = HookEvent::new(
            Id::from_uuid(uuid::Uuid::from_u128(u128::from(serial))),
            kind,
            SessionRef::parse(session).unwrap(),
            "/work/arches/web",
            Timestamp::from_millis(at + i64::try_from(serial).unwrap()),
            details,
        )
        .unwrap();
        hooks.receive(&event).await.unwrap();
        sessions.settled().await;
    }
    FavoriteService::new(store.clone(), runners, clock, ids, signal)
        .mark("s1", Some("keep"))
        .await
        .unwrap();
    let ticket = SessionRepository::ticket_id(store.as_ref(), &TicketKey::parse("ARC-1").unwrap())
        .await
        .unwrap()
        .unwrap();
    Sessions { repository, ticket }
}

#[tokio::test]
async fn sessions_are_read_by_repository_ticket_and_id_through_indexes() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let Sessions { repository, ticket } = seed_sessions(&board).await;
    let statements = recorder();
    statements.take();
    let store = board.store.as_ref();
    for scope in [
        SessionScope {
            repository: Some(repository),
            ticket: None,
        },
        SessionScope {
            repository: None,
            ticket: Some(ticket),
        },
        SessionScope {
            repository: Some(repository),
            ticket: Some(ticket),
        },
    ] {
        let found = SessionRepository::list(store, scope).await.unwrap();
        assert!(!found.is_empty(), "{scope:?}");
    }
    SessionRepository::get(store, &SessionRef::parse("s1").unwrap())
        .await
        .unwrap()
        .unwrap();
    let seen = statements.take();
    board.store.close().await;

    assert_indexed(
        &board.path,
        seen,
        &[
            "FROM claude_sessions WHERE repository_id = ?",
            "FROM ticket_sessions WHERE ticket_id = ?",
            "WHERE ts.ticket_id = ? AND s.repository_id = ?",
            "FROM claude_sessions s",
            "FROM session_subagents a",
            "WHERE ts.session_id IN",
        ],
    )
    .await;
}

/// The plans of the recorded statements holding every one of `parts`; at least one must exist.
async fn plans_of(
    path: &std::path::Path,
    seen: &[String],
    parts: &[&str],
) -> Vec<(String, String)> {
    let mut connection = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    let mut plans = Vec::new();
    for sql in seen
        .iter()
        .filter(|sql| parts.iter().all(|part| sql.contains(part)))
    {
        plans.push((sql.clone(), explain(&mut connection, sql).await.join("\n")));
    }
    connection.close().await.unwrap();
    assert!(!plans.is_empty(), "nothing ran {parts:?}: {seen:#?}");
    plans
}

#[tokio::test]
async fn every_session_and_favorite_is_read_in_index_order_without_a_sort() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    seed_sessions(&board).await;
    let statements = recorder();
    let store = board.store.as_ref();
    statements.take();
    SessionRepository::list(store, SessionScope::default())
        .await
        .unwrap();
    let sessions = statements.take();
    FavoriteRepository::list(store, None).await.unwrap();
    let favorites = statements.take();
    board.store.close().await;

    let path = &board.path;
    for (sql, plan) in plans_of(path, &sessions, &["FROM claude_sessions s", "ORDER BY"]).await {
        assert!(
            plan.contains("SCAN s USING INDEX ix_claude_sessions_activity"),
            "{sql}: {plan}"
        );
        assert!(!plan.contains("TEMP B-TREE"), "{sql}: {plan}");
    }
    let tables = [
        (&sessions, "FROM session_subagents a"),
        (&favorites, "FROM favorite_resumes r"),
    ];
    for (seen, from) in tables {
        for (sql, plan) in plans_of(path, seen, &[from, "ORDER BY"]).await {
            assert!(!plan.contains("TEMP B-TREE"), "{sql}: {plan}");
        }
    }
    for (sql, plan) in plans_of(path, &favorites, &["FROM favorites", "ORDER BY marked_at"]).await {
        assert!(
            plan.contains("SCAN favorites USING INDEX ix_favorites_marked"),
            "{sql}: {plan}"
        );
    }
}

#[tokio::test]
async fn favorites_are_read_by_repository_and_id_through_indexes() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let Sessions { repository, .. } = seed_sessions(&board).await;
    let statements = recorder();
    statements.take();
    let store = board.store.as_ref();
    let listed = FavoriteRepository::list(store, Some(repository))
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    FavoriteRepository::get(store, &SessionRef::parse("s1").unwrap())
        .await
        .unwrap()
        .unwrap();
    let seen = statements.take();
    board.store.close().await;

    assert_indexed(
        &board.path,
        seen,
        &[
            "FROM favorites WHERE repository_id = ?",
            "WHERE session_id IN (SELECT value FROM json_each(?1))",
            "FROM favorite_resumes r",
            "FROM claude_sessions s",
        ],
    )
    .await;
}

#[tokio::test]
async fn notes_are_read_by_board_and_number_through_indexes() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let store = board.store.clone();
    let tickets = Arc::new(TicketService::new(
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    ));
    let notes = NoteService::new(
        store.clone(),
        tickets,
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    let jotted = NewNote {
        title: String::from("Idea"),
        labels: vec![String::from("ui")],
        ..NewNote::default()
    };
    let person = Author {
        by_person: true,
        name: None,
        session: None,
    };
    notes
        .add(
            board.main.project(),
            board.main.id(),
            &jotted,
            person,
            &board.person,
        )
        .await
        .unwrap();
    let statements = recorder();
    statements.take();
    let listed = NoteRepository::list(
        store.as_ref(),
        board.main.project(),
        board.main.id(),
        &NoteState::ALL,
        None,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(listed.len(), 1);
    NoteRepository::get(store.as_ref(), listed[0].note.number)
        .await
        .unwrap()
        .unwrap();
    let seen = statements.take();
    store.close().await;

    assert_indexed(
        &board.path,
        seen,
        &[
            "FROM notes WHERE board_id = ?",
            "FROM notes n",
            "FROM note_labels l",
            "FROM note_sightings s",
        ],
    )
    .await;
}

#[tokio::test]
async fn single_rows_and_one_projects_boards_are_read_through_indexes() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let store = board.store.clone();
    let statements = recorder();
    statements.take();
    let by_project = BoardRepository::list(store.as_ref(), Some(board.main.project()))
        .await
        .unwrap();
    assert_eq!(by_project.len(), 2);
    let mut write = SnippetRepository::begin(store.as_ref()).await.unwrap();
    write
        .snippet(&SnippetId::parse("night").unwrap())
        .await
        .unwrap();
    drop(write);
    CustomizationRepository::get(
        store.as_ref(),
        ExtensionPoint::Skill,
        &OverlayName::parse("review").unwrap(),
    )
    .await
    .unwrap();
    ThemeRepository::get(store.as_ref(), &ThemeId::parse("night-blue").unwrap())
        .await
        .unwrap();
    let seen = statements.take();
    store.close().await;

    assert_indexed(
        &board.path,
        seen,
        &[
            "WHERE b.project_id = ?",
            "FROM css_snippets",
            "FROM customization_overlays",
            "FROM installed_themes",
        ],
    )
    .await;
}

#[tokio::test]
async fn the_spend_of_each_scope_is_read_through_its_run_index() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let board = board(dir.path()).await;
    let store = board.store.clone();
    let (from, until) = (Timestamp::from_millis(0), Timestamp::from_millis(1_000));
    let statements = recorder();
    statements.take();
    store
        .spend(BudgetScope::All, None, from, until)
        .await
        .unwrap();
    store
        .spend(
            BudgetScope::Account(Id::from_uuid(uuid::Uuid::from_u128(1))),
            None,
            from,
            until,
        )
        .await
        .unwrap();
    store
        .spend(
            BudgetScope::Project(board.main.project()),
            Some("ARC"),
            from,
            until,
        )
        .await
        .unwrap();
    let seen = statements.take();
    store.close().await;

    let reads = [
        (
            "WHERE created_at >= ? AND created_at < ?",
            "ix_runs_created_at",
        ),
        (
            "WHERE account_id = ? AND created_at >= ? AND created_at < ?",
            "ix_runs_account_created",
        ),
        (
            "WHERE subject_key >= ? AND subject_key < ?",
            "ix_runs_subject",
        ),
    ];
    let needles: Vec<&str> = reads.iter().map(|(needle, _)| *needle).collect();
    assert_indexed(&board.path, seen.clone(), &needles).await;
    let mut connection = SqliteConnectOptions::new()
        .filename(&board.path)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    for (needle, index) in reads {
        let sql = seen.iter().find(|sql| sql.contains(needle)).unwrap();
        let plan = explain(&mut connection, sql).await.join(
            "
",
        );
        assert!(plan.contains(&format!("INDEX {index} ")), "{plan}");
    }
    connection.close().await.unwrap();
}

/// A map of 40 folders with 6 files each, and exact calls from every file into other folders.
async fn seed_code_map(path: &std::path::Path, store: &Store) -> CodeIndexId {
    let repository: Id<Repository> = Id::from_uuid(uuid::Uuid::from_u128(1));
    let mut connection = SqliteConnectOptions::new()
        .filename(path)
        .connect()
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO repositories (id, name, created_at, updated_at) VALUES (?, 'arches', 1, 1)",
    )
    .bind(repository.as_uuid())
    .execute(&mut connection)
    .await
    .unwrap();
    let new = CodeIndex::initial(repository, "/work/arches", Timestamp::from_millis(1)).unwrap();
    let index = CodeIndexRepository::ensure(store, &new).await.unwrap().id();
    let id = index.value();
    let seeds = [
        format!(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 239)
             INSERT INTO code_files (index_id, path, language, hash, size)
             SELECT {id}, 'src/m' || (i / 6) || '/f' || i || '.rs', 'rust', printf('%064d', i), 10
             FROM n"
        ),
        format!(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 959)
             INSERT INTO code_symbols (file_id, kind, name, qualified_name, start_line, end_line)
             SELECT (SELECT min(id) FROM code_files WHERE index_id = {id}) + i / 4, 'function',
                    'f' || i, 'q::f' || i, 1, 3
             FROM n"
        ),
        format!(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1199)
             INSERT INTO code_edges (index_id, from_symbol, to_symbol, target_name, kind, line,
                                     resolution, match_mode)
             SELECT {id}, 1 + (i / 5) * 4 + i % 4, 1 + ((i * 7 + 13) % 240) * 4 + i % 3,
                    't', 'calls', 1, 'exact', 0
             FROM n"
        ),
    ];
    for seed in seeds {
        sqlx::query(sqlx::AssertSqlSafe(seed))
            .execute(&mut connection)
            .await
            .unwrap();
    }
    connection.close().await.unwrap();
    index
}

#[tokio::test]
async fn the_folder_graph_is_read_through_the_indexes_of_the_map() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nullradix.db");
    let store = Store::open(&path).await.unwrap();
    let index = seed_code_map(&path, &store).await;
    let statements = recorder();
    statements.take();
    let read = store.folder_read(index, 2000, 16).await.unwrap();
    assert_eq!((read.counts.len(), read.total), (40, 40));
    assert!(read.links.links.iter().any(|link| link.from != link.to));
    let seen = statements.take();
    store.close().await;

    let files = "SEARCH f USING COVERING INDEX sqlite_autoindex_code_files_1 (index_id=?)";
    for (sql, plan) in plans_of(&path, &seen, &["FROM code_files f", "json_each(?2)"]).await {
        // no table is read whole; the map is entered by its index and each edge by its symbol
        assert!(plan.contains(files), "{sql}: {plan}");
        assert!(
            plan.contains("ix_code_symbols_file (file_id=?)"),
            "{sql}: {plan}"
        );
        assert!(
            plan.contains("SEARCH e USING INDEX ix_code_edges_from (from_symbol=?)"),
            "{sql}: {plan}"
        );
        assert!(
            plan.contains("SEARCH ts USING INTEGER PRIMARY KEY"),
            "{sql}: {plan}"
        );
        for table in ["code_files", "code_symbols", "code_edges"] {
            assert!(!plan.contains(&format!("SCAN {table}")), "{sql}: {plan}");
        }
        // the folder of a file is worked out once; the one index built is on that list
        let built: Vec<&str> = plan
            .lines()
            .filter(|line| line.contains("AUTOMATIC"))
            .collect();
        assert_eq!(
            built,
            ["SEARCH dst USING AUTOMATIC COVERING INDEX (file_id=?)"],
            "{sql}: {plan}"
        );
    }
    for (sql, plan) in plans_of(&path, &seen, &["FROM code_files f WHERE f.index_id = ?1"]).await {
        assert!(plan.contains(files), "{sql}: {plan}");
        assert!(!plan.contains("SCAN f"), "{sql}: {plan}");
    }
}

#[tokio::test]
async fn the_costs_are_read_by_creation_time_or_by_ticket_through_an_index() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nullradix.db");
    let store = Store::open(&path).await.unwrap();
    let statements = recorder();
    let range = CostsQuery {
        from: Timestamp::from_millis(0),
        until: Timestamp::from_millis(1),
        account: None,
        project: None,
        ticket: None,
        limit: 10,
    };
    statements.take();
    CostsRepository::runs(&store, &range).await.unwrap();
    let ranged = statements.take();
    let ticket = CostsQuery {
        ticket: Some(TicketKey::parse("ARC-0001").unwrap()),
        ..range
    };
    CostsRepository::runs(&store, &ticket).await.unwrap();
    let ticketed = statements.take();
    store.close().await;

    for (sql, plan) in plans_of(&path, &ranged, &["FROM runs"]).await {
        assert!(
            plan.contains("USING INDEX ix_runs_created_at"),
            "{sql}: {plan}"
        );
        assert!(!plan.contains("TEMP B-TREE"), "{sql}: {plan}");
    }
    for (sql, plan) in plans_of(&path, &ticketed, &["FROM runs"]).await {
        assert!(
            plan.contains("USING INDEX ix_runs_subject"),
            "{sql}: {plan}"
        );
        assert!(!plan.contains("TEMP B-TREE"), "{sql}: {plan}");
    }
}
