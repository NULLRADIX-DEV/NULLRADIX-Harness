#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::memory::{
    IMPORT_MAX, IMPORT_NAME_MAX, ImportOptions, MemoryActor, MemoryFilter, MemoryInput,
    MemoryRepository, MemoryService, MemorySummary, ScopeFilter, ScopeInput,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{ChangeSignal, Clock, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Board, Id, MEMORY_BODY_MAX, MemoryDraft, MemoryEntry, MemoryKind, MemoryOrigin, MemoryScope,
    MemoryState, Project, Validity,
};
use nullradix_store::Store;

struct Fixture {
    memory: MemoryService,
    store: Arc<Store>,
    project: Id<Project>,
    board: Id<Board>,
    _dir: nullradix_testkit::TestDir,
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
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
        store,
        project: project.id(),
        board: board.board.id(),
        _dir: dir,
    }
}

const PERSON: MemoryActor = MemoryActor::Person;

/// Stores a global rule as agents proposed them before they wrote at once.
async fn leave_a_proposal(fx: &Fixture, title: &str, body: &str) -> MemoryEntry {
    let draft = MemoryDraft::new(
        MemoryScope::Global,
        MemoryKind::Rule,
        title,
        body,
        &[] as &[&str],
        false,
        Validity::default(),
    )
    .unwrap();
    let id = Id::from_uuid(uuid::Uuid::now_v7());
    let mut record = MemoryEntry::by_agent(id, draft, String::from("run:old"), SystemClock.now())
        .record()
        .clone();
    record.state = MemoryState::Proposed;
    let proposal = MemoryEntry::restore(record);
    let mut write =
        MemoryRepository::begin(fx.store.as_ref(), &nullradix_domain::Revision::person())
            .await
            .unwrap();
    write.insert(&proposal).await.unwrap();
    write.commit().await.unwrap();
    proposal
}

fn entry(scope: &str, kind: &str, title: &str, body: &str) -> MemoryInput {
    MemoryInput {
        scope: ScopeInput {
            scope: scope.to_owned(),
            ..ScopeInput::default()
        },
        kind: kind.to_owned(),
        title: title.to_owned(),
        body: body.to_owned(),
        ..MemoryInput::default()
    }
}

async fn create(fx: &Fixture, input: &MemoryInput) -> String {
    fx.memory
        .create(&PERSON, input)
        .await
        .unwrap()
        .entry
        .id()
        .to_string()
}

async fn body_of(fx: &Fixture, id: &str) -> String {
    fx.memory
        .get(&PERSON, id)
        .await
        .unwrap()
        .entry
        .record()
        .body
        .clone()
}

async fn all_ids(fx: &Fixture) -> Vec<String> {
    let page = fx
        .memory
        .list(
            &PERSON,
            &MemoryFilter {
                limit: 500,
                ..MemoryFilter::default()
            },
        )
        .await
        .unwrap();
    page.items
        .into_iter()
        .map(|item| item.id.to_string())
        .collect()
}

fn marker_lines(text: &str) -> usize {
    text.lines()
        .filter(|line| line.starts_with("<!-- memory "))
        .count()
}

const TRICKY: [&str; 8] = [
    "plain",
    "ends with a line end\n",
    "<!-- memory {\"id\":\"x\"} -->\nafter",
    "<!-- /memory -->",
    "\\<!-- memory",
    "\\\\<!-- /memory -->\nnext",
    "C:\\dir\\new\\\\ \\n \\\n<!-- memory\n\\<!-- /memory\n",
    "tab\there\n\n\nthree blank lines above",
];

#[tokio::test]
async fn bodies_with_marker_lines_and_backslashes_survive_export_and_import() {
    let fx = fixture().await;
    let mut ids = Vec::new();
    for (n, body) in TRICKY.iter().enumerate() {
        ids.push(create(&fx, &entry("global", "knowledge", &format!("T{n}"), body)).await);
    }
    let text = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    assert_eq!(marker_lines(&text), TRICKY.len());
    for id in &ids {
        let version = fx
            .memory
            .get(&PERSON, id)
            .await
            .unwrap()
            .entry
            .record()
            .version;
        fx.memory.delete(&PERSON, id, version).await.unwrap();
    }
    assert_eq!(all_ids(&fx).await.len(), 0);
    let report = fx
        .memory
        .import(&PERSON, text.clone().into_bytes())
        .await
        .unwrap();
    assert_eq!(report.added, TRICKY.len() as u64);
    assert_eq!(report.skipped, 0);
    for (id, body) in ids.iter().zip(TRICKY) {
        assert_eq!(body_of(&fx, id).await, body);
    }
    let again = fx.memory.import(&PERSON, text.into_bytes()).await.unwrap();
    assert_eq!(again.unchanged, TRICKY.len() as u64);
    assert_eq!(again.added + again.updated + again.skipped, 0);
    fx.store.close().await;
}

