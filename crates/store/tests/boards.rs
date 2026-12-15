#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{
    BoardRepository, BoardService, BoardSummary, CreatedBranch, local_person,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::repositories::{CheckoutRepository, RunnerRepository, RunnerService};
use nullradix_app::{
    ChangeFeed, ChangeOp, ChangeSignal, Clock, Entity, ErrorKind, SystemClock, UuidV7Generator,
};
use nullradix_domain::{
    Actor, ActorKind, ActorName, Checkout, CheckoutPath, Id, Project, Repository, RepositoryName,
    Runner, RunnerName, RunnerOs, Timestamp, Version,
};
use nullradix_store::Store;
use tokio::sync::watch::Receiver;

struct Fixture {
    boards: BoardService,
    projects: ProjectService,
    runners: Arc<RunnerService>,
    person: Actor,
    store: Arc<Store>,
    head: Receiver<i64>,
}

impl Fixture {
    /// Board changes in the feed, oldest first.
    async fn board_ops(&self) -> Vec<ChangeOp> {
        self.store
            .changes_since(0, 100)
            .await
            .unwrap()
            .into_iter()
            .filter(|change| change.entity == Entity::Board)
            .map(|change| change.op)
            .collect()
    }

    /// The head seq the signal announced since the last call, if it moved.
    fn signalled(&mut self) -> Option<i64> {
        self.head
            .has_changed()
            .unwrap()
            .then(|| *self.head.borrow_and_update())
    }
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let head = signal.subscribe();
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let runners = common::runners(&store, &signal).await;
    Fixture {
        boards: BoardService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            runners.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ),
        projects: ProjectService::new(
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal,
        ),
        runners,
        person,
        store,
        head,
    }
}

async fn project(fx: &Fixture, key: &str) -> Project {
    fx.projects.create(key, key).await.unwrap()
}

fn unknown() -> Id<Project> {
    Id::from_uuid(uuid::Uuid::from_u128(9))
}

fn names(summaries: Vec<BoardSummary>) -> Vec<String> {
    summaries
        .into_iter()
        .map(|summary| summary.board.name().as_str().to_owned())
        .collect()
}

#[tokio::test]
async fn the_local_person_is_created_once() {
    let store = Store::in_memory().await.unwrap();
    let first = local_person(&store, " anna ", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let again = local_person(&store, "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    assert_eq!(first, again);
    assert_eq!(first.name().as_str(), "anna");
    let error = local_person(&store, " ", &UuidV7Generator, &SystemClock)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "actor-name-empty");
}

#[tokio::test]
async fn boards_list_by_project_key_then_name() {
    let fx = fixture().await;
    let zed = project(&fx, "ZED").await;
    let arc = project(&fx, "ARC").await;
    let empty = project(&fx, "EMP").await;
    for (project, name) in [(&zed, "alpha"), (&arc, "beta"), (&arc, "Alpha")] {
        fx.boards
            .create(project.id(), name, &fx.person)
            .await
            .unwrap();
    }

    assert_eq!(
        names(fx.boards.list(None).await.unwrap()),
        ["Alpha", "beta", "alpha"]
    );
    let only_arc = fx.boards.list(Some(arc.id())).await.unwrap();
    assert_eq!(only_arc[0].owner_name, "anna");
    assert_eq!(only_arc[0].open_tickets, 0);
    assert_eq!(names(only_arc), ["Alpha", "beta"]);
    assert_eq!(fx.boards.list(Some(empty.id())).await.unwrap(), []);
    let error = fx.boards.list(Some(unknown())).await.unwrap_err();
    assert_eq!(error.code(), "project-not-found");
}

#[tokio::test]
async fn boards_need_their_project_an_owner_and_a_valid_name() {
    let fx = fixture().await;
    let error = fx
        .boards
        .create(unknown(), "Main", &fx.person)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "project-not-found");
    let arc = project(&fx, "ARC").await;
    let error = fx
        .boards
        .create(arc.id(), "  ", &fx.person)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "board-name-empty");

    let stranger = Actor::new(
        Id::from_uuid(uuid::Uuid::from_u128(7)),
        ActorKind::Human,
        ActorName::parse("ghost").unwrap(),
        SystemClock.now(),
    );
    let error = fx
        .boards
        .create(arc.id(), "Main", &stranger)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Internal);
    assert_eq!(fx.board_ops().await, []);
}

