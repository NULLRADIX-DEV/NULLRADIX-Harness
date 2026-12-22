#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_app::accounts::AccountRepository;
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::codex_catalog::CodexCatalog;
use nullradix_app::comments::Author;
use nullradix_app::known_values::{
    BoardValues, KeyValues, KnownValueRepository, KnownValueService, ProjectValues, Titled,
};
use nullradix_app::notes::{NewNote, NoteService};
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::{NewQuestion, QuestionService};
use nullradix_app::repositories::RunnerService;
use nullradix_app::tickets::{NewTicket, TicketPatch, TicketService, WriteOptions};
use nullradix_app::usage::{CodexAccounts, CodexCatalogRead, CodexLoginRead, CodexUsage};
use nullradix_app::{AppError, ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Account, AccountKind, AccountName, AccountSlug, Actor, Board, CodexModel, ConfigDir, Id,
    Project, Timestamp, allowed_models,
};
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
    runners: Arc<RunnerService>,
    projects: ProjectService,
    person: Actor,
    store: Arc<Store>,
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let runners = common::runners(&store, &signal).await;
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
            runners.clone(),
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
        projects: ProjectService::new(store.clone(), clock, ids, signal),
        runners,
        person,
        store,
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

    async fn specced(&self, board: &Board, title: &str, spec: &str) {
        let input = NewTicket {
            title: title.to_owned(),
            spec: Some(spec.to_owned()),
            ..NewTicket::default()
        };
        self.tickets
            .create(board.project(), board.id(), &input, &self.person, PERSON)
            .await
            .unwrap();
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
            .create(board.project(), &input, BY_PERSON, false, &self.person)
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
    fx.specced(&main, "Log in", "001-login").await;
    fx.specced(&main, "Log out", "001-login").await;
    fx.specced(&side, "Pay", "002-pay").await;

    assert_eq!(
        fx.values.board(main.project(), main.id()).await.unwrap(),
        BoardValues {
            labels: strings(&["Docs", "api", "ui"]),
            assignees: strings(&["anna", "zoe"]),
            target_branches: strings(&["main", "release/2"]),
            specs: strings(&["001-login"]),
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

fn titled(key: &str, title: &str) -> Titled {
    Titled {
        key: key.to_owned(),
        title: title.to_owned(),
    }
}

#[tokio::test]
async fn a_project_offers_its_question_tags_and_the_keys_of_its_tickets_and_questions() {
    let fx = fixture().await;
    let arc = fx.board(fx.project("ARC").await, "Main").await;
    let web = fx.board(fx.project("WEB").await, "Main").await;
    fx.question(&arc, "Which database?", &["storage", "arch"])
        .await;
    fx.question(&arc, "Which cache?", &["storage"]).await;
    fx.question(&web, "Which font?", &["design"]).await;
    fx.specced(&arc, "Log in", "001-login").await;
    fx.specced(&web, "Pick a font", "003-type").await;
    assert_eq!(
        fx.values.project(arc.project()).await.unwrap(),
        ProjectValues {
            question_tags: strings(&["arch", "storage"]),
            tickets: vec![titled("ARC-0001", "Log in")],
            questions: vec![
                titled("ARC-Q0002", "Which cache?"),
                titled("ARC-Q0001", "Which database?"),
            ],
        }
    );
    assert_eq!(
        code(fx.values.project(Id::from_uuid(uuid::Uuid::nil())).await),
        "project-not-found"
    );
    let capped = fx
        .store
        .project_values(arc.project(), 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(capped.questions, vec![titled("ARC-Q0002", "Which cache?")]);
    assert_eq!(capped.tickets, vec![titled("ARC-0001", "Log in")]);
}

#[tokio::test]
async fn every_key_lists_the_newest_tickets_and_questions_of_all_projects() {
    let fx = fixture().await;
    let arc = fx.board(fx.project("ARC").await, "Main").await;
    let web = fx.board(fx.project("WEB").await, "Main").await;
    fx.specced(&arc, "Log in", "001-login").await;
    fx.specced(&web, "Pick a font", "003-type").await;
    fx.specced(&arc, "Log out", "001-login").await;
    fx.question(&web, "Which font?", &[]).await;
    fx.question(&arc, "Which cache?", &[]).await;
    assert_eq!(
        fx.values.keys().await.unwrap(),
        KeyValues {
            tickets: vec![
                titled("ARC-0002", "Log out"),
                titled("WEB-0001", "Pick a font"),
                titled("ARC-0001", "Log in"),
            ],
            questions: vec![
                titled("ARC-Q0001", "Which cache?"),
                titled("WEB-Q0001", "Which font?"),
            ],
        }
    );
    let capped = fx.store.every_key(2).await.unwrap();
    assert_eq!(
        capped.tickets,
        vec![
            titled("ARC-0002", "Log out"),
            titled("WEB-0001", "Pick a font")
        ]
    );
    assert_eq!(capped.questions.len(), 2);
}

#[tokio::test]
async fn a_board_lists_the_branches_of_its_checkout_and_none_without_one() {
    let fx = fixture().await;
    let board = fx.board(fx.project("ARC").await, "Main").await;
    let without = fx
        .boards
        .branches(board.project(), board.id())
        .await
        .unwrap();
    assert_eq!(without, Vec::<String>::new());
    let local = fx.runners.local().id();
    fx.boards
        .set_repository(
            board.project(),
            board.id(),
            local,
            "/work/arches",
            board.version(),
        )
        .await
        .unwrap();
    assert_eq!(
        fx.boards
            .branches(board.project(), board.id())
            .await
            .unwrap(),
        strings(&["main", "arches/next"])
    );
    assert_eq!(
        code(
            fx.boards
                .branches(board.project(), Id::from_uuid(uuid::Uuid::nil()))
                .await
        ),
        "board-not-found"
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
async fn dispatcher_values_follow_the_stored_configuration_and_accounts() {
    let fx = fixture().await;
    let values = fx.values.dispatcher().await.unwrap();
    for expected in [
        "auto",
        "profile:small",
        "profile:large",
        "model:opus",
        "account:default",
    ] {
        assert!(
            values.label_keywords.contains(&expected.to_owned()),
            "{expected} in {:?}",
            values.label_keywords
        );
    }
    assert!(!values.label_keywords.contains(&String::from("model:fable")));
    assert_eq!(values.models, allowed_models(false));
    assert_eq!(values.codex_models, Vec::new());
    assert!(!values.models.contains(&String::from("fable")));
    assert!(values.tools.contains(&String::from("Read")));
    assert!(values.tools.contains(&String::from("Bash(git diff:*)")));
}

/// The model list of every Codex home, the same for all.
struct CodexLists(Vec<CodexModel>);

#[async_trait]
impl CodexAccounts for CodexLists {
    async fn login(&self, _dir: Option<&ConfigDir>) -> CodexLoginRead {
        CodexLoginRead::Missing
    }

    async fn limits(&self, _dir: Option<&ConfigDir>) -> Option<CodexUsage> {
        None
    }

    async fn models(&self, _dir: Option<&ConfigDir>) -> Option<CodexCatalogRead> {
        Some(CodexCatalogRead {
            models: self.0.clone(),
            fetched_at: None,
        })
    }

    fn folder(&self, _dir: Option<&ConfigDir>) -> String {
        String::new()
    }

    async fn ensure_rules(&self, _dir: Option<&ConfigDir>, _content: &str) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn dispatcher_values_list_the_models_of_the_codex_accounts_after_the_claude_aliases() {
    let fx = fixture().await;
    let account = Account::new(
        Id::from_uuid(uuid::Uuid::now_v7()),
        AccountSlug::parse("gpt").unwrap(),
        AccountName::parse("Gpt").unwrap(),
        ConfigDir::from_stored(String::from("/accounts/gpt")),
        9,
        Timestamp::from_millis(0),
    )
    .of_kind(AccountKind::Codex);
    AccountRepository::insert(fx.store.as_ref(), &account)
        .await
        .unwrap();
    let model = CodexModel {
        slug: String::from("gpt-6.2-sol"),
        name: String::from("GPT-6.2-Sol"),
        efforts: vec![String::from("low"), String::from("max")],
        default_effort: Some(String::from("low")),
        listed: true,
    };
    let catalog = CodexCatalog::new(
        fx.store.clone(),
        Arc::new(CodexLists(vec![model.clone()])),
        Arc::new(SystemClock),
    );
    let values = KnownValueService::new(
        fx.store.clone(),
        fx.store.clone(),
        fx.store.clone(),
        fx.store.clone(),
    )
    .with_codex_catalog(Arc::new(catalog));
    let dispatcher = values.dispatcher().await.unwrap();
    assert_eq!(dispatcher.codex_models, vec![model]);
    let at = |keyword: &str| {
        dispatcher
            .label_keywords
            .iter()
            .position(|word| word == keyword)
    };
    assert!(at("model:gpt-6.2-sol") > at("model:opus[1m]"));
    assert!(at("model:gpt-6.2-sol") < at("effort:low"));
    assert_eq!(dispatcher.models, allowed_models(false));
}
