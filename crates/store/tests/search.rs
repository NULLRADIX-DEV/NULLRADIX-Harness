#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    clippy::cloned_ref_to_slice_refs,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read as one story"
)]

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::comments::{Author, CommentService};
use nullradix_app::notes::{NewNote, NoteService};
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::{Answer, NewQuestion, QuestionService};
use nullradix_app::search::{SearchInput, SearchService};
use nullradix_app::search_logs::{LineHit, LogEnd, LogInput, LogRead, LogScan, RunLogReader};
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{AppError, ChangeSignal, Clock, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Actor, Board, Id, LogBudget, LogCursor, LogRequest, LogResults, LogStop, MATCH_END,
    MATCH_START, Project, Run, RunKind, SearchField, SearchHit, SearchKind, SearchRequest,
    SearchResults, SearchStatus, TextMatcher, Timestamp,
};
use nullradix_store::Store;

/// Reads no output: the tests of the text search do not look into runs.
struct NoLogs;

#[async_trait::async_trait]
impl RunLogReader for NoLogs {
    async fn scan(&self, scan: LogScan) -> Result<LogRead, AppError> {
        Ok(LogRead {
            hits: Vec::new(),
            bytes: 0,
            last_seq: scan.after,
            end: LogEnd::Gone,
        })
    }
}

struct Fixture {
    store: Arc<Store>,
    search: SearchService,
    tickets: Arc<TicketService>,
    comments: CommentService,
    notes: NoteService,
    questions: QuestionService,
    boards: BoardService,
    person: Actor,
    arc: Id<Project>,
    zed: Id<Project>,
    main: Board,
    side: Board,
    other: Board,
    raw: sqlx::SqlitePool,
    _dir: nullradix_testkit::TestDir,
}

const PERSON: Author<'static> = Author {
    by_person: true,
    name: None,
    session: None,
};

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .busy_timeout(std::time::Duration::from_mins(1)),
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
    let arc = projects.create("ARC", "Arches").await.unwrap();
    let zed = projects.create("ZED", "Zed").await.unwrap();
    let main = boards
        .create(arc.id(), "Main", &person)
        .await
        .unwrap()
        .board;
    let side = boards
        .create(arc.id(), "Side", &person)
        .await
        .unwrap()
        .board;
    let other = boards
        .create(zed.id(), "Other", &person)
        .await
        .unwrap()
        .board;
    let tickets = Arc::new(TicketService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    ));
    Fixture {
        store: store.clone(),
        search: SearchService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            Arc::new(NoLogs),
            Arc::new(SystemClock),
        ),
        comments: CommentService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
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
            clock,
            ids,
            signal,
        ),
        tickets,
        boards,
        person,
        arc: arc.id(),
        zed: zed.id(),
        main,
        side,
        other,
        raw,
        _dir: dir,
    }
}

fn request(q: &str) -> SearchRequest<'_> {
    SearchRequest {
        q,
        ..SearchRequest::default()
    }
}

fn mark(text: &str) -> String {
    text.replace('[', &MATCH_START.to_string())
        .replace(']', &MATCH_END.to_string())
}

impl Fixture {
    async fn ticket(
        &self,
        board: &Board,
        title: &str,
        description: &str,
        labels: &[&str],
    ) -> String {
        let input = NewTicket {
            title: title.to_owned(),
            description: Some(description.to_owned()),
            labels: labels.iter().map(|label| (*label).to_owned()).collect(),
            ..NewTicket::default()
        };
        self.tickets
            .create(
                board.project(),
                board.id(),
                &input,
                &self.person,
                WriteOptions::default(),
            )
            .await
            .unwrap()
            .ticket
            .key()
            .to_string()
    }

    async fn comment(&self, key: &str, body: &str) {
        self.comments
            .add(key, body, PERSON, &self.person)
            .await
            .unwrap();
    }

    async fn note(&self, board: &Board, title: &str, body: &str, labels: &[&str]) -> i64 {
        let input = NewNote {
            title: title.to_owned(),
            body: Some(body.to_owned()),
            labels: labels.iter().map(|label| (*label).to_owned()).collect(),
            force: true,
            ..NewNote::default()
        };
        self.notes
            .add(board.project(), board.id(), &input, PERSON, &self.person)
            .await
            .unwrap()
            .note
            .number
    }

    async fn question(
        &self,
        project: Id<Project>,
        title: &str,
        description: &str,
        tags: &[&str],
    ) -> String {
        let input = NewQuestion {
            title: title.to_owned(),
            description: Some(description.to_owned()),
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            ..NewQuestion::default()
        };
        self.questions
            .create(project, &input, PERSON, false, &self.person)
            .await
            .unwrap()
            .view
            .row
            .question
            .key()
            .to_string()
    }

    async fn answer(&self, key: &str, text: &str) {
        let answer = Answer {
            text: Some(text.to_owned()),
            ..Answer::default()
        };
        self.questions
            .answer(key, &answer, PERSON, &self.person, None)
            .await
            .unwrap();
    }

    async fn run(&self, request: SearchRequest<'_>) -> SearchResults {
        self.search
            .search(&SearchInput {
                request,
                ..SearchInput::default()
            })
            .await
            .unwrap()
    }

    async fn refused(&self, input: SearchInput<'_>) -> AppError {
        self.search.search(&input).await.unwrap_err()
    }

    async fn find(&self, q: &str) -> SearchResults {
        self.run(request(q)).await
    }

    async fn sql(&self, sql: &str) {
        sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
            .execute(&self.raw)
            .await
            .unwrap();
    }

    /// Every index must hold exactly what its content table does.
    async fn check_indexes(&self) {
        for table in [
            "ticket_search",
            "comment_search",
            "note_search",
            "question_search",
        ] {
            self.sql(&format!(
                "INSERT INTO {table} ({table}, rank) VALUES ('integrity-check', 1)"
            ))
            .await;
            self.sql(&format!(
                "INSERT INTO {table} ({table}) VALUES ('integrity-check')"
            ))
            .await;
        }
    }
}

async fn changes(connection: &mut sqlx::SqliteConnection) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT total_changes()")
        .fetch_one(connection)
        .await
        .unwrap()
}

/// The key or number of each hit with its kind, in the order of the answer.
fn names(results: &SearchResults) -> Vec<String> {
    results
        .items
        .iter()
        .map(|hit| {
            hit.key
                .clone()
                .unwrap_or_else(|| format!("N{}", hit.number.unwrap()))
        })
        .collect()
}

fn hit<'a>(results: &'a SearchResults, name: &str) -> &'a SearchHit {
    results
        .items
        .iter()
        .find(|hit| {
            hit.key.as_deref() == Some(name) || format!("N{}", hit.number.unwrap_or(-1)) == name
        })
        .unwrap()
}

#[tokio::test]
async fn tickets_are_found_by_their_text_and_by_their_comments_once_each() {
    let f = fixture().await;
    let login = f
        .ticket(
            &f.main,
            "Login page",
            "uses the walrus cache for sessions",
            &["UI", "web"],
        )
        .await;
    let tuning = f
        .ticket(&f.main, "Walrus tuning", "unrelated words", &[])
        .await;
    let billing = f.ticket(&f.main, "Billing", "nothing here", &[]).await;
    let again = f
        .ticket(&f.main, "Walrus again", "the walrus is back", &[])
        .await;
    f.comment(&billing, "the walrus escaped").await;
    f.comment(&again, "walrus in a comment").await;
    f.comment(&again, "another walrus comment").await;
    f.sql("UPDATE tickets SET plan = 'step one: feed the plankton' WHERE title = 'Billing'")
        .await;

    let found = f.find("walrus").await;
    let all = names(&found);
    assert_eq!(all.len(), 4, "{all:?}");
    assert_eq!(all[3], billing, "comment only hits come last");
    assert!(
        all.iter().position(|key| *key == tuning) < all.iter().position(|key| *key == login),
        "a title outranks a description: {all:?}"
    );
    let first = hit(&found, &login);
    assert_eq!(first.field, SearchField::Description);
    assert_eq!(first.snippet, mark("uses the [walrus] cache for sessions"));
    assert_eq!(first.labels, ["UI", "web"]);
    assert_eq!(first.project_key.as_deref(), Some("ARC"));
    assert_eq!(first.board_name.as_deref(), Some("Main"));
    assert_eq!(first.comment_id, None);
    let via_comment = hit(&found, &billing);
    assert_eq!(via_comment.field, SearchField::Comment);
    assert_eq!(via_comment.snippet, mark("the [walrus] escaped"));
    assert!(via_comment.comment_id.is_some());
    assert_eq!(hit(&found, &tuning).field, SearchField::Title);
    let own = hit(&found, &again);
    assert_eq!((own.field, own.comment_id), (SearchField::Title, None));

    let newest = f.find("another").await;
    assert_eq!(names(&newest), [again.clone()]);
    assert_eq!(newest.items[0].field, SearchField::Comment);
    let words_apart = f.find("billing plankton").await;
    assert_eq!(
        names(&words_apart),
        [billing.clone()],
        "words in two fields"
    );
    assert_eq!(words_apart.items[0].field, SearchField::Title);
    let plan = f.find("plankton").await;
    assert_eq!(plan.items[0].field, SearchField::Plan);
    assert!(f.find("walrus walrusx").await.items.is_empty());
    assert!(f.find("narwhal").await.items.is_empty());
    f.check_indexes().await;
}

