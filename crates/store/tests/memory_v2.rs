#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use nullradix_app::memory::MemoryRepository;
use nullradix_domain::{
    Id, MemoryChanges, MemoryDetails, MemoryDraft, MemoryEntry, MemoryKind, MemoryScope, OriginRef,
    Timestamp, Validity, Version,
};
use nullradix_store::Store;

const NOW: Timestamp = Timestamp::from_millis(1_000);

fn draft(kind: MemoryKind, title: &str, always: bool) -> MemoryDraft {
    MemoryDraft::new(
        MemoryScope::Global,
        kind,
        title,
        "Body text",
        &[] as &[&str],
        always,
        Validity::default(),
    )
    .unwrap()
}

fn details() -> MemoryDetails {
    MemoryDetails::new(
        Some("Because the daemon is the only writer."),
        Some("When a second process wants the file."),
        Some("One writer, WAL"),
        Some(Timestamp::from_millis(9_000)),
        Some(OriginRef::parse("claude-session:7f3e-01").unwrap()),
    )
    .unwrap()
}

async fn insert(store: &Store, entry: &MemoryEntry) {
    let mut write = MemoryRepository::begin(store, &nullradix_domain::Revision::person())
        .await
        .unwrap();
    write.insert(entry).await.unwrap();
    write.commit().await.unwrap();
}

async fn read(store: &Store, id: Id<MemoryEntry>) -> MemoryEntry {
    let mut write = MemoryRepository::begin(store, &nullradix_domain::Revision::person())
        .await
        .unwrap();
    write.entry(id).await.unwrap().unwrap()
}

fn new_id() -> Id<MemoryEntry> {
    Id::from_uuid(uuid::Uuid::now_v7())
}

#[tokio::test]
async fn the_new_optional_fields_round_trip_through_insert_and_update() {
    let store = Store::in_memory().await.unwrap();
    let id = new_id();
    let entry = MemoryEntry::by_person(
        id,
        draft(MemoryKind::Decision, "Use WAL", false).with_details(details()),
        NOW,
    );
    insert(&store, &entry).await;
    let stored = read(&store, id).await;
    assert_eq!(stored, entry);
    assert_eq!(stored.record().details, details());

    let next = MemoryDetails {
        why: None,
        how_to_apply: Some(String::from("Always")),
        ..MemoryDetails::default()
    };
    let edited = stored
        .edited(
            MemoryChanges {
                details: Some(next.clone()),
                ..MemoryChanges::default()
            },
            Timestamp::from_millis(2_000),
        )
        .unwrap();
    let mut write = MemoryRepository::begin(&store, &nullradix_domain::Revision::person())
        .await
        .unwrap();
    write.update(&edited, Version::INITIAL).await.unwrap();
    write.commit().await.unwrap();
    let after = read(&store, id).await;
    assert_eq!(after.record().details, next);
    assert_eq!(after, edited);
}

#[tokio::test]
async fn entries_without_the_new_fields_read_them_as_none() {
    let store = Store::in_memory().await.unwrap();
    let id = new_id();
    insert(
        &store,
        &MemoryEntry::by_person(id, draft(MemoryKind::Rule, "Plain", false), NOW),
    )
    .await;
    assert_eq!(
        read(&store, id).await.record().details,
        MemoryDetails::default()
    );
}

#[tokio::test]
async fn a_journal_entry_is_stored_and_read_back() {
    let store = Store::in_memory().await.unwrap();
    let id = new_id();
    insert(
        &store,
        &MemoryEntry::by_person(id, draft(MemoryKind::Journal, "2026-12-12", false), NOW),
    )
    .await;
    assert_eq!(read(&store, id).await.record().kind, MemoryKind::Journal);
}

#[tokio::test]
async fn a_journal_entry_that_is_always_stays_out_of_the_prompt_entries() {
    let store = Store::in_memory().await.unwrap();
    let journal = new_id();
    let rule = new_id();
    insert(
        &store,
        &MemoryEntry::by_person(journal, draft(MemoryKind::Journal, "Day", true), NOW),
    )
    .await;
    insert(
        &store,
        &MemoryEntry::by_person(rule, draft(MemoryKind::Rule, "Kept", true), NOW),
    )
    .await;
    let always: Vec<Id<MemoryEntry>> = MemoryRepository::prompt_entries(&store, None, None, NOW)
        .await
        .unwrap()
        .into_iter()
        .map(|view| view.entry.id())
        .collect();
    assert_eq!(always, [rule]);
}
