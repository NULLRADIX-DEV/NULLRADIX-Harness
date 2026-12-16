#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::memory::{
    MemoryActor, MemoryFilter, MemoryInput, MemoryPatch, MemoryRepository, MemoryService,
    MemoryView, ScopeFilter, ScopeInput,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{
    ChangeFeed, ChangeOp, ChangeSignal, Clock, Entity, SystemClock, UuidV7Generator,
};
use nullradix_domain::{
    Board, Id, MemoryDraft, MemoryEntry, MemoryKind, MemoryOrigin, MemoryQuery, MemoryScope,
    MemoryState, Project, Timestamp, Validity,
};
use nullradix_store::Store;

struct Fixture {
    memory: MemoryService,
    projects: ProjectService,
    store: Arc<Store>,
    project: Id<Project>,
    board: Id<Board>,
    raw: sqlx::SqlitePool,
    _dir: nullradix_testkit::TestDir,
}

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
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        common::runners(&store, &signal).await,
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let project = projects.create("ARC", "Arc").await.unwrap();
    let board = boards.create(project.id(), "Main", &person).await.unwrap();
    Fixture {
        memory: MemoryService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal,
        ),
        projects,
        store,
        project: project.id(),
        board: board.board.id(),
        raw,
        _dir: dir,
    }
}

fn input(scope: &str, title: &str, body: &str) -> MemoryInput {
    MemoryInput {
        scope: ScopeInput {
            scope: scope.to_owned(),
            ..ScopeInput::default()
        },
        kind: String::from("knowledge"),
        title: title.to_owned(),
        body: body.to_owned(),
        ..MemoryInput::default()
    }
}

fn filter(query: &str) -> MemoryFilter {
    MemoryFilter {
        query: MemoryQuery::parse(query).unwrap(),
        limit: 50,
        ..MemoryFilter::default()
    }
}

/// Stores a global rule as agents proposed them before they wrote at once.
async fn leave_a_proposal(fx: &Fixture, title: &str) -> Id<MemoryEntry> {
    let draft = MemoryDraft::new(
        MemoryScope::Global,
        MemoryKind::Rule,
        title,
        "x",
        &[] as &[&str],
        false,
        Validity::default(),
    )
    .unwrap();
    let id = Id::from_uuid(uuid::Uuid::now_v7());
    let mut record = MemoryEntry::by_agent(id, draft, String::from("run:wish"), SystemClock.now())
        .record()
        .clone();
    record.state = MemoryState::Proposed;
    let mut write =
        MemoryRepository::begin(fx.store.as_ref(), &nullradix_domain::Revision::person())
            .await
            .unwrap();
    write.insert(&MemoryEntry::restore(record)).await.unwrap();
    write.commit().await.unwrap();
    id
}

async fn titles(fx: &Fixture, filter: &MemoryFilter) -> Vec<String> {
    fx.memory
        .list(&MemoryActor::Person, filter)
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.title)
        .collect()
}

#[tokio::test]
async fn an_entry_round_trips_with_every_field_and_feeds_changes() {
    let fx = fixture().await;
    let mut entry = input("project", "Use WAL", "The database runs in WAL mode.");
    entry.scope.project = Some(String::from("ARC"));
    entry.tags = vec![String::from("store"), String::from("sqlite")];
    entry.always = true;
    entry.valid_from = Some(10);
    entry.valid_until = Some(4_000_000_000_000);
    let created = fx
        .memory
        .create(
            &MemoryActor::Agent {
                writer: Some(String::from("run:r1")),
            },
            &entry,
        )
        .await
        .unwrap();
    let id = created.entry.id().to_string();
    let read = fx.memory.get(&MemoryActor::Person, &id).await.unwrap();
    assert_eq!(read, created);
    let record = read.entry.record();
    assert_eq!(record.scope, MemoryScope::Project(fx.project));
    assert_eq!(read.project_key.as_deref(), Some("ARC"));
    assert_eq!(record.tags, ["sqlite", "store"]);
    assert_eq!(record.state, MemoryState::Active);
    assert!(record.always);
    assert_eq!(record.origin, MemoryOrigin::Agent);
    assert_eq!(record.proposed_by.as_deref(), Some("run:r1"));
    assert_eq!(record.validity.from, Some(Timestamp::from_millis(10)));
    let edited = fx
        .memory
        .update(
            &MemoryActor::Person,
            &id,
            &MemoryPatch {
                title: Some(String::from("Keep WAL")),
                ..MemoryPatch::default()
            },
            read.entry.record().version,
        )
        .await
        .unwrap();
    assert_eq!(
        fx.memory.get(&MemoryActor::Person, &id).await.unwrap(),
        edited
    );
    let stale = fx
        .memory
        .delete(&MemoryActor::Person, &id, record.version)
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    fx.memory
        .delete(&MemoryActor::Person, &id, edited.entry.record().version)
        .await
        .unwrap();
    assert_eq!(
        fx.memory
            .get(&MemoryActor::Person, &id)
            .await
            .unwrap_err()
            .code(),
        "memory-not-found"
    );
    let ops: Vec<ChangeOp> = fx
        .store
        .changes_since(0, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|change| change.entity == Entity::Memory)
        .map(|change| change.op)
        .collect();
    assert_eq!(ops, [ChangeOp::Insert, ChangeOp::Update, ChangeOp::Delete]);
}

