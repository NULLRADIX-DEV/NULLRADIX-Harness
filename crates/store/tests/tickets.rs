#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read from top to bottom"
)]

mod common;

use std::sync::Arc;

use nullradix_app::Change;
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::comments::CommentWrite;
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::{NewQuestion, OpenQuestion, QuestionService, QuestionWrite};
use nullradix_app::tickets::{
    CardSnapshot, NewTicket, PlanInput, Reach, StepGuard, StepPatch, TicketDetail, TicketFilter,
    TicketPatch, TicketRead, TicketRepository, TicketScope, TicketService, TicketSnapshot,
    TicketWrite, WriteOptions,
};
use nullradix_app::worktrees::{WorktreeEntry, WorktreeWrite};
use nullradix_app::{
    AppError, ChangeFeed, ChangeOp, ChangeSignal, Clock, Entity, SystemClock, UuidV7Generator,
};
use nullradix_domain::{
    Actor, Board, Column, Id, Priority, Project, Step, TicketKey, TicketStatus, Timestamp, Version,
};
use nullradix_domain::{
    Comment, DependencyIndex, HistoryEntry, ProjectKey, Question, QuestionKey, Repository,
    Research, Runner, Ticket, Tombstone, Worktree, WorktreeBranch, WorktreeDraft, WorktreePath,
    WorktreePurpose,
};
use nullradix_store::Store;
use tokio::sync::watch::Receiver;

struct Fixture {
    tickets: TicketService,
    boards: BoardService,
    projects: ProjectService,
    person: Actor,
    store: Arc<Store>,
    head: Receiver<i64>,
    local: Id<Runner>,
}

const AGENT: WriteOptions = WriteOptions {
    by_person: false,
    force: false,
    allow_duplicate: false,
    from_agent: false,
};
const PERSON: WriteOptions = WriteOptions {
    by_person: true,
    force: false,
    allow_duplicate: false,
    from_agent: false,
};
const FROM_AGENT: WriteOptions = WriteOptions {
    by_person: false,
    force: false,
    allow_duplicate: false,
    from_agent: true,
};

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let head = signal.subscribe();
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let runners = common::runners(&store, &signal).await;
    let local = runners.local().id();
    Fixture {
        tickets: TicketService::new(
            store.clone(),
            store.clone(),
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
        boards: BoardService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            runners,
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
        projects: ProjectService::new(store.clone(), clock, ids, signal),
        person,
        store,
        head,
        local,
    }
}

impl Fixture {
    async fn board(&self, key: &str) -> (Project, Board) {
        let project = self.projects.create(key, key).await.unwrap();
        let board = self
            .boards
            .create(project.id(), "Main", &self.person)
            .await
            .unwrap()
            .board;
        (project, board)
    }

    async fn create(
        &self,
        board: &Board,
        input: NewTicket,
        options: WriteOptions,
    ) -> Result<String, String> {
        self.tickets
            .create(board.project(), board.id(), &input, &self.person, options)
            .await
            .map(|view| view.ticket.key().to_string())
            .map_err(|error| error.code().to_owned())
    }

    async fn update(
        &self,
        key: &str,
        patch: TicketPatch,
        version: i64,
        options: WriteOptions,
    ) -> Result<TicketDetail, String> {
        self.tickets
            .update(
                key,
                &patch,
                &self.person,
                Version::parse(version).unwrap(),
                options,
            )
            .await
            .map_err(|error| error.code().to_owned())
    }

    /// The id of step `number` of the ticket, as a caller reads it before a change.
    async fn step(&self, key: &str, number: usize) -> Id<Step> {
        self.tickets.get(key).await.unwrap().steps[number - 1].id
    }

    async fn keys(&self, filter: TicketFilter) -> Vec<String> {
        self.tickets
            .list(&filter)
            .await
            .unwrap()
            .into_iter()
            .map(|view| view.ticket.key().to_string())
            .collect()
    }
}

fn titled(title: &str) -> NewTicket {
    NewTicket {
        title: title.to_owned(),
        ..NewTicket::default()
    }
}

#[tokio::test]
async fn new_tickets_get_the_next_number_and_the_legacy_defaults() {
    let mut fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let (_, other) = fx.board("ZED").await;
    fx.head.borrow_and_update();

    let view = fx
        .tickets
        .create(
            board.project(),
            board.id(),
            &titled("  First  "),
            &fx.person,
            AGENT,
        )
        .await
        .unwrap();
    assert!(fx.head.has_changed().unwrap());
    let record = view.ticket.record();
    assert_eq!(record.key.to_string(), "ARC-0001");
    assert_eq!(record.title.as_str(), "First");
    assert_eq!(
        (record.status, record.priority, record.needs_planning),
        (TicketStatus::Backlog, Priority::Normal, true)
    );
    assert_eq!(view.column, Column::Backlog);
    assert_eq!(view.created_by_name, "anna");

    assert_eq!(
        fx.create(&board, titled("Second"), AGENT).await,
        Ok(String::from("ARC-0002"))
    );
    assert_eq!(
        fx.create(&other, titled("First"), AGENT).await,
        Ok(String::from("ZED-0001"))
    );
    let feed = fx.store.changes_since(0, 100).await.unwrap();
    let last = feed.last().unwrap();
    assert_eq!((last.entity, last.op), (Entity::Ticket, ChangeOp::Insert));

    let detail = fx.tickets.get("arc-1").await.unwrap();
    assert_eq!(detail.view, view);
    assert_eq!(detail.history.len(), 1);
    let created = &detail.history[0];
    assert_eq!(
        (
            created.field.as_str(),
            created.from.as_deref(),
            created.to.as_deref()
        ),
        ("status", None, Some("backlog"))
    );
    assert_eq!(
        (created.note.as_deref(), created.actor_name.as_str()),
        (Some("created"), "anna")
    );
    let boards = fx.boards.list(None).await.unwrap();
    assert_eq!(boards[0].open_tickets, 2);
}

/// Inputs refused on create, each with the code naming why.
fn refused_inputs() -> Vec<(NewTicket, &'static str)> {
    vec![
        (titled(" "), "title-empty"),
        (titled(&"x".repeat(401)), "value-too-long"),
        (
            NewTicket {
                labels: vec!["x".repeat(101)],
                ..titled("Labels")
            },
            "value-too-long",
        ),
        (
            NewTicket {
                depends_on: vec![String::from("nope")],
                ..titled("Bad key")
            },
            "ticket-id-invalid",
        ),
        (
            NewTicket {
                depends_on: vec![String::from("ARC-9")],
                ..titled("Unknown")
            },
            "dependency-unknown",
        ),
        (
            NewTicket {
                target_branch: Some(String::from("ticket/ARC-1")),
                ..titled("Branch")
            },
            "target-branch-invalid",
        ),
        (
            NewTicket {
                status: Some(String::from("not-needed")),
                ..titled("Unneeded")
            },
            "not-needed-human-only",
        ),
        (
            NewTicket {
                status: Some(String::from("waiting")),
                ..titled("Waiting")
            },
            "status-invalid",
        ),
        (
            NewTicket {
                priority: Some(String::from("critical")),
                ..titled("Critical")
            },
            "priority-invalid",
        ),
        (
            NewTicket {
                depends_on: vec![String::from("arc-1")],
                ..titled("Itself")
            },
            "dependency-self",
        ),
        (
            NewTicket {
                status: Some(String::from("done")),
                acceptance: Some(String::from("  ")),
                ..titled("Done")
            },
            "acceptance-missing",
        ),
    ]
}

#[tokio::test]
async fn refused_tickets_take_no_number_and_leave_no_trace() {
    let fx = fixture().await;
    let (project, board) = fx.board("ARC").await;
    let cases = refused_inputs();
    for (input, code) in cases {
        assert_eq!(fx.create(&board, input, AGENT).await, Err(code.to_owned()));
    }
    let missing: Id<Project> = Id::from_uuid(uuid::Uuid::from_u128(9));
    let error = fx
        .tickets
        .create(missing, board.id(), &titled("Lost"), &fx.person, AGENT)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "project-not-found");
    let (_, foreign) = fx.board("ZED").await;
    let error = fx
        .tickets
        .create(
            project.id(),
            foreign.id(),
            &titled("Lost"),
            &fx.person,
            AGENT,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "board-not-found");

    assert_eq!(
        fx.create(&board, titled("Fine"), AGENT).await,
        Ok(String::from("ARC-0001"))
    );
    let tickets = fx.store.changes_since(0, 100).await.unwrap();
    assert_eq!(
        tickets
            .iter()
            .filter(|change| change.entity == Entity::Ticket)
            .count(),
        1
    );
}

#[tokio::test]
async fn open_tickets_with_the_same_title_are_refused_unless_allowed() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let (_, other) = fx.board("ZED").await;
    fx.create(&board, titled("Login page"), AGENT)
        .await
        .unwrap();

    let error = fx
        .tickets
        .create(
            board.project(),
            board.id(),
            &titled(" LOGIN page "),
            &fx.person,
            AGENT,
        )
        .await
        .unwrap_err();
    assert_eq!(
        (error.code(), error.existing()),
        ("ticket-duplicate", Some("ARC-0001"))
    );
    let allowed = WriteOptions {
        allow_duplicate: true,
        from_agent: false,
        ..AGENT
    };
    assert!(
        fx.create(&board, titled("Login page"), allowed)
            .await
            .is_ok()
    );
    assert!(fx.create(&other, titled("Login page"), AGENT).await.is_ok());
    // with two open twins the lowest number is named; case folds beyond ASCII too
    let again = fx
        .tickets
        .create(
            board.project(),
            board.id(),
            &titled("login PAGE"),
            &fx.person,
            AGENT,
        )
        .await
        .unwrap_err();
    assert_eq!(again.existing(), Some("ARC-0001"));
    fx.create(&board, titled("\u{c4}rger im \u{d6}l"), AGENT)
        .await
        .unwrap();
    let folded = fx
        .tickets
        .create(
            board.project(),
            board.id(),
            &titled("\u{e4}RGER IM \u{f6}L"),
            &fx.person,
            AGENT,
        )
        .await
        .unwrap_err();
    assert_eq!(
        (folded.code(), folded.existing()),
        ("ticket-duplicate", Some("ARC-0003"))
    );

    let done = NewTicket {
        status: Some(String::from("done")),
        acceptance: Some(String::from("It works")),
        ..titled("Logout")
    };
    fx.create(&board, done, PERSON).await.unwrap();
    assert!(fx.create(&board, titled("Logout"), AGENT).await.is_ok());
}

#[tokio::test]
async fn renaming_a_ticket_replaces_its_duplicate_title() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let key = fx.create(&board, titled("Before"), AGENT).await.unwrap();
    let rename = TicketPatch {
        title: Some(String::from("After")),
        ..TicketPatch::default()
    };
    fx.update(&key, rename, 1, PERSON).await.unwrap();
    assert_eq!(
        fx.create(&board, titled("AFTER"), AGENT).await,
        Err(String::from("ticket-duplicate"))
    );
    fx.create(&board, titled("Before"), AGENT).await.unwrap();
}

#[tokio::test]
async fn dependencies_decide_columns_locks_and_what_unlocks() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("Base"), AGENT).await.unwrap();
    let waiting = NewTicket {
        depends_on: vec![String::from("arc-1"), String::from("ARC-0001")],
        ..titled("On top")
    };
    fx.create(&board, waiting, AGENT).await.unwrap();

    let top = fx.tickets.get("ARC-2").await.unwrap().view;
    assert_eq!(top.ticket.record().depends_on.len(), 1);
    assert_eq!(top.column, Column::Waiting);
    let base = fx.tickets.get("ARC-1").await.unwrap().view;
    assert_eq!(top.depends_open, [base.ticket.key().clone()]);
    assert_eq!(base.dependents, [top.ticket.key().clone()]);
    assert_eq!(base.unlocks, base.dependents);

    let started = NewTicket {
        depends_on: vec![String::from("ARC-1")],
        status: Some(String::from("in-progress")),
        ..titled("Started")
    };
    assert_eq!(
        fx.create(&board, started.clone(), PERSON).await,
        Err(String::from("dependency-open"))
    );
    let forced = WriteOptions {
        force: true,
        ..AGENT
    };
    assert_eq!(
        fx.create(&board, started, forced).await,
        Ok(String::from("ARC-0003"))
    );
    let not_needed = NewTicket {
        status: Some(String::from("not-needed")),
        ..titled("Unneeded")
    };
    assert!(fx.create(&board, not_needed, PERSON).await.is_ok());
}