#[tokio::test]
async fn an_import_updates_by_id_adds_the_rest_and_counts_each() {
    let fx = fixture().await;
    let mut project = entry("project", "decision", "Project call", "p body");
    project.scope.project = Some(String::from("ARC"));
    project.tags = vec![String::from("one"), String::from("two")];
    project.always = true;
    project.valid_from = Some(10);
    project.valid_until = Some(4_000_000_000_000);
    let mut board = entry("board", "rule", "Board rule", "b body");
    board.scope.board = Some(fx.board.to_string());
    let kept = create(&fx, &entry("global", "knowledge", "Kept", "same")).await;
    let changed = create(&fx, &entry("global", "knowledge", "Changed", "before")).await;
    let removed = create(&fx, &entry("global", "knowledge", "Removed", "gone soon")).await;
    let project_id = create(&fx, &project).await;
    let board_id = create(&fx, &board).await;
    let text = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    assert!(text.contains("\"project\":\"ARC\""));
    assert!(text.contains(&format!("\"board\":\"{}\"", fx.board)));
    let version = |id: &str| {
        let id = id.to_owned();
        let memory = &fx.memory;
        async move {
            memory
                .get(&PERSON, &id)
                .await
                .unwrap()
                .entry
                .record()
                .version
        }
    };
    fx.memory
        .update(
            &PERSON,
            &changed,
            &nullradix_app::memory::MemoryPatch {
                body: Some(String::from("edited after the export")),
                ..Default::default()
            },
            version(&changed).await,
        )
        .await
        .unwrap();
    fx.memory
        .delete(&PERSON, &removed, version(&removed).await)
        .await
        .unwrap();
    let report = fx.memory.import(&PERSON, text.into_bytes()).await.unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(report.updated, 1);
    assert_eq!(report.unchanged, 3);
    assert_eq!(report.skipped, 0);
    assert_eq!(body_of(&fx, &changed).await, "before");
    let back = fx.memory.get(&PERSON, &removed).await.unwrap();
    let record = back.entry.record();
    assert_eq!(record.origin, MemoryOrigin::Import);
    assert_eq!(record.state, MemoryState::Active);
    assert_eq!(record.title, "Removed");
    let project_back = fx.memory.get(&PERSON, &project_id).await.unwrap();
    let record = project_back.entry.record();
    assert_eq!(record.scope.project(), Some(fx.project));
    assert_eq!(record.tags, ["one", "two"]);
    assert!(record.always);
    assert_eq!(record.kind, MemoryKind::Decision);
    assert_eq!(
        fx.memory
            .get(&PERSON, &board_id)
            .await
            .unwrap()
            .entry
            .record()
            .scope
            .board(),
        Some(fx.board)
    );
    assert_eq!(body_of(&fx, &kept).await, "same");
}

#[tokio::test]
async fn export_holds_every_entry_but_rejected_ones_and_import_keeps_states() {
    let fx = fixture().await;
    let active = create(&fx, &entry("global", "rule", "Active one", "a")).await;
    let archived = create(&fx, &entry("global", "rule", "Archived one", "b")).await;
    let version = fx
        .memory
        .get(&PERSON, &archived)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    fx.memory
        .archive(&PERSON, &archived, version)
        .await
        .unwrap();
    let proposed = leave_a_proposal(&fx, "Proposed one", "c").await;
    let rejected = leave_a_proposal(&fx, "Rejected one", "d").await;
    fx.memory
        .reject(
            &PERSON,
            &rejected.id().to_string(),
            None,
            rejected.record().version,
        )
        .await
        .unwrap();
    let text = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    assert_eq!(marker_lines(&text), 3);
    assert!(!text.contains("Rejected one"));
    assert!(text.contains("\"state\":\"archived\""));
    assert!(text.contains("\"state\":\"proposed\""));
    let report = fx.memory.import(&PERSON, text.into_bytes()).await.unwrap();
    assert_eq!(report.unchanged, 3);
    let state = |id: String| {
        let memory = &fx.memory;
        async move { memory.get(&PERSON, &id).await.unwrap().entry.record().state }
    };
    assert_eq!(state(active).await, MemoryState::Active);
    assert_eq!(state(archived).await, MemoryState::Archived);
    assert_eq!(
        state(proposed.id().to_string()).await,
        MemoryState::Proposed
    );
}

#[tokio::test]
async fn a_rejected_entry_named_by_a_block_is_skipped_and_stays_as_it_is() {
    let fx = fixture().await;
    let rejected = leave_a_proposal(&fx, "Rejected one", "d").await;
    let id = rejected.id().to_string();
    fx.memory
        .reject(&PERSON, &id, None, rejected.record().version)
        .await
        .unwrap();
    let doc = format!(
        "<!-- memory {{\"id\":\"{id}\",\"kind\":\"rule\",\"title\":\"Revived\"}} -->\nnew\n<!-- /memory -->\n"
    );
    let report = fx.memory.import(&PERSON, doc.into_bytes()).await.unwrap();
    assert_eq!((report.added, report.updated, report.skipped), (0, 0, 1));
    let after = fx.memory.get(&PERSON, &id).await.unwrap();
    assert_eq!(after.entry.record().state, MemoryState::Rejected);
    assert_eq!(after.entry.record().title, "Rejected one");
}

#[tokio::test]
async fn damaged_and_invalid_blocks_are_skipped_and_the_rest_goes_in() {
    let fx = fixture().await;
    let id = |n: u32| format!("00000000-0000-7000-8000-{n:012}");
    let block =
        |fields: &str, body: &str| format!("<!-- memory {fields} -->\n{body}\n<!-- /memory -->\n");
    let doc = [
        "# a note around\n".to_owned(),
        block(&format!("{{\"id\":\"{}\",\"kind\":\"rule\",\"title\":\"Fine\"}}", id(1)), "ok"),
        block("{broken json}", "lost"),
        block(&format!("{{\"id\":\"{}\",\"kind\":\"nonsense\",\"title\":\"Kind\"}}", id(2)), "x"),
        block(&format!("{{\"id\":\"{}\",\"kind\":\"rule\",\"title\":\"\"}}", id(3)), "x"),
        block(&format!("{{\"id\":\"{}\",\"kind\":\"rule\",\"title\":\"No body\"}}", id(4)), " "),
        block(
            &format!("{{\"id\":\"{}\",\"kind\":\"rule\",\"title\":\"Scope\",\"scope\":\"project\",\"project\":\"NOPE\"}}", id(5)),
            "x",
        ),
        block(
            &format!("{{\"id\":\"{}\",\"kind\":\"rule\",\"title\":\"Dates\",\"validFrom\":9,\"validUntil\":3}}", id(6)),
            "x",
        ),
        block("{\"kind\":\"rule\",\"title\":\"No id\"}", "x"),
        block(&format!("{{\"id\":\"{}\",\"kind\":\"rule\",\"title\":\"Tag\",\"tags\":[\"BAD TAG\"]}}", id(7)), "x"),
        block(&format!("{{\"id\":\"{}\",\"kind\":\"rule\",\"title\":\"Bell\"}}", id(8)), "a\u{7}b"),
        "<!-- memory {\"id\":\"cut\"} -->\ncut off".to_owned(),
    ]
    .concat();
    let report = fx.memory.import(&PERSON, doc.into_bytes()).await.unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(report.skipped, 10);
    assert_eq!(all_ids(&fx).await, [id(1)]);
}

