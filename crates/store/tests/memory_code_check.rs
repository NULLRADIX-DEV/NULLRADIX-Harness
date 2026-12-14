#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    reason = "integration tests fail loudly"
)]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::code_map::CodeIndexRepository;
use nullradix_app::memory::{
    AgentCodeLink, CODE_MAP_ACTOR, CodeLinkInput, GraphFilter, MemoryActor, MemoryInput,
    MemoryRepository, MemoryService, ScopeInput,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{AppError, ChangeSignal, Clock as _, ErrorKind, SystemClock, UuidV7Generator};
use nullradix_domain::{
    CodeIndex, CodeIndexId, CodeLanguage, Id, IndexedFile, MemoryKind, ParsedFile, ParsedSymbol,
    Repository, SymbolKind, Timestamp, Version, VersionActor, symbol_body_hash,
};
use nullradix_store::Store;

struct Fixture {
    memory: MemoryService,
    store: Arc<Store>,
    repository: Id<Repository>,
    other: Id<Repository>,
    index: CodeIndexId,
    head: tokio::sync::watch::Receiver<i64>,
    _dir: nullradix_testkit::TestDir,
}

fn file_hash(path: &str) -> String {
    symbol_body_hash(path.as_bytes())
}

fn body_of(name: &str, revision: u8) -> String {
    symbol_body_hash(format!("{name}:{revision}").as_bytes())
}

fn symbol(name: &str, qualified: &str, line: u32, revision: u8) -> ParsedSymbol {
    ParsedSymbol {
        kind: SymbolKind::Function,
        name: name.to_owned(),
        qualified_name: qualified.to_owned(),
        parent: None,
        start_line: line,
        end_line: line + 2,
        signature: format!("fn {name}()"),
        doc: String::new(),
        body_hash: body_of(qualified, revision),
    }
}

fn indexed(path: &str, symbols: Vec<ParsedSymbol>) -> IndexedFile {
    IndexedFile {
        path: path.to_owned(),
        language: CodeLanguage::Rust,
        hash: file_hash(path),
        size: 10,
        parsed: ParsedFile {
            symbols,
            edges: Vec::new(),
            truncated: false,
        },
    }
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let signal = ChangeSignal::new();
    let head = signal.subscribe();
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let runners = common::runners(&store, &signal).await;
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        runners.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let mut repositories = Vec::new();
    for (key, folder) in [("ARC", "/work/arches"), ("OTH", "/work/others")] {
        let project = projects.create(key, key).await.unwrap();
        let board = boards
            .create(project.id(), "Main", &person)
            .await
            .unwrap()
            .board;
        let pointed = boards
            .set_repository(
                project.id(),
                board.id(),
                runners.local().id(),
                folder,
                board.version(),
            )
            .await
            .unwrap();
        repositories.push(pointed.board.repository().unwrap());
    }
    let (repository, other) = (repositories[0], repositories[1]);
    let index = store
        .ensure(&CodeIndex::initial(repository, "/work/arches", Timestamp::from_millis(1)).unwrap())
        .await
        .unwrap();
    store
        .replace_files(
            index.id(),
            &[],
            &[
                indexed(
                    "src/lib.rs",
                    vec![
                        symbol("alpha", "arches::alpha", 1, 1),
                        symbol("beta", "arches::beta", 10, 1),
                        // the same name twice: the first by line is the one a link follows
                        symbol("twin", "arches::twin", 20, 1),
                        symbol("twin", "arches::twin", 30, 2),
                    ],
                ),
                indexed("src/main.rs", Vec::new()),
            ],
        )
        .await
        .unwrap();
    let memory = MemoryService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal,
    );
    Fixture {
        memory,
        store,
        repository,
        other,
        index: index.id(),
        head,
        _dir: dir,
    }
}

fn input(scope: &str, project: Option<&str>) -> MemoryInput {
    MemoryInput {
        scope: ScopeInput {
            scope: scope.to_owned(),
            project: project.map(str::to_owned),
            ..ScopeInput::default()
        },
        kind: MemoryKind::Knowledge.as_str().to_owned(),
        title: String::from("Where the money moves"),
        body: String::from("Look at alpha."),
        ..MemoryInput::default()
    }
}

async fn entry(fx: &Fixture, scope: &str, project: Option<&str>) -> String {
    fx.memory
        .create(&MemoryActor::Person, &input(scope, project))
        .await
        .unwrap()
        .entry
        .id()
        .to_string()
}