#[tokio::test]
async fn lists_filter_and_keep_the_display_order() {
    let fx = fixture().await;
    let (project, board) = fx.board("ARC").await;
    let (_, other) = fx.board("ZED").await;
    for (title, priority, labels) in [
        ("Low one", "low", vec![String::from("ui")]),
        ("Urgent one", "urgent", Vec::new()),
        ("Needle in text", "normal", vec![String::from("ui, api")]),
    ] {
        let input = NewTicket {
            priority: Some(priority.to_owned()),
            labels,
            ..titled(title)
        };
        fx.create(&board, input, AGENT).await.unwrap();
    }
    let planned = NewTicket {
        status: Some(String::from("planned")),
        needs_planning: Some(false),
        ..titled("Planned")
    };
    fx.create(&board, planned, AGENT).await.unwrap();
    fx.create(&other, titled("Elsewhere"), AGENT).await.unwrap();

    let all = fx.keys(TicketFilter::default()).await;
    assert_eq!(
        all,
        ["ARC-0002", "ZED-0001", "ARC-0003", "ARC-0001", "ARC-0004"]
    );
    let on_board = TicketScope {
        board: Some(board.id()),
        ..TicketScope::default()
    };
    let scoped = |filter: TicketFilter| TicketFilter {
        scope: on_board,
        ..filter
    };
    assert_eq!(fx.keys(scoped(TicketFilter::default())).await.len(), 4);
    let label = TicketFilter {
        label: Some(String::from("ui")),
        ..TicketFilter::default()
    };
    assert_eq!(fx.keys(scoped(label)).await, ["ARC-0003", "ARC-0001"]);
    let query = TicketFilter {
        query: Some(String::from("NEEDLE")),
        ..TicketFilter::default()
    };
    assert_eq!(fx.keys(query).await, ["ARC-0003"]);
    let by_key = TicketFilter {
        query: Some(String::from("zed-0001")),
        ..TicketFilter::default()
    };
    assert_eq!(fx.keys(by_key).await, ["ZED-0001"]);
    let columns = TicketFilter {
        columns: Some(vec![Column::Planned]),
        needs_planning: Some(false),
        ..TicketFilter::default()
    };
    assert_eq!(fx.keys(columns).await, ["ARC-0004"]);
    let in_project = TicketFilter {
        scope: TicketScope {
            project: Some(project.id()),
            board: None,
        },
        assignee: Some(String::from("nobody")),
        ..TicketFilter::default()
    };
    assert_eq!(fx.keys(in_project).await, Vec::<String>::new());

    let missing = TicketFilter {
        scope: TicketScope {
            board: Some(Id::from_uuid(uuid::Uuid::from_u128(9))),
            ..TicketScope::default()
        },
        ..TicketFilter::default()
    };
    let error = fx.tickets.list(&missing).await.unwrap_err();
    assert_eq!(error.code(), "board-not-found");
}

#[tokio::test]
async fn tickets_are_found_by_loose_keys_only() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("One"), AGENT).await.unwrap();
    assert!(fx.tickets.get(" arc-0001 ").await.is_ok());
    assert_eq!(
        fx.tickets.get("ARC-2").await.unwrap_err().code(),
        "ticket-not-found"
    );
    assert_eq!(
        fx.tickets.get("ARC").await.unwrap_err().code(),
        "ticket-id-invalid"
    );
}

#[tokio::test]
async fn boards_go_with_their_tickets_and_open_ones_only_when_asked() {
    let fx = fixture().await;
    let (project, board) = fx.board("ARC").await;
    let other = fx
        .boards
        .create(project.id(), "Other", &fx.person)
        .await
        .unwrap()
        .board;
    fx.create(&board, titled("Open"), AGENT).await.unwrap();
    let done = NewTicket {
        status: Some(String::from("done")),
        acceptance: Some(String::from("works")),
        ..titled("Done")
    };
    fx.create(&board, done, PERSON).await.unwrap();
    let waiting = NewTicket {
        depends_on: vec![String::from("ARC-1"), String::from("ARC-2")],
        ..titled("Elsewhere")
    };
    fx.create(&other, waiting, AGENT).await.unwrap();

    let error = fx
        .boards
        .delete(
            project.id(),
            board.id(),
            board.version(),
            false,
            &fx.person,
            false,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "board-has-open-tickets");
    assert!(error.message().contains("ARC-0001"));
    assert!(!error.message().contains("ARC-0002"));

    let deleted = fx
        .boards
        .delete(
            project.id(),
            board.id(),
            board.version(),
            true,
            &fx.person,
            false,
        )
        .await
        .unwrap();
    let deleted: Vec<String> = deleted.iter().map(ToString::to_string).collect();
    assert_eq!(deleted, ["ARC-0001", "ARC-0002"]);
    assert_eq!(
        fx.tickets.get("ARC-1").await.unwrap_err().code(),
        "ticket-not-found"
    );
    let survivor = fx.tickets.get("ARC-3").await.unwrap();
    let record = survivor.view.ticket.record();
    assert_eq!((record.depends_on.len(), record.version.value()), (0, 3));
    let notes: Vec<Option<&str>> = survivor
        .history
        .iter()
        .map(|line| line.note.as_deref())
        .collect();
    assert_eq!(
        notes,
        [
            Some("created"),
            Some("dependency deleted"),
            Some("dependency deleted")
        ]
    );
    let boards = fx.boards.list(None).await.unwrap();
    assert_eq!(boards.len(), 1);

    let empty = fx
        .boards
        .create(project.id(), "Done only", &fx.person)
        .await
        .unwrap()
        .board;
    let finished = NewTicket {
        status: Some(String::from("not-needed")),
        ..titled("Dropped")
    };
    fx.create(&empty, finished, PERSON).await.unwrap();
    let gone = fx
        .boards
        .delete(
            project.id(),
            empty.id(),
            empty.version(),
            false,
            &fx.person,
            false,
        )
        .await
        .unwrap();
    assert_eq!(gone.len(), 1);
}

fn patch() -> TicketPatch {
    TicketPatch::default()
}

#[tokio::test]
async fn updates_check_locks_and_versions_like_legacy() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("Base"), AGENT).await.unwrap();
    fx.create(&board, titled("Top"), AGENT).await.unwrap();

    let nothing = fx.update("ARC-1", patch(), 1, AGENT).await;
    assert_eq!(nothing.unwrap_err(), "nothing-changed");
    let stale = TicketPatch {
        title: Some(String::from("Again")),
        ..patch()
    };
    assert_eq!(
        fx.update("ARC-1", stale, 2, AGENT).await.unwrap_err(),
        "version-conflict"
    );
    let first = TicketPatch {
        depends_on: Some(vec![String::from("ARC-2")]),
        ..patch()
    };
    fx.update("ARC-1", first, 1, AGENT).await.unwrap();
    let back = TicketPatch {
        depends_on_add: Some(vec![String::from("ARC-1")]),
        ..patch()
    };
    assert_eq!(
        fx.update("ARC-2", back, 1, AGENT).await.unwrap_err(),
        "dependency-cycle"
    );
    let start = TicketPatch {
        status: Some(String::from("in-progress")),
        ..patch()
    };
    let locked = fx.update("ARC-1", start.clone(), 2, PERSON).await;
    assert_eq!(locked.unwrap_err(), "dependency-open");
    let forced = WriteOptions {
        force: true,
        ..AGENT
    };
    let started = fx.update("ARC-1", start, 2, forced).await.unwrap();
    let record = started.view.ticket.record();
    assert_eq!(
        (record.status, record.version.value()),
        (TicketStatus::InProgress, 3)
    );

    // a change without effect writes nothing, but a stale version still fails
    let same = TicketPatch {
        title: Some(String::from("Base")),
        ..patch()
    };
    let kept = fx.update("ARC-1", same.clone(), 3, AGENT).await.unwrap();
    assert_eq!(kept.view.ticket.record().version.value(), 3);
    assert_eq!(kept.history.len(), 3);
    assert_eq!(
        fx.update("ARC-1", same, 2, AGENT).await.unwrap_err(),
        "version-conflict"
    );
}

#[tokio::test]
async fn a_no_op_update_changes_no_version_and_sends_no_change() {
    let mut fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("One"), AGENT).await.unwrap();
    let same = TicketPatch {
        title: Some(String::from("One")),
        priority: Some(String::from("normal")),
        labels: Some(Vec::new()),
        ..patch()
    };
    fx.head.borrow_and_update();
    let detail = fx.update("ARC-1", same.clone(), 1, AGENT).await.unwrap();
    assert_eq!(detail.view.ticket.record().version, Version::INITIAL);
    assert_eq!(detail.history.len(), 1);
    assert!(!fx.head.has_changed().unwrap());
    let real = TicketPatch {
        priority: Some(String::from("high")),
        ..same
    };
    let changed = fx.update("ARC-1", real, 1, AGENT).await.unwrap();
    assert_eq!(changed.view.ticket.record().version.value(), 2);
    assert!(fx.head.has_changed().unwrap());
}

#[tokio::test]
async fn updates_write_fields_and_move_between_boards_of_one_project() {
    let fx = fixture().await;
    let (project, board) = fx.board("ARC").await;
    fx.create(&board, titled("Base"), AGENT).await.unwrap();
    let fields = TicketPatch {
        assignee: Some(Some(String::from(" claude "))),
        labels: Some(vec![String::from("ui, UI, api")]),
        description: Some(String::from("four")),
        target_branch: Some(Some(String::from("release/2"))),
        ..patch()
    };
    let detail = fx.update("ARC-1", fields, 1, AGENT).await.unwrap();
    let record = detail.view.ticket.record();
    assert_eq!(record.assignee.as_deref(), Some("claude"));
    assert_eq!(record.labels, ["ui", "api"]);
    let fields: Vec<&str> = detail.history[1..]
        .iter()
        .map(|line| line.field.as_str())
        .collect();
    assert_eq!(
        fields,
        ["assignee", "targetBranch", "labels", "description"]
    );
    let cleared = TicketPatch {
        assignee: Some(None),
        target_branch: Some(Some(String::from("  "))),
        ..patch()
    };
    let detail = fx.update("ARC-1", cleared, 2, AGENT).await.unwrap();
    let record = detail.view.ticket.record();
    assert_eq!(
        (record.assignee.as_ref(), record.target_branch.as_ref()),
        (None, None)
    );
    let long = TicketPatch {
        assignee: Some(Some("x".repeat(101))),
        ..patch()
    };
    assert_eq!(
        fx.update("ARC-1", long, 3, AGENT).await.unwrap_err(),
        "value-too-long"
    );

    let (_, foreign) = fx.board("ZED").await;
    let elsewhere = TicketPatch {
        board: Some(foreign.id()),
        ..patch()
    };
    let refused = fx.update("ARC-1", elsewhere, 3, AGENT).await;
    assert_eq!(refused.unwrap_err(), "board-other-project");
    let second = fx
        .boards
        .create(project.id(), "Second", &fx.person)
        .await
        .unwrap()
        .board;
    let moved = TicketPatch {
        board: Some(second.id()),
        ..patch()
    };
    let detail = fx.update("ARC-1", moved, 3, AGENT).await.unwrap();
    let record = detail.view.ticket.record();
    assert_eq!(record.board, second.id());
}

