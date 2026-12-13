#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read as one story"
)]

use std::sync::Arc;
use std::time::Duration;

use nullradix_app::projects::ProjectService;
use nullradix_app::ticket_templates::{
    TicketTemplateRepository, TicketTemplateService, WriteOutcome,
};
use nullradix_app::{
    AppError, ChangeFeed, ChangeOp, ChangeSignal, Entity, SystemClock, UuidV7Generator,
};
use nullradix_domain::{Id, Priority, Project, TicketTemplateDraft, Timestamp, Version};
use nullradix_store::Store;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

struct Fixture {
    service: TicketTemplateService,
    projects: ProjectService,
    signal: ChangeSignal,
    store: Arc<Store>,
    project: Project,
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
    let clock = Arc::new(SystemClock);
    let projects = ProjectService::new(
        store.clone(),
        clock.clone(),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let project = projects.create("ARC", "Arches").await.unwrap();
    Fixture {
        service: TicketTemplateService::new(store.clone(), store.clone(), clock, signal.clone()),
        projects,
        signal,
        store,
        project,
        raw,
        _dir: dir,
    }
}

fn draft(name: &str) -> TicketTemplateDraft {
    TicketTemplateDraft {
        name: name.to_owned(),
        description: format!("## {name}\n"),
        acceptance: String::from("- done"),
        labels: vec![name.to_lowercase()],
        priority: Some(Priority::High),
    }
}

fn names(state: &nullradix_app::ticket_templates::TemplateState) -> Vec<&str> {
    state
        .templates
        .items()
        .iter()
        .map(nullradix_domain::TicketTemplate::name)
        .collect()
}

fn code<T: std::fmt::Debug>(result: Result<T, AppError>) -> &'static str {
    result.unwrap_err().code()
}

impl Fixture {
    fn id(&self) -> Id<Project> {
        self.project.id()
    }

    async fn feed(&self) -> Vec<(Entity, uuid::Uuid, ChangeOp)> {
        self.store
            .changes_since(0, 1000)
            .await
            .unwrap()
            .into_iter()
            .filter(|change| change.entity == Entity::Setting)
            .map(|change| (change.entity, change.entity_id, change.op))
            .collect()
    }

    /// Whether the signal that wakes the event streams holds the newest change.
    async fn signal_is_current(&self) -> bool {
        *self.signal.subscribe().borrow() == self.store.head().await.unwrap()
    }