#[tokio::test]
async fn a_scope_that_does_not_exist_here_skips_its_block_and_a_project_key_maps_over() {
    let source = fixture().await;
    let mut project = entry("project", "knowledge", "In project", "p");
    project.scope.project = Some(String::from("ARC"));
    let mut board = entry("board", "knowledge", "On board", "b");
    board.scope.board = Some(source.board.to_string());
    create(&source, &entry("global", "knowledge", "Global", "g")).await;
    create(&source, &project).await;
    create(&source, &board).await;
    let text = source
        .memory
        .export(&PERSON, ScopeFilter::Any)
        .await
        .unwrap();
    // a second installation has the project key but other ids
    let other = fixture().await;
    assert_ne!(other.project, source.project);
    let report = other
        .memory
        .import(&PERSON, text.into_bytes())
        .await
        .unwrap();
    assert_eq!((report.added, report.skipped), (2, 1));
    let page = other
        .memory
        .list(
            &PERSON,
            &MemoryFilter {
                limit: 50,
                ..MemoryFilter::default()
            },
        )
        .await
        .unwrap();
    let scoped = page
        .items
        .iter()
        .find(|item| item.title == "In project")
        .unwrap();
    assert_eq!(scoped.scope.project(), Some(other.project));
}

#[tokio::test]
async fn an_import_is_capped_at_64_mib_and_must_be_text() {
    let fx = fixture().await;
    let exact = vec![b' '; IMPORT_MAX];
    let report = fx.memory.import(&PERSON, exact).await.unwrap();
    assert_eq!((report.added, report.skipped), (0, 1));
    let over = vec![b' '; IMPORT_MAX + 1];
    let error = fx.memory.import(&PERSON, over).await.unwrap_err();
    assert_eq!(error.code(), "memory-import-too-large");
    assert_eq!(error.fields()[0].field, "body");
    let binary = fx
        .memory
        .import(&PERSON, vec![0xff, 0xfe, 0x41])
        .await
        .unwrap_err();
    assert_eq!(binary.code(), "memory-import-invalid");
}

#[tokio::test]
async fn an_empty_installation_exports_a_document_without_entries() {
    let fx = fixture().await;
    let text = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    assert_eq!(marker_lines(&text), 0);
    let report = fx.memory.import(&PERSON, text.into_bytes()).await.unwrap();
    assert_eq!(
        (
            report.added,
            report.updated,
            report.unchanged,
            report.skipped
        ),
        (0, 0, 0, 1)
    );
}

#[tokio::test]
async fn an_export_can_be_narrowed_to_global_a_project_with_its_boards_or_a_board() {
    let fx = fixture().await;
    let mut project = entry("project", "knowledge", "In project", "p");
    project.scope.project = Some(String::from("ARC"));
    let mut board = entry("board", "knowledge", "On board", "b");
    board.scope.board = Some(fx.board.to_string());
    create(&fx, &entry("global", "knowledge", "Global one", "g")).await;
    create(&fx, &project).await;
    create(&fx, &board).await;
    let titles = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| line.starts_with("<!-- memory "))
            .map(|line| {
                let start = line.find("\"title\":\"").unwrap() + 9;
                line[start..].split('"').next().unwrap().to_owned()
            })
            .collect()
    };
    let export = |scope| {
        let memory = &fx.memory;
        async move { memory.export(&PERSON, scope).await.unwrap() }
    };
    assert_eq!(titles(&export(ScopeFilter::Any).await).len(), 3);
    assert_eq!(titles(&export(ScopeFilter::Global).await), ["Global one"]);
    assert_eq!(
        titles(&export(ScopeFilter::Project(fx.project)).await),
        ["In project", "On board"]
    );
    assert_eq!(
        titles(&export(ScopeFilter::Board(fx.board)).await),
        ["On board"]
    );
}

#[tokio::test]
async fn an_export_of_more_than_64_mib_is_refused_and_one_just_under_is_written() {
    let fx = fixture().await;
    let kib = |n: usize| "x".repeat(n * 1024);
    // 255 entries of 256 KiB and their headers stay under 64 MiB
    for n in 0..255 {
        create(
            &fx,
            &entry("global", "knowledge", &format!("Big {n}"), &kib(256)),
        )
        .await;
    }
    let text = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    assert!(text.len() < 64 * 1024 * 1024);
    assert!(text.len() > 63 * 1024 * 1024);
    for n in 255..257 {
        create(
            &fx,
            &entry("global", "knowledge", &format!("Big {n}"), &kib(256)),
        )
        .await;
    }
    let error = fx
        .memory
        .export(&PERSON, ScopeFilter::Any)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "memory-export-too-large");
    assert!(error.message().contains("scope=global"));
    // a narrower export of the same entries goes through
    let none = fx
        .memory
        .export(&PERSON, ScopeFilter::Project(fx.project))
        .await
        .unwrap();
    assert_eq!(marker_lines(&none), 0);
}

#[tokio::test]
async fn a_block_naming_a_project_or_board_without_a_scope_gets_that_scope() {
    let fx = fixture().await;
    let doc = format!(
        "<!-- memory {{\"id\":\"00000000-0000-7000-8000-000000000001\",\"project\":\"ARC\",\"kind\":\"rule\",\"title\":\"P\"}} -->\np\n<!-- /memory -->\n\
         <!-- memory {{\"id\":\"00000000-0000-7000-8000-000000000002\",\"board\":\"{}\",\"kind\":\"rule\",\"title\":\"B\"}} -->\nb\n<!-- /memory -->\n\
         <!-- memory {{\"id\":\"00000000-0000-7000-8000-000000000003\",\"kind\":\"rule\",\"title\":\"G\"}} -->\ng\n<!-- /memory -->\n",
        fx.board
    );
    let report = fx.memory.import(&PERSON, doc.into_bytes()).await.unwrap();
    assert_eq!((report.added, report.skipped), (3, 0));
    let scope_of = |n: u32| {
        let memory = &fx.memory;
        async move {
            memory
                .get(&PERSON, &format!("00000000-0000-7000-8000-{n:012}"))
                .await
                .unwrap()
                .entry
                .record()
                .scope
        }
    };
    assert_eq!(scope_of(1).await.project(), Some(fx.project));
    assert_eq!(scope_of(1).await.board(), None);
    assert_eq!(scope_of(2).await.board(), Some(fx.board));
    assert_eq!(scope_of(3).await.project(), None);
}