#[tokio::test]
async fn spec_and_areas_are_stored_trimmed_changed_cleared_and_written_to_the_history() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let input = NewTicket {
        spec: Some(String::from(" 001-login ")),
        spec_task: Some(String::from("T012")),
        touches: vec![
            String::from(" src/login "),
            String::from("  "),
            String::from("docs"),
        ],
        consumes: vec![String::from("GET /me")],
        produces: vec![String::from("POST /login, sets a cookie")],
        ..titled("Login")
    };
    fx.create(&board, input, AGENT).await.unwrap();
    let detail = fx.tickets.get("ARC-1").await.unwrap();
    let record = detail.view.ticket.record();
    assert_eq!(record.spec.as_deref(), Some("001-login"));
    assert_eq!(record.spec_task.as_deref(), Some("T012"));
    assert_eq!(record.touches, ["src/login", "docs"]);
    assert_eq!(record.consumes, ["GET /me"]);
    assert_eq!(record.produces, ["POST /login, sets a cookie"]);

    let change = TicketPatch {
        spec: Some(Some(String::from("002-board"))),
        touches: Some(vec![String::from("  ")]),
        produces: Some(vec![String::from("a"), String::from("b")]),
        ..patch()
    };
    let detail = fx.update("ARC-1", change, 1, AGENT).await.unwrap();
    let record = detail.view.ticket.record();
    assert_eq!(record.spec.as_deref(), Some("002-board"));
    assert_eq!(record.spec_task.as_deref(), Some("T012"));
    assert_eq!(record.touches, Vec::<String>::new());
    assert_eq!(record.consumes, ["GET /me"]);
    let written: Vec<(&str, Option<&str>, Option<&str>)> = detail.history[1..]
        .iter()
        .map(|line| {
            (
                line.field.as_str(),
                line.from.as_deref(),
                line.to.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        written,
        [
            ("spec", Some("001-login"), Some("002-board")),
            ("touches", Some(r#"["src/login","docs"]"#), Some("[]")),
            (
                "produces",
                Some(r#"["POST /login, sets a cookie"]"#),
                Some(r#"["a","b"]"#)
            ),
        ]
    );

    let same = TicketPatch {
        spec: Some(Some(String::from("002-board"))),
        produces: Some(vec![String::from(" a "), String::from("b")]),
        ..patch()
    };
    let detail = fx.update("ARC-1", same, 2, AGENT).await.unwrap();
    assert_eq!(detail.view.ticket.record().version.value(), 2, "no change");

    let cleared = TicketPatch {
        spec: Some(None),
        spec_task: Some(Some(String::from("  "))),
        ..patch()
    };
    let detail = fx.update("ARC-1", cleared, 2, AGENT).await.unwrap();
    let record = detail.view.ticket.record();
    assert_eq!(
        (record.spec.as_ref(), record.spec_task.as_ref()),
        (None, None)
    );
    let listed = fx.tickets.list(&TicketFilter::default()).await.unwrap();
    assert_eq!(listed[0].ticket.record().produces, ["a", "b"]);
}

#[tokio::test]
async fn spec_and_areas_are_capped_in_a_field_problem_not_a_database_error() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let long = |count: usize| "x".repeat(count);
    let entries = |count: usize| vec![String::from("x"); count];
    let refused = [
        NewTicket {
            spec: Some(long(201)),
            ..titled("A")
        },
        NewTicket {
            spec_task: Some(long(21)),
            ..titled("B")
        },
        NewTicket {
            touches: vec![long(501)],
            ..titled("C")
        },
        NewTicket {
            consumes: entries(101),
            ..titled("D")
        },
        NewTicket {
            produces: entries(101),
            ..titled("E")
        },
    ];
    for input in refused {
        let title = input.title.clone();
        assert_eq!(
            fx.create(&board, input, AGENT).await,
            Err(String::from("value-too-long")),
            "{title}"
        );
    }
    let fits = NewTicket {
        spec: Some(long(200)),
        spec_task: Some(long(20)),
        touches: vec![long(500)],
        consumes: entries(100),
        produces: entries(100),
        ..titled("Fits")
    };
    fx.create(&board, fits, AGENT).await.unwrap();
    let emoji = "\u{1f600}".repeat(101);
    assert_eq!(
        fx.update(
            "ARC-1",
            TicketPatch {
                spec: Some(Some(emoji)),
                ..patch()
            },
            1,
            AGENT
        )
        .await
        .unwrap_err(),
        "value-too-long",
        "units count as UTF-16, like legacy"
    );
    for change in [
        TicketPatch {
            spec_task: Some(Some(long(21))),
            ..patch()
        },
        TicketPatch {
            touches: Some(entries(101)),
            ..patch()
        },
        TicketPatch {
            consumes: Some(vec![long(501)]),
            ..patch()
        },
    ] {
        assert_eq!(
            fx.update("ARC-1", change, 1, AGENT).await.unwrap_err(),
            "value-too-long"
        );
    }
}

#[tokio::test]
async fn moves_clear_the_block_reason_and_skip_no_ops() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("One"), AGENT).await.unwrap();
    let blocked = TicketPatch {
        status: Some(String::from("blocked")),
        blocked_reason: Some(Some(String::from("waits"))),
        ..patch()
    };
    fx.tickets
        .update("ARC-1", &blocked, &fx.person, Version::INITIAL, AGENT)
        .await
        .unwrap();
    let move_to = |status: Option<&'static str>, acceptance: Option<&'static str>| {
        let fx = &fx;
        async move {
            fx.tickets
                .move_to("ARC-1", status, acceptance, &fx.person, None, PERSON)
                .await
                .map_err(|error| error.code().to_owned())
        }
    };
    assert_eq!(move_to(None, None).await.unwrap_err(), "status-missing");
    let same = move_to(Some("blocked"), None).await.unwrap();
    assert_eq!(same.ticket.record().version.value(), 2);
    assert_eq!(
        move_to(Some("done"), None).await.unwrap_err(),
        "acceptance-missing"
    );
    let done = move_to(Some("done"), Some("It works")).await.unwrap();
    let record = done.ticket.record();
    assert_eq!(
        (record.status, record.blocked_reason.as_ref()),
        (TicketStatus::Done, None)
    );
    assert_eq!(record.version.value(), 3);
    let history = fx.tickets.get("ARC-1").await.unwrap().history;
    let last = history.last().unwrap();
    assert_eq!(last.note.as_deref(), Some("moved"));
    let stale = fx
        .tickets
        .move_to(
            "ARC-1",
            Some("planned"),
            None,
            &fx.person,
            Some(Version::INITIAL),
            AGENT,
        )
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
}

#[tokio::test]
async fn deleted_tickets_free_their_dependents_and_leave_the_numbers_unused() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("Base"), AGENT).await.unwrap();
    let top = NewTicket {
        depends_on: vec![String::from("ARC-1")],
        ..titled("Top")
    };
    fx.create(&board, top, AGENT).await.unwrap();

    let stale = fx
        .tickets
        .delete("ARC-1", &fx.person, Some(Version::INITIAL.next()), false)
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    fx.tickets
        .delete("arc-1", &fx.person, None, false)
        .await
        .unwrap();
    assert_eq!(
        fx.tickets.get("ARC-1").await.unwrap_err().code(),
        "ticket-not-found"
    );
    let top = fx.tickets.get("ARC-2").await.unwrap();
    assert_eq!(top.view.column, Column::Backlog);
    let last = top.history.last().unwrap();
    assert_eq!(
        (
            last.field.as_str(),
            last.from.as_deref(),
            last.to.as_deref()
        ),
        ("dependsOn", Some(r#"["ARC-0001"]"#), Some("[]"))
    );
    assert_eq!(
        fx.create(&board, titled("Next"), AGENT).await,
        Ok(String::from("ARC-0003"))
    );
    let feed = fx.store.changes_since(0, 100).await.unwrap();
    let ops: Vec<ChangeOp> = feed
        .iter()
        .filter(|change| change.entity == Entity::Ticket)
        .map(|change| change.op)
        .collect();
    assert_eq!(
        ops,
        [
            ChangeOp::Insert,
            ChangeOp::Insert,
            ChangeOp::Update,
            ChangeOp::Delete,
            ChangeOp::Insert
        ]
    );
    assert_eq!(
        fx.tickets
            .delete("ARC-1", &fx.person, None, false)
            .await
            .unwrap_err()
            .code(),
        "ticket-not-found"
    );
}

#[tokio::test]
async fn checks_run_in_the_legacy_order_and_skip_blank_dependencies() {
    let fx = fixture().await;
    let (project, board) = fx.board("ARC").await;
    let first = NewTicket {
        depends_on: vec![String::new(), String::from(" ")],
        ..titled("Login page")
    };
    assert_eq!(
        fx.create(&board, first, AGENT).await,
        Ok(String::from("ARC-0001"))
    );
    let blank_entries = NewTicket {
        depends_on: vec![String::from("ARC-1"), String::new()],
        ..titled("Logout")
    };
    assert_eq!(
        fx.create(&board, blank_entries, AGENT).await,
        Ok(String::from("ARC-0002"))
    );

    let duplicate_first = NewTicket {
        labels: vec!["x".repeat(101)],
        ..titled("login PAGE")
    };
    assert_eq!(
        fx.create(&board, duplicate_first, AGENT).await,
        Err(String::from("ticket-duplicate"))
    );
    let dependency_before_branch = NewTicket {
        depends_on: vec![String::from("ARC-99")],
        target_branch: Some(String::from("ticket")),
        ..titled("Lost")
    };
    assert_eq!(
        fx.create(&board, dependency_before_branch, AGENT).await,
        Err(String::from("dependency-unknown"))
    );
    let missing: Id<Board> = Id::from_uuid(uuid::Uuid::from_u128(9));
    let error = fx
        .tickets
        .create(project.id(), missing, &titled(" "), &fx.person, AGENT)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "board-not-found");
}

#[tokio::test]
async fn updates_clear_the_block_reason_and_lock_not_needed_like_legacy() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("One"), AGENT).await.unwrap();
    fx.create(&board, titled("Two"), AGENT).await.unwrap();
    let blocked = TicketPatch {
        status: Some(String::from("blocked")),
        blocked_reason: Some(Some(String::from("waits"))),
        ..patch()
    };
    fx.update("ARC-1", blocked, 1, AGENT).await.unwrap();
    let noted = TicketPatch {
        status: Some(String::from("planned")),
        blocked_reason: Some(Some(String::from("still noted"))),
        ..patch()
    };
    assert_eq!(
        fx.update("ARC-1", noted, 2, AGENT).await.unwrap_err(),
        "blocked-reason-not-blocked"
    );
    let still = fx.tickets.get("ARC-1").await.unwrap();
    assert_eq!(still.view.ticket.record().version.value(), 2);
    assert_eq!(
        still.view.ticket.record().blocked_reason.as_deref(),
        Some("waits")
    );
    let again = TicketPatch {
        status: Some(String::from("blocked")),
        blocked_reason: Some(Some(String::from("waits again"))),
        ..patch()
    };
    let detail = fx.update("ARC-1", again, 2, AGENT).await.unwrap();
    assert_eq!(
        detail.view.ticket.record().blocked_reason.as_deref(),
        Some("waits again")
    );
    let left = TicketPatch {
        status: Some(String::from("backlog")),
        ..patch()
    };
    let detail = fx.update("ARC-1", left, 3, AGENT).await.unwrap();
    let record = detail.view.ticket.record();
    assert_eq!(record.blocked_reason, None);

    let unneeded = TicketPatch {
        status: Some(String::from("not-needed")),
        ..patch()
    };
    let refused = fx.update("ARC-2", unneeded.clone(), 1, AGENT).await;
    assert_eq!(refused.unwrap_err(), "not-needed-human-only");
    fx.update("ARC-2", unneeded, 1, PERSON).await.unwrap();
    let moved = fx
        .tickets
        .move_to("ARC-1", Some("not-needed"), None, &fx.person, None, AGENT)
        .await
        .unwrap_err();
    assert_eq!(moved.code(), "not-needed-human-only");
}

#[tokio::test]
async fn dependency_lists_replace_add_and_remove_in_the_legacy_order() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    for title in ["A", "B", "C", "Top"] {
        fx.create(&board, titled(title), AGENT).await.unwrap();
    }
    let keys = |detail: &TicketDetail| -> Vec<String> {
        detail
            .view
            .ticket
            .record()
            .depends_on
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    let joined = TicketPatch {
        depends_on: Some(vec![String::from("ARC-1, ARC-2")]),
        ..patch()
    };
    let refused = fx.update("ARC-4", joined, 1, AGENT).await;
    assert_eq!(refused.unwrap_err(), "ticket-id-invalid");
    let replaced = TicketPatch {
        depends_on: Some(vec![
            String::from("ARC-1"),
            String::from("ARC-2"),
            String::from("ARC-3"),
        ]),
        depends_on_remove: Some(vec![String::from("arc-2")]),
        ..patch()
    };
    let detail = fx.update("ARC-4", replaced, 1, AGENT).await.unwrap();
    assert_eq!(keys(&detail), ["ARC-0001", "ARC-0003"]);
    let added = TicketPatch {
        depends_on_add: Some(vec![String::from("ARC-2")]),
        ..patch()
    };
    let detail = fx.update("ARC-4", added, 2, AGENT).await.unwrap();
    assert_eq!(keys(&detail), ["ARC-0001", "ARC-0003", "ARC-0002"]);

    fx.tickets
        .delete("ARC-1", &fx.person, None, false)
        .await
        .unwrap();
    let top = fx.tickets.get("ARC-4").await.unwrap();
    let last = top.history.last().unwrap();
    assert_eq!(
        (last.from.as_deref(), last.to.as_deref()),
        (
            Some(r#"["ARC-0003","ARC-0002","ARC-0001"]"#),
            Some(r#"["ARC-0003","ARC-0002"]"#)
        )
    );
}

fn guard(version: i64) -> StepGuard {
    StepGuard {
        version: Some(Version::parse(version).unwrap()),
        expect_text: None,
    }
}

#[tokio::test]
async fn steps_start_with_the_ticket_and_count_on_the_board() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let blank = NewTicket {
        steps: vec![String::from("Write"), String::from(" ")],
        ..titled("Blank step")
    };
    assert_eq!(
        fx.create(&board, blank, AGENT).await,
        Err(String::from("step-empty"))
    );
    let input = NewTicket {
        steps: vec![String::from(" Write "), String::from("Test")],
        ..titled("Stepped")
    };
    fx.create(&board, input, AGENT).await.unwrap();
    let detail = fx.tickets.get("ARC-1").await.unwrap();
    let texts: Vec<&str> = detail.steps.iter().map(|step| step.text.as_str()).collect();
    assert_eq!(texts, ["Write", "Test"]);
    assert_eq!((detail.view.steps.done, detail.view.steps.total), (0, 2));
    assert_eq!(detail.history.len(), 1);

    let checked = fx
        .tickets
        .change_step(
            "ARC-1",
            fx.step("ARC-1", 2).await,
            &StepPatch {
                done: Some(true),
                ..StepPatch::default()
            },
            &guard(1),
            &fx.person,
        )
        .await
        .unwrap();
    assert_eq!(checked.view.ticket.record().version.value(), 2);
    let line = checked.history.last().unwrap();
    assert_eq!(
        (
            line.field.as_str(),
            line.from.as_deref(),
            line.to.as_deref(),
            line.note.as_deref()
        ),
        ("step", Some("2: open"), Some("2: done"), Some("Test"))
    );
    let listed = fx.tickets.list(&TicketFilter::default()).await.unwrap();
    assert_eq!((listed[0].steps.done, listed[0].steps.total), (1, 2));
}

#[tokio::test]
async fn step_changes_follow_the_legacy_guards() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let input = NewTicket {
        steps: vec![String::from("a"), String::from("b")],
        ..titled("Stepped")
    };
    fx.create(&board, input, AGENT).await.unwrap();
    let none = StepGuard::default();
    let code = |result: Result<TicketDetail, nullradix_app::AppError>| {
        result.map(|_| ()).map_err(|error| error.code().to_owned())
    };

    let added = fx
        .tickets
        .add_step("ARC-1", "z", Some("how"), Some(1), &none, &fx.person)
        .await
        .unwrap();
    let texts: Vec<&str> = added.steps.iter().map(|step| step.text.as_str()).collect();
    assert_eq!(texts, ["z", "a", "b"]);
    assert_eq!(added.steps[0].detail.as_deref(), Some("how"));
    let far = fx
        .tickets
        .add_step("ARC-1", "x", None, Some(5), &none, &fx.person)
        .await;
    assert_eq!(code(far), Err(String::from("step-not-found")));
    let stale = fx
        .tickets
        .add_step("ARC-1", "x", None, None, &guard(1), &fx.person)
        .await;
    assert_eq!(code(stale), Err(String::from("version-conflict")));
    let moved_away = StepGuard {
        version: None,
        expect_text: Some(String::from("a")),
    };
    let changed = fx
        .tickets
        .remove_step("ARC-1", fx.step("ARC-1", 1).await, &moved_away, &fx.person)
        .await;
    assert_eq!(code(changed), Err(String::from("step-changed")));

    let nothing = fx
        .tickets
        .change_step(
            "ARC-1",
            fx.step("ARC-1", 1).await,
            &StepPatch::default(),
            &none,
            &fx.person,
        )
        .await;
    assert_eq!(code(nothing), Err(String::from("nothing-changed")));
    let both = StepPatch {
        text: Some(String::from("zz")),
        detail: Some(None),
        done: Some(true),
    };
    let edited = fx
        .tickets
        .change_step("ARC-1", fx.step("ARC-1", 1).await, &both, &none, &fx.person)
        .await
        .unwrap();
    assert_eq!(edited.view.ticket.record().version.value(), 3);
    let notes: Vec<Option<&str>> = edited.history[2..]
        .iter()
        .map(|line| line.note.as_deref())
        .collect();
    assert_eq!(notes, [Some("step edited"), Some("zz")]);
    assert_eq!(
        (edited.steps[0].detail.as_ref(), edited.steps[0].done),
        (None, true)
    );

    let again = StepPatch {
        done: Some(true),
        ..StepPatch::default()
    };
    let same = fx
        .tickets
        .change_step(
            "ARC-1",
            fx.step("ARC-1", 1).await,
            &again,
            &none,
            &fx.person,
        )
        .await
        .unwrap();
    assert_eq!(same.view.ticket.record().version.value(), 3);
}