#[tokio::test]
async fn the_newest_matching_comment_is_shown_and_words_may_not_join_two_comments() {
    let f = fixture().await;
    let key = f.ticket(&f.main, "Talk", "x", &[]).await;
    f.comment(&key, "otter first").await;
    f.comment(&key, "badger second otter").await;
    f.sql("UPDATE comments SET created_at = 1000 WHERE body = 'otter first'")
        .await;
    f.sql("UPDATE comments SET created_at = 2000 WHERE body = 'badger second otter'")
        .await;

    let found = f.find("otter").await;
    assert_eq!(found.items.len(), 1);
    assert_eq!(found.items[0].snippet, mark("badger second [otter]"));
    assert_eq!(found.items[0].at.as_millis(), 2000);
    assert!(
        f.find("first badger").await.items.is_empty(),
        "every word must be in one comment"
    );
}

#[tokio::test]
async fn questions_and_notes_are_found_by_their_text_and_comments() {
    let f = fixture().await;
    let store = f
        .question(f.arc, "Which store", "walrus or seal", &["db"])
        .await;
    f.answer(&store, "pick the stoat").await;
    let quiet = f.question(f.arc, "Quiet", "nothing", &[]).await;
    f.questions
        .comment(&quiet, "the otter says hello", PERSON, &f.person)
        .await
        .unwrap();
    let swim = f
        .note(&f.main, "Otter notes", "the otter swims", &["fauna"])
        .await;

    let seal = f.find("seal").await;
    assert_eq!(names(&seal), [store.clone()]);
    let hit_seal = &seal.items[0];
    assert_eq!(hit_seal.kind, SearchKind::Question);
    assert_eq!(hit_seal.field, SearchField::Description);
    assert_eq!(hit_seal.board_id, None);
    assert_eq!(hit_seal.status.as_str(), "answered");
    assert_eq!(hit_seal.labels, ["db"]);
    assert!(store.starts_with("ARC-Q"));
    let decision = f.find("stoat").await;
    assert_eq!(decision.items[0].field, SearchField::DecisionText);
    assert_eq!(decision.items[0].snippet, mark("pick the [stoat]"));

    let otter = f.find("otter").await;
    assert_eq!(names(&otter), [quiet.clone(), format!("N{swim}")]);
    assert_eq!(otter.items[0].field, SearchField::Comment);
    assert_eq!(otter.items[0].kind, SearchKind::Question);
    let note = &otter.items[1];
    assert_eq!(note.kind, SearchKind::Note);
    assert_eq!(note.field, SearchField::Title);
    assert_eq!(note.number, Some(swim));
    assert_eq!(note.key, None);
    assert_eq!(note.labels, ["fauna"]);
    assert_eq!(note.status.as_str(), "open");
    assert_eq!(note.board_name.as_deref(), Some("Main"));
    assert_eq!(f.find("swims").await.items[0].field, SearchField::Body);
    f.check_indexes().await;
}

#[tokio::test]
async fn words_under_three_characters_are_found_by_containment() {
    let f = fixture().await;
    let older = f.ticket(&f.main, "Go to Mars", "plain", &[]).await;
    let newer = f.ticket(&f.main, "Tune the cache", "go slow", &[]).await;
    f.sql("UPDATE tickets SET updated_at = 1000 WHERE title = 'Go to Mars'")
        .await;
    f.sql("UPDATE tickets SET updated_at = 2000 WHERE title = 'Tune the cache'")
        .await;
    f.note(&f.main, "Nothing", "no match", &[]).await;

    let go = f.find("GO").await;
    assert_eq!(names(&go), [newer.clone(), older.clone()], "newest first");
    assert_eq!(go.items[0].snippet, mark("[go] slow"));
    assert_eq!(go.items[0].field, SearchField::Description);
    assert_eq!(go.items[1].snippet, mark("[Go] to Mars"));
    let mixed = f.find("go mars").await;
    assert_eq!(names(&mixed), [older.clone()]);
    let mixed = f.find("go cache").await;
    assert_eq!(
        names(&mixed),
        [newer.clone()],
        "a long and a short word together"
    );
    assert!(f.find("zz").await.items.is_empty());
}

#[tokio::test]
async fn a_short_word_and_a_long_word_must_share_one_text_even_in_comments() {
    let f = fixture().await;
    let split = f
        .ticket(&f.main, "UI colours", "tidy up the palette", &[])
        .await;
    f.comment(&split, "the walrus escaped").await;
    let joined = f.ticket(&f.main, "Plain title", "nothing", &[]).await;
    f.comment(&joined, "ui walrus together").await;
    let own = f.ticket(&f.main, "UI walrus", "own text", &[]).await;

    let both = f.find("ui walrus").await;
    assert_eq!(
        names(&both),
        [own.clone(), joined.clone()],
        "the short word in the ticket and the long one in its comment join nothing"
    );
    assert_eq!(both.items[0].field, SearchField::Title);
    assert_eq!(both.items[1].field, SearchField::Comment);
    assert_eq!(both.items[1].snippet, mark("[ui] [walrus] together"));
    let short = f.find("ui").await;
    assert_eq!(names(&short), [own, split.clone(), joined]);
    assert_eq!(short.items[2].field, SearchField::Comment);
    let reverse = f.find("ui escaped").await;
    assert!(
        reverse.items.is_empty(),
        "the long word is in the comment, the short one in the ticket"
    );
}

#[tokio::test]
async fn a_title_hit_outranks_a_description_hit_in_a_much_shorter_row() {
    let f = fixture().await;
    // the long row is about three times the average length, the short one the average
    let filler = |times: usize| "lorem ipsum dolor ".repeat(times);
    let long = f
        .ticket(&f.main, "Kraken in the title", &filler(15), &[])
        .await;
    let short = f
        .ticket(&f.main, "Short", &format!("kraken {}", filler(5)), &[])
        .await;
    for n in 0..4 {
        f.ticket(&f.main, &format!("Other {n}"), &filler(3), &[])
            .await;
    }
    let found = f.find("kraken").await;
    assert_eq!(
        names(&found),
        [long, short],
        "title weighs more than length"
    );
    assert_eq!(found.items[0].field, SearchField::Title);

    let note_long = f
        .note(&f.main, "Octopus in the title", &filler(15), &[])
        .await;
    let note_short = f
        .note(&f.main, "Brief", &format!("octopus {}", filler(5)), &[])
        .await;
    for n in 0..4 {
        f.note(&f.main, &format!("Another {n}"), &filler(3), &[])
            .await;
    }
    let notes = f.find("octopus").await;
    assert_eq!(
        names(&notes),
        [format!("N{note_long}"), format!("N{note_short}")]
    );
    assert_eq!(notes.items[0].field, SearchField::Title);
}

