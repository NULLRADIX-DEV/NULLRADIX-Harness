#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::docs::progress::{
    DocTicket, SpecProgressRepository, SpecProgressService, SpecRead,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{ChangeFeed, ChangeSignal, ErrorKind, SystemClock, UuidV7Generator};
use nullradix_domain::{Actor, Board, Column, Id, Project, SpecProgress, TicketStatus};
use nullradix_store::Store;

const PERSON: WriteOptions = WriteOptions {
    by_person: true,
    force: false,
    allow_duplicate: false,
    from_agent: false,
};

struct Fixture {
    store: Arc<Store>,
    projects: ProjectService,
    boards: BoardService,
    tickets: TicketService,
    person: Actor,
    progress: SpecProgressService,
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    Fixture {
        projects: ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone()),
        boards: BoardService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            common::runners(&store, &signal).await,
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
        tickets: TicketService::new(store.clone(), store.clone(), clock, ids, signal),
        progress: SpecProgressService::new(store.clone()),
        person,
        store,
    }
}

impl Fixture {
    async fn project(&self, key: &str) -> Id<Project> {
        self.projects.create(key, key).await.unwrap().id()
    }

    async fn board(&self, project: Id<Project>, name: &str) -> Board {
        self.boards
            .create(project, name, &self.person)
            .await
            .unwrap()
            .board
    }

    /// Creates a ticket and returns its key.
    async fn ticket(&self, board: &Board, input: NewTicket) -> String {
        let input = NewTicket {
            acceptance: Some(String::from("works")),
            ..input
        };
        self.tickets
            .create(board.project(), board.id(), &input, &self.person, PERSON)
            .await
            .unwrap()
            .ticket
            .key()
            .to_string()
    }
}

fn spec(title: &str, spec: &str, status: &str, depends_on: &[&str]) -> NewTicket {
    NewTicket {
        title: title.to_owned(),
        spec: Some(spec.to_owned()),
        status: Some(status.to_owned()),
        depends_on: depends_on.iter().map(|key| (*key).to_owned()).collect(),
        ..NewTicket::default()
    }
}

fn counts(progress: &SpecProgress) -> [usize; 7] {
    [
        progress.total,
        progress.done,
        progress.blocked,
        progress.waiting,
        progress.in_progress,
        progress.open,
        progress.not_needed,
    ]
}

fn keys(tickets: &[DocTicket]) -> Vec<String> {
    tickets
        .iter()
        .map(|ticket| ticket.key.to_string())
        .collect()
}

#[tokio::test]
async fn a_ticket_waits_only_while_a_dependency_is_open() {
    let f = fixture().await;
    let project = f.project("ARC").await;
    let board = f.board(project, "Main").await;
    // ARC-1 is outside the spec on purpose: its status still decides the waiting
    f.ticket(&board, spec("Elsewhere", "other", "in-progress", &[]))
        .await;
    f.ticket(&board, spec("Finished", "s", "done", &[])).await;
    f.ticket(&board, spec("Waits on open", "s", "planned", &["ARC-1"]))
        .await;
    f.ticket(
        &board,
        spec("Needs a finished one", "s", "planned", &["ARC-2"]),
    )
    .await;
    f.ticket(&board, spec("Blocked on open", "s", "blocked", &["ARC-1"]))
        .await;
    f.ticket(&board, spec("Unneeded", "s", "not-needed", &[]))
        .await;

    let found = f.progress.project(project, None).await.unwrap();

    let names: Vec<&str> = found
        .iter()
        .map(|progress| progress.spec.as_str())
        .collect();
    assert_eq!(names, ["other", "s"]);
    // total, done, blocked, waiting, in progress, open, not needed
    assert_eq!(counts(&found[1]), [4, 1, 1, 1, 0, 1, 1]);
    assert_eq!(counts(&found[0]), [1, 0, 0, 0, 1, 0, 0]);
}

#[tokio::test]
async fn a_ticket_on_another_board_counts_for_the_project_but_lists_its_spec_for_that_board_only() {
    let f = fixture().await;
    let project = f.project("ARC").await;
    let main = f.board(project, "Main").await;
    let side = f.board(project, "Side").await;
    f.ticket(&main, spec("A", "shared", "done", &[])).await;
    f.ticket(&side, spec("B", "shared", "planned", &[])).await;
    f.ticket(&side, spec("C", "side-only", "planned", &[]))
        .await;

    let all = f.progress.project(project, None).await.unwrap();
    assert_eq!(all.len(), 2);
    let on_main = f.progress.project(project, Some(main.id())).await.unwrap();
    assert_eq!(on_main.len(), 1);
    assert_eq!(on_main[0].spec, "shared");
    assert_eq!(counts(&on_main[0]), [2, 1, 0, 0, 0, 1, 0]);
    let on_side = f.progress.project(project, Some(side.id())).await.unwrap();
    assert_eq!(on_side.len(), 2);
}