#[tokio::test]
async fn steps_go_by_id_whatever_their_number() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let input = NewTicket {
        steps: vec![String::from("a"), String::from("b"), String::from("c")],
        ..titled("Stepped")
    };
    fx.create(&board, input, AGENT).await.unwrap();
    let none = StepGuard::default();
    let first = fx.step("ARC-1", 1).await;
    let moved = fx
        .tickets
        .move_step("ARC-1", first, 3, &none, &fx.person)
        .await
        .unwrap();
    let texts: Vec<&str> = moved.steps.iter().map(|step| step.text.as_str()).collect();
    assert_eq!(texts, ["b", "c", "a"]);
    assert_eq!(moved.steps[2].id, first);
    let checked = fx
        .tickets
        .change_step(
            "ARC-1",
            first,
            &StepPatch {
                done: Some(true),
                ..StepPatch::default()
            },
            &none,
            &fx.person,
        )
        .await
        .unwrap();
    let line = checked.history.last().unwrap();
    assert_eq!(line.from.as_deref(), Some("3: open"));
    let removed = fx
        .tickets
        .remove_step("ARC-1", first, &none, &fx.person)
        .await
        .unwrap();
    assert_eq!(removed.steps.len(), 2);
    assert_eq!(
        removed.history.last().unwrap().from.as_deref(),
        Some("3: a")
    );

    let gone = fx
        .tickets
        .change_step("ARC-1", first, &StepPatch::default(), &none, &fx.person)
        .await
        .unwrap_err();
    assert_eq!(gone.code(), "step-not-found");
    let missing = fx
        .tickets
        .change_step("ARC-9", first, &StepPatch::default(), &none, &fx.person)
        .await
        .unwrap_err();
    assert_eq!(missing.code(), "ticket-not-found");
    let stale = StepGuard {
        version: Some(Version::INITIAL),
        expect_text: None,
    };
    let second = fx.step("ARC-1", 1).await;
    let outdated = fx
        .tickets
        .change_step("ARC-1", second, &StepPatch::default(), &stale, &fx.person)
        .await
        .unwrap_err();
    assert_eq!(outdated.code(), "version-conflict");
    let changed = StepGuard {
        version: None,
        expect_text: Some(String::from("z")),
    };
    let conflict = fx
        .tickets
        .change_step("ARC-1", second, &StepPatch::default(), &changed, &fx.person)
        .await
        .unwrap_err();
    assert_eq!(conflict.code(), "step-changed");
}

/// A clock the test moves by hand.
struct HandClock(std::sync::Mutex<i64>);

impl Clock for HandClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(*self.0.lock().unwrap())
    }
}

#[tokio::test]
async fn claims_take_free_tickets_and_release_gives_them_back() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("Base"), AGENT).await.unwrap();
    let top = NewTicket {
        depends_on: vec![String::from("ARC-1")],
        ..titled("Top")
    };
    fx.create(&board, top, AGENT).await.unwrap();
    let claim =
        |key: &'static str, agent: &'static str, status: Option<&'static str>, force: bool| {
            let fx = &fx;
            async move {
                fx.tickets
                    .claim(key, agent, status, &fx.person, None, force, false)
                    .await
                    .map_err(|error| error.code().to_owned())
            }
        };

    assert_eq!(
        claim("ARC-1", " ", None, false).await.unwrap_err(),
        "agent-missing"
    );
    let claimed = claim("ARC-1", "claude", None, false).await.unwrap();
    let record = claimed.ticket.record();
    assert_eq!(
        (record.assignee.as_deref(), record.status),
        (Some("claude"), TicketStatus::InProgress)
    );
    assert_eq!(
        claim("ARC-1", "claude", None, false).await.unwrap_err(),
        "ticket-assigned"
    );
    assert!(claim("ARC-1", "other", Some("blocked"), true).await.is_ok());
    assert_eq!(
        claim("ARC-2", "claude", None, false).await.unwrap_err(),
        "dependency-open"
    );
    let unneeded = claim("ARC-2", "claude", Some("not-needed"), false).await;
    assert_eq!(unneeded.unwrap_err(), "not-needed-human-only");

    let released = fx
        .tickets
        .release("ARC-1", Some("planned"), &fx.person, None, AGENT)
        .await
        .unwrap();
    let record = released.ticket.record();
    assert_eq!(
        (record.assignee.as_ref(), record.status),
        (None, TicketStatus::Planned)
    );
    let history = fx.tickets.get("ARC-1").await.unwrap().history;
    let notes: Vec<Option<&str>> = history.iter().map(|line| line.note.as_deref()).collect();
    assert!(notes.contains(&Some("claimed")) && notes.contains(&Some("released")));
}

#[tokio::test]
async fn a_release_on_a_stale_version_changes_nothing() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("Base"), AGENT).await.unwrap();
    let claimed = fx
        .tickets
        .claim("ARC-1", "claude", None, &fx.person, None, false, false)
        .await
        .unwrap();
    let stale = claimed.ticket.record().version;
    fx.tickets
        .claim(
            "ARC-1",
            "other",
            Some("blocked"),
            &fx.person,
            None,
            true,
            false,
        )
        .await
        .unwrap();
    let refused = fx
        .tickets
        .release("ARC-1", Some("planned"), &fx.person, Some(stale), AGENT)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "version-conflict");
    let record = fx.tickets.get("ARC-1").await.unwrap().view.ticket;
    assert_eq!(record.record().assignee.as_deref(), Some("other"));
    assert_eq!(record.record().status, TicketStatus::Blocked);
}

#[tokio::test]
async fn people_accept_tickets_that_wait_for_them() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let input = NewTicket {
        acceptance: Some(String::from("Reviewed")),
        ..titled("Review me")
    };
    fx.create(&board, input, AGENT).await.unwrap();
    let not_yet = fx.tickets.accept("ARC-1", &fx.person, None, true).await;
    assert_eq!(not_yet.unwrap_err().code(), "accept-not-possible");
    let waiting = TicketPatch {
        status: Some(String::from("blocked")),
        blocked_reason: Some(Some(String::from("Human Interaction: Review before merge"))),
        ..patch()
    };
    fx.update("ARC-1", waiting, 1, AGENT).await.unwrap();
    let accepted = fx
        .tickets
        .accept("ARC-1", &fx.person, None, true)
        .await
        .unwrap();
    let record = accepted.ticket.record();
    assert_eq!(
        (record.status, record.blocked_reason.as_ref()),
        (TicketStatus::Done, None)
    );

    let bare = NewTicket {
        status: Some(String::from("blocked")),
        ..titled("No acceptance")
    };
    fx.create(&board, bare, AGENT).await.unwrap();
    let reason = TicketPatch {
        blocked_reason: Some(Some(String::from("Human Interaction"))),
        ..patch()
    };
    fx.update("ARC-2", reason, 1, AGENT).await.unwrap();
    let refused = fx.tickets.accept("ARC-2", &fx.person, None, true).await;
    assert_eq!(refused.unwrap_err().code(), "acceptance-missing");
}

#[tokio::test]
async fn plans_and_planning_claims_follow_the_legacy_rules() {
    let fx = fixture().await;
    let clock = Arc::new(HandClock(std::sync::Mutex::new(
        SystemClock.now().as_millis(),
    )));
    let tickets = TicketService::new(
        fx.store.clone(),
        fx.store.clone(),
        clock.clone(),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    let (_, board) = fx.board("ARC").await;
    for title in ["One", "Two"] {
        fx.create(&board, titled(title), AGENT).await.unwrap();
    }
    let peek = tickets
        .next_planning(TicketScope::default(), None, &fx.person, false)
        .await
        .unwrap();
    assert_eq!(peek.unwrap().ticket.key().to_string(), "ARC-0001");
    let first = tickets
        .next_planning(TicketScope::default(), Some("planner"), &fx.person, false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.ticket.key().to_string(), "ARC-0001");
    let second = tickets
        .next_planning(TicketScope::default(), Some("other"), &fx.person, false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.ticket.key().to_string(), "ARC-0002");
    let taken = tickets
        .claim_planning("ARC-1", "other", &fx.person, false)
        .await;
    assert_eq!(taken.unwrap_err().code(), "plan-claimed");
    tickets
        .claim_planning("ARC-1", "planner", &fx.person, false)
        .await
        .unwrap();
    *clock.0.lock().unwrap() += 15 * 60 * 1000;
    tickets
        .claim_planning("ARC-1", "other", &fx.person, false)
        .await
        .unwrap();
    tickets
        .release_planning("ARC-1", "planner", &fx.person, false)
        .await
        .unwrap();
    let still = tickets.get("ARC-1").await.unwrap().view;
    let owner = still
        .ticket
        .record()
        .planning_claim
        .as_ref()
        .map(|(name, _)| name.as_str());
    assert_eq!(owner, Some("other"));

    let empty = tickets
        .plan("ARC-1", &PlanInput::default(), &fx.person, PERSON)
        .await;
    assert_eq!(empty.unwrap_err().code(), "plan-empty");
    let plan = PlanInput {
        plan: Some(String::from("Do it")),
        diagram: Some(String::from("```mermaid\ngraph TD\n```")),
        acceptance: Some(String::from("  ")),
        ..PlanInput::default()
    };
    let planned = tickets
        .plan("ARC-1", &plan, &fx.person, PERSON)
        .await
        .unwrap();
    let record = planned.ticket.record();
    assert_eq!(
        (record.status, record.needs_planning),
        (TicketStatus::Planned, false)
    );
    assert_eq!(
        (record.diagram.as_str(), record.acceptance.as_str()),
        ("graph TD", "")
    );
    assert_eq!(record.planning_claim, None);
    assert_eq!(
        record.planned.as_ref().map(|(name, _)| name.as_str()),
        Some("anna")
    );
    let history = tickets.get("ARC-1").await.unwrap().history;
    let last = history.last().unwrap();
    assert_eq!(last.note.as_deref(), Some("planned"));
    // the claim on ARC-2 is fifteen minutes old by now; ARC-2 is free again
    let next = tickets
        .next_planning(TicketScope::default(), None, &fx.person, false)
        .await
        .unwrap();
    assert_eq!(next.unwrap().ticket.key().to_string(), "ARC-0002");
}

#[tokio::test]
async fn an_agent_plans_only_into_planned_blocked_or_in_planning() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("One"), AGENT).await.unwrap();
    let agent = Actor::new(
        fx.person.id(),
        nullradix_domain::ActorKind::Session,
        fx.person.name().clone(),
        SystemClock.now(),
    );
    for status in ["backlog", "in-progress", "done", "not-needed"] {
        let input = PlanInput {
            plan: Some(String::from("Do it")),
            status: Some(status.to_owned()),
            ..PlanInput::default()
        };
        let refused = fx.tickets.plan("ARC-1", &input, &agent, FROM_AGENT).await;
        assert_eq!(
            refused.unwrap_err().code(),
            "plan-status-denied",
            "{status}"
        );
    }
    for status in ["planned", "blocked", "in-planning"] {
        let input = PlanInput {
            plan: Some(String::from("Do it")),
            status: Some(status.to_owned()),
            ..PlanInput::default()
        };
        fx.tickets
            .plan("ARC-1", &input, &agent, FROM_AGENT)
            .await
            .unwrap();
    }
    // the gate reads the request headers, not the author kind
    let input = PlanInput {
        plan: Some(String::from("Do it")),
        status: Some(String::from("done")),
        acceptance: Some(String::from("It works")),
        ..PlanInput::default()
    };
    let named_outside_a_session = fx
        .tickets
        .plan("ARC-1", &input, &fx.person, FROM_AGENT)
        .await;
    assert_eq!(
        named_outside_a_session.unwrap_err().code(),
        "plan-status-denied"
    );
    fx.tickets
        .plan("ARC-1", &input, &agent, AGENT)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_plan_text_above_the_cap_is_a_field_problem_and_one_at_the_cap_is_kept() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("One"), AGENT).await.unwrap();
    let at_cap = "x".repeat(nullradix_app::tickets::PLAN_TEXT_MAX);
    let over = format!("{at_cap}x");
    for field in ["plan", "handbook", "diagram", "acceptance"] {
        let mut input = PlanInput {
            plan: Some(String::from("Do it")),
            ..PlanInput::default()
        };
        let text = Some(over.clone());
        match field {
            "plan" => input.plan = text,
            "handbook" => input.handbook = text,
            "diagram" => input.diagram = text,
            _ => input.acceptance = text,
        }
        let refused = fx.tickets.plan("ARC-1", &input, &fx.person, PERSON).await;
        assert_eq!(refused.unwrap_err().code(), "value-too-long", "{field}");
    }
    let input = PlanInput {
        plan: Some(at_cap.clone()),
        ..PlanInput::default()
    };
    let planned = fx
        .tickets
        .plan("ARC-1", &input, &fx.person, PERSON)
        .await
        .unwrap();
    assert_eq!(planned.ticket.record().plan, at_cap);
}