#[tokio::test]
async fn search_finds_words_in_title_body_and_tags_and_ranks_titles_first() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    fx.memory
        .create(
            &person,
            &input("global", "Logging", "Write traces with tracing."),
        )
        .await
        .unwrap();
    fx.memory
        .create(
            &person,
            &input("global", "Tracing spans", "Name each span."),
        )
        .await
        .unwrap();
    let mut tagged = input("global", "Ports", "Daemon ports.");
    tagged.tags = vec![String::from("networking")];
    fx.memory.create(&person, &tagged).await.unwrap();
    assert_eq!(
        titles(&fx, &filter("TRACING")).await,
        ["Tracing spans", "Logging"]
    );
    assert_eq!(titles(&fx, &filter("network")).await, ["Ports"]);
    assert_eq!(
        titles(&fx, &filter("tracing span")).await,
        ["Tracing spans"]
    );
    assert_eq!(titles(&fx, &filter("absent")).await, Vec::<String>::new());
    let hit = fx
        .memory
        .list(&MemoryActor::Person, &filter("traces"))
        .await
        .unwrap();
    assert!(
        hit.items[0]
            .snippet
            .as_deref()
            .unwrap()
            .contains("\u{2}traces\u{3}"),
        "{:?}",
        hit.items[0].snippet
    );
}

const FRONT: &str = "---\nname: Wombat notes\ndescription: Quokka habit of the team\n---\nThe body holds an axolotl.\n";

async fn snippet_of(fx: &Fixture, query: &str) -> Option<String> {
    let page = fx
        .memory
        .list(&MemoryActor::Person, &filter(query))
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1, "{query}");
    page.items[0].snippet.clone()
}

#[tokio::test]
async fn a_hit_in_the_front_matter_name_shows_no_snippet() {
    let fx = fixture().await;
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Team notes", FRONT))
        .await
        .unwrap();
    assert_eq!(snippet_of(&fx, "wombat").await, None);
}

#[tokio::test]
async fn a_hit_in_the_front_matter_description_shows_the_description_text() {
    let fx = fixture().await;
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Team notes", FRONT))
        .await
        .unwrap();
    let snippet = snippet_of(&fx, "quokka").await.unwrap();
    assert!(snippet.contains("\u{2}Quokka\u{3}"), "{snippet:?}");
    assert!(!snippet.contains("---"), "{snippet:?}");
    assert!(!snippet.contains("name:"), "{snippet:?}");
    assert!(!snippet.contains("description:"), "{snippet:?}");
    assert!(!snippet.contains("axolotl"), "{snippet:?}");
}

#[tokio::test]
async fn a_hit_in_the_body_after_the_front_matter_shows_body_text_only() {
    let fx = fixture().await;
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Team notes", FRONT))
        .await
        .unwrap();
    let snippet = snippet_of(&fx, "axolotl").await.unwrap();
    assert!(snippet.contains("\u{2}axolotl\u{3}"), "{snippet:?}");
    assert!(!snippet.contains("---"), "{snippet:?}");
    assert!(!snippet.contains("name:"), "{snippet:?}");
    assert!(!snippet.contains("Quokka"), "{snippet:?}");
}

async fn create_plain(fx: &Fixture, body: &str) {
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Team notes", body))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_word_in_the_name_and_the_body_shows_the_body_text() {
    let fx = fixture().await;
    create_plain(
        &fx,
        "---\nname: legacy-parity\ndescription: Every feature moves over\n---\nKeep the legacy way.\n",
    )
    .await;
    let snippet = snippet_of(&fx, "legacy").await.unwrap();
    assert!(snippet.contains("\u{2}legacy\u{3}"), "{snippet:?}");
    assert!(snippet.contains("way"), "{snippet:?}");
    assert!(!snippet.contains("name:"), "{snippet:?}");
}

#[tokio::test]
async fn a_word_in_the_name_and_the_description_shows_the_description_text() {
    let fx = fixture().await;
    create_plain(
        &fx,
        "---\nname: legacy-parity\ndescription: Every legacy feature moves over\n---\nThe body says little.\n",
    )
    .await;
    let snippet = snippet_of(&fx, "legacy").await.unwrap();
    assert!(snippet.contains("\u{2}legacy\u{3}"), "{snippet:?}");
    assert!(snippet.contains("Every"), "{snippet:?}");
    assert!(!snippet.contains("name:"), "{snippet:?}");
    assert!(!snippet.contains("description:"), "{snippet:?}");
}

#[tokio::test]
async fn a_word_only_in_the_name_with_other_front_matter_shows_no_snippet() {
    let fx = fixture().await;
    create_plain(
        &fx,
        "---\nname: legacy-parity\ndescription: Every feature moves over\n---\nThe body says little.\n",
    )
    .await;
    assert_eq!(snippet_of(&fx, "legacy").await, None);
}

#[tokio::test]
async fn a_hit_in_a_block_scalar_description_shows_its_text() {
    let fx = fixture().await;
    create_plain(
        &fx,
        "---\nname: Plain\ndescription: >-\n  Folded text about\n  the platypus habit\ntype: x\n---\nBody.\n",
    )
    .await;
    let snippet = snippet_of(&fx, "platypus").await.unwrap();
    assert!(snippet.contains("\u{2}platypus\u{3}"), "{snippet:?}");
    assert!(!snippet.contains("description:"), "{snippet:?}");
    assert!(!snippet.contains("type:"), "{snippet:?}");
}

#[tokio::test]
async fn a_term_that_is_inside_the_description_key_still_shows_the_description_hit() {
    let fx = fixture().await;
    create_plain(
        &fx,
        "---\nname: Plain\ndescription: Run the build script first\n---\nBody.\n",
    )
    .await;
    let snippet = snippet_of(&fx, "script").await.unwrap();
    assert!(
        snippet.contains("build \u{2}script\u{3} first"),
        "{snippet:?}"
    );
    assert!(!snippet.contains("description:"), "{snippet:?}");
    assert!(!snippet.contains("des"), "{snippet:?}");
}

#[tokio::test]
async fn a_term_that_is_inside_the_key_of_a_block_scalar_description_shows_its_hit() {
    let fx = fixture().await;
    create_plain(
        &fx,
        "---\nname: Plain\ndescription: >-\n  Folded text about\n  the motion habit\ntype: x\n---\nBody.\n",
    )
    .await;
    let snippet = snippet_of(&fx, "tion").await.unwrap();
    assert!(snippet.contains("mo\u{2}tion\u{3} habit"), "{snippet:?}");
    assert!(!snippet.contains("description:"), "{snippet:?}");
    assert!(!snippet.contains("type:"), "{snippet:?}");
}