#[tokio::test]
async fn another_project_and_tickets_without_a_spec_do_not_count() {
    let f = fixture().await;
    let project = f.project("ARC").await;
    let board = f.board(project, "Main").await;
    let other = f.project("WEB").await;
    let other_board = f.board(other, "Web").await;
    f.ticket(&board, spec("Mine", "s", "planned", &[])).await;
    f.ticket(
        &board,
        NewTicket {
            title: String::from("No spec"),
            ..NewTicket::default()
        },
    )
    .await;
    f.ticket(&other_board, spec("Theirs", "s", "done", &[]))
        .await;
    f.ticket(&other_board, spec("Theirs too", "elsewhere", "done", &[]))
        .await;

    let found = f.progress.project(project, None).await.unwrap();

    assert_eq!(found.len(), 1);
    assert_eq!(counts(&found[0]), [1, 0, 0, 0, 0, 1, 0]);
}

#[tokio::test]
async fn a_missing_project_or_a_board_of_another_project_is_not_found() {
    let f = fixture().await;
    let project = f.project("ARC").await;
    let other = f.project("WEB").await;
    let other_board = f.board(other, "Web").await;
    let nowhere = Id::from_uuid(uuid::Uuid::from_u128(7));

    let error = f.progress.project(nowhere, None).await.unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::NotFound, "project-not-found")
    );
    let error = f
        .progress
        .project(project, Some(other_board.id()))
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::NotFound, "board-not-found")
    );
    let error = f
        .progress
        .document_tickets(project, other_board.id(), "docs/adr/a.md")
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::NotFound, "board-not-found")
    );
    let error = f
        .progress
        .document_tickets(nowhere, other_board.id(), "docs/adr/a.md")
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::NotFound, "project-not-found")
    );
}

#[tokio::test]
async fn a_bad_path_is_not_found_only_after_the_project_and_the_board_are_checked() {
    let f = fixture().await;
    let project = f.project("ARC").await;
    let board = f.board(project, "Main").await;
    let other = f.project("WEB").await;
    let other_board = f.board(other, "Web").await;
    let nowhere = Id::from_uuid(uuid::Uuid::from_u128(7));
    let code = |error: nullradix_app::AppError| error.code();

    let bad = |project, board| f.progress.document_tickets(project, board, "README.md");
    assert_eq!(
        code(bad(nowhere, board.id()).await.unwrap_err()),
        "project-not-found"
    );
    assert_eq!(
        code(bad(project, other_board.id()).await.unwrap_err()),
        "board-not-found"
    );
    assert_eq!(
        code(bad(project, board.id()).await.unwrap_err()),
        "doc-not-found"
    );
}

#[tokio::test]
async fn a_document_lists_the_tickets_of_its_path_file_name_and_topic() {
    let f = fixture().await;
    let project = f.project("ARC").await;
    let board = f.board(project, "Main").await;
    let side = f.board(project, "Side").await;
    let path = "docs/superpowers/specs/2026-01-02-login-design.md";
    f.ticket(&board, spec("By path", path, "planned", &[]))
        .await;
    f.ticket(
        &side,
        spec("By file name", "2026-01-02-login-design", "done", &[]),
    )
    .await;
    f.ticket(&board, spec("By topic", "login", "planned", &[]))
        .await;
    f.ticket(&board, spec("Other spec", "logout", "planned", &[]))
        .await;
    f.ticket(&board, spec("Waits", "login", "planned", &["ARC-4"]))
        .await;
    let other = f.project("WEB").await;
    let other_board = f.board(other, "Web").await;
    f.ticket(&other_board, spec("Other project", "login", "planned", &[]))
        .await;

    let found = f
        .progress
        .document_tickets(project, board.id(), path)
        .await
        .unwrap()
        .items;

    assert_eq!(
        keys(&found),
        ["ARC-0001", "ARC-0002", "ARC-0003", "ARC-0005"]
    );
    let columns: Vec<Column> = found.iter().map(|ticket| ticket.column).collect();
    assert_eq!(
        columns,
        [
            Column::Planned,
            Column::Done,
            Column::Planned,
            Column::Waiting
        ]
    );
    assert_eq!(found[1].status, TicketStatus::Done);
}

#[tokio::test]
async fn the_tickets_of_a_document_stop_at_the_limit_with_the_lowest_numbers() {
    let f = fixture().await;
    let project = f.project("ARC").await;
    let board = f.board(project, "Main").await;
    for title in ["One", "Two", "Three"] {
        f.ticket(&board, spec(title, "login", "planned", &[])).await;
    }

    let read = f
        .store
        .doc_ticket_rows(project, board.id(), &[String::from("login")], 2)
        .await
        .unwrap();

    let SpecRead::Found(snapshot) = read else {
        panic!("the board is there");
    };
    let titles: Vec<&str> = snapshot.rows.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(titles, ["One", "Two"]);
}

#[tokio::test]
async fn reading_progress_and_tickets_writes_nothing() {
    let f = fixture().await;
    let project = f.project("ARC").await;
    let board = f.board(project, "Main").await;
    f.ticket(&board, spec("A", "login", "planned", &[])).await;
    let head = f.store.head().await.unwrap();

    f.progress.project(project, None).await.unwrap();
    f.progress
        .document_tickets(project, board.id(), "docs/adr/login.md")
        .await
        .unwrap();

    assert_eq!(f.store.head().await.unwrap(), head);
}