/// Hands out the store's writes, but lets a rival change ARC-1 just before the first one.
struct Rival {
    store: Arc<Store>,
    moves_to: Option<Id<Board>>,
    armed: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl TicketRepository for Rival {
    async fn begin(&self) -> Result<Box<dyn TicketWrite>, AppError> {
        if self.armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
            let mut write = TicketRepository::begin(self.store.as_ref()).await?;
            let key = TicketKey::parse("ARC-1").unwrap();
            let before = write.ticket(&key).await?.unwrap();
            let mut after = before.record().clone();
            match self.moves_to {
                Some(board) => after.board = board,
                None => after.planning_claim = Some((String::from("rival"), SystemClock.now())),
            }
            let revised = before.revised(after, SystemClock.now());
            write.update(&revised, before.record().version, &[]).await?;
            write.commit().await?;
        }
        TicketRepository::begin(self.store.as_ref()).await
    }

    async fn list(&self, scope: TicketScope) -> Result<TicketSnapshot, AppError> {
        self.store.list(scope).await
    }

    async fn get(&self, key: &TicketKey) -> Result<Option<TicketRead>, AppError> {
        self.store.get(key).await
    }

    async fn cards(&self, scope: TicketScope) -> Result<CardSnapshot, AppError> {
        self.store.cards(scope).await
    }
}

#[tokio::test]
async fn the_planning_queue_checks_again_under_the_write() {
    for moves in [false, true] {
        let fx = fixture().await;
        let (project, board) = fx.board("ARC").await;
        let other = fx
            .boards
            .create(project.id(), "Other", &fx.person)
            .await
            .unwrap()
            .board;
        fx.create(&board, titled("One"), AGENT).await.unwrap();
        fx.create(&board, titled("Two"), AGENT).await.unwrap();
        let rival = Rival {
            store: fx.store.clone(),
            moves_to: moves.then(|| other.id()),
            armed: std::sync::atomic::AtomicBool::new(true),
        };
        let tickets = TicketService::new(
            Arc::new(rival),
            fx.store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            ChangeSignal::new(),
        );
        let scope = TicketScope {
            board: Some(board.id()),
            ..TicketScope::default()
        };
        let claimed = tickets
            .next_planning(scope, Some("planner"), &fx.person, false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            claimed.ticket.key().to_string(),
            "ARC-0002",
            "moves: {moves}"
        );
    }
}

#[tokio::test]
async fn claims_and_plans_keep_versions_columns_and_history_like_legacy() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    for title in ["One", "Two", "Three"] {
        let input = NewTicket {
            status: Some(String::from("planned")),
            acceptance: Some(String::from("works")),
            ..titled(title)
        };
        fx.create(&board, input, AGENT).await.unwrap();
    }
    let stale = fx
        .tickets
        .claim(
            "ARC-1",
            "claude",
            None,
            &fx.person,
            Some(Version::INITIAL.next()),
            false,
            false,
        )
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    let first = fx
        .tickets
        .claim("ARC-1", "claude", None, &fx.person, None, false, false)
        .await
        .unwrap();
    fx.tickets
        .claim("ARC-2", "claude", None, &fx.person, None, false, false)
        .await
        .unwrap();
    fx.tickets
        .claim(
            "ARC-3",
            "claude",
            Some("planned"),
            &fx.person,
            None,
            false,
            false,
        )
        .await
        .unwrap();
    fx.tickets
        .release("ARC-3", Some("in-progress"), &fx.person, None, AGENT)
        .await
        .unwrap();

    let base = NewTicket {
        status: Some(String::from("planned")),
        ..titled("Base")
    };
    fx.create(&board, base, AGENT).await.unwrap();
    let waiting = TicketPatch {
        status: Some(String::from("blocked")),
        blocked_reason: Some(Some(String::from("Human Interaction: review"))),
        depends_on: Some(vec![String::from("ARC-4")]),
        ..patch()
    };
    let version = first.ticket.record().version.value();
    fx.update("ARC-1", waiting, version, AGENT).await.unwrap();
    let open = fx
        .tickets
        .accept("ARC-1", &fx.person, None, true)
        .await
        .unwrap_err();
    assert_eq!(open.code(), "dependency-open");
    let stale = fx
        .tickets
        .accept("ARC-1", &fx.person, Some(Version::INITIAL), true)
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");

    let claimed = fx
        .tickets
        .claim_planning("ARC-4", "planner", &fx.person, false)
        .await
        .unwrap();
    let renewed = fx
        .tickets
        .claim_planning("ARC-4", "planner", &fx.person, false)
        .await
        .unwrap();
    assert_eq!(
        renewed.ticket.record().version.value(),
        claimed.ticket.record().version.value() + 1
    );
    let history = fx.tickets.get("ARC-4").await.unwrap().history;
    let claims = history
        .iter()
        .filter(|line| line.field == "planningClaimBy")
        .count();
    assert_eq!(claims, 1);
}

#[tokio::test]
async fn tickets_move_between_boards_of_one_project_all_or_none() {
    let fx = fixture().await;
    let (project, board) = fx.board("ARC").await;
    let target = fx
        .boards
        .create(project.id(), "Target", &fx.person)
        .await
        .unwrap()
        .board;
    let (_, foreign) = fx.board("ZED").await;
    fx.create(&board, titled("One"), AGENT).await.unwrap();
    fx.create(&board, titled("Two"), AGENT).await.unwrap();
    fx.create(&target, titled("Here"), AGENT).await.unwrap();
    fx.create(&foreign, titled("Away"), AGENT).await.unwrap();
    let project_id = project.id();
    let import = |keys: &[&str]| {
        let keys: Vec<String> = keys.iter().map(|key| (*key).to_owned()).collect();
        let fx = &fx;
        let target = &target;
        async move {
            fx.tickets
                .move_to_board(project_id, target.id(), &keys, &fx.person)
                .await
                .map_err(|error| error.code().to_owned())
        }
    };

    assert_eq!(import(&[]).await.unwrap_err(), "input-invalid");
    let too_many: Vec<String> = (1..=201).map(|number| format!("ARC-{number}")).collect();
    let refs: Vec<&str> = too_many.iter().map(String::as_str).collect();
    assert_eq!(import(&refs).await.unwrap_err(), "input-invalid");
    assert_eq!(
        import(&["ARC-1", "ARC-3"]).await.unwrap_err(),
        "ticket-already-on-board"
    );
    assert_eq!(
        import(&["ARC-1", "ZED-1"]).await.unwrap_err(),
        "board-other-project"
    );
    assert_eq!(import(&["ARC-9"]).await.unwrap_err(), "ticket-not-found");
    let still = fx.tickets.get("ARC-1").await.unwrap().view;
    assert_eq!(still.ticket.record().board, board.id());

    let moved = import(&["arc-2", "ARC-1", "ARC-0002"]).await.unwrap();
    let keys: Vec<String> = moved
        .iter()
        .map(|view| view.ticket.key().to_string())
        .collect();
    assert_eq!(keys, ["ARC-0002", "ARC-0001"]);
    let history = fx.tickets.get("ARC-1").await.unwrap().history;
    let last = history.last().unwrap();
    assert_eq!(
        (last.field.as_str(), last.note.as_deref()),
        ("boardId", Some("taken from board Main"))
    );
}

impl Fixture {
    /// A board of `project` pointing to the repository checked out at `path`.
    async fn board_in(&self, project: Id<Project>, name: &str, path: Option<&str>) -> Board {
        let board = self
            .boards
            .create(project, name, &self.person)
            .await
            .unwrap()
            .board;
        match path {
            Some(path) => {
                self.boards
                    .set_repository(project, board.id(), self.local, path, board.version())
                    .await
                    .unwrap()
                    .board
            }
            None => board,
        }
    }

    /// Links the ticket to a worktree of the board's repository, as a start does.
    async fn start(&self, key: &str, board: &Board) {
        let ticket = self.tickets.get(key).await.unwrap().view.ticket;
        let branch = format!("ticket/{key}");
        let draft = WorktreeDraft {
            repository: board.repository().unwrap(),
            runner: self.local,
            branch: WorktreeBranch::parse(&branch).unwrap(),
            target_branch: None,
            path: WorktreePath::parse(&format!("/work/trees/{key}")).unwrap(),
            purpose: WorktreePurpose::Work,
        };
        let worktree = Worktree::new(
            Id::from_uuid(uuid::Uuid::now_v7()),
            draft,
            SystemClock.now(),
        );
        let mut write = TicketRepository::begin(self.store.as_ref()).await.unwrap();
        write.insert_worktree(&worktree, ticket.id()).await.unwrap();
        write.commit().await.unwrap();
    }

    async fn placement(&self, key: &str) -> (Id<Board>, i64, Option<String>) {
        let record = self
            .tickets
            .get(key)
            .await
            .unwrap()
            .view
            .ticket
            .record()
            .clone();
        (record.board, record.version.value(), record.branch)
    }
}

#[tokio::test]
async fn a_started_ticket_moves_only_to_a_board_of_its_repository() {
    let fx = fixture().await;
    let project = fx.projects.create("ARC", "Arches").await.unwrap();
    let main = fx
        .board_in(project.id(), "Main", Some("/work/arches"))
        .await;
    let sibling = fx
        .board_in(project.id(), "Sibling", Some("/work/arches"))
        .await;
    let other = fx.board_in(project.id(), "Other", Some("/work/zed")).await;
    let bare = fx.board_in(project.id(), "Bare", None).await;
    for title in ["Started", "Waiting"] {
        fx.create(&main, titled(title), AGENT).await.unwrap();
    }
    fx.start("ARC-1", &main).await;
    let before = fx.placement("ARC-1").await;
    assert_eq!(before.2.as_deref(), Some("ticket/ARC-1"));

    for target in [&other, &bare] {
        let patch = TicketPatch {
            board: Some(target.id()),
            ..patch()
        };
        assert_eq!(
            fx.update("ARC-1", patch, before.1, AGENT)
                .await
                .unwrap_err(),
            "ticket-worktree-other-repository"
        );
    }
    assert_eq!(fx.placement("ARC-1").await, before);

    let project_id = project.id();
    let import = |target: &Board, keys: &[&str]| {
        let keys: Vec<String> = keys.iter().map(|key| (*key).to_owned()).collect();
        let (fx, target) = (&fx, target.id());
        async move {
            fx.tickets
                .move_to_board(project_id, target, &keys, &fx.person)
                .await
                .map_err(|error| error.code().to_owned())
        }
    };
    let waiting = fx.placement("ARC-2").await;
    assert_eq!(
        import(&other, &["ARC-2", "ARC-1"]).await.unwrap_err(),
        "ticket-worktree-other-repository"
    );
    assert_eq!(fx.placement("ARC-2").await, waiting);
    assert_eq!(fx.placement("ARC-1").await, before);

    let moved = import(&other, &["ARC-2"]).await.unwrap();
    assert_eq!(moved[0].ticket.record().board, other.id());
    let same = TicketPatch {
        board: Some(sibling.id()),
        ..patch()
    };
    let detail = fx.update("ARC-1", same, before.1, AGENT).await.unwrap();
    assert_eq!(detail.view.ticket.record().board, sibling.id());
    assert_eq!(
        import(&main, &["ARC-1"]).await.unwrap()[0]
            .ticket
            .record()
            .board,
        main.id()
    );
}

#[tokio::test]
async fn a_board_keeps_its_repository_while_tickets_are_started() {
    let fx = fixture().await;
    let project = fx.projects.create("ARC", "Arches").await.unwrap();
    let main = fx
        .board_in(project.id(), "Main", Some("/work/arches"))
        .await;
    let other = fx.board_in(project.id(), "Other", Some("/work/zed")).await;
    for title in ["One", "Two", "Three"] {
        fx.create(&main, titled(title), AGENT).await.unwrap();
    }
    fx.start("ARC-1", &main).await;
    fx.start("ARC-2", &main).await;
    let version = |board: &Board| {
        let (boards, id, project) = (&fx.boards, board.id(), board.project());
        async move { boards.get(project, id).await.unwrap().board.version() }
    };

    let refused = fx
        .boards
        .set_repository(
            project.id(),
            main.id(),
            fx.local,
            "/work/zed",
            version(&main).await,
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "board-has-started-tickets");
    assert_eq!(
        refused.message(),
        "board Main has 2 started tickets; merging them or clearing their branch link \
         releases them"
    );
    let refused = fx
        .boards
        .clear_repository(project.id(), main.id(), version(&main).await)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "board-has-started-tickets");
    let same = fx
        .boards
        .set_repository(
            project.id(),
            main.id(),
            fx.local,
            "/work/arches",
            version(&main).await,
        )
        .await
        .unwrap();
    assert_eq!(same.board.repository(), main.repository());

    let release = TicketPatch {
        clear_link: true,
        ..patch()
    };
    let ticket = fx.placement("ARC-1").await;
    fx.update("ARC-1", release, ticket.1, AGENT).await.unwrap();
    let refused = fx
        .boards
        .clear_repository(project.id(), main.id(), version(&main).await)
        .await
        .unwrap_err();
    assert_eq!(
        refused.message(),
        "board Main has 1 started ticket; merging it or clearing its branch link releases it"
    );
    let ticket = fx.placement("ARC-2").await;
    let release = TicketPatch {
        clear_link: true,
        ..patch()
    };
    fx.update("ARC-2", release, ticket.1, AGENT).await.unwrap();
    let moved = fx
        .boards
        .set_repository(
            project.id(),
            main.id(),
            fx.local,
            "/work/zed",
            version(&main).await,
        )
        .await
        .unwrap();
    assert_eq!(moved.board.repository(), other.repository());
    let cleared = fx
        .boards
        .clear_repository(project.id(), main.id(), version(&main).await)
        .await
        .unwrap();
    assert_eq!(cleared.board.repository(), None);
}