    async fn rows(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM settings WHERE key LIKE 'ticket-templates.%'")
            .fetch_one(&self.raw)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn nothing_saved_answers_the_built_ins_with_no_version() {
    let f = fixture().await;
    let state = f.service.get(f.id()).await.unwrap();
    assert_eq!(names(&state), ["Bug", "Feature", "Refactor"]);
    assert_eq!(state.version, None);
    assert!(f.feed().await.is_empty());
}

#[tokio::test]
async fn the_first_save_is_version_one_and_every_save_bumps_it() {
    let f = fixture().await;
    let first = f
        .service
        .put(f.id(), 0, &[draft("Bug"), draft("Chore")])
        .await
        .unwrap();
    assert_eq!(first.version, Some(Version::INITIAL));
    assert_eq!(names(&first), ["Bug", "Chore"]);
    assert_eq!(f.service.get(f.id()).await.unwrap(), first);
    assert!(f.signal_is_current().await, "a save wakes the streams");
    let second = f.service.put(f.id(), 1, &[draft("Chore")]).await.unwrap();
    assert_eq!(second.version, Some(Version::parse(2).unwrap()));
    assert_eq!(f.service.get(f.id()).await.unwrap(), second);
    let project = f.id().as_uuid();
    assert_eq!(
        f.feed().await,
        [
            (Entity::Setting, project, ChangeOp::Insert),
            (Entity::Setting, project, ChangeOp::Update)
        ]
    );
}

#[tokio::test]
async fn an_empty_saved_list_means_no_templates() {
    let f = fixture().await;
    let saved = f.service.put(f.id(), 0, &[]).await.unwrap();
    assert!(saved.templates.is_empty());
    let read = f.service.get(f.id()).await.unwrap();
    assert!(read.templates.is_empty());
    assert_eq!(read.version, Some(Version::INITIAL));
}

#[tokio::test]
async fn a_stale_save_and_a_save_that_expects_nothing_on_a_saved_row_conflict() {
    let f = fixture().await;
    f.service.put(f.id(), 0, &[draft("Bug")]).await.unwrap();
    f.service.put(f.id(), 1, &[draft("Bug")]).await.unwrap();
    assert_eq!(
        code(f.service.put(f.id(), 1, &[draft("Other")]).await),
        "version-conflict"
    );
    assert_eq!(
        code(f.service.put(f.id(), 0, &[draft("Other")]).await),
        "version-conflict"
    );
    assert_eq!(
        names(&f.service.get(f.id()).await.unwrap()),
        ["Bug"],
        "a refused save changes nothing"
    );
    assert_eq!(f.feed().await.len(), 2);
}

#[tokio::test]
async fn a_version_when_nothing_is_saved_conflicts() {
    let f = fixture().await;
    assert_eq!(
        code(f.service.put(f.id(), 3, &[draft("Bug")]).await),
        "version-conflict"
    );
    assert_eq!(f.rows().await, 0);
}

#[tokio::test]
async fn a_negative_version_and_invalid_templates_are_refused_before_anything_is_written() {
    let f = fixture().await;
    assert_eq!(
        code(f.service.put(f.id(), -1, &[draft("Bug")]).await),
        "version-invalid"
    );
    let refused = f
        .service
        .put(f.id(), 0, &[draft("Bug"), draft("bug")])
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "ticket-templates-invalid");
    assert_eq!(refused.fields()[0].field, "items[1].name");
    assert_eq!(f.rows().await, 0);
}

#[tokio::test]
async fn clearing_brings_the_built_ins_back_at_a_higher_version_and_wakes_the_streams() {
    let f = fixture().await;
    f.service.put(f.id(), 0, &[draft("Chore")]).await.unwrap();
    f.service.clear(f.id(), 1).await.unwrap();
    let state = f.service.get(f.id()).await.unwrap();
    assert_eq!(names(&state), ["Bug", "Feature", "Refactor"]);
    assert_eq!(state.version, Some(Version::parse(2).unwrap()));
    assert_eq!(f.rows().await, 1, "a marker row keeps the version counting");
    let project = f.id().as_uuid();
    assert_eq!(
        f.feed().await.last(),
        Some(&(Entity::Setting, project, ChangeOp::Update))
    );
    assert!(f.signal_is_current().await, "a restore wakes the streams");
}

#[tokio::test]
async fn a_save_after_a_restore_needs_the_version_of_the_restore() {
    let f = fixture().await;
    f.service.put(f.id(), 0, &[draft("Bug")]).await.unwrap();
    // tab A read version 1; tab B restores the built-ins and saves again
    f.service.clear(f.id(), 1).await.unwrap();
    f.service.put(f.id(), 2, &[draft("Chore")]).await.unwrap();
    assert_eq!(
        code(f.service.put(f.id(), 1, &[draft("Stale")]).await),
        "version-conflict"
    );
    assert_eq!(
        code(f.service.put(f.id(), 0, &[draft("Stale")]).await),
        "version-conflict"
    );
    let state = f.service.get(f.id()).await.unwrap();
    assert_eq!(names(&state), ["Chore"]);
    assert_eq!(state.version, Some(Version::parse(3).unwrap()));
}

#[tokio::test]
async fn a_save_on_the_restored_built_ins_needs_the_marker_version_not_zero() {
    let f = fixture().await;
    f.service.put(f.id(), 0, &[draft("Bug")]).await.unwrap();
    f.service.clear(f.id(), 1).await.unwrap();
    assert_eq!(
        code(f.service.put(f.id(), 0, &[draft("Chore")]).await),
        "version-conflict"
    );
    assert_eq!(
        code(f.service.put(f.id(), 1, &[draft("Chore")]).await),
        "version-conflict"
    );
    let saved = f.service.put(f.id(), 2, &[draft("Chore")]).await.unwrap();
    assert_eq!(saved.version, Some(Version::parse(3).unwrap()));
}

#[tokio::test]
async fn clearing_with_a_stale_version_or_with_nothing_saved_conflicts() {
    let f = fixture().await;
    let nothing = f.service.clear(f.id(), 1).await.unwrap_err();
    assert_eq!(nothing.code(), "version-conflict");
    assert!(nothing.message().contains("no saved ticket templates"));
    f.service.put(f.id(), 0, &[draft("Chore")]).await.unwrap();
    let stale = f.service.clear(f.id(), 2).await.unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    assert!(stale.message().contains("were changed by someone else"));
    assert_eq!(code(f.service.clear(f.id(), 0).await), "version-invalid");
    assert_eq!(f.rows().await, 1);
    assert_eq!(f.feed().await.len(), 1, "a refused restore records nothing");
}

#[tokio::test]
async fn an_unknown_project_answers_not_found_for_get_put_and_clear() {
    let f = fixture().await;
    let unknown = Id::from_uuid(uuid::Uuid::from_u128(99));
    assert_eq!(code(f.service.get(unknown).await), "project-not-found");
    assert_eq!(
        code(f.service.put(unknown, 0, &[draft("Bug")]).await),
        "project-not-found"
    );
    assert_eq!(code(f.service.clear(unknown, 1).await), "project-not-found");
    assert_eq!(f.rows().await, 0);
}

#[tokio::test]
async fn a_stored_row_with_an_invalid_entry_reads_without_it() {
    let f = fixture().await;
    let key = format!("ticket-templates.{}", f.id().as_uuid());
    let long = "d".repeat(8001);
    let value = serde_json::json!({ "items": [
        { "name": "Kept", "description": "", "acceptance": "", "labels": [], "priority": null },
        { "name": "Dropped", "description": long, "acceptance": "", "labels": [], "priority": null },
        { "name": "Also kept", "description": "", "acceptance": "", "labels": ["x"], "priority": "low" },
    ]})
    .to_string();
    sqlx::query("INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 4, 0)")
        .bind(key)
        .bind(value)
        .execute(&f.raw)
        .await
        .unwrap();
    let state = f.service.get(f.id()).await.unwrap();
    assert_eq!(names(&state), ["Kept", "Also kept"]);
    assert_eq!(state.version, Some(Version::parse(4).unwrap()));
}

#[tokio::test]
async fn a_project_deleted_before_the_write_answers_no_project_and_leaves_no_row() {
    let f = fixture().await;
    f.projects
        .delete(f.id(), f.project.version())
        .await
        .unwrap();
    let outcome = f
        .store
        .write(f.id(), "{\"items\":[]}", None, Timestamp::from_millis(1))
        .await
        .unwrap();
    assert_eq!(outcome, WriteOutcome::NoProject);
    assert_eq!(
        code(f.service.clear(f.id(), 1).await),
        "project-not-found",
        "a restore on a gone project finds no project"
    );
    assert_eq!(f.rows().await, 0);
    assert!(f.feed().await.is_empty());
}

#[tokio::test]
async fn deleting_a_project_removes_its_templates_and_no_other_row() {
    let f = fixture().await;
    let other = f.projects.create("BOX", "Boxes").await.unwrap();
    f.service.put(f.id(), 0, &[draft("Bug")]).await.unwrap();
    f.service
        .put(other.id(), 0, &[draft("Chore")])
        .await
        .unwrap();
    assert_eq!(f.rows().await, 2);
    f.projects
        .delete(f.id(), f.project.version())
        .await
        .unwrap();
    assert_eq!(f.rows().await, 1);
    assert_eq!(
        names(&f.service.get(other.id()).await.unwrap()),
        ["Chore"],
        "the other project keeps its templates"
    );
    let feed = f.feed().await;
    assert!(
        feed.iter().all(|(_, _, op)| *op != ChangeOp::Delete),
        "the project delete covers the row, no setting change is added"
    );
}

#[tokio::test]
async fn two_writes_with_the_same_expected_version_apply_once() {
    let f = fixture().await;
    f.service.put(f.id(), 0, &[draft("Bug")]).await.unwrap();
    let at = Timestamp::from_millis(5);
    let (first, second) = tokio::join!(
        f.store
            .write(f.id(), "{\"items\":[]}", Some(Version::INITIAL), at),
        f.store
            .write(f.id(), "{\"items\":[]}", Some(Version::INITIAL), at),
    );
    let outcomes = [first.unwrap(), second.unwrap()];
    let applied = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, WriteOutcome::Applied(_, version) if *version == Version::parse(2).unwrap()))
        .count();
    let stale = outcomes
        .iter()
        .filter(|outcome| **outcome == WriteOutcome::Stale)
        .count();
    assert_eq!((applied, stale), (1, 1));
}
