#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::sync::Arc;

use nullradix_app::memory::{
    DuplicateRef, DuplicateReport, MemoryActor, MemoryInput, MemoryRepository, MemoryService,
    ScanLimits, ScopeInput,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{ChangeSignal, ErrorKind, SystemClock, UuidV7Generator};
use nullradix_domain::{Id, MemoryEntry, MemoryOrigin, MemoryScope, MemoryState, Version};
use nullradix_store::Store;
use sqlx::Row as _;

const LESSON: &str = "Heredocs unescape backslashes in the Bash tool, so write files that \
     contain backslashes with the Write or Edit tools instead of a shell heredoc.";
const OTHER: &str = "The release pipeline signs the installer, uploads it to the update feed and \
     then announces the new version in the channel for everybody.";

struct Fixture {
    memory: MemoryService,
    store: Arc<Store>,
    raw: sqlx::SqlitePool,
    _dir: nullradix_testkit::TestDir,
}

async fn fixture() -> Fixture {
    fixture_with(None).await
}

async fn fixture_with(limits: Option<ScanLimits>) -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    let signal = ChangeSignal::new();
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    projects.create("ARC", "Arc").await.unwrap();
    projects.create("BOX", "Box").await.unwrap();
    let memory = MemoryService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal,
    );
    Fixture {
        memory: match limits {
            Some(limits) => memory.with_scan_limits(limits),
            None => memory,
        },
        store,
        raw,
        _dir: dir,
    }
}

const PERSON: MemoryActor = MemoryActor::Person;

fn agent() -> MemoryActor {
    MemoryActor::Agent {
        writer: Some(String::from("run:1")),
    }
}

fn input(area: Option<&str>, kind: &str, title: &str, body: &str) -> MemoryInput {
    MemoryInput {
        scope: ScopeInput {
            scope: String::from(if area.is_some() { "project" } else { "global" }),
            project: area.map(str::to_owned),
            board: None,
        },
        kind: kind.to_owned(),
        title: title.to_owned(),
        body: body.to_owned(),
        tags: vec![String::from("shell")],
        ..MemoryInput::default()
    }
}

async fn add(fx: &Fixture, area: Option<&str>, title: &str, body: &str) -> DuplicateRef {
    let view = fx
        .memory
        .create(&PERSON, &input(area, "knowledge", title, body))
        .await
        .unwrap();
    DuplicateRef {
        id: view.entry.id(),
        version: view.entry.record().version,
    }
}

async fn report(fx: &Fixture) -> DuplicateReport {
    fx.memory.duplicates(&PERSON, false).await.unwrap()
}

async fn fresh(fx: &Fixture, id: Id<MemoryEntry>) -> DuplicateRef {
    let view = fx.memory.get(&PERSON, &id.to_string()).await.unwrap();
    DuplicateRef {
        id,
        version: view.entry.record().version,
    }
}

async fn state_of(fx: &Fixture, id: Id<MemoryEntry>) -> MemoryState {
    fx.memory
        .get(&PERSON, &id.to_string())
        .await
        .unwrap()
        .entry
        .record()
        .state
}

async fn links(fx: &Fixture) -> Vec<(Id<MemoryEntry>, Id<MemoryEntry>)> {
    sqlx::query("SELECT from_entry, to_entry FROM memory_links WHERE kind = 'supersedes'")
        .fetch_all(&fx.raw)
        .await
        .unwrap()
        .into_iter()
        .map(|row| {
            (
                Id::from_uuid(row.get::<uuid::Uuid, _>(0)),
                Id::from_uuid(row.get::<uuid::Uuid, _>(1)),
            )
        })
        .collect()
}