#[tokio::test]
async fn clearing_the_link_in_the_same_patch_allows_the_board_move() {
    let fx = fixture().await;
    let project = fx.projects.create("ARC", "Arches").await.unwrap();
    let main = fx
        .board_in(project.id(), "Main", Some("/work/arches"))
        .await;
    let other = fx.board_in(project.id(), "Other", Some("/work/zed")).await;
    fx.create(&main, titled("Started"), AGENT).await.unwrap();
    fx.start("ARC-1", &main).await;
    let before = fx.placement("ARC-1").await;

    let move_only = TicketPatch {
        board: Some(other.id()),
        ..patch()
    };
    assert_eq!(
        fx.update("ARC-1", move_only, before.1, AGENT)
            .await
            .unwrap_err(),
        "ticket-worktree-other-repository"
    );
    let release_and_move = TicketPatch {
        board: Some(other.id()),
        clear_link: true,
        ..patch()
    };
    let detail = fx
        .update("ARC-1", release_and_move, before.1, AGENT)
        .await
        .unwrap();
    let record = detail.view.ticket.record();
    assert_eq!((record.board, record.branch.as_deref()), (other.id(), None));
}

/// Delegates every write to the store and notes which lock reads a claim makes.
struct Counting {
    inner: Box<dyn TicketWrite>,
    reads: Arc<std::sync::Mutex<Vec<&'static str>>>,
    gate: Option<Arc<Gate>>,
}

/// Holds a write right after it read the dependency index, until the test lets it go on.
#[derive(Default)]
struct Gate {
    reached: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

struct Reading {
    store: Arc<Store>,
    reads: Arc<std::sync::Mutex<Vec<&'static str>>>,
    gate: Option<Arc<Gate>>,
}

#[async_trait::async_trait]
impl TicketRepository for Reading {
    async fn begin(&self) -> Result<Box<dyn TicketWrite>, AppError> {
        Ok(Box::new(Counting {
            inner: TicketRepository::begin(self.store.as_ref()).await?,
            reads: self.reads.clone(),
            gate: self.gate.clone(),
        }))
    }

    async fn list(&self, scope: TicketScope) -> Result<TicketSnapshot, AppError> {
        self.store.list(scope).await
    }

    async fn get(&self, key: &TicketKey) -> Result<Option<TicketRead>, AppError> {
        self.store.get(key).await
    }

    async fn cards(&self, scope: TicketScope) -> Result<CardSnapshot, AppError> {
        self.store.cards(scope).await
    }
}

#[async_trait::async_trait]
impl WorktreeWrite for Counting {
    async fn insert_worktree(
        &mut self,
        worktree: &Worktree,
        owner: Id<Ticket>,
    ) -> Result<Change, AppError> {
        self.inner.insert_worktree(worktree, owner).await
    }
    async fn join_worktree(
        &mut self,
        worktree: Id<Worktree>,
        ticket: Id<Ticket>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner.join_worktree(worktree, ticket, at).await
    }
    async fn release_link(
        &mut self,
        ticket: Id<Ticket>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner.release_link(ticket, at).await
    }
    async fn retire_branch(
        &mut self,
        repository: Id<Repository>,
        runner: Id<Runner>,
        branch: &WorktreeBranch,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner
            .retire_branch(repository, runner, branch, at)
            .await
    }
    async fn live_worktree(
        &mut self,
        ticket: Id<Ticket>,
    ) -> Result<Option<WorktreeEntry>, AppError> {
        self.inner.live_worktree(ticket).await
    }
    async fn set_ready(
        &mut self,
        worktree: Id<Worktree>,
        ready: bool,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner.set_ready(worktree, ready, at).await
    }
    async fn claim_removal(
        &mut self,
        worktree: Id<Worktree>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner.claim_removal(worktree, at).await
    }
    async fn mark_removed(
        &mut self,
        worktree: Id<Worktree>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner.mark_removed(worktree, at).await
    }
    async fn mark_restored(
        &mut self,
        worktree: Id<Worktree>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner.mark_restored(worktree, at).await
    }
    async fn mark_ensured(
        &mut self,
        worktree: Id<Worktree>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner.mark_ensured(worktree, at).await
    }
    async fn mark_kept(
        &mut self,
        worktree: Id<Worktree>,
        reason: Option<&str>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        self.inner.mark_kept(worktree, reason, at).await
    }
}

#[async_trait::async_trait]
impl CommentWrite for Counting {
    async fn insert_comment(&mut self, comment: &Comment) -> Result<Change, AppError> {
        self.inner.insert_comment(comment).await
    }
}

#[async_trait::async_trait]
impl QuestionWrite for Counting {
    async fn take_question_number(&mut self, project: Id<Project>) -> Result<u32, AppError> {
        self.inner.take_question_number(project).await
    }
    async fn question(&mut self, key: &QuestionKey) -> Result<Option<Question>, AppError> {
        self.inner.question(key).await
    }
    async fn insert_question(&mut self, question: &Question) -> Result<Change, AppError> {
        self.inner.insert_question(question).await
    }
    async fn update_question(
        &mut self,
        question: &Question,
        expected: Version,
    ) -> Result<Change, AppError> {
        self.inner.update_question(question, expected).await
    }
    async fn update_question_lists(&mut self, question: &Question) -> Result<(), AppError> {
        self.inner.update_question_lists(question).await
    }
    async fn question_edges(
        &mut self,
    ) -> Result<std::collections::HashMap<QuestionKey, Vec<QuestionKey>>, AppError> {
        self.reads.lock().unwrap().push("question_edges");
        self.inner.question_edges().await
    }
    async fn insert_research(&mut self, research: &Research) -> Result<(), AppError> {
        self.inner.insert_research(research).await
    }
    async fn research(&mut self, question: Id<Question>) -> Result<Vec<Research>, AppError> {
        self.inner.research(question).await
    }
    async fn open_questions(&mut self, ticket: Id<Ticket>) -> Result<Vec<OpenQuestion>, AppError> {
        self.reads.lock().unwrap().push("open_questions");
        self.inner.open_questions(ticket).await
    }
    async fn questions_naming(&mut self, ticket: Id<Ticket>) -> Result<Vec<Question>, AppError> {
        self.inner.questions_naming(ticket).await
    }
    async fn note_tickets(&mut self, history: &[HistoryEntry]) -> Result<(), AppError> {
        self.inner.note_tickets(history).await
    }
}

#[async_trait::async_trait]
impl TicketWrite for Counting {
    async fn board(&mut self, id: Id<Board>) -> Result<Option<(Board, ProjectKey)>, AppError> {
        self.inner.board(id).await
    }
    async fn open_title(
        &mut self,
        board: Id<Board>,
        folded: &str,
    ) -> Result<Option<TicketKey>, AppError> {
        self.inner.open_title(board, folded).await
    }
    async fn dependency_index(
        &mut self,
        tickets: &[TicketKey],
        reach: Reach,
    ) -> Result<DependencyIndex, AppError> {
        self.reads.lock().unwrap().push("dependency_index");
        let index = self.inner.dependency_index(tickets, reach).await;
        if let Some(gate) = &self.gate {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
        index
    }
    async fn autopilot_keep_label(&mut self) -> Result<Option<String>, AppError> {
        self.inner.autopilot_keep_label().await
    }
    async fn bundles_by_spec(&mut self) -> Result<bool, AppError> {
        self.inner.bundles_by_spec().await
    }
    async fn take_number(&mut self, project: Id<Project>) -> Result<u32, AppError> {
        self.inner.take_number(project).await
    }
    async fn insert(
        &mut self,
        ticket: &Ticket,
        history: &[HistoryEntry],
    ) -> Result<Change, AppError> {
        self.inner.insert(ticket, history).await
    }
    async fn ticket(&mut self, key: &TicketKey) -> Result<Option<Ticket>, AppError> {
        self.inner.ticket(key).await
    }
    async fn board_tickets(&mut self, board: Id<Board>) -> Result<Vec<Ticket>, AppError> {
        self.inner.board_tickets(board).await
    }
    async fn dependents(&mut self, ticket: Id<Ticket>) -> Result<Vec<Ticket>, AppError> {
        self.inner.dependents(ticket).await
    }
    async fn update(
        &mut self,
        ticket: &Ticket,
        expected: Version,
        history: &[HistoryEntry],
    ) -> Result<Change, AppError> {
        self.inner.update(ticket, expected, history).await
    }
    async fn delete(&mut self, ticket: &Ticket, tombstone: &Tombstone) -> Result<Change, AppError> {
        self.inner.delete(ticket, tombstone).await
    }
    async fn delete_board(
        &mut self,
        board: Id<Board>,
        expected: Version,
        at: Timestamp,
    ) -> Result<Change, AppError> {
        self.inner.delete_board(board, expected, at).await
    }
    async fn steps(&mut self, ticket: Id<Ticket>) -> Result<Vec<Step>, AppError> {
        self.inner.steps(ticket).await
    }
    async fn replace_steps(&mut self, ticket: Id<Ticket>, steps: &[Step]) -> Result<(), AppError> {
        self.inner.replace_steps(ticket, steps).await
    }
    async fn commit(self: Box<Self>) -> Result<(), AppError> {
        self.inner.commit().await
    }
}

#[tokio::test]
async fn question_dependencies_load_the_graph_only_for_question_targets() {
    let fx = fixture().await;
    let (project, board) = fx.board("ARC").await;
    fx.create(&board, titled("Login"), AGENT).await.unwrap();
    let reads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let questions = QuestionService::new(
        Arc::new(Reading {
            store: fx.store.clone(),
            reads: reads.clone(),
            gate: None,
        }),
        fx.store.clone(),
        fx.store.clone(),
        fx.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    let author = nullradix_app::comments::Author::default();
    for title in ["First", "Second"] {
        let input = NewQuestion {
            title: title.to_owned(),
            ..NewQuestion::default()
        };
        questions
            .create(project.id(), &input, author, false, &fx.person)
            .await
            .unwrap();
    }
    let on_ticket = questions
        .set_dependencies("ARC-Q2", &[String::from("ARC-1")], Version::INITIAL)
        .await
        .unwrap();
    assert!(!reads.lock().unwrap().contains(&"question_edges"));
    questions
        .set_dependencies(
            "ARC-Q2",
            &[String::from("ARC-Q1")],
            on_ticket.view.row.question.record().version,
        )
        .await
        .unwrap();
    assert!(reads.lock().unwrap().contains(&"question_edges"));
}

#[tokio::test]
async fn a_claim_reads_dependencies_and_questions_only_when_the_checks_before_them_pass() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let reads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let tickets = TicketService::new(
        Arc::new(Reading {
            store: fx.store.clone(),
            reads: reads.clone(),
            gate: None,
        }),
        fx.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    for title in ["One", "Two", "Three"] {
        fx.create(&board, titled(title), AGENT).await.unwrap();
    }
    let blocker = NewTicket {
        depends_on: vec![String::from("ARC-1")],
        ..titled("Four")
    };
    fx.create(&board, blocker, AGENT).await.unwrap();
    fx.tickets
        .claim(
            "ARC-2",
            "claude",
            Some("planned"),
            &fx.person,
            None,
            false,
            false,
        )
        .await
        .unwrap();
    let claim = async |key: &str, status: Option<&str>, force: bool| {
        reads.lock().unwrap().clear();
        let result = tickets
            .claim(key, "other", status, &fx.person, None, force, false)
            .await;
        let seen = reads.lock().unwrap().clone();
        (
            result.map(|_| ()).map_err(|error| error.code().to_owned()),
            seen,
        )
    };
    let (result, seen) = claim("ARC-2", None, false).await;
    assert_eq!(
        (result, seen),
        (Err(String::from("ticket-assigned")), vec![])
    );
    let (result, seen) = claim("ARC-3", Some("not_needed"), false).await;
    assert_eq!(
        (result, seen),
        (Err(String::from("not-needed-human-only")), vec![])
    );
    let (result, seen) = claim("ARC-4", None, false).await;
    assert_eq!(
        (result, seen),
        (
            Err(String::from("dependency-open")),
            vec!["dependency_index"]
        )
    );
    // a forced claim skips the dependency and question locks, so it reads neither
    let (result, seen) = claim("ARC-3", None, true).await;
    assert_eq!((result, seen), (Ok(()), vec![]));
}

#[tokio::test]
async fn an_update_reads_the_dependency_index_once_for_all_its_checks() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let reads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let tickets = TicketService::new(
        Arc::new(Reading {
            store: fx.store.clone(),
            reads: reads.clone(),
            gate: None,
        }),
        fx.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    for title in ["One", "Two"] {
        let done = NewTicket {
            status: Some(String::from("done")),
            acceptance: Some(String::from("It works.")),
            ..titled(title)
        };
        fx.create(&board, done, PERSON).await.unwrap();
    }
    let both = NewTicket {
        depends_on: vec![String::from("ARC-1"), String::from("ARC-2")],
        ..titled("Three")
    };
    fx.create(&board, both, PERSON).await.unwrap();
    // the cycle check, the agent's dropped dependency and the status lock all need the index
    let patch = TicketPatch {
        depends_on: Some(vec![String::from("ARC-2")]),
        status: Some(String::from("planned")),
        ..TicketPatch::default()
    };
    let version = Version::parse(1).unwrap();
    let updated = tickets
        .update("ARC-3", &patch, &fx.person, version, FROM_AGENT)
        .await
        .unwrap();
    assert_eq!(updated.view.ticket.record().status, TicketStatus::Planned);
    let seen = reads.lock().unwrap().clone();
    let index_reads = seen
        .iter()
        .filter(|read| **read == "dependency_index")
        .count();
    assert_eq!(index_reads, 1, "{seen:?}");
}

/// Plants a reason on a ticket not blocked, like a legacy row.
async fn plant_stale_reason(fx: &Fixture, key: &str, reason: &str) {
    let mut write = TicketRepository::begin(fx.store.as_ref()).await.unwrap();
    let before = write
        .ticket(&TicketKey::parse(key).unwrap())
        .await
        .unwrap()
        .unwrap();
    let mut after = before.record().clone();
    after.blocked_reason = Some(reason.to_owned());
    let revised = before.revised(after, SystemClock.now());
    write
        .update(&revised, before.record().version, &[])
        .await
        .unwrap();
    write.commit().await.unwrap();
}

async fn record_of(fx: &Fixture, key: &str) -> nullradix_domain::TicketRecord {
    fx.tickets
        .get(key)
        .await
        .unwrap()
        .view
        .ticket
        .record()
        .clone()
}

#[tokio::test]
async fn release_runs_the_status_locks_of_a_move() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("Base"), AGENT).await.unwrap();
    let top = NewTicket {
        depends_on: vec![String::from("ARC-1")],
        ..titled("Top")
    };
    fx.create(&board, top, AGENT).await.unwrap();
    fx.tickets
        .claim(
            "ARC-2",
            "claude",
            Some("planned"),
            &fx.person,
            None,
            false,
            false,
        )
        .await
        .unwrap();
    let before = record_of(&fx, "ARC-2").await;
    let release = |status: &'static str, options: WriteOptions| {
        let fx = &fx;
        async move {
            fx.tickets
                .release("ARC-2", Some(status), &fx.person, None, options)
                .await
                .map_err(|error| error.code().to_owned())
        }
    };