#[tokio::test]
async fn a_term_that_is_inside_a_metadata_description_key_shows_the_description_hit() {
    let fx = fixture().await;
    create_plain(
        &fx,
        "---\nname: Plain\nmetadata:\n  description: Run the build script first\n---\nBody.\n",
    )
    .await;
    let snippet = snippet_of(&fx, "script").await.unwrap();
    assert!(
        snippet.contains("build \u{2}script\u{3} first"),
        "{snippet:?}"
    );
    assert!(!snippet.contains("metadata"), "{snippet:?}");
}

#[tokio::test]
async fn a_hit_in_the_description_and_the_body_shows_the_body_text() {
    let fx = fixture().await;
    create_plain(
        &fx,
        "---\nname: Plain\ndescription: Run the build script first\n---\nThe body has a script too.\n",
    )
    .await;
    let snippet = snippet_of(&fx, "script").await.unwrap();
    assert!(snippet.contains("a \u{2}script\u{3} too"), "{snippet:?}");
    assert!(!snippet.contains("build"), "{snippet:?}");
}

#[tokio::test]
async fn a_hit_on_the_front_matter_fence_shows_no_front_matter_line() {
    let fx = fixture().await;
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Team notes", FRONT))
        .await
        .unwrap();
    let snippet = snippet_of(&fx, "---").await;
    assert!(snippet.is_none_or(|text| !text.contains("name:")));
}

#[tokio::test]
async fn a_hit_in_a_body_without_front_matter_is_cut_around_the_hit() {
    let fx = fixture().await;
    let body = format!("{} needle {}", "before ".repeat(20), "after ".repeat(20));
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Plain", &body))
        .await
        .unwrap();
    let snippet = snippet_of(&fx, "needle").await.unwrap();
    assert!(snippet.contains("\u{2}needle\u{3}"), "{snippet:?}");
    assert!(snippet.starts_with("..."), "{snippet:?}");
    assert!(snippet.ends_with("..."), "{snippet:?}");
    assert!(snippet.chars().count() < 40, "{snippet:?}");
}

#[tokio::test]
async fn short_words_match_by_containment() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    fx.memory
        .create(&person, &input("global", "Go modules", "Use go mod tidy."))
        .await
        .unwrap();
    fx.memory
        .create(&person, &input("global", "Rust", "Crates and workspaces."))
        .await
        .unwrap();
    assert_eq!(titles(&fx, &filter("go")).await, ["Go modules"]);
    assert_eq!(titles(&fx, &filter("go tidy")).await, ["Go modules"]);
    assert_eq!(
        titles(&fx, &filter("go crates")).await,
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn quotes_and_operators_in_a_search_are_plain_text() {
    let fx = fixture().await;
    fx.memory
        .create(
            &MemoryActor::Person,
            &input("global", "Quotes", "say \"NEAR\" AND OR NOT *"),
        )
        .await
        .unwrap();
    assert_eq!(titles(&fx, &filter("\"near\"")).await, ["Quotes"]);
    assert_eq!(titles(&fx, &filter("NOT* (or")).await, Vec::<String>::new());
    assert_eq!(titles(&fx, &filter("and")).await, ["Quotes"]);
}

#[tokio::test]
async fn filters_narrow_by_kind_state_tag_scope_and_force() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    let mut rule = input("global", "Global rule", "x");
    rule.kind = String::from("rule");
    rule.tags = vec![String::from("web")];
    fx.memory.create(&person, &rule).await.unwrap();
    let mut on_project = input("project", "Project fact", "x");
    on_project.scope.project = Some(String::from("ARC"));
    fx.memory.create(&person, &on_project).await.unwrap();
    let mut on_board = input("board", "Board fact", "x");
    on_board.scope.board = Some(fx.board.to_string());
    fx.memory.create(&person, &on_board).await.unwrap();
    let mut expired = input("global", "Expired", "x");
    expired.valid_until = Some(5);
    fx.memory.create(&person, &expired).await.unwrap();
    leave_a_proposal(&fx, "Wish").await;

    let mut by = filter("");
    by.kind = Some(MemoryKind::Rule);
    let mut found = titles(&fx, &by).await;
    found.sort();
    assert_eq!(found, ["Global rule", "Wish"]);
    by.state = Some(MemoryState::Proposed);
    assert_eq!(titles(&fx, &by).await, ["Wish"]);
    let mut by = filter("");
    by.tag = Some(String::from("web"));
    assert_eq!(titles(&fx, &by).await, ["Global rule"]);
    by.tag = Some(String::from("we"));
    assert_eq!(titles(&fx, &by).await, Vec::<String>::new());
    let mut by = filter("");
    by.scope = ScopeFilter::Project(fx.project);
    let mut found = titles(&fx, &by).await;
    found.sort();
    assert_eq!(found, ["Board fact", "Project fact"]);
    by.scope = ScopeFilter::Board(fx.board);
    assert_eq!(titles(&fx, &by).await, ["Board fact"]);
    by.scope = ScopeFilter::Global;
    assert_eq!(titles(&fx, &by).await.len(), 3);
    let mut by = filter("");
    by.state = Some(MemoryState::Active);
    by.in_force_at = Some(Timestamp::from_millis(10));
    let mut found = titles(&fx, &by).await;
    found.sort();
    assert_eq!(found, ["Board fact", "Global rule", "Project fact"]);
    let mut by = filter("");
    by.origin = Some(MemoryOrigin::Agent);
    assert_eq!(titles(&fx, &by).await, ["Wish"]);
    by.origin = Some(MemoryOrigin::Person);
    assert_eq!(titles(&fx, &by).await.len(), 4);
    by.origin = Some(MemoryOrigin::File);
    assert_eq!(titles(&fx, &by).await, Vec::<String>::new());
}