fn file(name: &str) -> ImportOptions {
    ImportOptions {
        name: Some(name.to_owned()),
        ..ImportOptions::default()
    }
}

fn into(scope: &str, project: Option<&str>, board: Option<String>) -> ImportOptions {
    ImportOptions {
        scope: Some(ScopeInput {
            scope: scope.to_owned(),
            project: project.map(str::to_owned),
            board,
        }),
        name: None,
    }
}

async fn plain(
    fx: &Fixture,
    text: &str,
    options: &ImportOptions,
) -> nullradix_app::memory::ImportReport {
    fx.memory
        .import_with(&PERSON, text.as_bytes().to_vec(), options)
        .await
        .unwrap()
}

async fn summaries(fx: &Fixture) -> Vec<MemorySummary> {
    fx.memory
        .list(
            &PERSON,
            &MemoryFilter {
                limit: 500,
                ..MemoryFilter::default()
            },
        )
        .await
        .unwrap()
        .items
}

async fn only(fx: &Fixture) -> MemorySummary {
    let mut all = summaries(fx).await;
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}

#[tokio::test]
async fn a_plain_markdown_file_becomes_one_entry_and_a_reimport_updates_it() {
    let fx = fixture().await;
    let text = "---\nname: Deploy notes\nmetadata:\n  type: feedback\n---\nUse the blue lane.\n";
    let report = plain(&fx, text, &file("notes/deploy.md")).await;
    assert_eq!(
        (
            report.added,
            report.updated,
            report.unchanged,
            report.skipped
        ),
        (1, 0, 0, 0)
    );
    let first = only(&fx).await;
    assert_eq!(first.title, "Deploy notes");
    assert_eq!(first.kind, MemoryKind::Experience);
    assert_eq!(first.origin, MemoryOrigin::Import);
    assert_eq!(first.state, MemoryState::Active);
    assert!(!first.always);
    assert_eq!(first.scope.project(), None);
    let again = plain(&fx, text, &file("notes/deploy.md")).await;
    assert_eq!(
        (again.added, again.updated, again.unchanged, again.skipped),
        (0, 0, 1, 0)
    );
    let edited = text.replace("blue", "green");
    let changed = plain(&fx, &edited, &file("notes/deploy.md")).await;
    assert_eq!(
        (changed.added, changed.updated, changed.unchanged),
        (0, 1, 0)
    );
    let after = only(&fx).await;
    assert_eq!(after.id, first.id);
    assert!(after.excerpt.contains("green lane"), "{}", after.excerpt);
    let other = plain(&fx, text, &file("other/deploy.md")).await;
    assert_eq!(other.added, 1);
    assert_eq!(summaries(&fx).await.len(), 2);
}

#[tokio::test]
async fn a_plain_file_without_a_name_is_told_apart_by_its_content() {
    let fx = fixture().await;
    let none = ImportOptions::default();
    assert_eq!(plain(&fx, "# One\nbody\n", &none).await.added, 1);
    assert_eq!(plain(&fx, "# One\nbody\n", &none).await.unchanged, 1);
    assert_eq!(plain(&fx, "# Two\nbody\n", &none).await.added, 1);
    assert_eq!(summaries(&fx).await.len(), 2);
}

#[tokio::test]
async fn memory_index_and_empty_files_are_skipped_and_claude_md_is_an_always_rule() {
    let fx = fixture().await;
    let index = plain(&fx, "- [A](a.md)\n", &file("memory/memory.MD")).await;
    assert_eq!((index.added, index.skipped), (0, 1));
    let nested = plain(&fx, "- [A](a.md)\n", &file("C:\\mem\\MEMORY.md")).await;
    assert_eq!((nested.added, nested.skipped), (0, 1));
    let empty = plain(&fx, " \n\t\n", &file("empty.md")).await;
    assert_eq!((empty.added, empty.skipped), (0, 1));
    let blank = plain(&fx, "", &ImportOptions::default()).await;
    assert_eq!((blank.added, blank.skipped), (0, 1));
    assert_eq!(summaries(&fx).await.len(), 0);
    let rule = plain(&fx, "# House rules\nBe kind.\n", &file("proj/claude.md")).await;
    assert_eq!(rule.added, 1);
    let entry = only(&fx).await;
    assert_eq!(entry.kind, MemoryKind::Rule);
    assert!(entry.always);
    assert_eq!(entry.title, "House rules");
}

async fn refused(fx: &Fixture, text: &str, options: &ImportOptions) -> nullradix_app::AppError {
    fx.memory
        .import_with(&PERSON, text.as_bytes().to_vec(), options)
        .await
        .unwrap_err()
}

#[tokio::test]
async fn a_file_that_cannot_be_an_entry_is_refused_as_a_body_problem() {
    let fx = fixture().await;
    let control = refused(&fx, "bad \u{7} text", &file("dir/bell.md")).await;
    assert_eq!(control.code(), "memory-import-file-invalid");
    assert_eq!(control.fields()[0].field, "body");
    let over = "x".repeat(MEMORY_BODY_MAX + 1);
    let error = refused(&fx, &over, &file("dir/big.md")).await;
    assert_eq!(error.code(), "memory-import-file-invalid");
    assert_eq!(error.fields()[0].field, "body");
    assert!(error.message().contains("262144"), "{}", error.message());
    assert_eq!(summaries(&fx).await.len(), 0);
    let exact = "x".repeat(MEMORY_BODY_MAX);
    assert_eq!(plain(&fx, &exact, &file("dir/big.md")).await.added, 1);
}

