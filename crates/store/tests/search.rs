#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    clippy::cloned_ref_to_slice_refs,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read as one story"
)]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::comments::{Author, CommentService};
use nullradix_app::notes::{NewNote, NoteService};
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::{Answer, NewQuestion, QuestionService};
use nullradix_app::search::{SearchInput, SearchService};
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{AppError, ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Actor, Board, Id, MATCH_END, MATCH_START, Project, SearchField, SearchHit, SearchKind,
    SearchRequest, SearchResults,
};
use nullradix_store::Store;

struct Fixture {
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
    _dir: tempfile::TempDir,
}

const PERSON: Author<'static> = Author {
    by_person: true,
    name: None,
    session: None,
};

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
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
        search: SearchService::new(store.clone(), store.clone(), store.clone()),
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
            .create(project, &input, PERSON, &self.person)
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
    assert_eq!(first.project_key, "ARC");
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