#[tokio::test]
async fn filters_narrow_the_hits() {
    let f = fixture().await;
    let main = f.ticket(&f.main, "Walrus main", "x", &["ui"]).await;
    let side = f.ticket(&f.side, "Walrus side", "x", &["db", "UI"]).await;
    let zed = f.ticket(&f.other, "Walrus zed", "x", &[]).await;
    f.tickets
        .move_to(
            &side,
            Some("in-progress"),
            None,
            &f.person,
            None,
            WriteOptions::default(),
        )
        .await
        .unwrap();
    let question = f.question(f.arc, "Walrus question", "x", &["ui"]).await;
    let note = f.note(&f.side, "Walrus note", "x", &["ui"]).await;
    let kinds = |results: &SearchResults| -> Vec<SearchKind> {
        results.items.iter().map(|hit| hit.kind).collect()
    };

    let all = f.find("walrus").await;
    assert_eq!(
        kinds(&all),
        [
            SearchKind::Ticket,
            SearchKind::Ticket,
            SearchKind::Ticket,
            SearchKind::Question,
            SearchKind::Note
        ]
    );
    let only = |kinds: &'static str| SearchRequest {
        q: "walrus",
        kinds: Some(kinds),
        ..SearchRequest::default()
    };
    assert_eq!(
        kinds(&f.run(only("note,question")).await),
        [SearchKind::Question, SearchKind::Note]
    );

    let in_project = f
        .search
        .search(&SearchInput {
            request: request("walrus"),
            project: Some(f.zed),
            board: None,
        })
        .await
        .unwrap();
    assert_eq!(names(&in_project), [zed.clone()]);
    let in_board = f
        .search
        .search(&SearchInput {
            request: request("walrus"),
            project: Some(f.arc),
            board: Some(f.side.id()),
        })
        .await
        .unwrap();
    let in_board = names(&in_board);
    assert_eq!(
        in_board,
        [side.clone(), format!("N{note}")],
        "no questions on a board"
    );

    let progress = f
        .run(SearchRequest {
            q: "walrus",
            status: Some("in-progress"),
            ..SearchRequest::default()
        })
        .await;
    assert_eq!(names(&progress), [side.clone()]);
    let open = f
        .run(SearchRequest {
            q: "walrus",
            status: Some("open, backlog"),
            ..SearchRequest::default()
        })
        .await;
    assert_eq!(
        open.items.len(),
        4,
        "backlog tickets, the open question and the open note"
    );
    assert!(
        open.items
            .iter()
            .all(|hit| hit.status.as_str() != "in-progress")
    );
    let answered = f
        .run(SearchRequest {
            q: "walrus",
            status: Some("promoted"),
            ..SearchRequest::default()
        })
        .await;
    assert!(answered.items.is_empty());

    let ui = f
        .run(SearchRequest {
            q: "walrus",
            label: Some("UI"),
            ..SearchRequest::default()
        })
        .await;
    assert_eq!(
        ui.items
            .iter()
            .map(|hit| hit.title.as_str())
            .collect::<Vec<_>>(),
        [
            "Walrus side",
            "Walrus main",
            "Walrus question",
            "Walrus note"
        ]
    );
    let both = f
        .run(SearchRequest {
            q: "walrus",
            label: Some("ui, DB"),
            ..SearchRequest::default()
        })
        .await;
    assert_eq!(names(&both), [side.clone()], "every label must be there");
    assert!(main.starts_with("ARC-"));
    assert_eq!(question.len(), "ARC-Q0001".len());
}

#[tokio::test]
async fn the_time_range_works_on_the_time_of_the_hit() {
    let f = fixture().await;
    let old = f.ticket(&f.main, "Walrus one", "x", &[]).await;
    let young = f.ticket(&f.main, "Walrus two", "x", &[]).await;
    let talked = f.ticket(&f.main, "Quiet", "x", &[]).await;
    f.comment(&talked, "walrus here").await;
    f.sql("UPDATE tickets SET updated_at = 1000 WHERE title = 'Walrus one'")
        .await;
    f.sql("UPDATE tickets SET updated_at = 3000 WHERE title = 'Walrus two'")
        .await;
    f.sql("UPDATE tickets SET updated_at = 9000 WHERE title = 'Quiet'")
        .await;
    f.sql("UPDATE comments SET created_at = 2000").await;
    let between = |from, to| SearchRequest {
        q: "walrus",
        from,
        to,
        ..SearchRequest::default()
    };

    assert_eq!(
        names(&f.run(between(None, None)).await),
        [young.clone(), old.clone(), talked.clone()]
    );
    assert_eq!(
        names(&f.run(between(Some(1000), Some(3000))).await),
        [old.clone(), talked.clone()],
        "the start is included, the end is not, a comment counts by its own time"
    );
    assert_eq!(
        names(&f.run(between(Some(3000), None)).await),
        [young.clone()]
    );
    assert_eq!(
        names(&f.run(between(None, Some(1000))).await),
        Vec::<String>::new()
    );
    let comment = f.run(between(Some(2000), Some(2001))).await;
    assert_eq!(comment.items[0].at.as_millis(), 2000);
    assert_eq!(comment.items[0].field, SearchField::Comment);
}

#[tokio::test]
async fn more_names_the_kinds_with_more_hits_than_the_limit() {
    let f = fixture().await;
    for n in 0..3 {
        f.ticket(&f.main, &format!("Walrus {n}"), "x", &[]).await;
    }
    f.note(&f.main, "Walrus note", "x", &[]).await;
    let limited = f
        .run(SearchRequest {
            q: "walrus",
            limit: Some(2),
            ..SearchRequest::default()
        })
        .await;
    assert_eq!(limited.items.len(), 3);
    assert_eq!(limited.more, [SearchKind::Ticket]);
    let enough = f
        .run(SearchRequest {
            q: "walrus",
            limit: Some(3),
            ..SearchRequest::default()
        })
        .await;
    assert_eq!(enough.items.len(), 4);
    assert!(enough.more.is_empty());
}

#[tokio::test]
async fn a_scope_that_does_not_exist_or_does_not_fit_is_refused() {
    let f = fixture().await;
    let ghost = Id::from_uuid(uuid::Uuid::from_u128(5));
    let error = f
        .refused(SearchInput {
            request: request("walrus"),
            project: Some(ghost),
            board: None,
        })
        .await;
    assert_eq!(error.code(), "search-scope-invalid");
    assert_eq!(error.fields()[0].field, "projectId");
    let error = f
        .refused(SearchInput {
            request: request("walrus"),
            project: None,
            board: Some(Id::from_uuid(uuid::Uuid::from_u128(6))),
        })
        .await;
    assert_eq!(error.fields()[0].field, "boardId");
    let error = f
        .refused(SearchInput {
            request: request("walrus"),
            project: Some(f.zed),
            board: Some(f.main.id()),
        })
        .await;
    assert_eq!(error.code(), "search-scope-invalid");
    assert_eq!(error.fields()[0].field, "boardId");
    let error = f
        .refused(SearchInput {
            request: request(" "),
            ..SearchInput::default()
        })
        .await;
    assert_eq!(error.code(), "search-query-empty");
    let error = f
        .refused(SearchInput {
            request: request("abc\0def"),
            ..SearchInput::default()
        })
        .await;
    assert_eq!(error.code(), "search-query-invalid");
    assert_eq!(error.fields()[0].field, "q");
}

#[tokio::test]
async fn the_indexes_follow_inserts_updates_and_deletes() {
    let f = fixture().await;
    let key = f.ticket(&f.main, "Tracked", "first walrus text", &[]).await;
    f.comment(&key, "a comment about otters").await;
    f.note(&f.main, "Tracked note", "otter body", &[]).await;
    let question = f
        .question(f.arc, "Tracked question", "otter description", &[])
        .await;
    f.check_indexes().await;
    assert_eq!(f.find("otter").await.items.len(), 3);

    f.sql("UPDATE tickets SET description = 'second lemur text', plan = 'a plan about eels'")
        .await;
    f.sql("UPDATE comments SET body = 'a comment about badgers'")
        .await;
    f.sql("UPDATE notes SET title = 'Renamed note', body = 'badger body'")
        .await;
    f.sql("UPDATE questions SET description = 'badger description'")
        .await;
    f.check_indexes().await;
    assert!(f.find("walrus").await.items.is_empty());
    assert_eq!(f.find("lemur").await.items.len(), 1);
    assert_eq!(f.find("eels").await.items[0].field, SearchField::Plan);
    assert_eq!(f.find("badger").await.items.len(), 3);
    assert!(f.find("otter").await.items.is_empty());

    f.answer(&question, "decided on a heron").await;
    f.check_indexes().await;
    assert_eq!(f.find("heron").await.items.len(), 1);
    f.sql("UPDATE questions SET decision_text = NULL, state = 'discarded', decision_option = NULL, decision_reason = 'no heron'")
        .await;
    f.check_indexes().await;
    assert_eq!(
        f.find("heron").await.items[0].field,
        SearchField::DecisionReason
    );

    f.sql("DELETE FROM questions").await;
    f.check_indexes().await;
    assert!(f.find("heron").await.items.is_empty());

    let doomed = f.ticket(&f.side, "Doomed", "badger ticket", &[]).await;
    f.comment(&doomed, "badger comment").await;
    f.note(&f.side, "Side note", "badger side", &[]).await;
    assert_eq!(f.find("badger").await.items.len(), 4);
    f.tickets
        .delete(&doomed, &f.person, None, false)
        .await
        .unwrap();
    f.check_indexes().await;
    assert_eq!(
        f.find("badger").await.items.len(),
        3,
        "the ticket and its comment left"
    );

    f.boards
        .delete(f.arc, f.main.id(), f.main.version(), true, &f.person, false)
        .await
        .unwrap();
    f.check_indexes().await;
    let left = f.find("badger").await;
    assert_eq!(
        left.items.len(),
        1,
        "the tickets, comments and notes of the board left"
    );
    assert_eq!(left.items[0].title, "Side note");
}