#[tokio::test]
async fn a_reimport_of_a_plain_file_keeps_what_the_person_changed() {
    let fx = fixture().await;
    let text = "---\nname: Deploy notes\nmetadata:\n  type: feedback\n---\nUse the blue lane.\n";
    let options = file("notes/deploy.md");
    assert_eq!(plain(&fx, text, &options).await.added, 1);
    let id = only(&fx).await.id.to_string();
    let version = fx
        .memory
        .get(&PERSON, &id)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    fx.memory
        .update(
            &PERSON,
            &id,
            &nullradix_app::memory::MemoryPatch {
                kind: Some(String::from("decision")),
                tags: Some(vec![String::from("mine")]),
                always: Some(true),
                validity: Some((Some(10), Some(4_000_000_000_000))),
                ..Default::default()
            },
            version,
        )
        .await
        .unwrap();
    let report = plain(&fx, &text.replace("blue", "green"), &options).await;
    assert_eq!((report.updated, report.added, report.unchanged), (1, 0, 0));
    let back = fx.memory.get(&PERSON, &id).await.unwrap();
    let record = back.entry.record();
    assert!(record.body.contains("green lane"), "{}", record.body);
    assert_eq!(record.tags, ["mine"]);
    assert_eq!(record.kind, MemoryKind::Decision);
    assert!(record.always);
    assert_eq!(
        record
            .validity
            .from
            .map(nullradix_domain::Timestamp::as_millis),
        Some(10)
    );
    assert_eq!(
        record
            .validity
            .until
            .map(nullradix_domain::Timestamp::as_millis),
        Some(4_000_000_000_000)
    );
}

#[tokio::test]
async fn only_a_path_names_a_plain_file_for_good() {
    let fx = fixture().await;
    let bare = file("CLAUDE.md");
    assert_eq!(plain(&fx, "# One\nrule\n", &bare).await.added, 1);
    assert_eq!(plain(&fx, "# One\nrule\n", &bare).await.unchanged, 1);
    assert_eq!(plain(&fx, "# Two\nother rule\n", &bare).await.added, 1);
    assert_eq!(summaries(&fx).await.len(), 2);
    let slash = file("repo/CLAUDE.md");
    assert_eq!(plain(&fx, "# Three\nrule\n", &slash).await.added, 1);
    assert_eq!(plain(&fx, "# Three\nchanged\n", &slash).await.updated, 1);
    let back = file("repo\\sub\\notes.md");
    assert_eq!(plain(&fx, "# Four\nnote\n", &back).await.added, 1);
    assert_eq!(plain(&fx, "# Four\nchanged\n", &back).await.updated, 1);
    assert_eq!(summaries(&fx).await.len(), 4);
}

#[tokio::test]
async fn a_target_scope_puts_plain_files_into_that_scope() {
    let fx = fixture().await;
    let in_project = into("project", Some("ARC"), None);
    assert_eq!(plain(&fx, "# P\nbody\n", &in_project).await.added, 1);
    let first = only(&fx).await;
    assert_eq!(first.scope.project(), Some(fx.project));
    assert_eq!(first.scope.board(), None);
    let mut named = in_project.clone();
    named.name = Some(String::from("docs/p.md"));
    assert_eq!(plain(&fx, "# P\nbody\n", &named).await.added, 1);
    assert_eq!(plain(&fx, "# P\nbody\n", &file("docs/p.md")).await.added, 1);
    let on_board = into("board", None, Some(fx.board.to_string()));
    assert_eq!(plain(&fx, "# B\nbody\n", &on_board).await.added, 1);
    let found = summaries(&fx).await;
    assert_eq!(found.len(), 4);
    assert!(
        found
            .iter()
            .any(|item| item.scope.board() == Some(fx.board))
    );
}

#[tokio::test]
async fn a_target_copies_export_blocks_and_the_next_import_updates_the_copy() {
    let fx = fixture().await;
    let id = create(&fx, &entry("global", "knowledge", "Moves", "text")).await;
    let text = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    let in_project = into("project", Some("ARC"), None);
    let copied = fx
        .memory
        .import_with(&PERSON, text.clone().into_bytes(), &in_project)
        .await
        .unwrap();
    assert_eq!((copied.added, copied.updated, copied.skipped), (1, 0, 0));
    let found = summaries(&fx).await;
    assert_eq!(found.len(), 2);
    let original = fx.memory.get(&PERSON, &id).await.unwrap();
    assert_eq!(original.entry.record().scope.project(), None);
    let copy = found.iter().find(|item| item.id.to_string() != id).unwrap();
    assert_eq!(copy.scope.project(), Some(fx.project));
    assert_eq!(copy.title, "Moves");
    let again = fx
        .memory
        .import_with(&PERSON, text.clone().into_bytes(), &in_project)
        .await
        .unwrap();
    assert_eq!((again.added, again.updated, again.unchanged), (0, 0, 1));
    let edited = text.replace("\ntext\n", "\nnew text\n");
    assert_ne!(edited, text);
    let updated = fx
        .memory
        .import_with(&PERSON, edited.into_bytes(), &in_project)
        .await
        .unwrap();
    assert_eq!(
        (updated.added, updated.updated, updated.unchanged),
        (0, 1, 0)
    );
    assert_eq!(body_of(&fx, &id).await, "text");
    assert_eq!(summaries(&fx).await.len(), 2);
    let own = fx
        .memory
        .import_with(
            &PERSON,
            text.clone().into_bytes(),
            &into("global", None, None),
        )
        .await
        .unwrap();
    assert_eq!((own.added, own.unchanged), (0, 1));
    let on_board = into("board", None, Some(fx.board.to_string()));
    let board = fx
        .memory
        .import_with(&PERSON, text.into_bytes(), &on_board)
        .await
        .unwrap();
    assert_eq!(board.added, 1);
    assert_eq!(summaries(&fx).await.len(), 3);
}

#[tokio::test]
async fn only_a_title_or_a_well_formed_block_makes_a_document_an_export() {
    let fx = fixture().await;
    let stray = "# Note\n<!-- memory: note -->\nbody\n";
    let report = plain(&fx, stray, &file("docs/stray.md")).await;
    assert_eq!((report.added, report.skipped), (1, 0));
    assert!(only(&fx).await.excerpt.contains("<!-- memory: note -->"));
    let damaged = "<!-- memory {broken} -->\nlost\n<!-- /memory -->\n";
    assert_eq!(plain(&fx, damaged, &file("docs/damaged.md")).await.added, 1);
    let empty = format!("\u{feff}{}", "# NULLRADIX memory\n\n");
    let report = plain(&fx, &empty, &ImportOptions::default()).await;
    assert_eq!(
        (
            report.added,
            report.skipped,
            report.unchanged,
            report.updated
        ),
        (0, 1, 0, 0)
    );
    assert_eq!(summaries(&fx).await.len(), 2);
}