async fn project_entry(fx: &Fixture) -> String {
    entry(fx, "project", Some("ARC")).await
}

fn file_link(repository: Id<Repository>, path: &str) -> CodeLinkInput {
    CodeLinkInput {
        repository: repository.to_string(),
        kind: String::from("file"),
        path: path.to_owned(),
        symbol: None,
    }
}

fn symbol_link(repository: Id<Repository>, path: &str, name: &str) -> CodeLinkInput {
    CodeLinkInput {
        repository: repository.to_string(),
        kind: String::from("symbol"),
        path: path.to_owned(),
        symbol: Some(name.to_owned()),
    }
}

async fn version_of(fx: &Fixture, id: &str) -> Version {
    fx.memory
        .get(&MemoryActor::Person, id)
        .await
        .unwrap()
        .entry
        .record()
        .version
}

async fn add(fx: &Fixture, id: &str, link: &CodeLinkInput) -> Result<(), AppError> {
    let version = version_of(fx, id).await;
    fx.memory
        .add_code_link(&MemoryActor::Person, id, link, version)
        .await
        .map(|_| ())
}

fn refusal<T: std::fmt::Debug>(result: Result<T, AppError>) -> (ErrorKind, String, Option<String>) {
    let error = result.unwrap_err();
    let field = error.fields().first().map(|problem| problem.field.clone());
    (error.kind(), error.code().to_owned(), field)
}

/// The code map after a run that read `files` again and dropped `gone`.
async fn reindex(fx: &Fixture, gone: &[&str], files: Vec<IndexedFile>) {
    let gone: Vec<String> = gone.iter().map(|path| (*path).to_owned()).collect();
    fx.store
        .replace_files(fx.index, &gone, &files)
        .await
        .unwrap();
}

fn lib_with_alpha(revision: u8) -> IndexedFile {
    indexed(
        "src/lib.rs",
        vec![
            symbol("alpha", "arches::alpha", 1, revision),
            symbol("beta", "arches::beta", 10, 1),
        ],
    )
}

async fn review_at(fx: &Fixture, id: &str) -> Option<Timestamp> {
    fx.memory
        .get(&MemoryActor::Person, id)
        .await
        .unwrap()
        .entry
        .record()
        .details
        .review_at
}

fn later() -> Timestamp {
    Timestamp::from_millis(SystemClock.now().as_millis() + 60_000)
}

#[tokio::test]
async fn a_changed_symbol_makes_its_entry_due_and_says_why() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(
        &fx,
        &id,
        &symbol_link(fx.repository, "src/lib.rs", "arches::alpha"),
    )
    .await
    .unwrap();
    let before = version_of(&fx, &id).await;
    reindex(&fx, &[], vec![lib_with_alpha(2)]).await;
    assert_eq!(fx.memory.check_code_links(fx.repository).await.unwrap(), 1);
    let due = review_at(&fx, &id).await.unwrap();
    assert!(due <= SystemClock.now());
    assert_eq!(version_of(&fx, &id).await, before.next());
    let link = &fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap()[0];
    assert_eq!(link.fingerprint, body_of("arches::alpha", 2));
    assert_eq!(link.changed_at, Some(due));
    assert_eq!(link.missing_at, None);
    // a system write with history
    let versions = fx
        .memory
        .versions(&MemoryActor::Person, &id, None, None)
        .await
        .unwrap();
    assert_eq!(
        versions.items[0].by,
        VersionActor::Agent(CODE_MAP_ACTOR.to_owned())
    );
    let stale = fx.store.upkeep_stale(later(), 10).await.unwrap();
    assert_eq!(stale.items.len(), 1);
    assert!(stale.items[0].code_changed && !stale.items[0].code_gone);
    // the same code again changes nothing
    assert_eq!(fx.memory.check_code_links(fx.repository).await.unwrap(), 0);
    assert_eq!(version_of(&fx, &id).await, before.next());
}

