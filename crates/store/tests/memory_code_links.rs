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
    CodeLinkInput, MemoryActor, MemoryInput, MemoryRepository, MemoryService, ScopeInput,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::{AppError, ChangeSignal, ErrorKind, SystemClock, UuidV7Generator};
use nullradix_domain::{
    CODE_LINKS_MAX, CodeIndex, CodeLanguage, Id, IndexedFile, MemoryKind, ParsedFile, ParsedSymbol,
    Repository, SymbolKind, Timestamp, Version, symbol_body_hash,
};
use nullradix_store::Store;

struct Fixture {
    memory: MemoryService,
    store: Arc<Store>,
    repository: Id<Repository>,
    other: Id<Repository>,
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

fn refusal(result: Result<(), AppError>) -> (ErrorKind, String, Option<String>) {
    let error = result.unwrap_err();
    let field = error.fields().first().map(|problem| problem.field.clone());
    (error.kind(), error.code().to_owned(), field)
}

fn invalid(code: &str, field: &str) -> (ErrorKind, String, Option<String>) {
    (ErrorKind::Invalid, code.to_owned(), Some(field.to_owned()))
}

#[tokio::test]
async fn a_file_link_keeps_the_hash_of_the_file_and_changes_the_entry_like_an_edit() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    let added = fx
        .memory
        .add_code_link(
            &MemoryActor::Person,
            &id,
            &file_link(fx.repository, "src/lib.rs"),
            Version::INITIAL,
        )
        .await
        .unwrap();
    assert_eq!(added.link.fingerprint, file_hash("src/lib.rs"));
    assert_eq!(added.link.target.path(), "src/lib.rs");
    assert_eq!(added.link.target.symbol(), None);
    assert_eq!(added.link.repository, fx.repository);
    assert_eq!(added.view.entry.record().version.value(), 2);
    let links = fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap();
    assert_eq!(links, vec![added.link]);
    // the old state of the entry is kept as for every change
    let page = fx
        .store
        .versions(added.view.entry.id(), None, 10)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].version, Version::INITIAL);
}

#[tokio::test]
async fn a_symbol_link_keeps_the_body_hash_of_the_first_definition_of_the_name() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    let alpha = fx
        .memory
        .add_code_link(
            &MemoryActor::Person,
            &id,
            &symbol_link(fx.repository, "src/lib.rs", "arches::alpha"),
            Version::INITIAL,
        )
        .await
        .unwrap();
    assert_eq!(alpha.link.fingerprint, body_of("arches::alpha", 1));
    assert_eq!(alpha.link.target.symbol(), Some("arches::alpha"));
    let twin = fx
        .memory
        .add_code_link(
            &MemoryActor::Person,
            &id,
            &symbol_link(fx.repository, "src/lib.rs", "arches::twin"),
            alpha.view.entry.record().version,
        )
        .await
        .unwrap();
    assert_eq!(twin.link.fingerprint, body_of("arches::twin", 1));
    // a file and a symbol of the same path are two links
    let both = fx
        .memory
        .add_code_link(
            &MemoryActor::Person,
            &id,
            &file_link(fx.repository, "src/lib.rs"),
            twin.view.entry.record().version,
        )
        .await
        .unwrap();
    let links = fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap();
    assert_eq!(links.len(), 3);
    assert_eq!(links[2].id, both.link.id);
}

#[tokio::test]
async fn an_entry_of_general_takes_no_code_links() {
    let fx = fixture().await;
    let id = entry(&fx, "global", None).await;
    let result = add(&fx, &id, &file_link(fx.repository, "src/lib.rs")).await;
    assert_eq!(refusal(result), invalid("memory-code-link-scope", "scope"));
    assert_eq!(version_of(&fx, &id).await, Version::INITIAL);
}