#[tokio::test]
async fn a_block_naming_an_unknown_scope_is_skipped_without_a_target_and_kept_with_one() {
    let fx = fixture().await;
    let doc = "<!-- memory {\"id\":\"00000000-0000-0000-0000-0000000000aa\",\"kind\":\"rule\",\"title\":\"Lost\",\"project\":\"NOPE\"} -->\nbody\n<!-- /memory -->\n";
    let none = plain(&fx, doc, &ImportOptions::default()).await;
    assert_eq!((none.added, none.skipped), (0, 1));
    let kept = plain(&fx, doc, &into("global", None, None)).await;
    assert_eq!((kept.added, kept.skipped), (1, 0));
    assert_eq!(only(&fx).await.scope.project(), None);
}

#[tokio::test]
async fn a_bad_target_scope_or_name_is_a_field_problem() {
    let fx = fixture().await;
    let refuse = |options: ImportOptions| {
        let memory = &fx.memory;
        async move {
            memory
                .import_with(&PERSON, b"# T\nbody\n".to_vec(), &options)
                .await
                .unwrap_err()
        }
    };
    let unknown_project = refuse(into("project", Some("NOPE"), None)).await;
    assert_eq!(unknown_project.code(), "memory-scope-invalid");
    assert_eq!(unknown_project.fields()[0].field, "project");
    let unknown_board = refuse(into(
        "board",
        None,
        Some(String::from("00000000-0000-0000-0000-000000000001")),
    ))
    .await;
    assert_eq!(unknown_board.code(), "memory-scope-invalid");
    assert_eq!(unknown_board.fields()[0].field, "board");
    let nowhere = refuse(into("nowhere", None, None)).await;
    assert_eq!(nowhere.code(), "memory-scope-invalid");
    assert_eq!(nowhere.fields()[0].field, "scope");
    let control = refuse(file("a\u{0}b.md")).await;
    assert_eq!(control.code(), "memory-import-name-invalid");
    assert_eq!(control.fields()[0].field, "name");
    let long = "a".repeat(IMPORT_NAME_MAX);
    assert_eq!(plain(&fx, "# T\nbody\n", &file(&long)).await.added, 1);
    let over = refuse(file(&format!("{long}a"))).await;
    assert_eq!(over.code(), "memory-import-name-invalid");
    assert_eq!(over.fields()[0].field, "name");
    assert_eq!(summaries(&fx).await.len(), 1);
}

const IN_ARC: &str = "\"scope\":\"project\",\"project\":\"ARC\"";
const EVERYWHERE: &str = "\"scope\":\"global\"";

fn block(id: &str, place: &str, title: &str, body: &str) -> String {
    format!(
        "<!-- memory {{\"id\":\"{id}\",{place},\"kind\":\"knowledge\",\"title\":\"{title}\"}} -->\n{body}\n<!-- /memory -->\n"
    )
}

async fn copy_of_moves(fx: &Fixture) -> (String, String) {
    let original = create(fx, &entry("global", "knowledge", "Moves", "x")).await;
    let text = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    let in_project = into("project", Some("ARC"), None);
    assert_eq!(plain(fx, &text, &in_project).await.added, 1);
    let copy = summaries(fx)
        .await
        .into_iter()
        .map(|item| item.id.to_string())
        .find(|id| *id != original)
        .unwrap();
    (original, copy)
}

#[tokio::test]
async fn a_copy_and_its_original_in_one_document_never_overwrite_the_persons_edit() {
    let fx = fixture().await;
    let (original, copy) = copy_of_moves(&fx).await;
    let version = fx
        .memory
        .get(&PERSON, &copy)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    fx.memory
        .update(
            &PERSON,
            &copy,
            &nullradix_app::memory::MemoryPatch {
                body: Some(String::from("mine")),
                ..Default::default()
            },
            version,
        )
        .await
        .unwrap();
    let c = block(&copy, IN_ARC, "Moves", "mine");
    let x = block(&original, EVERYWHERE, "Moves", "x");
    for doc in [format!("{c}{x}"), format!("{x}{c}")] {
        let report = plain(&fx, &doc, &into("project", Some("ARC"), None)).await;
        assert_eq!(
            (
                report.added,
                report.updated,
                report.unchanged,
                report.skipped
            ),
            (0, 0, 1, 1),
            "{doc}"
        );
        assert_eq!(body_of(&fx, &copy).await, "mine");
        assert_eq!(body_of(&fx, &original).await, "x");
    }
    assert_eq!(summaries(&fx).await.len(), 2);
}

#[tokio::test]
async fn of_two_blocks_with_one_id_the_last_is_written() {
    let fx = fixture().await;
    let id = "00000000-0000-0000-0000-0000000000b1";
    let doc = format!(
        "{}{}",
        block(id, EVERYWHERE, "First", "one"),
        block(id, EVERYWHERE, "Second", "two")
    );
    let report = plain(&fx, &doc, &ImportOptions::default()).await;
    assert_eq!((report.added, report.updated, report.skipped), (1, 0, 1));
    assert_eq!(body_of(&fx, id).await, "two");
}

#[tokio::test]
async fn a_rejected_original_is_skipped_also_when_a_target_asks_for_a_copy() {
    let fx = fixture().await;
    let rejected = leave_a_proposal(&fx, "No", "d").await;
    let id = rejected.id().to_string();
    fx.memory
        .reject(&PERSON, &id, None, rejected.record().version)
        .await
        .unwrap();
    let doc = block(&id, EVERYWHERE, "No", "d");
    let report = plain(&fx, &doc, &into("project", Some("ARC"), None)).await;
    assert_eq!((report.added, report.updated, report.skipped), (0, 0, 1));
    let copies = summaries(&fx).await;
    assert!(copies.iter().all(|item| item.scope.project().is_none()));
}

