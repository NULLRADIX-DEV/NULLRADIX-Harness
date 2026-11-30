#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::comments::Author;
use nullradix_app::known_values::{BoardValues, KnownValueService};
use nullradix_app::notes::{NewNote, NoteService};
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::{NewQuestion, QuestionService};
use nullradix_app::tickets::{NewTicket, TicketPatch, TicketService, WriteOptions};
use nullradix_app::{AppError, ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{Actor, Board, Id, Project};
use nullradix_store::Store;

const PERSON: WriteOptions = WriteOptions {
    by_person: true,
    force: false,
    allow_duplicate: false,
    from_agent: false,
};

const BY_PERSON: Author<'static> = Author {
    by_person: true,
    name: None,
    session: None,
};

struct Fixture {
    values: KnownValueService,
    tickets: Arc<TicketService>,
    notes: NoteService,
    questions: QuestionService,
    boards: BoardService,
    projects: ProjectService,
    person: Actor,
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let tickets = Arc::new(TicketService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    Fixture {
        values: KnownValueService::new(store.clone(), store.clone(), store.clone(), store.clone()),
        notes: NoteService::new(
            store.clone(),
            tickets.clone(),
            store.clone(),
            store.clone(),
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
        questions: QuestionService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            store.clone(),
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
        tickets,
        boards: BoardService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            common::runners(&store, &signal).await,
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
        projects: ProjectService::new(store.clone(), clock, ids, signal),
        person,
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn code<T>(result: Result<T, AppError>) -> String {
    result
        .err()
        .map_or_else(String::new, |error| error.code().to_owned())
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

    async fn ticket(&self, board: &Board, labels: &[&str], branch: Option<&str>) -> String {
        let input = NewTicket {
            title: format!("Ticket {}", labels.join(" ")),
            labels: strings(labels),
            target_branch: branch.map(str::to_owned),
            ..NewTicket::default()
        };
        self.tickets
            .create(board.project(), board.id(), &input, &self.person, PERSON)
            .await
            .unwrap()
            .ticket
            .key()
            .to_string()
    }

    async fn assign(&self, key: &str, assignee: &str) {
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
            assignee: Some(Some(assignee.to_owned())),
            ..TicketPatch::default()
        };
        self.tickets
            .update(key, &patch, &self.person, version, PERSON)
            .await
            .unwrap();
    }

    async fn note(&self, board: &Board, title: &str, labels: &[&str]) {
        let input = NewNote {
            title: title.to_owned(),
            labels: strings(labels),
            ..NewNote::default()
        };
        self.notes
            .add(board.project(), board.id(), &input, BY_PERSON, &self.person)
            .await
            .unwrap();
    }

    async fn question(&self, board: &Board, title: &str, tags: &[&str]) {
        let input = NewQuestion {
            title: title.to_owned(),
            tags: strings(tags),
            ..NewQuestion::default()
        };
        self.questions
            .create(board.project(), &input, BY_PERSON, &self.person)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_board_offers_what_its_tickets_and_notes_hold_sorted_once() {
    let fx = fixture().await;
    let arc = fx.project("ARC").await;
    let main = fx.board(arc, "Main").await;
    let side = fx.board(arc, "Side").await;
    let first = fx.ticket(&main, &["ui", "api"], Some("release/2")).await;
    let second = fx.ticket(&main, &["api", "Docs"], Some("main")).await;
    fx.ticket(&main, &[], Some("release/2")).await;
    fx.ticket(&side, &["side-only"], Some("side")).await;
    fx.assign(&first, "zoe").await;
    fx.assign(&second, "anna").await;
    fx.note(&main, "Login is slow", &["perf", "web"]).await;
    fx.note(&main, "Cache misses", &["perf"]).await;
    fx.note(&side, "Elsewhere", &["side-note"]).await;

    assert_eq!(
        fx.values.board(main.project(), main.id()).await.unwrap(),
        BoardValues {
            labels: strings(&["Docs", "api", "ui"]),
            assignees: strings(&["anna", "zoe"]),
            target_branches: strings(&["main", "release/2"]),
            note_labels: strings(&["perf", "web"]),
        }
    );
}

#[tokio::test]
async fn a_board_without_tickets_offers_nothing_and_a_missing_one_is_not_found() {
    let fx = fixture().await;
    let main = fx.board(fx.project("ARC").await, "Main").await;
    let other = fx.board(fx.project("WEB").await, "Main").await;
    assert_eq!(
        fx.values.board(main.project(), main.id()).await.unwrap(),
        BoardValues::default()
    );
    assert_eq!(
        code(fx.values.board(other.project(), main.id()).await),
        "board-not-found"
    );
    assert_eq!(
        code(
            fx.values
                .board(Id::from_uuid(uuid::Uuid::nil()), main.id())
                .await
        ),
        "project-not-found"
    );
}

#[tokio::test]
async fn question_tags_stay_in_their_project() {
    let fx = fixture().await;
    let arc = fx.board(fx.project("ARC").await, "Main").await;
    let web = fx.board(fx.project("WEB").await, "Main").await;
    fx.question(&arc, "Which database?", &["storage", "arch"])
        .await;
    fx.question(&arc, "Which cache?", &["storage"]).await;
    fx.question(&web, "Which font?", &["design"]).await;
    assert_eq!(
        fx.values.question_tags(arc.project()).await.unwrap(),
        strings(&["arch", "storage"])
    );
    assert_eq!(
        code(
            fx.values
                .question_tags(Id::from_uuid(uuid::Uuid::nil()))
                .await
        ),
        "project-not-found"
    );
}

#[tokio::test]
async fn ticket_labels_come_from_every_board() {
    let fx = fixture().await;
    let arc = fx.board(fx.project("ARC").await, "Main").await;
    let web = fx.board(fx.project("WEB").await, "Main").await;
    fx.ticket(&arc, &["ui", "api"], None).await;
    fx.ticket(&web, &["ui", "design"], None).await;
    assert_eq!(
        fx.values.ticket_labels().await.unwrap(),
        strings(&["api", "design", "ui"])
    );
}

#[tokio::test]
async fn label_keywords_come_from_the_stored_configuration_and_accounts() {
    let fx = fixture().await;
    let keywords = fx.values.label_keywords().await.unwrap();
    for expected in [
        "auto",
        "profile:small",
        "profile:large",
        "model:opus",
        "account:default",
    ] {
        assert!(
            keywords.contains(&expected.to_owned()),
            "{expected} in {keywords:?}"
        );
    }
    assert!(!keywords.contains(&String::from("model:fable")));
}