#[tokio::test]
async fn a_save_that_changes_no_text_does_not_touch_the_index() {
    let f = fixture().await;
    f.ticket(&f.main, "Stable", "same text", &[]).await;
    f.note(&f.main, "Stable", "same body", &[]).await;
    f.question(f.arc, "Stable", "same text", &[]).await;
    let mut connection = f.raw.acquire().await.unwrap();
    for (rewrite, edit) in [
        (
            "UPDATE tickets SET title = title, description = description, acceptance = acceptance, plan = plan, handbook = handbook, updated_at = 5, status = 'planned'",
            "UPDATE tickets SET description = 'other text', updated_at = 6",
        ),
        (
            "UPDATE notes SET title = title, body = body, updated_at = 5",
            "UPDATE notes SET body = 'other body'",
        ),
        (
            "UPDATE questions SET title = title, description = description, decision_text = decision_text, decision_reason = decision_reason, updated_at = 5",
            "UPDATE questions SET description = 'other text'",
        ),
    ] {
        let before = changes(&mut connection).await;
        sqlx::query(rewrite)
            .execute(&mut *connection)
            .await
            .unwrap();
        let rewritten = changes(&mut connection).await - before;
        assert_eq!(rewritten, 1, "only the row itself: {rewrite}");
        sqlx::query(edit).execute(&mut *connection).await.unwrap();
        assert!(
            changes(&mut connection).await - before - rewritten > 1,
            "{edit}"
        );
    }
    drop(connection);
    f.check_indexes().await;
}

#[tokio::test]
async fn the_index_folds_letters_like_the_snippet_does() {
    let f = fixture().await;
    for (title, body) in [
        ("one", "\u{c4}pfel and more"),
        ("two", "Stra\u{df}e is long"),
        ("three", "\u{130}stanbul city"),
        ("four", "\u{212a}elvin scale"),
        ("five", "\u{391}\u{3a3} sigma"),
        ("six", "\u{392}\u{392}\u{3a3} final sigma"),
    ] {
        f.note(&f.main, title, body, &[]).await;
    }
    for (query, title) in [
        ("\u{e4}pfel", "one"),
        ("\u{c4}PFEL", "one"),
        ("stra\u{df}e", "two"),
        ("STRA\u{df}E", "two"),
        ("kelvin", "four"),
        ("stanbul", "three"),
        ("\u{3b1}\u{3c3}", "five"),
        ("\u{392}\u{392}\u{3a3}", "six"),
    ] {
        let found = f.find(query).await;
        let titles: Vec<&str> = found.items.iter().map(|hit| hit.title.as_str()).collect();
        assert_eq!(titles, [title], "{query}");
        let snippet = &found.items[0].snippet;
        assert!(
            snippet.contains(MATCH_START),
            "{query} found but not marked: {snippet}"
        );
    }
    assert!(f.find("strasse").await.items.is_empty());
    assert!(
        f.find("istanbul").await.items.is_empty(),
        "a dotted capital I stays a dotted capital I"
    );
}

#[tokio::test]
async fn the_letters_the_snippet_folds_are_the_letters_the_index_folds() {
    let f = fixture().await;
    let pairs = [
        ('\u{b5}', '\u{3bc}'),
        ('\u{17f}', 's'),
        ('\u{3c2}', '\u{3c3}'),
        ('\u{3d0}', '\u{3b2}'),
        ('\u{3d1}', '\u{3b8}'),
        ('\u{3d5}', '\u{3c6}'),
        ('\u{3d6}', '\u{3c0}'),
        ('\u{3f0}', '\u{3ba}'),
        ('\u{3f1}', '\u{3c1}'),
        ('\u{3f5}', '\u{3b5}'),
        ('\u{1e9b}', '\u{1e61}'),
        ('\u{1fbe}', '\u{3b9}'),
    ];
    for (n, (from, to)) in pairs.into_iter().enumerate() {
        f.note(&f.main, &format!("n{n}"), &format!("qq{from}zz"), &[])
            .await;
        let found = f.find(&format!("qq{to}zz")).await;
        assert_eq!(
            found.items.len(),
            1,
            "the index does not fold {from:?} to {to:?}"
        );
        assert!(
            found.items[0].snippet.contains(MATCH_START),
            "{from:?} not marked"
        );
        f.sql("DELETE FROM notes").await;
    }
}

/// A run row as the journal keeps it; the tests set what the search reads.
struct NewRun<'a> {
    label: &'a str,
    status: &'a str,
    created_at: i64,
    kind: Option<&'a str>,
    subject: Option<&'a str>,
    error: Option<&'a str>,
    abort_reason: Option<&'a str>,
}

impl Default for NewRun<'_> {
    fn default() -> Self {
        Self {
            label: "run",
            status: "succeeded",
            created_at: 1000,
            kind: None,
            subject: None,
            error: None,
            abort_reason: None,
        }
    }
}

fn run_id(n: u128) -> Id<Run> {
    Id::from_uuid(uuid::Uuid::from_u128(n))
}