#[tokio::test]
async fn the_agent_filter_lists_the_newest_change_first() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    fx.memory
        .create(&person, &input("global", "By hand", "x"))
        .await
        .unwrap();
    store_written(&fx, "run:first", 3_000, MemoryState::Active).await;
    store_written(&fx, "session:second", 5_000, MemoryState::Active).await;
    store_written(&fx, "run:third", 4_000, MemoryState::Active).await;
    let mut by = filter("");
    by.origin = Some(MemoryOrigin::Agent);
    let listed = fx.memory.list(&person, &by).await.unwrap();
    let writers: Vec<_> = listed
        .items
        .iter()
        .filter_map(|item| item.proposed_by.as_deref())
        .collect();
    assert_eq!(writers, ["session:second", "run:third", "run:first"]);
}

#[tokio::test]
async fn pages_say_whether_more_follow() {
    let fx = fixture().await;
    for n in 0..3 {
        fx.memory
            .create(
                &MemoryActor::Person,
                &input("global", &format!("E{n}"), "x"),
            )
            .await
            .unwrap();
    }
    let mut page = filter("");
    page.limit = 2;
    let first = fx.memory.list(&MemoryActor::Person, &page).await.unwrap();
    assert_eq!(first.items.len(), 2);
    page.before = Some(first.next.unwrap());
    let second = fx.memory.list(&MemoryActor::Person, &page).await.unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.next, None);
    // the store itself takes an empty page without failing
    page.limit = 0;
    page.before = None;
    for query in ["", "x"] {
        page.query = filter(query).query;
        let empty = MemoryRepository::list(fx.store.as_ref(), &page)
            .await
            .unwrap();
        assert!(empty.items.is_empty() && empty.next.is_none());
    }
}

/// Entries all changed at one moment; only the seq orders them.
async fn tied(fx: &Fixture, count: usize, body: &str) {
    for n in 0..count {
        fx.memory
            .create(
                &MemoryActor::Person,
                &input("global", &format!("T{n:02}"), body),
            )
            .await
            .unwrap();
    }
    sqlx::query("UPDATE memory_entries SET updated_at = 5")
        .execute(&fx.raw)
        .await
        .unwrap();
}

async fn all_pages(fx: &Fixture, query: &str, limit: u32) -> Vec<Vec<String>> {
    let mut page = filter(query);
    page.limit = limit;
    let mut pages = Vec::new();
    loop {
        let found = fx.memory.list(&MemoryActor::Person, &page).await.unwrap();
        pages.push(found.items.iter().map(|item| item.title.clone()).collect());
        match found.next {
            Some(next) => page.before = Some(next),
            None => return pages,
        }
    }
}

#[tokio::test]
async fn pages_of_a_list_are_disjoint_and_ties_go_by_the_newest_seq() {
    let fx = fixture().await;
    tied(&fx, 7, "same words here").await;
    let pages = all_pages(&fx, "", 3).await;
    assert_eq!(
        pages,
        [
            vec!["T06", "T05", "T04"],
            vec!["T03", "T02", "T01"],
            vec!["T00"]
        ]
    );
    let pages = all_pages(&fx, "same words", 3).await;
    let flat: Vec<&String> = pages.iter().flatten().collect();
    assert_eq!(flat.len(), 7, "{pages:?}");
    let mut unique = flat.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 7, "{pages:?}");
    assert_eq!(pages[0], ["T06", "T05", "T04"], "equal ranks go by seq");
}

#[tokio::test]
async fn a_cursor_of_the_other_order_is_refused() {
    let fx = fixture().await;
    tied(&fx, 3, "words").await;
    let mut page = filter("");
    page.limit = 1;
    let list = fx.memory.list(&MemoryActor::Person, &page).await.unwrap();
    let mut search = filter("words");
    search.before = list.next;
    let refused = fx
        .memory
        .list(&MemoryActor::Person, &search)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "memory-cursor-invalid");
}

#[tokio::test]
async fn always_entries_reach_prompts_of_their_scope_only() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    let mut global = input("global", "Everywhere", "x");
    global.always = true;
    fx.memory.create(&person, &global).await.unwrap();
    let mut on_board = input("board", "Board only", "x");
    on_board.scope.board = Some(fx.board.to_string());
    on_board.always = true;
    fx.memory.create(&person, &on_board).await.unwrap();
    let mut plain = input("global", "Plain", "x");
    plain.always = false;
    fx.memory.create(&person, &plain).await.unwrap();
    let names = |views: Vec<MemoryView>| -> Vec<String> {
        views
            .into_iter()
            .map(|view| view.entry.record().title.clone())
            .collect()
    };
    let store: &dyn MemoryRepository = fx.store.as_ref();
    assert_eq!(
        names(store.prompt_entries(None, None, NOW).await.unwrap()),
        ["Everywhere", "Plain"]
    );
    assert_eq!(
        names(
            store
                .prompt_entries(Some(fx.project), Some(fx.board), NOW)
                .await
                .unwrap()
        ),
        ["Everywhere", "Board only", "Plain"]
    );
    let other = fx.projects.create("OTH", "Other").await.unwrap();
    let mut elsewhere = input("project", "Other project only", "x");
    elsewhere.scope.project = Some(String::from("OTH"));
    elsewhere.always = true;
    fx.memory.create(&person, &elsewhere).await.unwrap();
    assert_eq!(
        names(
            store
                .prompt_entries(Some(other.id()), None, NOW)
                .await
                .unwrap()
        ),
        ["Everywhere", "Other project only", "Plain"]
    );
    assert_eq!(
        names(
            store
                .prompt_entries(Some(fx.project), Some(fx.board), NOW)
                .await
                .unwrap()
        ),
        ["Everywhere", "Board only", "Plain"]
    );
    let section = fx
        .memory
        .prompt_section(Some(fx.project), Some(fx.board))
        .await
        .unwrap()
        .unwrap();
    assert!(section.contains("Board only") && !section.contains("Title: Plain"));
    assert!(!section.contains("Other project only"), "{section}");
    assert!(
        section.contains(&format!("scope=\"board {} of project ARC\"", fx.board)),
        "{section}"
    );
}