    assert_eq!(
        release("done", AGENT).await.unwrap_err(),
        "acceptance-missing"
    );
    assert_eq!(
        release("done", PERSON).await.unwrap_err(),
        "acceptance-missing"
    );
    let acceptance = TicketPatch {
        acceptance: Some(String::from("It works")),
        ..patch()
    };
    fx.update("ARC-2", acceptance, before.version.value(), AGENT)
        .await
        .unwrap();
    for status in ["done", "in-progress"] {
        assert_eq!(
            release(status, AGENT).await.unwrap_err(),
            "dependency-open",
            "{status}"
        );
    }
    assert_eq!(
        release("not-needed", AGENT).await.unwrap_err(),
        "not-needed-human-only"
    );
    assert_eq!(
        release("not-needed", FROM_AGENT).await.unwrap_err(),
        "not-needed-human-only"
    );
    let still = record_of(&fx, "ARC-2").await;
    assert_eq!(still.assignee.as_deref(), Some("claude"));
    assert_eq!(still.status, TicketStatus::Planned);

    let given_back = release("planned", AGENT).await.unwrap();
    assert_eq!(given_back.ticket.record().assignee, None);
    fx.tickets
        .claim(
            "ARC-2",
            "claude",
            Some("planned"),
            &fx.person,
            None,
            false,
            false,
        )
        .await
        .unwrap();
    let unneeded = release("not-needed", PERSON).await.unwrap();
    let record = unneeded.ticket.record();
    assert_eq!(
        (record.assignee.as_deref(), record.status),
        (None, TicketStatus::NotNeeded)
    );
}

#[tokio::test]
async fn plan_runs_the_status_locks_of_a_move() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("Base"), AGENT).await.unwrap();
    let top = NewTicket {
        depends_on: vec![String::from("ARC-1")],
        acceptance: Some(String::from("Known")),
        ..titled("Top")
    };
    fx.create(&board, top, AGENT).await.unwrap();
    fx.create(&board, titled("Bare"), AGENT).await.unwrap();
    let plan =
        |key: &'static str, status: &str, acceptance: Option<&str>, options: WriteOptions| {
            let input = PlanInput {
                plan: Some(String::from("Do it")),
                status: Some(status.to_owned()),
                acceptance: acceptance.map(str::to_owned),
                ..PlanInput::default()
            };
            let fx = &fx;
            async move {
                fx.tickets
                    .plan(key, &input, &fx.person, options)
                    .await
                    .map_err(|error| error.code().to_owned())
            }
        };

    assert_eq!(
        plan("ARC-3", "done", None, PERSON).await.unwrap_err(),
        "acceptance-missing"
    );
    assert_eq!(
        plan("ARC-3", "done", Some("  "), PERSON).await.unwrap_err(),
        "acceptance-missing"
    );
    assert_eq!(
        plan("ARC-2", "done", None, PERSON).await.unwrap_err(),
        "dependency-open"
    );
    assert_eq!(
        plan("ARC-2", "in-progress", None, AGENT).await.unwrap_err(),
        "dependency-open"
    );
    assert_eq!(
        plan("ARC-2", "not-needed", None, AGENT).await.unwrap_err(),
        "not-needed-human-only"
    );
    assert_eq!(record_of(&fx, "ARC-2").await.plan, "");
    assert!(plan("ARC-2", "planned", None, FROM_AGENT).await.is_ok());
    assert!(
        plan("ARC-3", "done", Some("It works"), PERSON)
            .await
            .is_ok()
    );
    assert!(plan("ARC-2", "not-needed", None, PERSON).await.is_ok());
}

#[tokio::test]
async fn claim_runs_the_status_locks_of_a_move() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("Base"), AGENT).await.unwrap();
    let top = NewTicket {
        depends_on: vec![String::from("ARC-1")],
        acceptance: Some(String::from("Known")),
        ..titled("Top")
    };
    fx.create(&board, top, AGENT).await.unwrap();
    let claim = |key: &'static str, status: &'static str, force: bool, from_agent: bool| {
        let fx = &fx;
        async move {
            fx.tickets
                .claim(
                    key,
                    "claude",
                    Some(status),
                    &fx.person,
                    None,
                    force,
                    from_agent,
                )
                .await
                .map_err(|error| error.code().to_owned())
        }
    };

    for (force, from_agent) in [(false, false), (true, false), (true, true)] {
        assert_eq!(
            claim("ARC-1", "done", force, from_agent).await.unwrap_err(),
            "acceptance-missing",
            "{force} {from_agent}"
        );
    }
    assert_eq!(
        claim("ARC-2", "done", false, false).await.unwrap_err(),
        "dependency-open"
    );
    assert_eq!(
        claim("ARC-2", "in-progress", true, true).await.unwrap_err(),
        "dependency-open"
    );
    assert!(claim("ARC-2", "in-progress", true, false).await.is_ok());
    assert!(claim("ARC-1", "planned", false, false).await.is_ok());
    assert_eq!(record_of(&fx, "ARC-1").await.status, TicketStatus::Planned);
}

#[tokio::test]
async fn a_reason_left_outside_blocked_goes_with_the_next_write() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let ready = |title: &str| NewTicket {
        status: Some(String::from("planned")),
        acceptance: Some(String::from("Known")),
        ..titled(title)
    };
    for title in ["Update", "Move", "Claim", "Release", "Plan"] {
        fx.create(&board, ready(title), AGENT).await.unwrap();
        let key = format!("ARC-{}", record_count(&fx).await);
        plant_stale_reason(&fx, &key, "Human Interaction: look").await;
    }
    let reason = |key: &'static str| {
        let fx = &fx;
        async move { record_of(fx, key).await.blocked_reason }
    };
    for key in ["ARC-1", "ARC-2", "ARC-3", "ARC-4", "ARC-5"] {
        assert_eq!(
            reason(key).await.as_deref(),
            Some("Human Interaction: look")
        );
    }

    let title = TicketPatch {
        title: Some(String::from("Update again")),
        ..patch()
    };
    fx.update("ARC-1", title, 2, AGENT).await.unwrap();
    fx.tickets
        .move_to("ARC-2", Some("planned"), None, &fx.person, None, PERSON)
        .await
        .unwrap();
    fx.tickets
        .claim("ARC-3", "claude", None, &fx.person, None, false, false)
        .await
        .unwrap();
    fx.tickets
        .release("ARC-4", None, &fx.person, None, AGENT)
        .await
        .unwrap();
    let input = PlanInput {
        plan: Some(String::from("Do it")),
        ..PlanInput::default()
    };
    fx.tickets
        .plan("ARC-5", &input, &fx.person, AGENT)
        .await
        .unwrap();
    for key in ["ARC-1", "ARC-2", "ARC-3", "ARC-4", "ARC-5"] {
        assert_eq!(reason(key).await, None, "{key}");
    }
}

async fn record_count(fx: &Fixture) -> usize {
    fx.tickets
        .list(&TicketFilter::default())
        .await
        .unwrap()
        .len()
}

#[tokio::test]
async fn a_blocked_reason_belongs_to_blocked_and_blocked_needs_none() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    fx.create(&board, titled("One"), AGENT).await.unwrap();
    let with = |status: Option<&str>, reason: Option<Option<&str>>| TicketPatch {
        status: status.map(str::to_owned),
        blocked_reason: reason.map(|reason| reason.map(str::to_owned)),
        ..patch()
    };
    let refused = fx
        .update("ARC-1", with(None, Some(Some("why"))), 1, AGENT)
        .await;
    assert_eq!(refused.unwrap_err(), "blocked-reason-not-blocked");
    let refused = fx
        .update("ARC-1", with(Some("planned"), Some(Some("why"))), 1, AGENT)
        .await;
    assert_eq!(refused.unwrap_err(), "blocked-reason-not-blocked");
    assert_eq!(record_of(&fx, "ARC-1").await.version, Version::INITIAL);

    let bare = fx
        .update("ARC-1", with(Some("blocked"), None), 1, AGENT)
        .await
        .unwrap();
    assert_eq!(bare.view.ticket.record().blocked_reason, None);
    let reasoned = fx
        .update("ARC-1", with(None, Some(Some("  why  "))), 2, AGENT)
        .await
        .unwrap();
    assert_eq!(
        reasoned.view.ticket.record().blocked_reason.as_deref(),
        Some("why")
    );
    let other = TicketPatch {
        priority: Some(String::from("high")),
        ..patch()
    };
    let kept = fx.update("ARC-1", other, 3, AGENT).await.unwrap();
    assert_eq!(
        kept.view.ticket.record().blocked_reason.as_deref(),
        Some("why")
    );
    let cleared = fx
        .update("ARC-1", with(Some("planned"), Some(None)), 4, AGENT)
        .await
        .unwrap();
    assert_eq!(cleared.view.ticket.record().blocked_reason, None);
}

/// Two boards in two projects whose dependencies cross: ARC-3 needs ARC-2 and WEB-1.
async fn crossing_boards(fx: &Fixture) -> (Board, Board) {
    let (_, arc) = fx.board("ARC").await;
    let (_, web) = fx.board("WEB").await;
    let ticket = |title: &str, depends_on: &[&str]| NewTicket {
        acceptance: Some(String::from("It works.")),
        depends_on: depends_on.iter().map(|key| (*key).to_owned()).collect(),
        ..titled(title)
    };
    let placed = [
        (&arc, ticket("Base", &[])),
        (&arc, ticket("Middle", &["ARC-1"])),
        (&web, ticket("Elsewhere", &[])),
        (&arc, ticket("Joined", &["ARC-2", "WEB-1"])),
        (&arc, ticket("Last", &["ARC-3"])),
        (&arc, ticket("Alone", &[])),
        (&web, ticket("Follower", &["ARC-3"])),
        (&web, ticket("Apart", &[])),
    ];
    for (board, input) in placed {
        fx.create(board, input, PERSON).await.unwrap();
    }
    for key in ["ARC-1", "WEB-1"] {
        let done = TicketPatch {
            status: Some(String::from("done")),
            ..patch()
        };
        fx.update(key, done, 1, PERSON).await.unwrap();
    }
    (arc, web)
}