impl Fixture {
    async fn add_run(&self, n: u128, run: &NewRun<'_>) {
        sqlx::query(
            "INSERT INTO runs (id, label, status, created_at, kind, subject_key, error, \
             abort_reason) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(uuid::Uuid::from_u128(n))
        .bind(run.label)
        .bind(run.status)
        .bind(run.created_at)
        .bind(run.kind)
        .bind(run.subject)
        .bind(run.error)
        .bind(run.abort_reason)
        .execute(&self.raw)
        .await
        .unwrap();
    }

    async fn runs_named(
        &self,
        q: &str,
        change: impl FnOnce(&mut SearchRequest<'_>),
    ) -> SearchResults {
        let mut asked = SearchRequest {
            q,
            kinds: Some("run"),
            ..SearchRequest::default()
        };
        change(&mut asked);
        self.run(asked).await
    }
}

/// The run of a hit by its id.
fn ids(results: &SearchResults) -> Vec<u128> {
    results.items.iter().map(|hit| hit.id.as_u128()).collect()
}

#[tokio::test]
async fn runs_are_found_by_label_error_or_abort_reason_with_their_subject() {
    let f = fixture().await;
    let ticket = f
        .ticket(&f.side, "Harbour login", "x", &["auth", "ops"])
        .await;
    let question = f.question(f.arc, "Which store?", "x", &["db"]).await;
    f.add_run(
        1,
        &NewRun {
            label: "work ARC-0001",
            status: "failed",
            created_at: 3000,
            kind: Some("work"),
            subject: Some(&ticket),
            error: Some("The harbour gate refused the token"),
            ..NewRun::default()
        },
    )
    .await;
    f.add_run(
        2,
        &NewRun {
            label: "research ARC-Q0001",
            status: "failed",
            created_at: 2000,
            kind: Some("research"),
            subject: Some(&question),
            abort_reason: Some("Ran out of turns at the Harbour"),
            ..NewRun::default()
        },
    )
    .await;
    f.add_run(
        3,
        &NewRun {
            label: "HARBOUR check by hand",
            created_at: 1000,
            ..NewRun::default()
        },
    )
    .await;
    f.add_run(
        4,
        &NewRun {
            label: "quiet",
            ..NewRun::default()
        },
    )
    .await;

    let found = f.runs_named("harbour", |_| ()).await;
    assert_eq!(ids(&found), [1, 2, 3], "newest first");
    assert!(found.more.is_empty());
    let work = &found.items[0];
    assert_eq!(work.kind, SearchKind::Run);
    assert_eq!(work.field, SearchField::Error);
    assert_eq!(work.snippet, mark("The [harbour] gate refused the token"));
    assert_eq!(work.key.as_deref(), Some(ticket.as_str()));
    assert_eq!(work.title, "Harbour login");
    assert_eq!(work.number, None);
    assert_eq!(work.comment_id, None);
    assert_eq!(work.status, SearchStatus::Failed);
    assert_eq!(work.at.as_millis(), 3000);
    assert_eq!(work.project_key.as_deref(), Some("ARC"));
    assert_eq!(work.board_name.as_deref(), Some("Side"));
    assert_eq!(work.labels, ["auth", "ops"]);
    let research = &found.items[1];
    assert_eq!(research.field, SearchField::AbortReason);
    assert_eq!(research.key.as_deref(), Some(question.as_str()));
    assert_eq!(research.title, "Which store?");
    assert_eq!(
        (research.board_id, research.board_name.as_deref()),
        (None, None)
    );
    assert_eq!(research.labels, ["db"]);
    let manual = &found.items[2];
    assert_eq!(manual.field, SearchField::Label);
    assert_eq!(manual.snippet, mark("[HARBOUR] check by hand"));
    assert_eq!(
        manual.title, "HARBOUR check by hand",
        "no subject, the label"
    );
    assert_eq!(manual.key, None);
    assert_eq!(
        (manual.project_id, manual.project_key.as_deref()),
        (None, None)
    );
    assert_eq!(manual.board_id, None);
    assert!(manual.labels.is_empty());
}

#[tokio::test]
async fn a_run_matches_when_its_texts_together_hold_every_word_and_folds_case_like_the_rest() {
    let f = fixture().await;
    f.add_run(
        1,
        &NewRun {
            label: "alpha gate",
            error: Some("beta harbour"),
            created_at: 3,
            ..NewRun::default()
        },
    )
    .await;
    f.add_run(
        2,
        &NewRun {
            label: "alpha",
            error: Some("Gate HARBOUR"),
            abort_reason: Some("harbour gate"),
            created_at: 2,
            ..NewRun::default()
        },
    )
    .await;
    f.add_run(
        3,
        &NewRun {
            label: "Stra\u{df}e \u{3a3}",
            created_at: 1,
            ..NewRun::default()
        },
    )
    .await;
    f.add_run(
        4,
        &NewRun {
            label: "nightly build",
            error: Some("the linker failed"),
            created_at: 0,
            ..NewRun::default()
        },
    )
    .await;
    assert!(f.runs_named("alpha zulu", |_| ()).await.items.is_empty());
    let split = f.runs_named("nightly linker", |_| ()).await;
    assert_eq!(
        ids(&split),
        [4],
        "the words are in the label and in the error"
    );
    assert_eq!(
        split.items[0].field,
        SearchField::Label,
        "the text with most words"
    );
    assert_eq!(split.items[0].snippet, mark("[nightly] build"));
    assert_eq!(ids(&f.runs_named("alpha harbour", |_| ()).await), [1, 2]);
    let found = f.runs_named("harbour GATE", |_| ()).await;
    assert_eq!(ids(&found), [1, 2], "run 1 holds one word in each text");
    assert_eq!(found.items[0].field, SearchField::Label);
    assert_eq!(found.items[0].snippet, mark("alpha [gate]"));
    assert_eq!(
        found.items[1].field,
        SearchField::Error,
        "the first text with every word"
    );
    assert_eq!(found.items[1].snippet, mark("[Gate] [HARBOUR]"));
    let folded = f.runs_named("stra\u{df}e \u{3c3}", |_| ()).await;
    assert_eq!(ids(&folded), [3]);
    assert_eq!(folded.items[0].snippet, mark("[Stra\u{df}e] [\u{3a3}]"));
    assert_eq!(ids(&f.runs_named("ga", |_| ()).await), [1, 2]);
}

#[tokio::test]
async fn runs_follow_the_filters_of_the_search_through_their_ticket_or_question() {
    let f = fixture().await;
    let main = f.ticket(&f.main, "Walrus main", "x", &["UI"]).await;
    let side = f.ticket(&f.side, "Walrus side", "x", &["ui", "db"]).await;
    let zed = f.ticket(&f.other, "Walrus zed", "x", &[]).await;
    let question = f.question(f.arc, "Walrus question", "x", &["ui"]).await;
    let runs = [
        (1, "failed", 100, "work", Some(main.as_str())),
        (2, "succeeded", 200, "work", Some(side.as_str())),
        (3, "timed-out", 300, "work", Some(zed.as_str())),
        (4, "failed", 400, "research", Some(question.as_str())),
        (5, "failed", 500, "work", None),
        (6, "failed", 600, "work", Some("GONE-0009")),
    ];
    for (n, status, at, kind, subject) in runs {
        f.add_run(
            n,
            &NewRun {
                label: "walrus pass",
                status,
                created_at: at,
                kind: Some(kind),
                subject,
                ..NewRun::default()
            },
        )
        .await;
    }
    let all = f.runs_named("walrus", |_| ()).await;
    assert_eq!(ids(&all), [6, 5, 4, 3, 2, 1]);
    assert_eq!(
        all.items[0].title, "walrus pass",
        "a subject that is gone shows the label"
    );
    assert_eq!(all.items[0].key.as_deref(), Some("GONE-0009"));
    assert_eq!(all.items[0].project_id, None);

    let in_project = f
        .search
        .search(&SearchInput {
            request: SearchRequest {
                q: "walrus",
                kinds: Some("run"),
                ..SearchRequest::default()
            },
            project: Some(f.zed),
            board: None,
        })
        .await
        .unwrap();
    assert_eq!(ids(&in_project), [3]);
    let in_arc = f
        .search
        .search(&SearchInput {
            request: request("walrus"),
            project: Some(f.arc),
            board: None,
        })
        .await
        .unwrap();
    let runs_in_arc: Vec<u128> = in_arc
        .items
        .iter()
        .filter(|hit| hit.kind == SearchKind::Run)
        .map(|hit| hit.id.as_u128())
        .collect();
    assert_eq!(
        runs_in_arc,
        [4, 2, 1],
        "the question runs belong to the project"
    );
    let on_board = f
        .search
        .search(&SearchInput {
            request: SearchRequest {
                q: "walrus",
                kinds: Some("run"),
                ..SearchRequest::default()
            },
            project: None,
            board: Some(f.side.id()),
        })
        .await
        .unwrap();
    assert_eq!(
        ids(&on_board),
        [2],
        "a board leaves out the runs of questions"
    );

    let failed = f.runs_named("walrus", |r| r.status = Some("failed")).await;
    assert_eq!(ids(&failed), [6, 5, 4, 1]);
    let two = f
        .runs_named("walrus", |r| r.status = Some("timed-out, succeeded"))
        .await;
    assert_eq!(ids(&two), [3, 2]);
    assert!(
        f.runs_named("walrus", |r| r.status = Some("done"))
            .await
            .items
            .is_empty(),
        "a ticket status picks no run"
    );
    let mixed = f.find("walrus").await;
    assert_eq!(mixed.items.len(), 3 + 1 + 6, "every kind, its runs last");
    assert_eq!(
        mixed.items.last().map(|hit| hit.kind),
        Some(SearchKind::Run)
    );
    let done_or_failed = f
        .run(SearchRequest {
            q: "walrus",
            status: Some("backlog,failed"),
            ..SearchRequest::default()
        })
        .await;
    let kinds: Vec<SearchKind> = done_or_failed.items.iter().map(|hit| hit.kind).collect();
    assert_eq!(
        kinds,
        [
            SearchKind::Ticket,
            SearchKind::Ticket,
            SearchKind::Ticket,
            SearchKind::Run,
            SearchKind::Run,
            SearchKind::Run,
            SearchKind::Run
        ],
        "each kind keeps the statuses it has"
    );

    let ui = f.runs_named("walrus", |r| r.label = Some("UI")).await;
    assert_eq!(
        ids(&ui),
        [4, 2, 1],
        "ticket labels and question tags, any case"
    );
    let both = f.runs_named("walrus", |r| r.label = Some("ui,db")).await;
    assert_eq!(ids(&both), [2]);

    let from = f.runs_named("walrus", |r| r.from = Some(300)).await;
    assert_eq!(ids(&from), [6, 5, 4, 3], "from is inclusive");
    let to = f.runs_named("walrus", |r| r.to = Some(300)).await;
    assert_eq!(ids(&to), [2, 1], "to is exclusive");
}

#[tokio::test]
async fn runs_have_a_limit_and_a_scan_that_say_when_more_are_left() {
    let f = fixture().await;
    for n in 1..=3 {
        f.add_run(
            n,
            &NewRun {
                label: "walrus",
                created_at: i64::try_from(n).unwrap() * 10,
                ..NewRun::default()
            },
        )
        .await;
    }
    let two = f.runs_named("walrus", |r| r.limit = Some(2)).await;
    assert_eq!((ids(&two), two.more), (vec![3, 2], vec![SearchKind::Run]));
    let three = f.runs_named("walrus", |r| r.limit = Some(3)).await;
    assert_eq!((three.items.len(), three.more.is_empty()), (3, true));
    // the same instant: the larger id first
    f.sql("UPDATE runs SET created_at = 5").await;
    let tie = f.runs_named("walrus", |_| ()).await;
    assert_eq!(ids(&tie), [3, 2, 1]);
}

#[tokio::test]
async fn a_search_scans_the_newest_runs_only_and_says_when_it_left_older_ones() {
    let f = fixture().await;
    let cap = i64::try_from(nullradix_store::RUN_SCAN_MAX).unwrap();
    // the oldest run is the only match; `cap` newer runs hold no word
    f.sql(&format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {cap}) \
         INSERT INTO runs (id, label, status, created_at) \
         SELECT randomblob(16), 'quiet', 'succeeded', 1000 + i FROM n"
    ))
    .await;
    f.add_run(
        1,
        &NewRun {
            label: "walrus",
            created_at: 1,
            ..NewRun::default()
        },
    )
    .await;
    let found = f.runs_named("walrus", |_| ()).await;
    assert!(found.items.is_empty(), "the 5001st run is out of reach");
    assert_eq!(found.more, [SearchKind::Run]);
    // one run less in front: the match is the last one scanned
    f.sql("DELETE FROM runs WHERE created_at = 1001").await;
    let found = f.runs_named("walrus", |_| ()).await;
    assert_eq!(ids(&found), [1]);
    assert!(found.more.is_empty());
    // the filters apply before the scan: only the old run passes this time window
    f.sql("INSERT INTO runs (id, label, status, created_at) VALUES (randomblob(16), 'quiet', 'succeeded', 1001)")
        .await;
    let window = f
        .runs_named("walrus", |r| {
            r.from = Some(1);
            r.to = Some(2);
        })
        .await;
    assert_eq!(ids(&window), [1]);
}