#[tokio::test]
async fn unchanged_code_writes_nothing() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(
        &fx,
        &id,
        &symbol_link(fx.repository, "src/lib.rs", "arches::beta"),
    )
    .await
    .unwrap();
    add(&fx, &id, &file_link(fx.repository, "src/main.rs"))
        .await
        .unwrap();
    let before = version_of(&fx, &id).await;
    // alpha changed, but the links point at beta and another file
    reindex(&fx, &[], vec![lib_with_alpha(2)]).await;
    let mut head = fx.head.clone();
    head.borrow_and_update();
    assert_eq!(fx.memory.check_code_links(fx.repository).await.unwrap(), 0);
    assert_eq!(version_of(&fx, &id).await, before);
    assert_eq!(review_at(&fx, &id).await, None);
    assert!(
        !head.has_changed().unwrap(),
        "a check without moves announced a change"
    );
}

#[tokio::test]
async fn a_gone_file_makes_its_entry_due_once_and_a_return_clears_the_mark() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(&fx, &id, &file_link(fx.repository, "src/main.rs"))
        .await
        .unwrap();
    reindex(&fx, &["src/main.rs"], Vec::new()).await;
    assert_eq!(fx.memory.check_code_links(fx.repository).await.unwrap(), 1);
    let gone = version_of(&fx, &id).await;
    let link = &fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap()[0];
    let missing_at = link.missing_at.unwrap();
    let stale = fx.store.upkeep_stale(later(), 10).await.unwrap();
    assert!(stale.items[0].code_gone);
    // still gone: no second write, the first time stays
    assert_eq!(fx.memory.check_code_links(fx.repository).await.unwrap(), 0);
    assert_eq!(version_of(&fx, &id).await, gone);
    let link = &fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap()[0];
    assert_eq!(link.missing_at, Some(missing_at));
    // back as it was: the mark goes, the entry is not written again
    reindex(&fx, &[], vec![indexed("src/main.rs", Vec::new())]).await;
    assert_eq!(fx.memory.check_code_links(fx.repository).await.unwrap(), 0);
    assert_eq!(version_of(&fx, &id).await, gone);
    let link = &fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap()[0];
    assert_eq!(link.missing_at, None);
}

#[tokio::test]
async fn a_gone_symbol_marks_its_entry() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(
        &fx,
        &id,
        &symbol_link(fx.repository, "src/lib.rs", "arches::beta"),
    )
    .await
    .unwrap();
    reindex(
        &fx,
        &[],
        vec![indexed(
            "src/lib.rs",
            vec![symbol("alpha", "arches::alpha", 1, 1)],
        )],
    )
    .await;
    assert_eq!(fx.memory.check_code_links(fx.repository).await.unwrap(), 1);
    let link = &fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap()[0];
    assert!(link.missing_at.is_some());
}

#[tokio::test]
async fn an_entry_due_already_keeps_its_date_but_its_links_move_on() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(
        &fx,
        &id,
        &symbol_link(fx.repository, "src/lib.rs", "arches::alpha"),
    )
    .await
    .unwrap();
    reindex(&fx, &[], vec![lib_with_alpha(2)]).await;
    fx.memory.check_code_links(fx.repository).await.unwrap();
    let (first, version) = (review_at(&fx, &id).await, version_of(&fx, &id).await);
    reindex(&fx, &[], vec![lib_with_alpha(3)]).await;
    assert_eq!(fx.memory.check_code_links(fx.repository).await.unwrap(), 0);
    assert_eq!(review_at(&fx, &id).await, first);
    assert_eq!(version_of(&fx, &id).await, version);
    let link = &fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap()[0];
    assert_eq!(link.fingerprint, body_of("arches::alpha", 3));
    // still a code reason: the link changed after the review date
    let stale = fx.store.upkeep_stale(later(), 10).await.unwrap();
    assert!(stale.items[0].code_changed);
}

#[tokio::test]
async fn an_archived_entry_is_not_made_due() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(&fx, &id, &file_link(fx.repository, "src/main.rs"))
        .await
        .unwrap();
    let version = version_of(&fx, &id).await;
    fx.memory
        .archive(&MemoryActor::Person, &id, version)
        .await
        .unwrap();
    let archived = version_of(&fx, &id).await;
    reindex(&fx, &["src/main.rs"], Vec::new()).await;
    assert_eq!(fx.memory.check_code_links(fx.repository).await.unwrap(), 0);
    assert_eq!(version_of(&fx, &id).await, archived);
    let link = &fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap()[0];
    assert!(
        link.missing_at.is_some(),
        "the link still knows its target is gone"
    );
}

fn writer() -> MemoryActor {
    MemoryActor::Agent {
        writer: Some(String::from("run:1")),
    }
}