#[tokio::test]
async fn board_writes_land_in_the_change_feed() {
    let mut fx = fixture().await;
    let arc = project(&fx, "ARC").await;
    fx.signalled();
    let board = fx
        .boards
        .create(arc.id(), "Main", &fx.person)
        .await
        .unwrap()
        .board;
    assert!(fx.signalled().is_some());

    let renamed = fx
        .boards
        .rename(arc.id(), board.id(), "Next", board.version())
        .await
        .unwrap()
        .board;
    assert!(fx.signalled().is_some());
    fx.boards
        .rename(arc.id(), board.id(), " Next ", renamed.version())
        .await
        .unwrap();
    fx.projects
        .delete(arc.id(), arc.version())
        .await
        .unwrap_err();
    assert_eq!(fx.signalled(), None);

    fx.boards
        .delete(
            arc.id(),
            board.id(),
            renamed.version(),
            false,
            &fx.person,
            false,
        )
        .await
        .unwrap();
    assert!(fx.signalled().is_some());
    let feed = fx.store.changes_since(0, 100).await.unwrap();
    let last = feed.last().unwrap();
    assert_eq!(
        (last.entity, last.entity_id),
        (Entity::Board, board.id().as_uuid())
    );
    assert_eq!(
        fx.board_ops().await,
        [ChangeOp::Insert, ChangeOp::Update, ChangeOp::Delete]
    );
}

#[tokio::test]
async fn boards_rename_with_their_version() {
    let fx = fixture().await;
    let arc = project(&fx, "ARC").await;
    let board = fx
        .boards
        .create(arc.id(), "Main", &fx.person)
        .await
        .unwrap()
        .board;

    let renamed = fx
        .boards
        .rename(arc.id(), board.id(), "Next", Version::INITIAL)
        .await
        .unwrap();
    assert_eq!(renamed.board.name().as_str(), "Next");
    let stale = fx
        .boards
        .rename(arc.id(), board.id(), "Again", Version::INITIAL)
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    let same = fx
        .boards
        .rename(arc.id(), board.id(), "Next", renamed.board.version())
        .await
        .unwrap();
    assert_eq!(same.board.version(), renamed.board.version());
}

#[tokio::test]
async fn boards_answer_only_under_their_own_project() {
    let fx = fixture().await;
    let arc = project(&fx, "ARC").await;
    let other = project(&fx, "OTH").await;
    let board = fx
        .boards
        .create(arc.id(), "Main", &fx.person)
        .await
        .unwrap()
        .board;

    let codes = [
        fx.boards.get(other.id(), board.id()).await.unwrap_err(),
        fx.boards
            .rename(other.id(), board.id(), "Taken", board.version())
            .await
            .unwrap_err(),
        fx.boards
            .delete(
                other.id(),
                board.id(),
                board.version(),
                false,
                &fx.person,
                false,
            )
            .await
            .unwrap_err(),
    ]
    .map(|error| error.code());
    assert_eq!(codes, ["board-not-found"; 3]);
    let error = fx.boards.get(unknown(), board.id()).await.unwrap_err();
    assert_eq!(error.code(), "project-not-found");
    assert_eq!(fx.board_ops().await, [ChangeOp::Insert]);
    let kept = fx.boards.get(arc.id(), board.id()).await.unwrap();
    assert_eq!(kept.board, board);
}

#[tokio::test]
async fn projects_with_boards_cannot_be_deleted_until_the_boards_are_gone() {
    let fx = fixture().await;
    let arc = project(&fx, "ARC").await;
    let board = fx
        .boards
        .create(arc.id(), "Main", &fx.person)
        .await
        .unwrap()
        .board;

    let refused = fx
        .projects
        .delete(arc.id(), arc.version())
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "project-has-boards");

    let stale = fx
        .boards
        .delete(
            arc.id(),
            board.id(),
            Version::INITIAL.next(),
            false,
            &fx.person,
            false,
        )
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    fx.boards
        .delete(
            arc.id(),
            board.id(),
            board.version(),
            false,
            &fx.person,
            false,
        )
        .await
        .unwrap();
    assert_eq!(fx.boards.list(None).await.unwrap(), Vec::new());
    fx.projects.delete(arc.id(), arc.version()).await.unwrap();
}

fn code<T>(result: Result<T, nullradix_app::AppError>) -> String {
    result
        .err()
        .map_or_else(String::new, |error| error.code().to_owned())
}