/// A clock that moves only when a test or a double moves it.
struct TickClock(AtomicI64);

impl Clock for TickClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

/// How a run of the in-memory logs ends when the budget lets it get that far.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    Read,
    Gone,
    Unreadable,
}

/// Text and size of each line of a run, the first line being number 1.
type Lines = (Fate, Vec<(String, u64)>);

/// Run, `after`, hits and bytes asked of a read.
type Read = (Id<Run>, i64, usize, u64);

/// The output of runs held in memory; reads like the runner does, without files.
struct MemoryLogs {
    lines: Mutex<HashMap<Id<Run>, Lines>>,
    reads: Mutex<Vec<Read>>,
    clock: Arc<TickClock>,
    /// Milliseconds a read of one line costs.
    line_ms: i64,
    /// Milliseconds the read of one run costs once it is done.
    run_ms: i64,
}

impl MemoryLogs {
    fn new(clock: Arc<TickClock>) -> Arc<Self> {
        Arc::new(Self {
            lines: Mutex::default(),
            reads: Mutex::default(),
            clock,
            line_ms: 0,
            run_ms: 0,
        })
    }

    fn put(&self, run: u128, texts: &[&str]) {
        let lines = texts
            .iter()
            .map(|text| ((*text).to_owned(), 10 + text.len() as u64))
            .collect();
        self.lines
            .lock()
            .unwrap()
            .insert(run_id(run), (Fate::Read, lines));
    }

    fn fate(&self, run: u128, fate: Fate) {
        self.lines
            .lock()
            .unwrap()
            .entry(run_id(run))
            .or_insert((fate, Vec::new()))
            .0 = fate;
    }

    /// The runs read, in order, each once per read.
    fn read_runs(&self) -> Vec<u128> {
        self.reads
            .lock()
            .unwrap()
            .iter()
            .map(|(run, ..)| run.as_uuid().as_u128())
            .collect()
    }
}

impl MemoryLogs {
    fn read(&self, scan: &LogScan) -> LogRead {
        let (fate, lines) = self
            .lines
            .lock()
            .unwrap()
            .get(&scan.run)
            .cloned()
            .unwrap_or((Fate::Gone, Vec::new()));
        let mut read = LogRead {
            hits: Vec::new(),
            bytes: 0,
            last_seq: scan.after,
            end: LogEnd::Finished,
        };
        if fate == Fate::Gone {
            read.end = LogEnd::Gone;
            return read;
        }
        let matcher = TextMatcher::new(&scan.query);
        for (index, (text, size)) in lines.iter().enumerate() {
            let seq = i64::try_from(index).unwrap() + 1;
            if seq <= scan.after {
                continue;
            }
            if read.bytes >= scan.bytes {
                break;
            }
            read.bytes += size;
            read.last_seq = seq;
            self.clock.0.fetch_add(self.line_ms, Ordering::SeqCst);
            if let Some(snippet) = matcher.snippet_of(text) {
                read.hits.push(LineHit {
                    seq,
                    at: Some(Timestamp::from_millis(seq * 1000)),
                    snippet,
                });
                if read.hits.len() >= scan.hits {
                    read.end = LogEnd::Hits;
                    return read;
                }
            }
            if (scan.stop)() {
                read.end = LogEnd::Stopped;
                return read;
            }
        }
        // the runner looks at its budget before it asks for the next line, the last one too
        if read.bytes >= scan.bytes {
            read.end = LogEnd::Bytes;
        } else if fate == Fate::Unreadable {
            read.end = LogEnd::Unreadable;
        }
        read
    }
}

#[async_trait::async_trait]
impl RunLogReader for MemoryLogs {
    async fn scan(&self, scan: LogScan) -> Result<LogRead, AppError> {
        self.reads
            .lock()
            .unwrap()
            .push((scan.run, scan.after, scan.hits, scan.bytes));
        let read = self.read(&scan);
        self.clock.0.fetch_add(self.run_ms, Ordering::SeqCst);
        Ok(read)
    }
}

/// A fixture whose log searches read from `logs`, on a clock of its own.
async fn with_logs(budget: LogBudget, line_ms: i64, run_ms: i64) -> (Fixture, Arc<MemoryLogs>) {
    let mut f = fixture().await;
    let clock = Arc::new(TickClock(AtomicI64::new(1_000_000)));
    let mut logs = MemoryLogs::new(clock.clone());
    let inner = Arc::get_mut(&mut logs).unwrap();
    (inner.line_ms, inner.run_ms) = (line_ms, run_ms);
    f.search = SearchService::new(
        f.store.clone(),
        f.store.clone(),
        f.store.clone(),
        logs.clone(),
        clock,
    )
    .with_log_budget(budget);
    (f, logs)
}

impl Fixture {
    async fn logs<'a>(&self, q: &'a str, change: impl FnOnce(&mut LogRequest<'a>)) -> LogResults {
        self.try_logs(q, change).await.unwrap()
    }

    async fn try_logs<'a>(
        &self,
        q: &'a str,
        change: impl FnOnce(&mut LogRequest<'a>),
    ) -> Result<LogResults, AppError> {
        let mut request = LogRequest {
            q,
            ..LogRequest::default()
        };
        change(&mut request);
        self.search
            .search_logs(&LogInput {
                request,
                ..LogInput::default()
            })
            .await
    }
}

fn hit_runs(results: &LogResults) -> Vec<(u128, i64)> {
    results
        .items
        .iter()
        .map(|hit| (hit.run.as_uuid().as_u128(), hit.seq))
        .collect()
}

#[tokio::test]
async fn a_log_search_reads_the_runs_newest_first_and_names_every_hit() {
    let (f, logs) = with_logs(LogBudget::default(), 0, 0).await;
    let ticket = f.ticket(&f.main, "Harbour login", "x", &[]).await;
    let question = f.question(f.arc, "Which store?", "x", &[]).await;
    f.add_run(
        1,
        &NewRun {
            label: "old run",
            created_at: 100,
            kind: Some("work"),
            subject: Some(&ticket),
            ..NewRun::default()
        },
    )
    .await;
    f.add_run(
        2,
        &NewRun {
            label: "research",
            created_at: 200,
            kind: Some("research"),
            subject: Some(&question),
            ..NewRun::default()
        },
    )
    .await;
    f.add_run(
        3,
        &NewRun {
            label: "by hand",
            created_at: 300,
            ..NewRun::default()
        },
    )
    .await;
    logs.put(1, &["start", "the harbour gate opens", "end"]);
    logs.put(2, &["the harbour again"]);
    logs.put(3, &["Harbour gate", "nothing", "harbour only"]);

    let found = f.logs("harbour gate", |_| ()).await;
    assert_eq!(logs.read_runs(), [3, 2, 1]);
    assert_eq!(hit_runs(&found), [(3, 1), (1, 2)]);
    assert_eq!(
        (found.stopped_by, found.before, found.skipped_runs),
        (LogStop::Done, None, 0)
    );
    let by_hand = &found.items[0];
    assert_eq!(
        by_hand.title, "by hand",
        "a run without a subject shows its label"
    );
    assert_eq!(
        (by_hand.subject_key.as_deref(), by_hand.run_kind),
        (None, None)
    );
    assert_eq!(by_hand.snippet, mark("[Harbour] [gate]"));
    assert_eq!(by_hand.at, Some(Timestamp::from_millis(1000)));
    let work = &found.items[1];
    assert_eq!(work.title, "Harbour login", "the title of the ticket");
    assert_eq!(work.subject_key.as_deref(), Some(ticket.as_str()));
    assert_eq!(work.run_kind, Some(RunKind::Work));
    assert_eq!(work.snippet, mark("the [harbour] [gate] opens"));
    let research = f.logs("harbour", |_| ()).await;
    let asked = research
        .items
        .iter()
        .find(|hit| hit.run == run_id(2))
        .unwrap();
    assert_eq!(asked.title, "Which store?");
    assert_eq!(asked.run_kind, Some(RunKind::Research));
    assert_eq!(research.items.len(), 4);
}