#[tokio::test]
async fn near_duplicates_are_found_across_projects_and_general_but_not_archived_or_other_text() {
    let fx = fixture().await;
    let general = add(&fx, None, "Heredoc escapes", LESSON).await;
    let arc = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let boxed = add(
        &fx,
        Some("BOX"),
        "Heredoc and backslashes",
        &LESSON.replace("tools", "tool"),
    )
    .await;
    let own = add(&fx, Some("BOX"), "Release", OTHER).await;
    let archived = add(&fx, Some("ARC"), "Heredoc escapes old", LESSON).await;
    fx.memory
        .archive(&PERSON, &archived.id.to_string(), archived.version)
        .await
        .unwrap();
    // journal days are never compared
    fx.memory
        .create(
            &PERSON,
            &input(Some("ARC"), "journal", "2026-12-13", LESSON),
        )
        .await
        .unwrap();
    let found = report(&fx).await;
    assert_eq!(found.clusters.len(), 1);
    let ids: Vec<_> = found.clusters[0].members.iter().map(|m| m.id).collect();
    assert_eq!(ids, [general.id, arc.id, boxed.id]);
    // General first, then by project key
    assert_eq!(found.clusters[0].members[0].scope, MemoryScope::Global);
    assert_eq!(
        found.clusters[0].members[1].project_key.as_deref(),
        Some("ARC")
    );
    assert!(!ids.contains(&own.id));
    assert!(!found.truncated);
    assert_eq!(found.threshold, 600);
}

#[tokio::test]
async fn agents_cannot_read_or_act_on_duplicates() {
    let fx = fixture().await;
    let a = add(&fx, None, "One", LESSON).await;
    let b = add(&fx, Some("ARC"), "One", LESSON).await;
    assert_eq!(
        fx.memory
            .duplicates(&agent(), false)
            .await
            .unwrap_err()
            .code(),
        "decision-needs-person"
    );
    let denied = |error: nullradix_app::AppError| {
        assert_eq!(error.kind(), ErrorKind::Forbidden);
        assert_eq!(error.code(), "decision-needs-person");
    };
    denied(
        fx.memory
            .merge_duplicates(&agent(), a, &[b])
            .await
            .unwrap_err(),
    );
    denied(
        fx.memory
            .lift_duplicates(&agent(), b, &[])
            .await
            .unwrap_err(),
    );
    denied(
        fx.memory
            .dismiss_duplicates(&agent(), &[a.id, b.id])
            .await
            .unwrap_err(),
    );
    assert_eq!(state_of(&fx, b.id).await, MemoryState::Active);
}

#[tokio::test]
async fn a_merge_archives_the_others_links_them_and_keeps_their_history() {
    let fx = fixture().await;
    let keeper = add(&fx, None, "Heredoc escapes", LESSON).await;
    let one = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let two = add(&fx, Some("BOX"), "Heredoc escapes", LESSON).await;
    let outcome = fx
        .memory
        .merge_duplicates(&PERSON, keeper, &[one, two])
        .await
        .unwrap();
    assert_eq!((outcome.entry, outcome.archived), (keeper.id, 2));
    assert_eq!(state_of(&fx, keeper.id).await, MemoryState::Active);
    assert_eq!(state_of(&fx, one.id).await, MemoryState::Archived);
    assert_eq!(state_of(&fx, two.id).await, MemoryState::Archived);
    // the keeper is untouched, and each archived entry keeps its old state
    assert_eq!(fresh(&fx, keeper.id).await.version, keeper.version);
    let versions = fx.store.versions(one.id, None, 10).await.unwrap();
    assert_eq!(versions.items.len(), 1);
    let mut linked = links(&fx).await;
    linked.sort();
    let mut expected = vec![(keeper.id, one.id), (keeper.id, two.id)];
    expected.sort();
    assert_eq!(linked, expected);
    assert_eq!(report(&fx).await.clusters, []);
}