#[tokio::test]
async fn deleting_a_project_takes_its_entries_along() {
    let fx = fixture().await;
    let empty = fx.projects.create("EMP", "Empty").await.unwrap();
    let mut on_project = input("project", "Project fact", "x");
    on_project.scope.project = Some(String::from("EMP"));
    fx.memory
        .create(&MemoryActor::Person, &on_project)
        .await
        .unwrap();
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Stays", "x"))
        .await
        .unwrap();
    fx.projects
        .delete(empty.id(), empty.version())
        .await
        .unwrap();
    assert_eq!(titles(&fx, &filter("")).await, ["Stays"]);
    assert_eq!(titles(&fx, &filter("fact")).await, Vec::<String>::new());
}

const NOW: Timestamp = Timestamp::from_millis(10);

#[tokio::test]
async fn always_entries_outside_their_validity_stay_out_of_prompts() {
    let fx = fixture().await;
    let mut later = input("global", "Later", "x");
    later.always = true;
    later.valid_from = Some(20);
    fx.memory
        .create(&MemoryActor::Person, &later)
        .await
        .unwrap();
    let mut over = input("global", "Over", "x");
    over.always = true;
    over.valid_until = Some(10);
    fx.memory.create(&MemoryActor::Person, &over).await.unwrap();
    let mut now = input("global", "Now", "x");
    now.always = true;
    now.valid_from = Some(10);
    now.valid_until = Some(11);
    fx.memory.create(&MemoryActor::Person, &now).await.unwrap();
    let store: &dyn MemoryRepository = fx.store.as_ref();
    let titles: Vec<String> = store
        .prompt_entries(None, None, NOW)
        .await
        .unwrap()
        .into_iter()
        .map(|view| view.entry.record().title.clone())
        .collect();
    assert_eq!(titles, ["Now"]);
}

#[tokio::test]
async fn deleted_seqs_are_never_given_again() {
    let fx = fixture().await;
    let first = fx
        .memory
        .create(&MemoryActor::Person, &input("global", "First", "x"))
        .await
        .unwrap();
    let seq = |raw: sqlx::SqlitePool| async move {
        sqlx::query_scalar::<_, i64>("SELECT MAX(seq) FROM memory_entries")
            .fetch_one(&raw)
            .await
            .unwrap()
    };
    let used = seq(fx.raw.clone()).await;
    fx.memory
        .delete(
            &MemoryActor::Person,
            &first.entry.id().to_string(),
            first.entry.record().version,
        )
        .await
        .unwrap();
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Second", "x"))
        .await
        .unwrap();
    assert!(seq(fx.raw.clone()).await > used);
}

async fn integrity(fx: &Fixture) {
    sqlx::query("INSERT INTO memory_search (memory_search, rank) VALUES ('integrity-check', 1)")
        .execute(&fx.raw)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_search_follows_edits_and_deletes() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    let created = fx
        .memory
        .create(
            &person,
            &input("global", "Logging", "Write traces with tracing."),
        )
        .await
        .unwrap();
    integrity(&fx).await;
    let id = created.entry.id().to_string();
    let edited = fx
        .memory
        .update(
            &person,
            &id,
            &MemoryPatch {
                title: Some(String::from("Metrics")),
                body: Some(String::from("Count requests.")),
                tags: Some(vec![String::from("prometheus")]),
                ..MemoryPatch::default()
            },
            created.entry.record().version,
        )
        .await
        .unwrap();
    integrity(&fx).await;
    assert_eq!(titles(&fx, &filter("traces")).await, Vec::<String>::new());
    assert_eq!(titles(&fx, &filter("logging")).await, Vec::<String>::new());
    assert_eq!(titles(&fx, &filter("count")).await, ["Metrics"]);
    assert_eq!(titles(&fx, &filter("prometheus")).await, ["Metrics"]);
    fx.memory
        .delete(&person, &id, edited.entry.record().version)
        .await
        .unwrap();
    integrity(&fx).await;
    assert_eq!(titles(&fx, &filter("count")).await, Vec::<String>::new());

    let empty = fx.projects.create("EMP", "Empty").await.unwrap();
    let mut gone = input("project", "Cascade", "removed with its project");
    gone.scope.project = Some(String::from("EMP"));
    fx.memory.create(&person, &gone).await.unwrap();
    fx.projects
        .delete(empty.id(), empty.version())
        .await
        .unwrap();
    integrity(&fx).await;
    assert_eq!(titles(&fx, &filter("cascade")).await, Vec::<String>::new());
}

#[tokio::test]
async fn short_words_match_in_any_case() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    fx.memory
        .create(
            &person,
            &input("global", "\u{d6}l wechseln", "Alle 15000 km."),
        )
        .await
        .unwrap();
    fx.memory
        .create(&person, &input("global", "Kein \u{f6}l", "OK so."))
        .await
        .unwrap();
    let mut both = titles(&fx, &filter("\u{d6}l")).await;
    both.sort();
    assert_eq!(both, ["Kein \u{f6}l", "\u{d6}l wechseln"]);
    let mut lower = titles(&fx, &filter("\u{f6}L")).await;
    lower.sort();
    assert_eq!(lower, ["Kein \u{f6}l", "\u{d6}l wechseln"]);
    assert_eq!(titles(&fx, &filter("ok")).await, ["Kein \u{f6}l"]);
    assert_eq!(titles(&fx, &filter("KM")).await, ["\u{d6}l wechseln"]);
}