#[tokio::test]
async fn an_entry_that_now_lives_in_the_target_is_updated_in_place() {
    let fx = fixture().await;
    let original = create(&fx, &entry("global", "knowledge", "Moves", "x")).await;
    let version = fx
        .memory
        .get(&PERSON, &original)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    fx.memory
        .update(
            &PERSON,
            &original,
            &nullradix_app::memory::MemoryPatch {
                scope: Some(ScopeInput {
                    scope: String::from("project"),
                    project: Some(String::from("ARC")),
                    board: None,
                }),
                ..Default::default()
            },
            version,
        )
        .await
        .unwrap();
    let doc = block(&original, EVERYWHERE, "Moves", "new");
    let report = plain(&fx, &doc, &into("project", Some("ARC"), None)).await;
    assert_eq!((report.added, report.updated, report.skipped), (0, 1, 0));
    assert_eq!(body_of(&fx, &original).await, "new");
    assert_eq!(summaries(&fx).await.len(), 1);
}

#[tokio::test]
async fn a_missing_entry_keeps_its_id_when_the_block_names_the_target_and_else_gets_a_copy_id() {
    let fx = fixture().await;
    let in_project = into("project", Some("ARC"), None);
    let here = "00000000-0000-0000-0000-0000000000c1";
    let report = plain(&fx, &block(here, IN_ARC, "Here", "a"), &in_project).await;
    assert_eq!(report.added, 1);
    assert_eq!(body_of(&fx, here).await, "a");
    let elsewhere = "00000000-0000-0000-0000-0000000000c2";
    let report = plain(
        &fx,
        &block(elsewhere, EVERYWHERE, "There", "b"),
        &in_project,
    )
    .await;
    assert_eq!(report.added, 1);
    let ids: Vec<String> = summaries(&fx)
        .await
        .into_iter()
        .map(|item| item.id.to_string())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(!ids.iter().any(|id| id == elsewhere));
}

#[tokio::test]
async fn among_copies_of_one_entry_the_last_wins_and_a_direct_block_beats_them_all() {
    let fx = fixture().await;
    let (original, copy) = copy_of_moves(&fx).await;
    let in_project = into("project", Some("ARC"), None);
    let first = block(&original, EVERYWHERE, "Moves", "first");
    let corrected = block(&original, EVERYWHERE, "Moves", "corrected");
    let report = plain(&fx, &format!("{first}{corrected}"), &in_project).await;
    assert_eq!((report.updated, report.skipped), (1, 1));
    assert_eq!(body_of(&fx, &copy).await, "corrected");
    let direct_first = block(&copy, IN_ARC, "Moves", "direct one");
    let direct_last = block(&copy, IN_ARC, "Moves", "direct two");
    let doc = format!("{direct_first}{first}{direct_last}{corrected}");
    let report = plain(&fx, &doc, &in_project).await;
    assert_eq!((report.updated, report.skipped), (1, 3));
    assert_eq!(body_of(&fx, &copy).await, "direct two");
    assert_eq!(body_of(&fx, &original).await, "x");
}

#[tokio::test]
async fn a_copy_the_person_moved_out_of_the_target_stays_where_it_is() {
    let fx = fixture().await;
    let (original, copy) = copy_of_moves(&fx).await;
    let version = fx
        .memory
        .get(&PERSON, &copy)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    fx.memory
        .update(
            &PERSON,
            &copy,
            &nullradix_app::memory::MemoryPatch {
                scope: Some(ScopeInput {
                    scope: String::from("global"),
                    ..ScopeInput::default()
                }),
                ..Default::default()
            },
            version,
        )
        .await
        .unwrap();
    let doc = block(&original, EVERYWHERE, "Moves", "newer");
    let report = plain(&fx, &doc, &into("project", Some("ARC"), None)).await;
    assert_eq!((report.updated, report.added), (1, 0));
    let back = fx.memory.get(&PERSON, &copy).await.unwrap();
    assert_eq!(back.entry.record().body, "newer");
    assert_eq!(back.entry.record().scope.project(), None);
}

#[tokio::test]
async fn entries_with_a_secret_are_skipped_and_counted_apart_and_the_rest_goes_in() {
    let fx = fixture().await;
    let id = |n: u32| format!("00000000-0000-7000-8000-{n:012}");
    let secret = ["ghp", "_", "R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx"].concat();
    let block = |n: u32, title: &str, tags: &str, body: &str| {
        format!(
            "<!-- memory {{\"id\":\"{}\",\"kind\":\"rule\",\"title\":\"{title}\",\"tags\":[{tags}]}} -->\n{body}\n<!-- /memory -->\n",
            id(n)
        )
    };
    let doc = [
        block(1, "Fine", "", "plain text"),
        block(2, "Body", "", &format!("the token is {secret}")),
        block(3, "Password", "", "db_password = \"Tr0ub4dor&3xKq\""),
        block(4, &format!("Title {secret}"), "", "x"),
        block(5, "Tag", &format!("\"{}\"", secret.to_lowercase()), "x"),
    ]
    .concat();
    let report = fx.memory.import(&PERSON, doc.into_bytes()).await.unwrap();
    assert_eq!(
        (report.added, report.skipped, report.skipped_secrets),
        (1, 0, 4)
    );
    assert_eq!(all_ids(&fx).await, [id(1)]);
    // an entry that exists keeps its text when the document brings a secret for it
    let again = block(1, "Fine", "", &format!("now {secret}"));
    let report = fx.memory.import(&PERSON, again.into_bytes()).await.unwrap();
    assert_eq!((report.updated, report.skipped_secrets), (0, 1));
    assert_eq!(body_of(&fx, &id(1)).await, "plain text");
}

#[tokio::test]
async fn a_plain_file_with_a_secret_is_skipped_and_counted() {
    let fx = fixture().await;
    let text = "# Notes\nuse api_key: Zk82mQ91xLpR7vTn4Wc here\n";
    let report = plain(&fx, text, &file("notes/a.md")).await;
    assert_eq!(
        (report.added, report.skipped, report.skipped_secrets),
        (0, 0, 1)
    );
    let stored = summaries(&fx).await;
    assert_eq!(stored.len(), 0, "{stored:?}");
}

async fn details_of(fx: &Fixture, id: &str) -> nullradix_domain::MemoryDetails {
    fx.memory
        .get(&PERSON, id)
        .await
        .unwrap()
        .entry
        .record()
        .details
        .clone()
}

fn detailed(title: &str) -> MemoryInput {
    MemoryInput {
        why: Some(String::from("Readers block writers.")),
        how_to_apply: Some(String::from("On every new store.\n- also tests")),
        description: Some(String::from("WAL for every store")),
        ..entry("global", "rule", title, "Always WAL mode.")
    }
}