#[tokio::test]
async fn a_merge_refuses_stale_versions_inactive_entries_and_loops_and_changes_nothing() {
    let fx = fixture().await;
    let a = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let b = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let stale = DuplicateRef {
        id: b.id,
        version: Version::parse(b.version.value() + 1).unwrap(),
    };
    let error = fx
        .memory
        .merge_duplicates(&PERSON, a, &[stale])
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    assert!(fx.memory.merge_duplicates(&PERSON, a, &[]).await.is_err());
    assert!(
        fx.memory
            .merge_duplicates(&PERSON, a, &[b, b])
            .await
            .is_err()
    );
    assert!(fx.memory.merge_duplicates(&PERSON, a, &[a]).await.is_err());
    // one good and one archived entry: the whole merge fails, the good one stays active
    let c = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let gone = add(&fx, Some("ARC"), "Heredoc escapes old", LESSON).await;
    fx.memory
        .archive(&PERSON, &gone.id.to_string(), gone.version)
        .await
        .unwrap();
    let gone = fresh(&fx, gone.id).await;
    let error = fx
        .memory
        .merge_duplicates(&PERSON, a, &[c, gone])
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-state-conflict");
    assert_eq!(state_of(&fx, c.id).await, MemoryState::Active);
    assert_eq!(links(&fx).await, []);
    // a loop: b replaces a, a comes back, and now a would replace b while b replaces a
    fx.memory.merge_duplicates(&PERSON, b, &[a]).await.unwrap();
    let a_archived = fresh(&fx, a.id).await;
    fx.memory
        .restore(&PERSON, &a.id.to_string(), a_archived.version)
        .await
        .unwrap();
    let (a, b) = (fresh(&fx, a.id).await, fresh(&fx, b.id).await);
    let error = fx
        .memory
        .merge_duplicates(&PERSON, a, &[b])
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-link-loop");
    assert_eq!(error.kind(), ErrorKind::Conflict);
    assert_eq!(state_of(&fx, b.id).await, MemoryState::Active);
    assert_eq!(links(&fx).await, [(b.id, a.id)]);
}

#[tokio::test]
async fn a_merge_into_a_narrower_scope_is_refused_and_changes_nothing() {
    let fx = fixture().await;
    let arc = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let boxed = add(&fx, Some("BOX"), "Heredoc escapes", LESSON).await;
    let general = add(&fx, None, "Heredoc escapes", LESSON).await;
    let same = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    for (keeper, other) in [(arc, boxed), (arc, general), (boxed, arc)] {
        let error = fx
            .memory
            .merge_duplicates(&PERSON, keeper, &[other])
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-merge-scope");
        assert_eq!(error.kind(), ErrorKind::Invalid);
    }
    // one entry out of scope stops the whole merge
    let error = fx
        .memory
        .merge_duplicates(&PERSON, arc, &[same, boxed])
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-merge-scope");
    for entry in [arc, boxed, general, same] {
        assert_eq!(state_of(&fx, entry.id).await, MemoryState::Active);
    }
    assert_eq!(links(&fx).await, []);
    // the same project, and General over anything, still merge
    fx.memory
        .merge_duplicates(&PERSON, arc, &[same])
        .await
        .unwrap();
    let arc = fresh(&fx, arc.id).await;
    let boxed = fresh(&fx, boxed.id).await;
    fx.memory
        .merge_duplicates(&PERSON, general, &[arc, boxed])
        .await
        .unwrap();
}

#[tokio::test]
async fn lifting_copies_a_project_entry_to_general_and_archives_every_project_copy() {
    let fx = fixture().await;
    let arc = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let boxed = add(&fx, Some("BOX"), "Heredoc escapes", LESSON).await;
    let outcome = fx
        .memory
        .lift_duplicates(&PERSON, arc, &[boxed])
        .await
        .unwrap();
    assert_eq!(outcome.archived, 2);
    let general = fx
        .memory
        .get(&PERSON, &outcome.entry.to_string())
        .await
        .unwrap();
    let record = general.entry.record();
    assert_eq!(record.scope, MemoryScope::Global);
    assert_eq!(record.state, MemoryState::Active);
    assert_eq!(record.origin, MemoryOrigin::Person);
    assert_eq!(
        (record.title.as_str(), record.body.as_str()),
        ("Heredoc escapes", LESSON)
    );
    assert_eq!(record.tags, ["shell"]);
    assert_eq!(state_of(&fx, arc.id).await, MemoryState::Archived);
    assert_eq!(state_of(&fx, boxed.id).await, MemoryState::Archived);
    let mut linked = links(&fx).await;
    linked.sort();
    let mut expected = vec![(outcome.entry, arc.id), (outcome.entry, boxed.id)];
    expected.sort();
    assert_eq!(linked, expected);
    assert_eq!(report(&fx).await.clusters, []);
}