#[tokio::test]
async fn lists_carry_an_excerpt_and_not_the_whole_body() {
    let fx = fixture().await;
    let long = format!("{}{}", "a".repeat(300), "TAIL");
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Long", &long))
        .await
        .unwrap();
    let page = fx
        .memory
        .list(&MemoryActor::Person, &filter(""))
        .await
        .unwrap();
    assert_eq!(page.items[0].excerpt, "a".repeat(300));
    assert_eq!(page.items[0].snippet, None);
    let hit = fx
        .memory
        .list(&MemoryActor::Person, &filter("tail"))
        .await
        .unwrap();
    assert!(
        hit.items[0]
            .snippet
            .as_deref()
            .unwrap()
            .contains("\u{2}TAIL\u{3}")
    );
}

#[tokio::test]
async fn lists_carry_a_summary_from_the_front_matter() {
    let fx = fixture().await;
    let described = "---\nname: n\ndescription: D\n---\nText";
    fx.memory
        .create(
            &MemoryActor::Person,
            &input("global", "Described", described),
        )
        .await
        .unwrap();
    let wide = format!("---\nname: n\nnote: {}\n---\nText", "x".repeat(5000));
    fx.memory
        .create(&MemoryActor::Person, &input("global", "Wide", &wide))
        .await
        .unwrap();
    let page = fx
        .memory
        .list(&MemoryActor::Person, &filter(""))
        .await
        .unwrap();
    let summary_of = |title: &str| {
        page.items
            .iter()
            .find(|item| item.title == title)
            .unwrap()
            .summary
            .clone()
    };
    assert_eq!(summary_of("Described"), "D");
    assert_eq!(summary_of("Wide"), "");
}

#[tokio::test]
async fn parallel_writes_of_one_run_stop_at_the_limit() {
    let fx = Arc::new(fixture().await);
    let agent = MemoryActor::Agent {
        writer: Some(String::from("run:busy")),
    };
    let limit = usize::try_from(nullradix_app::memory::MEMORY_WRITES_MAX).unwrap();
    // every write waits here: all of them reach the store together
    let gate = Arc::new(tokio::sync::Barrier::new(limit + 10));
    let mut tasks = Vec::new();
    for n in 0..limit + 10 {
        let fx = fx.clone();
        let agent = agent.clone();
        let gate = gate.clone();
        tasks.push(tokio::spawn(async move {
            let mut entry = input("global", &format!("Note {n}"), "x");
            entry.kind = String::from("rule");
            gate.wait().await;
            fx.memory.create(&agent, &entry).await
        }));
    }
    let mut stored = 0;
    let mut refused = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(_) => stored += 1,
            Err(error) => {
                assert_eq!(error.code(), "memory-write-limit");
                refused += 1;
            }
        }
    }
    assert_eq!((stored, refused), (limit, 10));
}

async fn counts(fx: &Fixture, state: MemoryState) -> Vec<(Option<String>, u64)> {
    let by = MemoryFilter {
        state: Some(state),
        ..MemoryFilter::default()
    };
    fx.store
        .count_by_area(&by)
        .await
        .unwrap()
        .into_iter()
        .map(|area| (area.project_key, area.count))
        .collect()
}

#[tokio::test]
async fn counts_entries_per_area() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    let other = fx.projects.create("BRV", "Bravo").await.unwrap();
    for title in ["Global one", "Global two"] {
        fx.memory
            .create(&person, &input("global", title, "x"))
            .await
            .unwrap();
    }
    let mut elsewhere = input("project", "Elsewhere", "x");
    elsewhere.scope.project = Some(other.key().to_string());
    fx.memory.create(&person, &elsewhere).await.unwrap();
    for title in ["Fact one", "Fact two"] {
        let mut fact = input("project", title, "x");
        fact.scope.project = Some(String::from("ARC"));
        fx.memory.create(&person, &fact).await.unwrap();
    }
    let mut on_board = input("board", "Board fact", "x");
    on_board.scope.board = Some(fx.board.to_string());
    fx.memory.create(&person, &on_board).await.unwrap();
    let mut old = input("project", "Old fact", "x");
    old.scope.project = Some(String::from("ARC"));
    let old = fx.memory.create(&person, &old).await.unwrap();
    fx.memory
        .archive(
            &person,
            &old.entry.id().to_string(),
            old.entry.record().version,
        )
        .await
        .unwrap();

    assert_eq!(
        counts(&fx, MemoryState::Active).await,
        [
            (None, 2),
            (Some(String::from("ARC")), 3),
            (Some(String::from("BRV")), 1)
        ]
    );
    assert_eq!(
        counts(&fx, MemoryState::Archived).await,
        [(Some(String::from("ARC")), 1)]
    );
    assert_eq!(counts(&fx, MemoryState::Proposed).await, []);
}

/// Stores a rule written by `writer` at `created_at`, in `state`.
async fn store_written(fx: &Fixture, writer: &str, created_at: i64, state: MemoryState) {
    let draft = MemoryDraft::new(
        MemoryScope::Global,
        MemoryKind::Rule,
        "Written",
        "twelve bytes",
        &[] as &[&str],
        false,
        Validity::default(),
    )
    .unwrap();
    let id = Id::from_uuid(uuid::Uuid::now_v7());
    let mut record = MemoryEntry::by_agent(
        id,
        draft,
        writer.to_owned(),
        Timestamp::from_millis(created_at),
    )
    .record()
    .clone();
    record.state = state;
    let mut write =
        MemoryRepository::begin(fx.store.as_ref(), &nullradix_domain::Revision::person())
            .await
            .unwrap();
    write.insert(&MemoryEntry::restore(record)).await.unwrap();
    write.commit().await.unwrap();
}