#[tokio::test]
async fn a_target_must_be_in_the_code_map_of_a_repository_of_the_project() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    assert_eq!(
        refusal(add(&fx, &id, &file_link(fx.repository, "src/gone.rs")).await),
        invalid("memory-code-link-target-missing", "path")
    );
    assert_eq!(
        refusal(
            add(
                &fx,
                &id,
                &symbol_link(fx.repository, "src/lib.rs", "arches::gone")
            )
            .await
        ),
        invalid("memory-code-link-target-missing", "symbol")
    );
    // a name of another file is no name of this one
    assert_eq!(
        refusal(
            add(
                &fx,
                &id,
                &symbol_link(fx.repository, "src/main.rs", "arches::alpha")
            )
            .await
        ),
        invalid("memory-code-link-target-missing", "symbol")
    );
    // the other project's repository, and one that does not exist
    assert_eq!(
        refusal(add(&fx, &id, &file_link(fx.other, "src/lib.rs")).await),
        invalid("memory-code-link-repository", "repository")
    );
    let unknown = file_link(Id::from_uuid(uuid::Uuid::from_u128(7)), "src/lib.rs");
    assert_eq!(
        refusal(add(&fx, &id, &unknown).await),
        invalid("memory-code-link-repository", "repository")
    );
    let mut garbled = file_link(fx.repository, "src/lib.rs");
    garbled.repository = String::from("not an id");
    assert_eq!(
        refusal(add(&fx, &id, &garbled).await),
        invalid("memory-code-link-repository", "repository")
    );
    assert_eq!(version_of(&fx, &id).await, Version::INITIAL);
    assert!(
        fx.memory
            .code_links(&MemoryActor::Person, &id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn paths_names_and_kinds_stop_at_their_caps() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    let long_path = file_link(fx.repository, &"p".repeat(1001));
    assert_eq!(
        refusal(add(&fx, &id, &long_path).await),
        invalid("memory-code-link-invalid", "path")
    );
    let long_name = symbol_link(fx.repository, "src/lib.rs", &"s".repeat(1001));
    assert_eq!(
        refusal(add(&fx, &id, &long_name).await),
        invalid("memory-code-link-invalid", "symbol")
    );
    // just inside the caps the target is looked up, and is not there
    let fits = file_link(fx.repository, &"p".repeat(1000));
    assert_eq!(
        refusal(add(&fx, &id, &fits).await),
        invalid("memory-code-link-target-missing", "path")
    );
    let mut no_name = symbol_link(fx.repository, "src/lib.rs", "x");
    no_name.symbol = None;
    assert_eq!(
        refusal(add(&fx, &id, &no_name).await),
        invalid("memory-code-link-invalid", "symbol")
    );
    let mut supersedes = file_link(fx.repository, "src/lib.rs");
    supersedes.kind = String::from("supersedes");
    assert_eq!(
        refusal(add(&fx, &id, &supersedes).await),
        invalid("memory-code-link-invalid", "kind")
    );
    supersedes.kind = String::from("folder");
    assert_eq!(
        refusal(add(&fx, &id, &supersedes).await),
        invalid("memory-link-invalid", "link")
    );
    assert_eq!(version_of(&fx, &id).await, Version::INITIAL);
}

#[tokio::test]
async fn the_same_target_is_linked_once() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    let link = symbol_link(fx.repository, "src/lib.rs", "arches::beta");
    add(&fx, &id, &link).await.unwrap();
    let error = add(&fx, &id, &link).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Conflict);
    assert_eq!(error.code(), "memory-code-link-exists");
    assert_eq!(version_of(&fx, &id).await.value(), 2);
    // another entry may link the same target
    let second = project_entry(&fx).await;
    add(&fx, &second, &link).await.unwrap();
}

#[tokio::test]
async fn an_entry_holds_at_most_fifty_code_links() {
    let fx = fixture().await;
    let files: Vec<IndexedFile> = (0..=CODE_LINKS_MAX)
        .map(|n| indexed(&format!("src/f{n}.rs"), Vec::new()))
        .collect();
    let index = fx.store.find(fx.repository).await.unwrap().unwrap();
    fx.store
        .replace_files(index.id(), &[], &files)
        .await
        .unwrap();
    let id = project_entry(&fx).await;
    for n in 0..CODE_LINKS_MAX {
        add(&fx, &id, &file_link(fx.repository, &format!("src/f{n}.rs")))
            .await
            .unwrap();
    }
    let above = file_link(fx.repository, &format!("src/f{CODE_LINKS_MAX}.rs"));
    assert_eq!(
        refusal(add(&fx, &id, &above).await),
        invalid("memory-code-links-full", "entry")
    );
    let links = fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap();
    assert_eq!(links.len(), CODE_LINKS_MAX);
    // a removed link makes room
    let version = version_of(&fx, &id).await;
    fx.memory
        .remove_code_link(&MemoryActor::Person, &id, links[0].id.value(), version)
        .await
        .unwrap();
    add(&fx, &id, &above).await.unwrap();
}

