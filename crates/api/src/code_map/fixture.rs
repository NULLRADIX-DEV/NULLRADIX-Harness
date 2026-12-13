//! A test daemon with a project whose repository has a map, for the routes and the MCP tools.

use std::ops::Deref;

use nullradix_app::code_map::CodeIndexRepository;
use nullradix_domain::{
    CodeIndex, CodeIndexId, CodeLanguage, EdgeKind, Id, IndexState, IndexedFile, ParsedEdge,
    ParsedFile, ParsedSymbol, Repository, Resolver, SymbolKind, Timestamp, symbol_body_hash,
};

use crate::tests::{TestApi, test_api};

pub(crate) const COMMIT: &str = "abc1234def";

pub(crate) fn sym(
    kind: SymbolKind,
    name: &str,
    qualified: &str,
    parent: Option<usize>,
    lines: (u32, u32),
) -> ParsedSymbol {
    ParsedSymbol {
        kind,
        name: name.to_owned(),
        qualified_name: qualified.to_owned(),
        parent,
        start_line: lines.0,
        end_line: lines.1,
        signature: format!("{} {name}()", kind.as_str()),
        doc: String::new(),
        body_hash: symbol_body_hash(qualified.as_bytes()),
    }
}

pub(crate) fn call(from: usize, name: &str, path: Option<&str>, line: u32) -> ParsedEdge {
    ParsedEdge {
        from,
        kind: EdgeKind::Calls,
        target_name: name.to_owned(),
        target_path: path.map(str::to_owned),
        line,
    }
}

pub(crate) fn rust_file(
    path: &str,
    symbols: Vec<ParsedSymbol>,
    edges: Vec<ParsedEdge>,
) -> IndexedFile {
    IndexedFile {
        path: path.to_owned(),
        language: CodeLanguage::Rust,
        hash: "a".repeat(64),
        size: 10,
        parsed: ParsedFile {
            symbols,
            edges,
            truncated: false,
        },
    }
}

/// The files of the project: callers, a service with a method, a store, and a call by name.
pub(crate) fn files() -> Vec<IndexedFile> {
    let mut all = callers();
    all.extend(services());
    all
}

/// The two files that call the service, one of them through a receiver of unknown type.
fn callers() -> Vec<IndexedFile> {
    let module = |name: &str, qualified: &str, end: u32| {
        sym(SymbolKind::Module, name, qualified, None, (1, end))
    };
    vec![
        rust_file(
            "src/api/routes.rs",
            vec![
                module("routes", "app::api::routes", 40),
                sym(
                    SymbolKind::Function,
                    "handle",
                    "app::api::routes::handle",
                    Some(0),
                    (5, 20),
                ),
            ],
            vec![
                call(1, "run", Some("app::app::service::Service::run"), 7),
                // a call on a receiver of unknown type: only the bare name is known
                call(1, "run", None, 9),
                call(1, "tokio::spawn", None, 11),
                call(1, "nowhere", Some("nowhere::gone"), 12),
            ],
        ),
        rust_file(
            "src/api/auth.rs",
            vec![
                module("auth", "app::api::auth", 30),
                sym(
                    SymbolKind::Function,
                    "check",
                    "app::api::auth::check",
                    Some(0),
                    (3, 12),
                ),
            ],
            vec![call(1, "run", Some("app::app::service::Service::run"), 6)],
        ),
    ]
}

/// The service with its method, the store it reads and the files a call by name joins.
fn services() -> Vec<IndexedFile> {
    let module = |name: &str, qualified: &str, end: u32| {
        sym(SymbolKind::Module, name, qualified, None, (1, end))
    };
    vec![
        rust_file(
            "src/app/service.rs",
            vec![
                module("service", "app::app::service", 60),
                sym(
                    SymbolKind::Struct,
                    "Service",
                    "app::app::service::Service",
                    Some(0),
                    (3, 50),
                ),
                sym(
                    SymbolKind::Method,
                    "run",
                    "app::app::service::Service::run",
                    Some(1),
                    (10, 30),
                ),
            ],
            vec![
                call(2, "get", Some("app::app::store::db::get"), 14),
                call(2, "push", None, 16),
            ],
        ),
        rust_file(
            "src/app/store/db.rs",
            vec![
                module("db", "app::app::store::db", 20),
                sym(
                    SymbolKind::Function,
                    "get",
                    "app::app::store::db::get",
                    Some(0),
                    (4, 8),
                ),
            ],
            Vec::new(),
        ),
        rust_file(
            "src/app/lookup.rs",
            vec![
                module("lookup", "app::app::lookup", 10),
                sym(
                    SymbolKind::Function,
                    "find",
                    "app::app::lookup::find",
                    Some(0),
                    (2, 9),
                ),
            ],
            // the path names a module the repository lacks, so only the name matches
            vec![call(1, "helper", Some("app::app::lookup::helper"), 4)],
        ),
        rust_file(
            "src/app/util.rs",
            vec![
                module("util", "app::app::util", 10),
                sym(
                    SymbolKind::Function,
                    "helper",
                    "app::app::util::helper",
                    Some(0),
                    (2, 5),
                ),
            ],
            Vec::new(),
        ),
    ]
}

