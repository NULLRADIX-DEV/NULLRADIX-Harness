#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::memory::{
    IMPORT_MAX, MemoryActor, MemoryFilter, MemoryInput, MemoryService, ScopeFilter, ScopeInput,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{Board, Id, MemoryKind, MemoryOrigin, MemoryState, Project};
use nullradix_store::Store;

struct Fixture {
    memory: MemoryService,
    project: Id<Project>,
    board: Id<Board>,
    _dir: tempfile::TempDir,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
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
        project: project.id(),
        board: board.board.id(),
        _dir: dir,
    }
}

const PERSON: MemoryActor = MemoryActor::Person;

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
    let agent = MemoryActor::Agent {
        proposer: Some(String::from("run:r1")),
    };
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
    let proposed = fx
        .memory
        .create(&agent, &entry("global", "rule", "Proposed one", "c"))
        .await
        .unwrap();
    assert_eq!(proposed.entry.record().state, MemoryState::Proposed);
    let rejected = fx
        .memory
        .create(&agent, &entry("global", "rule", "Rejected one", "d"))
        .await
        .unwrap();
    fx.memory
        .reject(
            &PERSON,
            &rejected.entry.id().to_string(),
            None,
            rejected.entry.record().version,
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
        state(proposed.entry.id().to_string()).await,
        MemoryState::Proposed
    );
}

#[tokio::test]
async fn a_rejected_entry_named_by_a_block_is_skipped_and_stays_as_it_is() {
    let fx = fixture().await;
    let agent = MemoryActor::Agent {
        proposer: Some(String::from("run:r1")),
    };
    let rejected = fx
        .memory
        .create(&agent, &entry("global", "rule", "Rejected one", "d"))
        .await
        .unwrap();
    let id = rejected.entry.id().to_string();
    fx.memory
        .reject(&PERSON, &id, None, rejected.entry.record().version)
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
    assert_eq!(report.added + report.skipped, 0);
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
        report.added + report.updated + report.unchanged + report.skipped,
        0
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