#[tokio::test]
async fn the_index_around_tickets_answers_like_one_over_all_tickets() {
    let fx = fixture().await;
    let (arc, web) = crossing_boards(&fx).await;
    let all = fx.tickets.list(&TicketFilter::default()).await.unwrap();
    let whole = DependencyIndex::new(all.iter().map(|view| {
        let record = view.ticket.record();
        (record.key.clone(), record.status, record.depends_on.clone())
    }));
    let expect = |key: &TicketKey, depends_on: &[TicketKey]| {
        (
            whole.open_dependencies(depends_on),
            whole.dependents(key).to_vec(),
            whole.unlocks(key),
        )
    };
    let mut views = Vec::new();
    for board in [&arc, &web] {
        let filter = TicketFilter {
            scope: TicketScope {
                project: None,
                board: Some(board.id()),
            },
            ..TicketFilter::default()
        };
        views.extend(fx.tickets.list(&filter).await.unwrap());
    }
    for view in &all {
        views.push(
            fx.tickets
                .get(&view.ticket.key().to_string())
                .await
                .unwrap()
                .view,
        );
    }
    assert_eq!(views.len(), 16);
    for view in views {
        let record = view.ticket.record();
        assert_eq!(
            (view.depends_open, view.dependents, view.unlocks),
            expect(&record.key, &record.depends_on),
            "{}",
            record.key
        );
    }
    let joined = fx.tickets.get("ARC-3").await.unwrap().view;
    assert_eq!(joined.depends_open, [TicketKey::parse("ARC-2").unwrap()]);
    assert_eq!(
        joined.dependents,
        [
            TicketKey::parse("ARC-4").unwrap(),
            TicketKey::parse("WEB-2").unwrap()
        ]
    );
    let middle = fx.tickets.get("ARC-2").await.unwrap().view;
    assert_eq!(middle.unlocks, [TicketKey::parse("ARC-3").unwrap()]);
}

#[tokio::test]
async fn the_index_reads_only_the_tickets_around_the_asked_ones() {
    let fx = fixture().await;
    crossing_boards(&fx).await;
    let mut write = TicketRepository::begin(fx.store.as_ref()).await.unwrap();
    let around = [TicketKey::parse("ARC-3").unwrap()];
    let mut read = async |reach| {
        let index = write.dependency_index(&around, reach).await.unwrap();
        let mut keys: Vec<String> = index.edges().keys().map(ToString::to_string).collect();
        keys.sort();
        keys
    };
    // its dependencies, its dependents and what those depend on; never ARC-6 or WEB-3
    assert_eq!(
        read(Reach::Direct).await,
        ["ARC-0002", "ARC-0003", "ARC-0004", "WEB-0001", "WEB-0002"]
    );
    // a cycle check follows the chain down to ARC-1 as well
    assert_eq!(
        read(Reach::Chains).await,
        [
            "ARC-0001", "ARC-0002", "ARC-0003", "ARC-0004", "WEB-0001", "WEB-0002"
        ]
    );
    for reach in [Reach::Direct, Reach::Chains] {
        let nothing = write.dependency_index(&[], reach).await.unwrap();
        assert!(nothing.edges().is_empty());
        let unknown = [TicketKey::parse("ARC-99").unwrap()];
        let missing = write.dependency_index(&unknown, reach).await.unwrap();
        assert!(missing.edges().is_empty());
    }
}

#[tokio::test]
async fn cycles_across_boards_and_projects_are_refused_with_their_path() {
    let fx = fixture().await;
    crossing_boards(&fx).await;
    let all = fx.tickets.list(&TicketFilter::default()).await.unwrap();
    let whole = DependencyIndex::new(all.iter().map(|view| {
        let record = view.ticket.record();
        (record.key.clone(), record.status, record.depends_on.clone())
    }));
    let closing = [
        TicketKey::parse("WEB-2").unwrap(),
        TicketKey::parse("ARC-4").unwrap(),
    ];
    let first = TicketKey::parse("ARC-1").unwrap();
    let expected = nullradix_domain::validate_dependencies(&first, &closing, whole.edges())
        .unwrap_err()
        .to_string();
    let patch = TicketPatch {
        depends_on: Some(closing.iter().map(ToString::to_string).collect()),
        ..patch()
    };
    let version = fx
        .tickets
        .get("ARC-1")
        .await
        .unwrap()
        .view
        .ticket
        .record()
        .version;
    let refused = fx
        .tickets
        .update("ARC-1", &patch, &fx.person, version, AGENT)
        .await
        .unwrap_err();
    assert_eq!(
        (refused.code(), refused.message()),
        ("dependency-cycle", expected.as_str())
    );
    assert!(expected.contains("WEB-0002"), "{expected}");
    let unknown = TicketPatch {
        depends_on_add: Some(vec![String::from("WEB-9")]),
        ..TicketPatch::default()
    };
    let refused = fx
        .tickets
        .update("ARC-1", &unknown, &fx.person, version, AGENT)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "dependency-unknown");
}

#[tokio::test]
async fn a_write_closing_a_cycle_waits_for_the_one_in_flight_and_is_refused() {
    let fx = fixture().await;
    let (_, arc) = fx.board("ARC").await;
    let (_, web) = fx.board("WEB").await;
    fx.create(&arc, titled("Here"), AGENT).await.unwrap();
    fx.create(&web, titled("There"), AGENT).await.unwrap();
    let gate = Arc::new(Gate::default());
    let gated = TicketService::new(
        Arc::new(Reading {
            store: fx.store.clone(),
            reads: Arc::new(std::sync::Mutex::new(Vec::new())),
            gate: Some(gate.clone()),
        }),
        fx.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    let towards = |key: &str| TicketPatch {
        depends_on: Some(vec![key.to_owned()]),
        ..TicketPatch::default()
    };
    let version = Version::parse(1).unwrap();
    let (here, there) = (towards("WEB-1"), towards("ARC-1"));
    let first = gated.update("ARC-1", &here, &fx.person, version, AGENT);
    let second = fx
        .tickets
        .update("WEB-1", &there, &fx.person, version, AGENT);
    tokio::pin!(first, second);
    // the first write checked its cycle and holds the writer, not yet committed
    tokio::select! {
        biased;
        _ = &mut first => panic!("the first write passed its gate"),
        () = gate.reached.notified() => {}
    }
    // the second starts now and has to wait instead of checking the old edges
    tokio::select! {
        biased;
        _ = &mut second => panic!("the second write ran beside the first"),
        () = std::future::ready(()) => {}
    }
    gate.release.notify_one();
    let (first, second) = tokio::join!(first, second);
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(second.unwrap_err().code(), "dependency-cycle");
}

#[tokio::test]
async fn cards_wait_on_open_dependencies_like_the_list() {
    let fx = fixture().await;
    let (arc, web) = crossing_boards(&fx).await;
    let ticket = |title: &str, depends_on: &[&str]| NewTicket {
        acceptance: Some(String::from("It works.")),
        depends_on: depends_on.iter().map(|key| (*key).to_owned()).collect(),
        ..titled(title)
    };
    // ARC-5 turns not needed, WEB-3 stays open, ARC-8 is deleted
    let more = [
        (&arc, ticket("Spare", &["ARC-5", "ARC-1"])),
        (&arc, ticket("Over the web", &["WEB-3", "ARC-5"])),
        (&arc, ticket("Goes away", &[])),
        (&arc, ticket("Needs the gone", &["ARC-8", "ARC-1"])),
        (&web, ticket("Twice", &["ARC-3", "ARC-4"])),
    ];
    for (board, input) in more {
        fx.create(board, input, PERSON).await.unwrap();
    }
    let unneeded = TicketPatch {
        status: Some(String::from("not-needed")),
        ..patch()
    };
    fx.update("ARC-5", unneeded, 1, PERSON).await.unwrap();
    fx.tickets
        .delete("ARC-8", &fx.person, None, false)
        .await
        .unwrap();

    let scopes = [
        TicketScope {
            project: None,
            board: Some(arc.id()),
        },
        TicketScope {
            project: None,
            board: Some(web.id()),
        },
        TicketScope {
            project: None,
            board: None,
        },
    ];
    let mut waiting = Vec::new();
    for scope in scopes {
        let cards = fx.tickets.cards(scope).await.unwrap();
        let views = fx
            .tickets
            .list(&TicketFilter {
                scope,
                ..TicketFilter::default()
            })
            .await
            .unwrap();
        assert_eq!(cards.len(), views.len());
        for (card, view) in cards.iter().zip(&views) {
            let key = view.ticket.key().to_string();
            assert_eq!(card.card.key, *view.ticket.key(), "{key}");
            assert_eq!(card.column, view.column, "{key}");
            assert_eq!(card.depends_open, view.depends_open, "{key}");
            if !card.depends_open.is_empty() {
                assert_eq!(card.column, Column::Waiting, "{key}");
                waiting.push(key);
            }
        }
    }
    waiting.sort();
    waiting.dedup();
    assert_eq!(
        waiting,
        ["ARC-0003", "ARC-0004", "ARC-0007", "WEB-0002", "WEB-0004"],
        "done, not needed and deleted dependencies are met; the rest are open"
    );
}

#[tokio::test]
async fn cards_show_what_the_list_shows_and_flag_texts_blank_as_rust_trims() {
    let fx = fixture().await;
    let (arc, _) = crossing_boards(&fx).await;
    let blank: String = (0..=u32::from(char::MAX))
        .filter_map(char::from_u32)
        .filter(|c| c.is_whitespace())
        .collect();
    let texts = [("ARC-2", blank.clone()), ("ARC-3", format!("{blank}x"))];
    for (key, text) in texts {
        let version = fx
            .tickets
            .get(key)
            .await
            .unwrap()
            .view
            .ticket
            .record()
            .version;
        let patch = TicketPatch {
            plan: Some(text.clone()),
            handbook: Some(text.clone()),
            diagram: Some(text),
            ..TicketPatch::default()
        };
        fx.update(key, patch, version.value(), PERSON)
            .await
            .unwrap();
    }
    let scope = TicketScope {
        project: None,
        board: Some(arc.id()),
    };
    let cards = fx.tickets.cards(scope).await.unwrap();
    let views = fx
        .tickets
        .list(&TicketFilter {
            scope,
            ..TicketFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(cards.len(), views.len());
    for (card, view) in cards.iter().zip(&views) {
        let record = view.ticket.record();
        let question_keys: Vec<_> = view.open_questions.iter().map(|q| &q.key).collect();
        let card_questions: Vec<_> = card.card.open_questions.iter().map(|q| &q.key).collect();
        assert_eq!(
            (
                &card.card.key,
                card.card.title.as_str(),
                card.card.status,
                card.card.priority,
                &card.card.labels,
                &card.card.assignee,
                card.card.needs_planning,
            ),
            (
                &record.key,
                record.title.as_str(),
                record.status,
                record.priority,
                &record.labels,
                &record.assignee,
                record.needs_planning,
            ),
        );
        assert_eq!(
            (
                &card.card.blocked_reason,
                card.card.version,
                card.card.steps,
                card_questions,
                card.column,
                &card.depends_open,
            ),
            (
                &record.blocked_reason,
                record.version,
                view.steps,
                question_keys,
                view.column,
                &view.depends_open,
            ),
            "{}",
            record.key
        );
        let shown = |text: &str| !text.trim().is_empty();
        assert_eq!(
            (
                card.card.texts.plan,
                card.card.texts.handbook,
                card.card.texts.diagram
            ),
            (
                shown(&record.plan),
                shown(&record.handbook),
                shown(&record.diagram)
            ),
            "{}",
            record.key
        );
    }
    let flags = |key: &str| {
        let found = cards
            .iter()
            .find(|card| card.card.key.to_string() == key)
            .unwrap();
        found.card.texts
    };
    assert!(!flags("ARC-0002").plan && !flags("ARC-0002").diagram);
    assert!(flags("ARC-0003").plan && flags("ARC-0003").handbook);

    let elsewhere = TicketScope {
        project: None,
        board: Some(Id::from_uuid(uuid::Uuid::now_v7())),
    };
    let listed = fx
        .tickets
        .list(&TicketFilter {
            scope: elsewhere,
            ..TicketFilter::default()
        })
        .await
        .unwrap_err();
    let carded = fx.tickets.cards(elsewhere).await.unwrap_err();
    assert_eq!(carded.code(), listed.code());
}

#[tokio::test]
async fn an_agent_cannot_create_or_add_a_label_that_fixes_the_level() {
    let fx = fixture().await;
    let (_, board) = fx.board("ARC").await;
    let labelled = |title: &str, labels: &[&str]| NewTicket {
        labels: labels.iter().map(|label| (*label).to_owned()).collect(),
        ..titled(title)
    };
    for label in ["effort:light", "profile:big"] {
        let refused = fx
            .create(&board, labelled("Agent", &["ui", label]), FROM_AGENT)
            .await;
        assert_eq!(
            refused,
            Err(String::from("decision-needs-person")),
            "{label}"
        );
    }
    // a person, or a write that does not come from an agent, may
    fx.create(&board, labelled("Person", &["effort:light"]), PERSON)
        .await
        .unwrap();
    fx.create(&board, labelled("Plain", &["effort:high"]), AGENT)
        .await
        .unwrap();
    let patch = |labels: &[&str]| TicketPatch {
        labels: Some(labels.iter().map(|label| (*label).to_owned()).collect()),
        ..TicketPatch::default()
    };
    // ARC-1 has the label already, ARC-2 does not
    let added = fx
        .update("ARC-2", patch(&["profile:big"]), 1, FROM_AGENT)
        .await;
    assert_eq!(added.unwrap_err(), "decision-needs-person");
    let kept = fx
        .update("ARC-1", patch(&["effort:light", "docs"]), 1, FROM_AGENT)
        .await;
    assert!(kept.is_ok());
    let removed = fx.update("ARC-1", patch(&["docs"]), 2, FROM_AGENT).await;
    assert!(removed.is_ok());
    let by_person = fx.update("ARC-2", patch(&["profile:big"]), 1, PERSON).await;
    assert!(by_person.is_ok());
}