#[tokio::test]
async fn lifting_a_general_entry_reuses_it_and_lifting_alone_moves_one_project_entry() {
    let fx = fixture().await;
    let general = add(&fx, None, "Heredoc escapes", LESSON).await;
    let arc = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let outcome = fx
        .memory
        .lift_duplicates(&PERSON, general, &[arc])
        .await
        .unwrap();
    assert_eq!((outcome.entry, outcome.archived), (general.id, 1));
    assert_eq!(state_of(&fx, general.id).await, MemoryState::Active);
    assert_eq!(state_of(&fx, arc.id).await, MemoryState::Archived);
    // a General entry alone has nothing to lift
    let error = fx
        .memory
        .lift_duplicates(&PERSON, general, &[])
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-duplicates-invalid");
    let alone = add(&fx, Some("BOX"), "Release", OTHER).await;
    let moved = fx
        .memory
        .lift_duplicates(&PERSON, alone, &[])
        .await
        .unwrap();
    assert_eq!(moved.archived, 1);
    assert_ne!(moved.entry, alone.id);
}

#[tokio::test]
async fn a_lift_keeps_the_general_entry_among_the_members_and_makes_no_second_copy() {
    let fx = fixture().await;
    let arc = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let general = add(&fx, None, "Heredoc escapes", LESSON).await;
    let boxed = add(&fx, Some("BOX"), "Heredoc escapes", LESSON).await;
    let outcome = fx
        .memory
        .lift_duplicates(&PERSON, arc, &[general, boxed])
        .await
        .unwrap();
    assert_eq!((outcome.entry, outcome.archived), (general.id, 2));
    assert_eq!(state_of(&fx, general.id).await, MemoryState::Active);
    assert_eq!(state_of(&fx, arc.id).await, MemoryState::Archived);
    assert_eq!(state_of(&fx, boxed.id).await, MemoryState::Archived);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memory_entries")
        .fetch_one(&fx.raw)
        .await
        .unwrap();
    assert_eq!(count, 3);
    let mut linked = links(&fx).await;
    linked.sort();
    let mut expected = vec![(general.id, arc.id), (general.id, boxed.id)];
    expected.sort();
    assert_eq!(linked, expected);
}

#[tokio::test]
async fn an_unchanged_set_of_entries_reuses_the_last_scan_and_a_change_scans_again() {
    let fx = fixture().await;
    let general = add(&fx, None, "Heredoc escapes", LESSON).await;
    let arc = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let first = report(&fx).await;
    assert_eq!(first.clusters.len(), 1);
    // behind the service's back: only a scan that reads the entries again would see it
    sqlx::query("UPDATE memory_entries SET title = 'Something else', body = ? WHERE id = ?")
        .bind(OTHER)
        .bind(arc.id.as_uuid())
        .execute(&fx.raw)
        .await
        .unwrap();
    assert_eq!(report(&fx).await, first);
    // scans at once agree, and none of them reads again
    let (a, b, c, d) = tokio::join!(
        fx.memory.duplicates(&PERSON, false),
        fx.memory.duplicates(&PERSON, false),
        fx.memory.duplicates(&PERSON, false),
        fx.memory.duplicates(&PERSON, false),
    );
    for found in [a, b, c, d] {
        assert_eq!(found.unwrap(), first);
    }
    // a change through the service scans again, and now sees what the row holds
    let third = add(&fx, Some("BOX"), "Heredoc escapes", LESSON).await;
    let later = report(&fx).await;
    let ids: Vec<_> = later.clusters[0].members.iter().map(|m| m.id).collect();
    assert_eq!(ids, [general.id, third.id]);
    // a dismissal is a change as well
    fx.memory
        .dismiss_duplicates(&PERSON, &[general.id, third.id])
        .await
        .unwrap();
    assert_eq!(report(&fx).await.clusters, []);
}