#[tokio::test]
async fn the_written_totals_count_one_writer_after_the_window_start_whatever_became_of_the_entries()
{
    let fx = fixture().await;
    store_written(&fx, "run:a", 100, MemoryState::Active).await;
    store_written(&fx, "run:a", 101, MemoryState::Archived).await;
    store_written(&fx, "run:a", 102, MemoryState::Rejected).await;
    store_written(&fx, "run:a", 103, MemoryState::Proposed).await;
    store_written(&fx, "run:b", 200, MemoryState::Active).await;
    fx.memory
        .create(&MemoryActor::Person, &input("global", "By the person", "x"))
        .await
        .unwrap();
    let mut write =
        MemoryRepository::begin(fx.store.as_ref(), &nullradix_domain::Revision::person())
            .await
            .unwrap();
    let since = |millis| Timestamp::from_millis(millis);
    let all = write.written_by("run:a", since(99)).await.unwrap();
    assert_eq!((all.count, all.bytes), (4, 4 * 12));
    // an entry written exactly at the window start has left the window
    let later = write.written_by("run:a", since(100)).await.unwrap();
    assert_eq!((later.count, later.bytes), (3, 3 * 12));
    let none = write.written_by("run:a", since(103)).await.unwrap();
    assert_eq!(none.count, 0);
    let other = write.written_by("run:b", since(0)).await.unwrap();
    assert_eq!(other.count, 1);
    let nobody = write.written_by("run:c", since(0)).await.unwrap();
    assert_eq!((nobody.count, nobody.bytes), (0, 0));
}

#[tokio::test]
async fn a_write_of_the_day_before_does_not_hold_a_writer() {
    let fx = fixture().await;
    let now = nullradix_app::Clock::now(&SystemClock).as_millis();
    let day = nullradix_app::memory::MEMORY_WRITE_WINDOW_MILLIS;
    let limit = nullradix_app::memory::MEMORY_WRITES_MAX;
    for _ in 0..limit {
        store_written(&fx, "run:old", now - day - 60_000, MemoryState::Active).await;
    }
    let agent = MemoryActor::Agent {
        writer: Some(String::from("run:old")),
    };
    let first = fx
        .memory
        .create(&agent, &input("global", "Fresh", "x"))
        .await
        .unwrap();
    assert_eq!(first.entry.record().state, MemoryState::Active);
}

async fn remember(fx: &Fixture, scope: &str, title: &str, body: &str, always: bool) {
    let mut entry = input(scope, title, body);
    entry.scope.project = (scope == "project").then(|| String::from("ARC"));
    entry.always = always;
    fx.memory
        .create(&MemoryActor::Person, &entry)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_preview_shows_what_a_session_and_a_run_get_and_follows_the_budget() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    for n in 0..3 {
        remember(
            &fx,
            "project",
            &format!("Always {n}"),
            &"a".repeat(2000),
            true,
        )
        .await;
    }
    remember(&fx, "global", "Quiet", "Found by id.", false).await;
    let preview = fx
        .memory
        .context_preview(&person, fx.project)
        .await
        .unwrap();
    assert!(!preview.budget.custom);
    assert_eq!(
        preview.budget.tokens,
        nullradix_domain::CONTEXT_BUDGET_DEFAULT
    );
    assert_eq!((preview.run.full, preview.run.lines), (3, 1));
    assert!(preview.run.text.contains("Title: Always 0"));
    assert!(preview.run.text.contains("[knowledge] Quiet: Found by id."));
    assert!(preview.session.text.starts_with("NULLRADIX memory:"));
    assert!(preview.session.text.contains("## Memory"));
    assert_eq!(
        preview.run.tokens,
        preview.run.text.chars().count().div_ceil(4)
    );
    assert!(preview.run.largest[0].tokens >= preview.run.largest[1].tokens);
    assert_eq!(preview.run.limit, 32 * 1024);

    // 3 blocks of about 550 tokens: a budget for two moves the third to a line
    let set = fx
        .memory
        .set_context_budget(&person, fx.project, Some(1300))
        .await
        .unwrap();
    assert_eq!((set.tokens, set.custom), (1300, true));
    let again = fx
        .memory
        .context_preview(&person, fx.project)
        .await
        .unwrap();
    assert_eq!((again.run.full, again.run.lines), (2, 2));
    assert_eq!((again.session.full, again.session.lines), (2, 2));
    // the section a run prompt carries is the same text, built under the same budget
    let section = fx
        .memory
        .prompt_section(Some(fx.project), None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(section, again.run.text);
    // another project keeps the default
    let other = fx.projects.create("OTH", "Other").await.unwrap();
    let theirs = fx
        .memory
        .context_preview(&person, other.id())
        .await
        .unwrap();
    assert!(!theirs.budget.custom);

    let reset = fx
        .memory
        .set_context_budget(&person, fx.project, None)
        .await
        .unwrap();
    assert!(!reset.custom);
    let last = fx
        .memory
        .context_preview(&person, fx.project)
        .await
        .unwrap();
    assert_eq!(last.run.full, 3);
}

#[tokio::test]
async fn only_the_person_reads_the_preview_and_sets_a_budget_inside_the_range() {
    let fx = fixture().await;
    let agent = MemoryActor::Agent { writer: None };
    assert_eq!(
        fx.memory
            .context_preview(&agent, fx.project)
            .await
            .unwrap_err()
            .code(),
        "decision-needs-person"
    );
    assert_eq!(
        fx.memory
            .set_context_budget(&agent, fx.project, Some(1000))
            .await
            .unwrap_err()
            .code(),
        "decision-needs-person"
    );
    for tokens in [0, 199, 50_001] {
        let refused = fx
            .memory
            .set_context_budget(&MemoryActor::Person, fx.project, Some(tokens))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "memory-budget-invalid", "{tokens}");
    }
    for tokens in [200, 50_000] {
        fx.memory
            .set_context_budget(&MemoryActor::Person, fx.project, Some(tokens))
            .await
            .unwrap();
    }
    let gone = Id::<Project>::from_uuid(uuid::Uuid::from_u128(9));
    let missing = fx
        .memory
        .context_preview(&MemoryActor::Person, gone)
        .await
        .unwrap_err();
    assert_eq!(missing.code(), "project-not-found");
}

