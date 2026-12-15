#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::sync::Arc;

use nullradix_app::projects::ProjectService;
use nullradix_app::{
    ChangeFeed, ChangeOp, ChangeSignal, Entity, ErrorKind, SystemClock, UuidV7Generator,
};
use nullradix_domain::{Id, Version};
use nullradix_store::Store;
use tokio::sync::watch::Receiver;

struct Fixture {
    projects: ProjectService,
    store: Arc<Store>,
    head: Receiver<i64>,
}

impl Fixture {
    async fn ops(&self) -> Vec<ChangeOp> {
        self.store
            .changes_since(0, 100)
            .await
            .unwrap()
            .into_iter()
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
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal,
    );
    Fixture {
        projects,
        store,
        head,
    }
}

fn unknown() -> Id<nullradix_domain::Project> {
    Id::from_uuid(uuid::Uuid::from_u128(9))
}

#[tokio::test]
async fn creates_lists_and_reads_projects() {
    let mut fx = fixture().await;
    let zed = fx.projects.create("ZED", "Zed").await.unwrap();
    let arc = fx.projects.create("ARC", "  Arches  ").await.unwrap();

    let keys: Vec<String> = fx
        .projects
        .list()
        .await
        .unwrap()
        .into_iter()
        .map(|project| project.key().to_string())
        .collect();
    assert_eq!(keys, vec!["ARC", "ZED"]);
    assert_eq!(fx.projects.get(arc.id()).await.unwrap(), arc);
    assert_eq!(arc.name().as_str(), "Arches");

    let feed = fx.store.changes_since(0, 10).await.unwrap();
    assert_eq!(feed.len(), 2);
    assert_eq!(
        (feed[0].entity, feed[0].entity_id, feed[0].op),
        (Entity::Project, zed.id().as_uuid(), ChangeOp::Insert)
    );
    assert_eq!(fx.signalled(), Some(feed[1].seq));
}

#[tokio::test]
async fn rejects_invalid_input_and_taken_keys() {
    let fx = fixture().await;
    let error = fx.projects.create("a!", "Arches").await.unwrap_err();
    assert_eq!(error.code(), "project-key-invalid");
    let error = fx.projects.create("ARC", " ").await.unwrap_err();
    assert_eq!(error.code(), "project-name-empty");
    let error = fx
        .projects
        .create("ARC", &"x".repeat(201))
        .await
        .unwrap_err();
    assert_eq!(error.code(), "value-too-long");

    let arc = fx.projects.create(" arc ", "Arches").await.unwrap();
    assert_eq!(arc.key().as_str(), "ARC");
    let error = fx.projects.create("A-rc", "Other").await.unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::Conflict, "project-exists")
    );
    assert_eq!(fx.ops().await, vec![ChangeOp::Insert]);
}

#[tokio::test]
async fn renames_with_optimistic_concurrency() {
    let mut fx = fixture().await;
    let project = fx.projects.create("ARC", "Arches").await.unwrap();
    fx.signalled();
    let renamed = fx
        .projects
        .update(project.id(), Some("Arches 2"), None, project.version())
        .await
        .unwrap();
    assert_eq!(renamed.name().as_str(), "Arches 2");
    assert_eq!(renamed.version(), Version::from_stored(2));
    assert_eq!(fx.projects.get(project.id()).await.unwrap(), renamed);
    assert_eq!(fx.signalled(), Some(2));

    let stale = fx
        .projects
        .update(project.id(), Some("Arches 3"), None, project.version())
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");

    let missing = fx
        .projects
        .update(unknown(), Some("Nope"), None, Version::INITIAL)
        .await
        .unwrap_err();
    assert_eq!(missing.code(), "project-not-found");
    assert_eq!(fx.ops().await, vec![ChangeOp::Insert, ChangeOp::Update]);
    assert_eq!(fx.signalled(), None);
}

#[tokio::test]
async fn renaming_to_the_same_name_changes_nothing() {
    let mut fx = fixture().await;
    let project = fx.projects.create("ARC", "Arches").await.unwrap();
    fx.signalled();
    let same = fx
        .projects
        .update(project.id(), Some(" Arches "), None, project.version())
        .await
        .unwrap();
    assert_eq!(same, project);
    assert_eq!(fx.ops().await, vec![ChangeOp::Insert]);
    assert_eq!(fx.signalled(), None);
}

#[tokio::test]
async fn the_estimate_switch_changes_with_the_name_in_one_version() {
    let mut fx = fixture().await;
    let project = fx.projects.create("ARC", "Arches").await.unwrap();
    assert!(project.estimate_confirm());
    fx.signalled();
    let off = fx
        .projects
        .update(project.id(), None, Some(false), project.version())
        .await
        .unwrap();
    assert!(!off.estimate_confirm());
    assert_eq!(off.version(), Version::from_stored(2));
    assert_eq!(fx.signalled(), Some(2));
    let both = fx
        .projects
        .update(project.id(), Some("Arches 2"), Some(true), off.version())
        .await
        .unwrap();
    assert!(both.estimate_confirm());
    assert_eq!(both.name().as_str(), "Arches 2");
    assert_eq!(both.version(), Version::from_stored(3));
    assert_eq!(fx.projects.get(project.id()).await.unwrap(), both);
    // the same switch changes nothing
    let same = fx
        .projects
        .update(project.id(), None, Some(true), both.version())
        .await
        .unwrap();
    assert_eq!(same, both);
}

#[tokio::test]
async fn deletes_with_optimistic_concurrency() {
    let mut fx = fixture().await;
    let project = fx.projects.create("ARC", "Arches").await.unwrap();
    fx.signalled();
    let stale = fx
        .projects
        .delete(project.id(), Version::from_stored(5))
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    let missing = fx
        .projects
        .delete(unknown(), Version::INITIAL)
        .await
        .unwrap_err();
    assert_eq!(missing.code(), "project-not-found");
    assert_eq!(fx.ops().await, vec![ChangeOp::Insert]);

    fx.projects
        .delete(project.id(), project.version())
        .await
        .unwrap();
    assert_eq!(fx.signalled(), Some(2));
    assert_eq!(
        fx.projects.get(project.id()).await.unwrap_err().code(),
        "project-not-found"
    );
    let after_delete = fx
        .projects
        .update(project.id(), Some("Ghost"), None, project.version())
        .await
        .unwrap_err();
    assert_eq!(after_delete.code(), "project-not-found");
    assert_eq!(fx.ops().await, vec![ChangeOp::Insert, ChangeOp::Delete]);
}