async fn board_at(fx: &Fixture, project: Id<Project>, name: &str, folder: &str) -> BoardSummary {
    let board = fx
        .boards
        .create(project, name, &fx.person)
        .await
        .unwrap()
        .board;
    fx.boards
        .set_repository(
            project,
            board.id(),
            fx.runners.local().id(),
            folder,
            board.version(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn pointing_a_board_at_a_checkout_gives_the_project_its_git_remote_once() {
    let mut fx = fixture().await;
    let arc = project(&fx, "ARC").await;
    assert_eq!(arc.remote_url(), None);
    // no origin: nothing to keep
    board_at(&fx, arc.id(), "Bare", "/work/norigin").await;
    assert_eq!(fx.projects.get(arc.id()).await.unwrap().remote_url(), None);
    fx.signalled();
    // a folder inside the checkout will do; the stored text is the normalized one
    board_at(&fx, arc.id(), "Main", "/work/Arches/web").await;
    let kept = fx.projects.get(arc.id()).await.unwrap();
    assert_eq!(kept.remote_url(), Some("github.com/acme/arches"));
    assert!(fx.signalled().is_some(), "the web learns of the new remote");
    // a rename the person had open is not outdated by it
    assert_eq!(kept.version(), arc.version());
    // a second repository does not replace the identity
    board_at(&fx, arc.id(), "Other", "/work/Bravo").await;
    let still = fx.projects.get(arc.id()).await.unwrap();
    assert_eq!(still.remote_url(), Some("github.com/acme/arches"));
    // the API-facing service writes a changed remote and ignores one that is equal
    fx.projects
        .record_remote(arc.id(), "github.com/acme/renamed")
        .await
        .unwrap();
    fx.signalled();
    fx.projects
        .record_remote(arc.id(), "github.com/acme/renamed")
        .await
        .unwrap();
    assert_eq!(fx.signalled(), None);
    let after = fx.projects.get(arc.id()).await.unwrap();
    assert_eq!(after.remote_url(), Some("github.com/acme/renamed"));
    // a rename with the old version still works
    fx.projects
        .update(arc.id(), Some("Arches"), None, arc.version())
        .await
        .unwrap();
}

#[tokio::test]
async fn creating_a_branch_needs_a_valid_name_and_a_checkout_and_maps_every_outcome() {
    let mut fx = fixture().await;
    let arc = project(&fx, "ARC").await.id();
    let bare = fx
        .boards
        .create(arc, "Bare", &fx.person)
        .await
        .unwrap()
        .board;
    let main = board_at(&fx, arc, "Main", "/work/arches").await.board;
    let empty = board_at(&fx, arc, "Empty", "/work/empty").await.board;
    let other = project(&fx, "OTH").await.id();
    let writes = fx.board_ops().await;
    fx.signalled();

    let created = fx
        .boards
        .create_branch(arc, main.id(), " release/1 ")
        .await
        .unwrap();
    assert_eq!(
        created,
        CreatedBranch {
            name: String::from("release/1"),
            created: true,
            from: Some(String::from("main")),
        }
    );
    let existed = fx.boards.create_branch(arc, main.id(), "main").await;
    assert_eq!(
        existed.unwrap(),
        CreatedBranch {
            name: String::from("main"),
            created: false,
            from: None,
        }
    );
    assert_eq!(
        code(fx.boards.create_branch(arc, main.id(), "Release/1").await),
        "branch-case-clash"
    );
    let no_commit = fx
        .boards
        .create_branch(arc, empty.id(), "next")
        .await
        .unwrap_err();
    assert_eq!(no_commit.code(), "no-commit");
    assert!(no_commit.message().contains("start the branch from"));
    assert_eq!(
        code(fx.boards.create_branch(arc, main.id(), "  ").await),
        "branch-name-empty"
    );
    for bad in ["a b", "ticket/x", "-x", "x..y"] {
        assert_eq!(
            code(fx.boards.create_branch(arc, main.id(), bad).await),
            "target-branch-invalid",
            "{bad}"
        );
    }
    let long = "b".repeat(401);
    assert_eq!(
        code(fx.boards.create_branch(arc, main.id(), &long).await),
        "value-too-long"
    );
    assert_eq!(
        code(fx.boards.create_branch(arc, bare.id(), "next").await),
        "board-repository-missing"
    );
    assert_eq!(
        code(
            fx.boards
                .create_branch(arc, Id::from_uuid(uuid::Uuid::nil()), "next")
                .await
        ),
        "board-not-found"
    );
    assert_eq!(
        code(fx.boards.create_branch(other, main.id(), "next").await),
        "board-not-found"
    );
    assert_eq!(
        code(fx.boards.create_branch(unknown(), main.id(), "next").await),
        "project-not-found"
    );
    // a branch is no row: nothing was written and nobody was told
    assert_eq!(fx.board_ops().await, writes);
    assert_eq!(fx.signalled(), None);
}

#[tokio::test]
async fn a_repository_without_a_checkout_on_this_machine_cannot_get_a_branch() {
    let fx = fixture().await;
    let arc = project(&fx, "ARC").await.id();
    let board = fx
        .boards
        .create(arc, "Main", &fx.person)
        .await
        .unwrap()
        .board;
    let now = Timestamp::from_millis(5);
    let build = Runner::new(
        Id::from_uuid(uuid::Uuid::now_v7()),
        RunnerName::parse("build").unwrap(),
        RunnerOs::Linux,
        now,
    );
    fx.store.ensure(&build).await.unwrap();
    let path = CheckoutPath::parse("/work/arches").unwrap();
    let repository = Repository::new(
        Id::from_uuid(uuid::Uuid::now_v7()),
        RepositoryName::parse("arches").unwrap(),
        now,
    );
    let checkout = Checkout::new(
        Id::from_uuid(uuid::Uuid::now_v7()),
        repository.id(),
        build.id(),
        path.clone(),
        path,
        now,
    );
    CheckoutRepository::insert(fx.store.as_ref(), &repository, &checkout)
        .await
        .unwrap();
    let pointed = board.with_repository(Some(repository.id()), now).unwrap();
    BoardRepository::update(fx.store.as_ref(), &pointed, board.version())
        .await
        .unwrap();
    assert_eq!(
        code(fx.boards.create_branch(arc, board.id(), "next").await),
        "checkout-missing"
    );
}