#[tokio::test]
async fn a_damaged_budget_row_reads_as_the_default_and_a_save_repairs_it() {
    let fx = fixture().await;
    sqlx::query("INSERT INTO settings (key, value, version, updated_at) VALUES ('memory-context', '[1]', 1, 0)")
        .execute(&fx.raw)
        .await
        .unwrap();
    let preview = fx
        .memory
        .context_preview(&MemoryActor::Person, fx.project)
        .await
        .unwrap();
    assert!(!preview.budget.custom);
    fx.memory
        .set_context_budget(&MemoryActor::Person, fx.project, Some(900))
        .await
        .unwrap();
    let after = fx
        .memory
        .context_preview(&MemoryActor::Person, fx.project)
        .await
        .unwrap();
    assert_eq!(after.budget.tokens, 900);
}

#[tokio::test]
async fn a_budget_outside_the_range_reads_as_the_default() {
    let fx = fixture().await;
    for stored in [199, 50_001, 0] {
        let value = format!(r#"{{"budgets":{{"{}":{stored}}}}}"#, fx.project.as_uuid());
        sqlx::query(
            "INSERT OR REPLACE INTO settings (key, value, version, updated_at) VALUES ('memory-context', ?, 1, 0)",
        )
        .bind(value)
        .execute(&fx.raw)
        .await
        .unwrap();
        let budget = fx
            .memory
            .context_preview(&MemoryActor::Person, fx.project)
            .await
            .unwrap()
            .budget;
        assert!(!budget.custom, "{stored}");
        assert_eq!(budget.tokens, 4000, "{stored}");
    }
    for stored in [200, 50_000] {
        let value = format!(r#"{{"budgets":{{"{}":{stored}}}}}"#, fx.project.as_uuid());
        sqlx::query("UPDATE settings SET value = ? WHERE key = 'memory-context'")
            .bind(value)
            .execute(&fx.raw)
            .await
            .unwrap();
        let budget = fx
            .memory
            .context_preview(&MemoryActor::Person, fx.project)
            .await
            .unwrap()
            .budget;
        assert_eq!(budget.tokens, stored);
    }
}

/// The entries the store reads for one index besides the always ones.
const INDEX_LIMIT: usize = 400;

#[tokio::test]
async fn the_index_load_is_bounded_ordered_and_leaves_out_journals_and_long_bodies() {
    let fx = fixture().await;
    let person = MemoryActor::Person;
    for n in 0..=INDEX_LIMIT {
        let mut entry = input("global", &format!("Note {n:03}"), "x");
        entry.kind = String::from("experience");
        fx.memory.create(&person, &entry).await.unwrap();
    }
    let mut rule = input("global", "Late rule", &"r".repeat(5000));
    rule.kind = String::from("rule");
    fx.memory.create(&person, &rule).await.unwrap();
    let mut journal = input("global", "Day log", "x");
    journal.kind = String::from("journal");
    fx.memory.create(&person, &journal).await.unwrap();
    remember(&fx, "global", "Always one", &"a".repeat(5000), true).await;
    // the rule takes a place of the limit, so the two oldest experiences fall off it
    sqlx::query("UPDATE memory_entries SET updated_at = 1 WHERE title = 'Note 000'")
        .execute(&fx.raw)
        .await
        .unwrap();
    sqlx::query("UPDATE memory_entries SET updated_at = 2 WHERE title = 'Note 001'")
        .execute(&fx.raw)
        .await
        .unwrap();
    let store: &dyn MemoryRepository = fx.store.as_ref();
    let views = store.prompt_entries(None, None, NOW).await.unwrap();
    let titles: Vec<&str> = views
        .iter()
        .map(|view| view.entry.record().title.as_str())
        .collect();
    assert_eq!(views.len(), INDEX_LIMIT + 1);
    assert_eq!(titles[0], "Always one");
    assert_eq!(titles[1], "Late rule");
    assert!(!titles.contains(&"Day log"));
    assert!(!titles.contains(&"Note 000"));
    assert!(!titles.contains(&"Note 001"));
    assert!(titles.contains(&"Note 002"));
    // always entries keep the whole body, the others a bounded head
    assert_eq!(views[0].entry.record().body.len(), 5000);
    assert!(views[1].entry.record().body.len() <= 400);
    assert!(views[1].entry.record().body.starts_with("rrr"));
}

#[tokio::test]
async fn the_index_counts_every_entry_past_its_load_cap_as_left_out() {
    let fx = fixture().await;
    let total = INDEX_LIMIT + 50;
    for n in 0..total {
        remember(&fx, "global", &format!("Note {n:03}"), "x", false).await;
    }
    let preview = fx
        .memory
        .context_preview(&MemoryActor::Person, fx.project)
        .await
        .unwrap();
    assert!(preview.run.left_out > 0);
    assert_eq!(preview.run.lines + preview.run.left_out, total);
    let left_out = preview.run.left_out;
    assert!(
        preview
            .run
            .text
            .contains(&format!("- and {left_out} more,")),
        "{}",
        preview.run.text
    );
}

#[tokio::test]
async fn a_front_matter_that_closes_after_the_first_400_characters_still_gives_the_line() {
    let fx = fixture().await;
    let filler = "tag-line: padding padding padding\n".repeat(20);
    let body = format!("---\nname: Late\n{filler}description: Closes late\n---\nBody.\n");
    assert!(body.find("description").unwrap() > 400);
    remember(&fx, "global", "Late close", &body, false).await;
    // an entry stored before descriptions were kept has none of its own
    sqlx::query("UPDATE memory_entries SET description = NULL WHERE title = 'Late close'")
        .execute(&fx.raw)
        .await
        .unwrap();
    let text = fx.memory.prompt_section(None, None).await.unwrap().unwrap();
    assert!(
        text.contains("[knowledge] Late close: Closes late\n"),
        "{text}"
    );
}