#[tokio::test]
async fn a_forced_scan_reads_again_though_no_entry_changed() {
    let fx = fixture().await;
    add(&fx, None, "Heredoc escapes", LESSON).await;
    let arc = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let first = report(&fx).await;
    assert_eq!(first.clusters.len(), 1);
    // behind the service's back, as a scan cut short by its deadline would leave things
    sqlx::query("UPDATE memory_entries SET title = 'Something else', body = ? WHERE id = ?")
        .bind(OTHER)
        .bind(arc.id.as_uuid())
        .execute(&fx.raw)
        .await
        .unwrap();
    assert_eq!(report(&fx).await, first);
    let forced = fx.memory.duplicates(&PERSON, true).await.unwrap();
    assert_eq!(forced.clusters, []);
    // the forced report is the one kept for the next plain read
    assert_eq!(report(&fx).await, forced);
}

#[tokio::test]
async fn a_scan_over_its_limits_says_so() {
    let fx = fixture_with(Some(ScanLimits {
        work: 0,
        deadline: None,
    }))
    .await;
    add(&fx, None, "Heredoc escapes", LESSON).await;
    add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let found = report(&fx).await;
    assert!(found.truncated);
    assert_eq!(found.clusters, []);
    let past = fixture_with(Some(ScanLimits {
        work: u64::MAX,
        deadline: Some(std::time::Instant::now()),
    }))
    .await;
    add(&past, None, "Heredoc escapes", LESSON).await;
    add(&past, Some("ARC"), "Heredoc escapes", LESSON).await;
    assert!(report(&past).await.truncated);
}

#[tokio::test]
async fn entries_of_skills_and_scripts_sources_are_not_compared_but_other_files_are() {
    let fx = fixture().await;
    let general = add(&fx, None, "Heredoc escapes", LESSON).await;
    let skill = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let script = add(&fx, Some("BOX"), "Heredoc escapes", LESSON).await;
    let doc = add(&fx, Some("BOX"), "Heredoc escapes docs", LESSON).await;
    for (entry, kind) in [(skill, "skills"), (script, "scripts"), (doc, "doc-repo")] {
        let source = uuid::Uuid::now_v7();
        sqlx::query(
            "INSERT INTO memory_sources (id, kind, path, scope, created_at, updated_at)
             VALUES (?, ?, ?, 'global', 1, 1)",
        )
        .bind(source)
        .bind(kind)
        .bind(format!("/sources/{kind}"))
        .execute(&fx.raw)
        .await
        .unwrap();
        sqlx::query("UPDATE memory_entries SET source_id = ? WHERE id = ?")
            .bind(source)
            .bind(entry.id.as_uuid())
            .execute(&fx.raw)
            .await
            .unwrap();
    }
    let found = report(&fx).await;
    let ids: Vec<_> = found.clusters[0].members.iter().map(|m| m.id).collect();
    // a skill or a script is meant to exist in many projects; a doc file is an ordinary entry
    assert_eq!(ids, [general.id, doc.id]);
    assert_eq!(found.scanned, 2);
}

#[tokio::test]
async fn a_lift_that_hits_a_secret_changes_nothing() {
    let fx = fixture().await;
    let arc = add(&fx, Some("ARC"), "Notes", LESSON).await;
    // an entry that already holds a key cannot be copied to General
    sqlx::query("UPDATE memory_entries SET body = ? WHERE id = ?")
        .bind("token ghp_R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx stays here for the example")
        .bind(arc.id.as_uuid())
        .execute(&fx.raw)
        .await
        .unwrap();
    let error = fx
        .memory
        .lift_duplicates(&PERSON, arc, &[])
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-secret");
    assert_eq!(state_of(&fx, arc.id).await, MemoryState::Active);
    assert_eq!(links(&fx).await, []);
}