/// A test daemon whose project `ARC` has one board pointing to the repository `Arches`.
pub(crate) struct Mapped {
    pub(crate) api: TestApi,
    /// Id of the project; its key is `ARC`.
    pub(crate) project: String,
    pub(crate) repository: Id<Repository>,
    pub(crate) root: String,
    _dir: nullradix_testkit::TestDir,
}

impl Deref for Mapped {
    type Target = TestApi;

    fn deref(&self) -> &TestApi {
        &self.api
    }
}

pub(crate) fn now() -> Timestamp {
    Timestamp::from_millis(1_764_000_000_000)
}

/// Binds a new project `key` to a new git repository `name`; its id, repository and root.
pub(crate) async fn bind(
    api: &TestApi,
    key: &str,
    name: &str,
    dir: &std::path::Path,
) -> (String, Id<Repository>, String) {
    let project = api.projects.create(key, key).await.unwrap();
    let (repository, root) = bind_board(api, project.id(), name, dir).await;
    (project.id().as_uuid().to_string(), repository, root)
}

/// Gives the project a board that points to a new git repository `name`.
pub(crate) async fn bind_board(
    api: &TestApi,
    project: Id<nullradix_domain::Project>,
    name: &str,
    dir: &std::path::Path,
) -> (Id<Repository>, String) {
    let board = api.boards.create(project, name, &api.person).await.unwrap();
    let folder = dir.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let status = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&folder)
        .status()
        .unwrap();
    assert!(status.success());
    let bound = api
        .boards
        .set_repository(
            project,
            board.board.id(),
            api.runners.local().id(),
            &folder.to_string_lossy(),
            board.board.version(),
        )
        .await
        .unwrap();
    let repository = bound.board.repository().unwrap();
    let summaries = api.runners.repositories().await.unwrap();
    let root = summaries
        .iter()
        .find(|summary| summary.repository.id() == repository)
        .and_then(|summary| summary.checkouts.first())
        .map(|checkout| checkout.path().as_str().to_owned())
        .unwrap();
    (repository, root)
}

/// Gives the repository a finished map of `files`.
pub(crate) async fn build_map(
    api: &TestApi,
    repository: Id<Repository>,
    root: &str,
    files: &[IndexedFile],
) -> CodeIndexId {
    let store = &api.store;
    let stored = store
        .ensure(&CodeIndex::initial(repository, root, now()).unwrap())
        .await
        .unwrap();
    let claimed = stored.claimed(root, now()).unwrap();
    assert!(store.save(&claimed, stored.version()).await.unwrap());
    let index = stored.id();
    store.replace_files(index, &[], files).await.unwrap();
    let symbols = store.symbols(index).await.unwrap();
    let pending = store.unresolved(index, None, 100_000).await.unwrap();
    let targets: Vec<_> = Resolver::new(&symbols)
        .resolve_all(&pending)
        .into_iter()
        .filter(|target| target.target.is_some())
        .collect();
    store.set_targets(&targets).await.unwrap();
    let counts = store.counts(index).await.unwrap();
    let finished = claimed.finished(Some(COMMIT), counts, None, now());
    assert!(store.save(&finished, claimed.version()).await.unwrap());
    index
}

pub(crate) async fn mapped_with(extra: Vec<IndexedFile>) -> Mapped {
    let api = test_api().await;
    let dir = nullradix_testkit::tempdir();
    let (project, repository, root) = bind(&api, "ARC", "Arches", dir.path()).await;
    let mut all = files();
    all.extend(extra);
    build_map(&api, repository, &root, &all).await;
    Mapped {
        api,
        project,
        repository,
        root,
        _dir: dir,
    }
}

pub(crate) async fn mapped() -> Mapped {
    mapped_with(Vec::new()).await
}

impl Mapped {
    /// Puts the map in `state` as a run of the worker would leave it.
    pub(crate) async fn put_state(&self, state: IndexState) {
        let store = &self.api.store;
        let stored = store.find(self.repository).await.unwrap().unwrap();
        let next = match state {
            IndexState::Indexing => stored.claimed(&self.root, now()).unwrap(),
            IndexState::Failed => {
                stored.failed("the walk of the checkout failed", stored.counts(), now())
            }
            IndexState::Idle => stored.finished(Some(COMMIT), stored.counts(), None, now()),
        };
        assert!(store.save(&next, stored.version()).await.unwrap());
    }
}

/// `count` functions in one file, named so a search finds them all.
pub(crate) fn bulk_files(count: usize) -> Vec<IndexedFile> {
    let mut symbols = vec![sym(
        SymbolKind::Module,
        "bulk",
        "app::bulk",
        None,
        (1, 1000),
    )];
    for at in 0..count {
        let line = u32::try_from(at).unwrap() + 2;
        symbols.push(sym(
            SymbolKind::Function,
            &format!("bulk_item_{at:03}"),
            &format!("app::bulk::bulk_item_{at:03}"),
            Some(0),
            (line, line),
        ));
    }
    vec![rust_file("src/bulk.rs", symbols, Vec::new())]
}