#[tokio::test]
async fn a_log_search_reads_only_the_runs_the_filters_pick() {
    let (f, logs) = with_logs(LogBudget::default(), 0, 0).await;
    let main = f.ticket(&f.main, "Main", "x", &["UI"]).await;
    let side = f.ticket(&f.side, "Side", "x", &["ui", "db"]).await;
    let zed = f.ticket(&f.other, "Zed", "x", &[]).await;
    let question = f.question(f.arc, "Question", "x", &["ui"]).await;
    let runs = [
        (1, "failed", 100, Some(main.as_str())),
        (2, "succeeded", 200, Some(side.as_str())),
        (3, "timed-out", 300, Some(zed.as_str())),
        (4, "failed", 400, Some(question.as_str())),
        (5, "failed", 500, None),
    ];
    for (n, status, at, subject) in runs {
        f.add_run(
            n,
            &NewRun {
                status,
                created_at: at,
                subject,
                ..NewRun::default()
            },
        )
        .await;
        logs.put(n, &["walrus"]);
    }
    let read = |reads: Vec<u128>| {
        logs.reads.lock().unwrap().clear();
        reads
    };
    assert_eq!(f.logs("walrus", |_| ()).await.items.len(), 5);
    assert_eq!(read(logs.read_runs()), [5, 4, 3, 2, 1]);
    let scoped = |project, board| LogInput {
        request: LogRequest {
            q: "walrus",
            ..LogRequest::default()
        },
        project,
        board,
    };
    f.search
        .search_logs(&scoped(Some(f.zed), None))
        .await
        .unwrap();
    assert_eq!(read(logs.read_runs()), [3]);
    f.search
        .search_logs(&scoped(Some(f.arc), None))
        .await
        .unwrap();
    assert_eq!(read(logs.read_runs()), [4, 2, 1]);
    f.search
        .search_logs(&scoped(None, Some(f.side.id())))
        .await
        .unwrap();
    assert_eq!(
        read(logs.read_runs()),
        [2],
        "runs of questions have no board"
    );
    f.logs("walrus", |r| r.status = Some("failed")).await;
    assert_eq!(read(logs.read_runs()), [5, 4, 1]);
    f.logs("walrus", |r| r.label = Some("ui")).await;
    assert_eq!(read(logs.read_runs()), [4, 2, 1]);
    f.logs("walrus", |r| (r.from, r.to) = (Some(200), Some(400)))
        .await;
    assert_eq!(read(logs.read_runs()), [3, 2]);
    let none = f.logs("walrus", |r| r.status = Some("backlog")).await;
    assert_eq!((none.items.len(), none.stopped_by), (0, LogStop::Done));
    assert!(logs.read_runs().is_empty(), "no run has a ticket status");
}

#[tokio::test]
async fn a_log_search_that_hits_its_limit_goes_on_after_the_last_line_it_looked_at() {
    let (f, logs) = with_logs(LogBudget::default(), 0, 0).await;
    for n in 1..=3 {
        f.add_run(
            n,
            &NewRun {
                created_at: i64::try_from(n).unwrap() * 100,
                ..NewRun::default()
            },
        )
        .await;
    }
    logs.put(3, &["hit", "miss", "hit", "hit", "hit"]);
    logs.put(2, &["miss"]);
    logs.put(1, &["hit", "hit"]);

    let first = f.logs("hit", |r| r.limit = Some(2)).await;
    assert_eq!(hit_runs(&first), [(3, 1), (3, 3)]);
    assert_eq!(first.stopped_by, LogStop::Hits);
    let cursor = first.before.unwrap();
    assert_eq!(cursor.run(), run_id(3));
    assert_eq!(
        cursor.after(),
        Some(3),
        "the run is cut after its last line looked at"
    );
    let text = cursor.to_string();
    let second = f
        .logs("hit", |r| {
            r.limit = Some(2);
            r.before = Some(&text);
        })
        .await;
    assert_eq!(hit_runs(&second), [(3, 4), (3, 5)], "the same run goes on");
    assert_eq!(second.stopped_by, LogStop::Hits);
    let cursor = second.before.unwrap();
    assert_eq!(cursor.after(), Some(5));
    let text = cursor.to_string();
    let third = f
        .logs("hit", |r| {
            r.limit = Some(2);
            r.before = Some(&text);
        })
        .await;
    assert_eq!(hit_runs(&third), [(1, 1), (1, 2)]);
    assert_eq!(third.stopped_by, LogStop::Hits);
    let text = third.before.unwrap().to_string();
    let last = f.logs("hit", |r| r.before = Some(&text)).await;
    assert_eq!(
        (last.items.len(), last.stopped_by, last.before),
        (0, LogStop::Done, None)
    );
    // the reads: run 3 from the start, again after 3, after 5 (nothing left), then 2 and 1
    let reads: Vec<(u128, i64)> = logs
        .reads
        .lock()
        .unwrap()
        .iter()
        .map(|(run, after, ..)| (run.as_uuid().as_u128(), *after))
        .collect();
    assert_eq!(reads, [(3, 0), (3, 3), (3, 5), (2, 0), (1, 0), (1, 2)]);
}

#[tokio::test]
async fn pages_of_any_size_read_every_run_and_line_once() {
    let (f, logs) = with_logs(LogBudget::default(), 0, 0).await;
    // 250 runs, a third of them at the same instant, to span pages of runs and ties
    for n in 1..=250_u128 {
        f.add_run(
            n,
            &NewRun {
                created_at: i64::try_from(n / 3).unwrap(),
                ..NewRun::default()
            },
        )
        .await;
        logs.put(n, &["hit", "miss", "hit"]);
    }
    logs.put(1, &["hit", "miss", "hit", "needle"]);
    let mut seen: Vec<(u128, i64)> = Vec::new();
    let mut before: Option<String> = None;
    let mut pages = 0;
    loop {
        let page = f
            .logs("hit", |r| {
                r.limit = Some(7);
                r.before = before.as_deref();
            })
            .await;
        seen.extend(hit_runs(&page));
        pages += 1;
        if page.stopped_by == LogStop::Done {
            assert_eq!(page.before, None);
            break;
        }
        assert_eq!(page.stopped_by, LogStop::Hits);
        before = page.before.map(|cursor| cursor.to_string());
    }
    assert_eq!(seen.len(), 500, "two hits in each of 250 runs");
    assert!(pages > 60, "{pages} pages");
    // newest run first, its lines in order, each exactly once
    let mut expected: Vec<(u128, i64)> = Vec::new();
    let mut runs: Vec<u128> = (1..=250).collect();
    runs.sort_by_key(|n| std::cmp::Reverse((n / 3, *n)));
    for n in runs {
        expected.extend([(n, 1), (n, 3)]);
    }
    assert_eq!(seen, expected);
    // one search reads all 250 runs, which take three reads of the database
    logs.reads.lock().unwrap().clear();
    let needle = f.logs("needle", |_| ()).await;
    assert_eq!(hit_runs(&needle), [(1, 4)]);
    assert_eq!(needle.stopped_by, LogStop::Done);
    let mut order: Vec<u128> = (1..=250).collect();
    order.sort_by_key(|n| std::cmp::Reverse((n / 3, *n)));
    assert_eq!(logs.read_runs(), order);
}

#[tokio::test]
async fn the_time_budget_stops_between_runs_and_inside_a_run_and_the_cursor_goes_on_from_there() {
    let budget = LogBudget {
        time: Duration::from_millis(3000),
        ..LogBudget::default()
    };
    // a run costs two seconds to open
    let (f, logs) = with_logs(budget, 0, 2000).await;
    for n in 1..=4 {
        f.add_run(
            n,
            &NewRun {
                created_at: i64::try_from(n).unwrap(),
                ..NewRun::default()
            },
        )
        .await;
        logs.put(n, &["hit"]);
    }
    let first = f.logs("hit", |_| ()).await;
    assert_eq!(
        hit_runs(&first),
        [(4, 1), (3, 1)],
        "the third run is out of time"
    );
    assert_eq!(first.stopped_by, LogStop::Time);
    let cursor = first.before.unwrap();
    assert_eq!(
        (cursor.run(), cursor.after()),
        (run_id(3), None),
        "after the last run read"
    );
    let text = cursor.to_string();
    let second = f.logs("hit", |r| r.before = Some(&text)).await;
    assert_eq!(hit_runs(&second), [(2, 1), (1, 1)]);
    assert_eq!(second.stopped_by, LogStop::Done);

    // a line costs a second: the third line of one run uses the budget up
    let (f, logs) = with_logs(budget, 1000, 0).await;
    for n in 1..=2 {
        f.add_run(
            n,
            &NewRun {
                created_at: i64::try_from(n).unwrap(),
                ..NewRun::default()
            },
        )
        .await;
        logs.put(n, &["hit", "hit", "hit", "hit", "hit"]);
    }
    let first = f.logs("hit", |_| ()).await;
    assert_eq!(hit_runs(&first), [(2, 1), (2, 2), (2, 3)]);
    assert_eq!(first.stopped_by, LogStop::Time);
    let cursor = first.before.unwrap();
    assert_eq!((cursor.run(), cursor.after()), (run_id(2), Some(3)));
    let text = cursor.to_string();
    let second = f.logs("hit", |r| r.before = Some(&text)).await;
    assert_eq!(hit_runs(&second), [(2, 4), (2, 5), (1, 1)]);
}