#[tokio::test]
async fn removing_a_link_changes_the_entry_and_knows_only_its_own_links() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    let other = project_entry(&fx).await;
    add(&fx, &id, &file_link(fx.repository, "src/lib.rs"))
        .await
        .unwrap();
    add(&fx, &other, &file_link(fx.repository, "src/lib.rs"))
        .await
        .unwrap();
    let mine = fx
        .memory
        .code_links(&MemoryActor::Person, &id)
        .await
        .unwrap()[0]
        .id;
    let theirs = fx
        .memory
        .code_links(&MemoryActor::Person, &other)
        .await
        .unwrap()[0]
        .id;
    // a link of another entry is not found here, and nothing changes
    let version = version_of(&fx, &id).await;
    let error = fx
        .memory
        .remove_code_link(&MemoryActor::Person, &id, theirs.value(), version)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(error.code(), "memory-code-link-not-found");
    assert_eq!(version_of(&fx, &id).await, version);
    assert_eq!(
        fx.memory
            .code_links(&MemoryActor::Person, &other)
            .await
            .unwrap()
            .len(),
        1
    );
    let view = fx
        .memory
        .remove_code_link(&MemoryActor::Person, &id, mine.value(), version)
        .await
        .unwrap();
    assert_eq!(view.entry.record().version, version.next());
    assert!(
        fx.memory
            .code_links(&MemoryActor::Person, &id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn code_links_of_a_deleted_entry_go_with_it() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(&fx, &id, &file_link(fx.repository, "src/lib.rs"))
        .await
        .unwrap();
    let version = version_of(&fx, &id).await;
    fx.memory
        .delete(&MemoryActor::Person, &id, version)
        .await
        .unwrap();
    let parsed = Id::from_uuid(id.parse().unwrap());
    assert!(fx.store.code_links(parsed).await.unwrap().is_empty());
}

#[tokio::test]
async fn agents_read_code_links_but_neither_add_nor_remove_them() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(&fx, &id, &file_link(fx.repository, "src/lib.rs"))
        .await
        .unwrap();
    let agent = MemoryActor::Agent {
        writer: Some(String::from("run:1")),
    };
    assert_eq!(fx.memory.code_links(&agent, &id).await.unwrap().len(), 1);
    let version = version_of(&fx, &id).await;
    let link = fx.memory.code_links(&agent, &id).await.unwrap()[0]
        .id
        .value();
    let added = fx
        .memory
        .add_code_link(
            &agent,
            &id,
            &file_link(fx.repository, "src/main.rs"),
            version,
        )
        .await
        .unwrap_err();
    assert_eq!(added.code(), "decision-needs-person");
    let removed = fx
        .memory
        .remove_code_link(&agent, &id, link, version)
        .await
        .unwrap_err();
    assert_eq!(removed.code(), "decision-needs-person");
    assert_eq!(version_of(&fx, &id).await, version);
}

#[tokio::test]
async fn reading_the_links_writes_nothing() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    add(&fx, &id, &file_link(fx.repository, "src/lib.rs"))
        .await
        .unwrap();
    let version = version_of(&fx, &id).await;
    let mut head = fx.head.clone();
    head.borrow_and_update();
    for _ in 0..3 {
        fx.memory
            .code_links(&MemoryActor::Person, &id)
            .await
            .unwrap();
    }
    assert_eq!(version_of(&fx, &id).await, version);
    assert!(!head.has_changed().unwrap(), "a read announced a change");
}

#[tokio::test]
async fn two_links_made_on_the_same_version_do_not_both_win() {
    let fx = fixture().await;
    let id = project_entry(&fx).await;
    let person = MemoryActor::Person;
    let (first, second) = (
        file_link(fx.repository, "src/lib.rs"),
        file_link(fx.repository, "src/main.rs"),
    );
    let (one, two) = tokio::join!(
        fx.memory
            .add_code_link(&person, &id, &first, Version::INITIAL),
        fx.memory
            .add_code_link(&person, &id, &second, Version::INITIAL),
    );
    let outcomes = [one.map(|_| ()), two.map(|_| ())];
    let (won, lost): (Vec<_>, Vec<_>) = outcomes.into_iter().partition(Result::is_ok);
    assert_eq!((won.len(), lost.len()), (1, 1));
    let error = lost.into_iter().next().unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Conflict);
    assert_eq!(
        fx.memory.code_links(&person, &id).await.unwrap().len(),
        1,
        "the link of the loser was not kept"
    );
    assert_eq!(version_of(&fx, &id).await.value(), 2);
}