fn agent_link(repository: Option<&str>, path: &str, symbol: Option<&str>) -> AgentCodeLink {
    AgentCodeLink {
        repository: repository.map(str::to_owned),
        path: path.to_owned(),
        symbol: symbol.map(str::to_owned),
    }
}

#[tokio::test]
async fn an_agent_that_writes_links_an_entry_in_force_by_repository_name() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    let version = version_of(&fx, &id).await;
    // the project has one repository, so the name may be left out
    let linked = fx
        .memory
        .agent_link_code(
            &writer(),
            &id,
            &agent_link(None, "src/lib.rs", Some("arches::alpha")),
        )
        .await
        .unwrap();
    assert_eq!(linked.link.target.symbol(), Some("arches::alpha"));
    assert_eq!(linked.link.repository, fx.repository);
    assert_eq!(version_of(&fx, &id).await, version.next());
    fx.memory
        .agent_link_code(
            &writer(),
            &id,
            &agent_link(Some("ARCHES"), "src/main.rs", None),
        )
        .await
        .unwrap();
    assert_eq!(
        refusal(
            fx.memory
                .agent_link_code(
                    &writer(),
                    &id,
                    &agent_link(Some("others"), "src/main.rs", None)
                )
                .await
        ),
        (
            ErrorKind::Invalid,
            String::from("memory-code-link-repository"),
            Some(String::from("repository"))
        )
    );
}

#[tokio::test]
async fn an_agent_without_a_writer_or_on_an_entry_not_in_force_links_nothing() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    let nobody = MemoryActor::Agent { writer: None };
    let refused = fx
        .memory
        .agent_link_code(&nobody, &id, &agent_link(None, "src/lib.rs", None))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "memory-writer-unknown");
    let version = version_of(&fx, &id).await;
    fx.memory
        .archive(&MemoryActor::Person, &id, version)
        .await
        .unwrap();
    let hidden = fx
        .memory
        .agent_link_code(&writer(), &id, &agent_link(None, "src/lib.rs", None))
        .await
        .unwrap_err();
    assert_eq!(hidden.kind(), ErrorKind::NotFound);
    let general = entry(&fx, "global", None).await;
    assert_eq!(
        refusal(
            fx.memory
                .agent_link_code(&writer(), &general, &agent_link(None, "src/lib.rs", None))
                .await
        ),
        (
            ErrorKind::Invalid,
            String::from("memory-code-link-scope"),
            Some(String::from("scope"))
        )
    );
}

#[tokio::test]
async fn links_of_other_repositories_are_left_alone() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(&fx, &id, &file_link(fx.repository, "src/main.rs"))
        .await
        .unwrap();
    let version = version_of(&fx, &id).await;
    reindex(&fx, &["src/main.rs"], Vec::new()).await;
    // a run of the other repository looks only at links into it
    assert_eq!(fx.memory.check_code_links(fx.other).await.unwrap(), 0);
    assert_eq!(version_of(&fx, &id).await, version);
    let entries = fx.store.code_linked_entries(fx.other).await.unwrap();
    assert!(entries.is_empty());
}

#[tokio::test]
async fn the_graph_shows_the_code_links_of_its_entries_and_which_code_went() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(
        &fx,
        &id,
        &symbol_link(fx.repository, "src/lib.rs", "arches::alpha"),
    )
    .await
    .unwrap();
    add(&fx, &id, &file_link(fx.repository, "src/main.rs"))
        .await
        .unwrap();
    reindex(&fx, &["src/main.rs"], vec![lib_with_alpha(1)]).await;
    fx.memory.check_code_links(fx.repository).await.unwrap();

    let graph = fx
        .memory
        .graph(&MemoryActor::Person, &GraphFilter::default())
        .await
        .unwrap();
    assert!(!graph.code.more);
    let mut links: Vec<_> = graph
        .code
        .items
        .iter()
        .map(|link| {
            (
                link.entry.to_string(),
                link.repository.as_str(),
                link.path.as_str(),
                link.symbol.as_deref(),
                link.missing,
            )
        })
        .collect();
    links.sort_unstable();
    assert_eq!(
        links,
        [
            (
                id.clone(),
                "arches",
                "src/lib.rs",
                Some("arches::alpha"),
                false
            ),
            (id, "arches", "src/main.rs", None, true),
        ]
    );
}