#[tokio::test]
async fn why_how_to_apply_description_and_origin_survive_an_export_and_an_import() {
    let fx = fixture().await;
    let by_person = create(&fx, &detailed("Person")).await;
    let agent = MemoryActor::Agent {
        writer: Some(String::from("run:r7")),
    };
    let by_agent = fx
        .memory
        .create(&agent, &detailed("Agent"))
        .await
        .unwrap()
        .entry
        .id()
        .to_string();
    let before = [
        details_of(&fx, &by_person).await,
        details_of(&fx, &by_agent).await,
    ];
    assert_eq!(before[1].origin_ref.as_ref().unwrap().to_string(), "run:r7");
    let text = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    assert!(
        text.contains("\"why\":\"Readers block writers.\""),
        "{text}"
    );
    assert!(!text.contains("**Why:**"), "{text}");
    for id in [&by_person, &by_agent] {
        let version = fx
            .memory
            .get(&PERSON, id)
            .await
            .unwrap()
            .entry
            .record()
            .version;
        fx.memory.delete(&PERSON, id, version).await.unwrap();
    }
    let report = fx
        .memory
        .import(&PERSON, text.clone().into_bytes())
        .await
        .unwrap();
    assert_eq!((report.added, report.skipped), (2, 0));
    assert_eq!(details_of(&fx, &by_person).await, before[0]);
    assert_eq!(details_of(&fx, &by_agent).await, before[1]);
    let again = fx
        .memory
        .import(&PERSON, text.clone().into_bytes())
        .await
        .unwrap();
    assert_eq!((again.unchanged, again.updated, again.added), (2, 0, 0));
    // an export made before the fields existed leaves them as the person set them
    let old = text
        .lines()
        .map(|line| {
            if line.starts_with("<!-- memory ") {
                let mut head: serde_json::Value = serde_json::from_str(
                    line.trim_start_matches("<!-- memory ")
                        .trim_end_matches(" -->"),
                )
                .unwrap();
                for key in ["why", "howToApply", "description", "originRef"] {
                    head.as_object_mut().unwrap().remove(key);
                }
                format!("<!-- memory {head} -->")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let kept = fx.memory.import(&PERSON, old.into_bytes()).await.unwrap();
    assert_eq!((kept.unchanged, kept.updated), (2, 0));
    assert_eq!(details_of(&fx, &by_agent).await, before[1]);
}

#[tokio::test]
async fn a_block_with_why_and_how_lines_in_its_text_gets_them_as_fields() {
    let fx = fixture().await;
    let id = "0198e5a0-0000-7000-8000-000000000001";
    let text = format!(
        "<!-- memory {{\"id\":\"{id}\",\"scope\":\"global\",\"kind\":\"rule\",\"title\":\"T\",\
         \"why\":\"From the line\"}} -->\nRule text.\n\n**Why:** from the text\n\n\
         **How to apply:** in the text\n<!-- /memory -->\n"
    );
    assert_eq!(
        fx.memory
            .import(&PERSON, text.clone().into_bytes())
            .await
            .unwrap()
            .added,
        1
    );
    let details = details_of(&fx, id).await;
    // the opening line wins and its field keeps the text's paragraph in the body
    assert_eq!(details.why.as_deref(), Some("From the line"));
    assert_eq!(details.how_to_apply.as_deref(), Some("in the text"));
    assert_eq!(
        body_of(&fx, id).await,
        "Rule text.\n\n**Why:** from the text"
    );
    let again = fx.memory.import(&PERSON, text.into_bytes()).await.unwrap();
    assert_eq!((again.unchanged, again.updated, again.added), (1, 0, 0));
    // exporting and importing that entry changes nothing
    let export = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    let back = fx
        .memory
        .import(&PERSON, export.into_bytes())
        .await
        .unwrap();
    assert_eq!((back.unchanged, back.updated, back.added), (1, 0, 0));
}

#[tokio::test]
async fn a_plain_claude_memory_file_brings_why_how_description_and_origin() {
    let fx = fixture().await;
    let text = "---\nname: Heredocs\ndescription: Escapes go through files\ntype: feedback\n\
                originSessionId: 7f3e-aa\n---\nUse Edit for backslashes.\n\n**Why:** shells \
                unescape them.\n\n**How to apply:** any edit with a backslash.\n";
    let report = plain(&fx, text, &file("memory/heredocs.md")).await;
    assert_eq!(report.added, 1);
    let id = only(&fx).await.id.to_string();
    let details = details_of(&fx, &id).await;
    assert_eq!(details.why.as_deref(), Some("shells unescape them."));
    assert_eq!(
        details.how_to_apply.as_deref(),
        Some("any edit with a backslash.")
    );
    assert_eq!(
        details.description.as_deref(),
        Some("Escapes go through files")
    );
    assert_eq!(
        details
            .origin_ref
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("claude-session:7f3e-aa")
    );
    assert!(!body_of(&fx, &id).await.contains("**Why:**"));
    let again = plain(&fx, text, &file("memory/heredocs.md")).await;
    assert_eq!((again.unchanged, again.updated, again.added), (1, 0, 0));
}

#[tokio::test]
async fn an_unchanged_export_imports_unchanged_although_a_body_holds_a_why_line() {
    let fx = fixture().await;
    let body = "Always WAL mode.\n\n**Why:** readers block writers.\n";
    let id = create(&fx, &entry("global", "rule", "Old style", body)).await;
    let version = fx
        .memory
        .get(&PERSON, &id)
        .await
        .unwrap()
        .entry
        .record()
        .version;
    let text = fx.memory.export(&PERSON, ScopeFilter::Any).await.unwrap();
    assert!(text.contains("\"details\":1"), "{text}");
    let report = fx.memory.import(&PERSON, text.into_bytes()).await.unwrap();
    assert_eq!((report.unchanged, report.updated, report.added), (1, 0, 0));
    let kept = fx.memory.get(&PERSON, &id).await.unwrap();
    assert_eq!(kept.entry.record().version, version);
    assert_eq!(kept.entry.record().body, body);
    assert_eq!(kept.entry.record().details.why, None);
}