#[tokio::test]
async fn a_time_that_is_up_before_the_first_run_still_reads_it_and_every_page_moves_on() {
    let budget = LogBudget {
        time: Duration::ZERO,
        ..LogBudget::default()
    };
    let (f, logs) = with_logs(budget, 0, 0).await;
    for n in 1..=3 {
        f.add_run(
            n,
            &NewRun {
                created_at: i64::try_from(n).unwrap(),
                ..NewRun::default()
            },
        )
        .await;
        logs.put(n, &["hit a", "hit b"]);
    }
    let mut seen = Vec::new();
    let mut incoming: Option<String> = None;
    for _ in 0..12 {
        let page = f.logs("hit", |r| r.before = incoming.as_deref()).await;
        seen.extend(hit_runs(&page));
        if page.stopped_by == LogStop::Done {
            break;
        }
        assert_eq!(page.stopped_by, LogStop::Time);
        let next = page.before.unwrap().to_string();
        assert_ne!(incoming.as_deref(), Some(next.as_str()), "a page moves on");
        incoming = Some(next);
    }
    assert_eq!(
        seen,
        [(3, 1), (3, 2), (2, 1), (2, 2), (1, 1), (1, 2)],
        "every line once, however little time there is"
    );
    // the first page alone: one line of the newest run, and a cursor inside that run
    logs.reads.lock().unwrap().clear();
    let first = f.logs("hit", |_| ()).await;
    assert_eq!(hit_runs(&first), [(3, 1)]);
    let cursor = first.before.unwrap();
    assert_eq!((cursor.run(), cursor.after()), (run_id(3), Some(1)));
    assert_eq!(logs.read_runs(), [3]);
}

#[tokio::test]
async fn the_byte_budget_is_shared_by_the_runs_and_the_cursor_goes_on_after_the_last_line() {
    // each line costs 10 bytes more than its text: 14 bytes
    let budget = LogBudget {
        bytes: 30,
        ..LogBudget::default()
    };
    let (f, logs) = with_logs(budget, 0, 0).await;
    for n in 1..=2 {
        f.add_run(
            n,
            &NewRun {
                created_at: i64::try_from(n).unwrap(),
                ..NewRun::default()
            },
        )
        .await;
    }
    logs.put(2, &["hit1"]);
    logs.put(1, &["hit2", "hit3", "hit4"]);
    let first = f.logs("hit", |_| ()).await;
    assert_eq!(hit_runs(&first), [(2, 1), (1, 1), (1, 2)]);
    assert_eq!(first.stopped_by, LogStop::Bytes);
    let cursor = first.before.unwrap();
    assert_eq!((cursor.run(), cursor.after()), (run_id(1), Some(2)));
    let handed: Vec<u64> = logs
        .reads
        .lock()
        .unwrap()
        .iter()
        .map(|read| read.3)
        .collect();
    assert_eq!(handed, [30, 16], "the second run gets what the first left");
    let text = cursor.to_string();
    let second = f.logs("hit", |r| r.before = Some(&text)).await;
    assert_eq!(hit_runs(&second), [(1, 3)]);
    assert_eq!(second.stopped_by, LogStop::Done);

    // a run that fills the budget to its last byte still stops the search after itself
    let budget = LogBudget {
        bytes: 14,
        ..LogBudget::default()
    };
    let (f, logs) = with_logs(budget, 0, 0).await;
    for n in 1..=2 {
        f.add_run(
            n,
            &NewRun {
                created_at: i64::try_from(n).unwrap(),
                ..NewRun::default()
            },
        )
        .await;
        logs.put(n, &["hit!"]);
    }
    let first = f.logs("hit", |_| ()).await;
    assert_eq!(hit_runs(&first), [(2, 1)]);
    assert_eq!(first.stopped_by, LogStop::Bytes);
    let cursor = first.before.unwrap();
    assert_eq!((cursor.run(), cursor.after()), (run_id(2), Some(1)));
}

#[tokio::test]
async fn runs_whose_output_is_gone_or_unreadable_are_counted_and_the_search_goes_on() {
    let (f, logs) = with_logs(LogBudget::default(), 0, 0).await;
    for n in 1..=4 {
        f.add_run(
            n,
            &NewRun {
                created_at: i64::try_from(n).unwrap(),
                ..NewRun::default()
            },
        )
        .await;
    }
    logs.put(4, &["hit"]);
    logs.fate(3, Fate::Gone);
    logs.put(2, &["hit", "broken"]);
    logs.fate(2, Fate::Unreadable);
    logs.put(1, &["hit"]);
    let found = f.logs("hit", |_| ()).await;
    assert_eq!(
        hit_runs(&found),
        [(4, 1), (2, 1), (1, 1)],
        "hits before a fault stay"
    );
    assert_eq!((found.skipped_runs, found.stopped_by), (2, LogStop::Done));
}

#[tokio::test]
async fn a_cursor_whose_run_is_gone_goes_on_with_the_next_older_run() {
    let (f, logs) = with_logs(LogBudget::default(), 0, 0).await;
    for n in 1..=3 {
        f.add_run(
            n,
            &NewRun {
                created_at: i64::try_from(n).unwrap(),
                ..NewRun::default()
            },
        )
        .await;
        logs.put(n, &["hit", "hit"]);
    }
    let cursor = LogCursor::new(Timestamp::from_millis(3), run_id(3), Some(1)).to_string();
    f.sql("DELETE FROM runs WHERE created_at = 3").await;
    let found = f.logs("hit", |r| r.before = Some(&cursor)).await;
    assert_eq!(
        hit_runs(&found),
        [(2, 1), (2, 2), (1, 1), (1, 2)],
        "no line skipped for the lost after"
    );
    let at_run = LogCursor::new(Timestamp::from_millis(2), run_id(2), None).to_string();
    let found = f.logs("hit", |r| r.before = Some(&at_run)).await;
    assert_eq!(
        hit_runs(&found),
        [(1, 1), (1, 2)],
        "a finished run is not read again"
    );
}

#[tokio::test]
async fn bad_requests_to_the_log_search_are_refused_before_any_run_is_read() {
    let (f, logs) = with_logs(LogBudget::default(), 0, 0).await;
    f.add_run(1, &NewRun::default()).await;
    logs.put(1, &["hit"]);
    let refused = |error: AppError, code: &str, field: &str| {
        assert_eq!(error.code(), code);
        assert_eq!(error.fields()[0].field, field);
    };
    refused(
        f.try_logs(" ", |_| ()).await.unwrap_err(),
        "search-query-empty",
        "q",
    );
    refused(
        f.try_logs("a\0b", |_| ()).await.unwrap_err(),
        "search-query-invalid",
        "q",
    );
    refused(
        f.try_logs("hit", |r| r.before = Some("garbage"))
            .await
            .unwrap_err(),
        "search-cursor-invalid",
        "before",
    );
    for limit in [0, 51, -1] {
        refused(
            f.try_logs("hit", |r| r.limit = Some(limit))
                .await
                .unwrap_err(),
            "search-limit-invalid",
            "limit",
        );
    }
    refused(
        f.try_logs("hit", |r| r.status = Some("nonsense"))
            .await
            .unwrap_err(),
        "search-status-invalid",
        "status",
    );
    refused(
        f.try_logs("hit", |r| (r.from, r.to) = (Some(5), Some(5)))
            .await
            .unwrap_err(),
        "search-time-invalid",
        "to",
    );
    let ghost = f
        .search
        .search_logs(&LogInput {
            request: LogRequest {
                q: "hit",
                ..LogRequest::default()
            },
            project: Some(Id::from_uuid(uuid::Uuid::from_u128(9))),
            board: None,
        })
        .await
        .unwrap_err();
    refused(ghost, "search-scope-invalid", "projectId");
    let fits_not = f
        .search
        .search_logs(&LogInput {
            request: LogRequest {
                q: "hit",
                ..LogRequest::default()
            },
            project: Some(f.zed),
            board: Some(f.main.id()),
        })
        .await
        .unwrap_err();
    refused(fits_not, "search-scope-invalid", "boardId");
    assert!(logs.read_runs().is_empty());
}