#[tokio::test]
async fn dismissed_pairs_do_not_come_back_but_other_pairs_do() {
    let fx = fixture().await;
    let a = add(&fx, Some("ARC"), "Heredoc escapes", LESSON).await;
    let b = add(&fx, Some("BOX"), "Heredoc escapes", LESSON).await;
    let c = add(&fx, None, "Heredoc escapes", LESSON).await;
    assert_eq!(report(&fx).await.clusters[0].members.len(), 3);
    fx.memory
        .dismiss_duplicates(&PERSON, &[a.id, b.id])
        .await
        .unwrap();
    // c still ties them together
    assert_eq!(report(&fx).await.clusters[0].members.len(), 3);
    fx.memory
        .dismiss_duplicates(&PERSON, &[c.id, b.id])
        .await
        .unwrap();
    // dismissing again changes nothing
    fx.memory
        .dismiss_duplicates(&PERSON, &[b.id, a.id])
        .await
        .unwrap();
    let found = report(&fx).await;
    let ids: Vec<_> = found.clusters[0].members.iter().map(|m| m.id).collect();
    assert_eq!(ids, [c.id, a.id]);
    assert_eq!(fx.store.duplicate_dismissals().await.unwrap().len(), 2);
    fx.memory
        .dismiss_duplicates(&PERSON, &[a.id, c.id])
        .await
        .unwrap();
    assert_eq!(report(&fx).await.clusters, []);
    // deleting an entry drops its pairs
    let version = fresh(&fx, a.id).await.version;
    fx.memory
        .delete(&PERSON, &a.id.to_string(), version)
        .await
        .unwrap();
    assert_eq!(fx.store.duplicate_dismissals().await.unwrap().len(), 1);
}

#[tokio::test]
async fn dismissing_needs_two_to_twenty_different_known_entries() {
    let fx = fixture().await;
    let a = add(&fx, None, "One", LESSON).await;
    let b = add(&fx, None, "Two", LESSON).await;
    let invalid =
        |error: nullradix_app::AppError| assert_eq!(error.code(), "memory-duplicates-invalid");
    invalid(
        fx.memory
            .dismiss_duplicates(&PERSON, &[a.id])
            .await
            .unwrap_err(),
    );
    invalid(
        fx.memory
            .dismiss_duplicates(&PERSON, &[a.id, a.id])
            .await
            .unwrap_err(),
    );
    let missing = Id::<MemoryEntry>::from_uuid(uuid::Uuid::from_u128(5));
    let error = fx
        .memory
        .dismiss_duplicates(&PERSON, &[a.id, missing])
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-not-found");
    fx.memory
        .dismiss_duplicates(&PERSON, &[a.id, b.id])
        .await
        .unwrap();
}

#[tokio::test]
async fn the_scan_reads_the_newest_entries_up_to_its_limit_and_cuts_long_bodies() {
    let fx = fixture().await;
    let long = format!("{LESSON} {}", "tail ".repeat(2000));
    add(&fx, Some("ARC"), "Old", OTHER).await;
    add(&fx, Some("ARC"), "Long", &long).await;
    add(&fx, Some("BOX"), "New", LESSON).await;
    let read = fx.store.duplicate_candidates(2, 100).await.unwrap();
    assert!(read.more);
    assert_eq!(read.items.len(), 2);
    assert_eq!(read.items[0].title, "New");
    assert_eq!(read.items[1].title, "Long");
    assert_eq!(read.items[1].text.chars().count(), 100);
    let all = fx.store.duplicate_candidates(10, 100).await.unwrap();
    assert!(!all.more);
}
