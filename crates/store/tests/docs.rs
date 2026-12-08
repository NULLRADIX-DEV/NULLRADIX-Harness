#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::fs;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use nullradix_app::boards::{BoardRepository, BoardService, BoardSummary, local_person};
use nullradix_app::docs::{
    DocFiles, DocListing, DocRead, DocsService, SEARCH_HITS_MAX, SourceState,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::repositories::{CheckoutRepository, RunnerRepository, RunnerService};
use nullradix_app::{AppError, ChangeFeed, ChangeSignal, ErrorKind, SystemClock, UuidV7Generator};
use nullradix_domain::doc::doc_hash;
use nullradix_domain::{
    Actor, Checkout, CheckoutPath, DOC_BYTES_MAX, DOCS_MAX, DocPath, Id, Project, Repository,
    RepositoryName, Runner, RunnerName, RunnerOs, Timestamp, Version,
};
use nullradix_store::Store;

/// Reads the folder `real` for any root and remembers the roots it was asked about.
struct Mapped {
    inner: Arc<Store>,
    real: String,
    roots: Mutex<Vec<String>>,
}

#[async_trait]
impl DocFiles for Mapped {
    async fn list(&self, root: &str) -> Result<DocListing, AppError> {
        self.roots.lock().unwrap().push(root.to_owned());
        DocFiles::list(self.inner.as_ref(), &self.real).await
    }

    async fn read(&self, root: &str, path: &DocPath) -> Result<DocRead, AppError> {
        self.roots.lock().unwrap().push(root.to_owned());
        DocFiles::read(self.inner.as_ref(), &self.real, path).await
    }

    async fn read_many(
        &self,
        root: &str,
        paths: Vec<DocPath>,
    ) -> Result<Vec<(DocPath, String)>, AppError> {
        self.roots.lock().unwrap().push(root.to_owned());
        DocFiles::read_many(self.inner.as_ref(), &self.real, paths).await
    }
}

struct Fixture {
    docs: DocsService,
    files: Arc<Mapped>,
    boards: Arc<BoardService>,
    runners: Arc<RunnerService>,
    project: Id<Project>,
    person: Actor,
    store: Arc<Store>,
    dir: tempfile::TempDir,
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let runners = common::runners(&store, &signal).await;
    let boards = Arc::new(BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        runners.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal,
    );
    let project = projects.create("ARC", "Arches").await.unwrap().id();
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(Mapped {
        inner: store.clone(),
        real: dir.path().to_str().unwrap().to_owned(),
        roots: Mutex::new(Vec::new()),
    });
    Fixture {
        docs: DocsService::new(boards.clone(), runners.clone(), files.clone()),
        files,
        boards,
        runners,
        project,
        person,
        store,
        dir,
    }
}

impl Fixture {
    async fn board(&self, name: &str) -> BoardSummary {
        self.boards
            .create(self.project, name, &self.person)
            .await
            .unwrap()
    }

    /// A board whose repository is checked out on this machine at `/work/Arches`.
    async fn ready_board(&self) -> Id<nullradix_domain::Board> {
        let board = self.board("Main").await;
        self.boards
            .set_repository(
                self.project,
                board.board.id(),
                self.runners.local().id(),
                "/work/Arches",
                Version::INITIAL,
            )
            .await
            .unwrap();
        board.board.id()
    }

    fn put(&self, relative: &str, text: &str) {
        let path = self.dir.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

fn code<T: std::fmt::Debug>(result: Result<T, AppError>) -> (ErrorKind, &'static str) {
    let error = result.unwrap_err();
    (error.kind(), error.code())
}

#[tokio::test]
async fn a_board_without_a_repository_lists_nothing_and_refuses_the_rest() {
    let fx = fixture().await;
    let board = fx.board("Main").await.board.id();
    let list = fx.docs.list(fx.project, board).await.unwrap();
    assert_eq!(list.state, SourceState::NoRepository);
    assert_eq!((list.root, list.repository_name), (None, None));
    assert!(list.items.is_empty() && !list.truncated);
    let refused = (ErrorKind::Invalid, "board-repository-missing");
    let path = "docs/adr/a.md";
    assert_eq!(code(fx.docs.read(fx.project, board, path).await), refused);
    assert_eq!(code(fx.docs.search(fx.project, board, "ab").await), refused);
}

#[tokio::test]
async fn a_repository_without_a_checkout_here_lists_nothing_and_refuses_the_rest() {
    let fx = fixture().await;
    let board = fx.board("Main").await.board;
    let now = Timestamp::from_millis(5);
    let build = Runner::new(
        Id::from_uuid(uuid::Uuid::now_v7()),
        RunnerName::parse("build").unwrap(),
        RunnerOs::Linux,
        now,
    );
    fx.store.ensure(&build).await.unwrap();
    let path = CheckoutPath::parse("/work/arches").unwrap();
    let repository = Repository::new(
        Id::from_uuid(uuid::Uuid::now_v7()),
        RepositoryName::parse("arches").unwrap(),
        now,
    );
    let checkout = Checkout::new(
        Id::from_uuid(uuid::Uuid::now_v7()),
        repository.id(),
        build.id(),
        path.clone(),
        path,
        now,
    );
    CheckoutRepository::insert(fx.store.as_ref(), &repository, &checkout)
        .await
        .unwrap();
    let pointed = board.with_repository(Some(repository.id()), now).unwrap();
    BoardRepository::update(fx.store.as_ref(), &pointed, board.version())
        .await
        .unwrap();
    let list = fx.docs.list(fx.project, board.id()).await.unwrap();
    assert_eq!(list.state, SourceState::NoCheckout);
    assert_eq!(list.root, None);
    assert_eq!(list.repository_name.as_deref(), Some("arches"));
    let refused = (ErrorKind::Invalid, "checkout-missing");
    let path = "docs/adr/a.md";
    assert_eq!(
        code(fx.docs.read(fx.project, board.id(), path).await),
        refused
    );
    assert_eq!(
        code(fx.docs.search(fx.project, board.id(), "ab").await),
        refused
    );
}

#[tokio::test]
async fn a_checkout_whose_folder_is_gone_is_told_apart() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put("docs/adr/a.md", "# A");
    let dir = fx.dir.path().to_path_buf();
    let gone = Arc::new(Mapped {
        inner: fx.store.clone(),
        real: dir.join("missing").to_str().unwrap().to_owned(),
        roots: Mutex::new(Vec::new()),
    });
    let docs = DocsService::new(fx.boards.clone(), fx.runners.clone(), gone);
    let list = docs.list(fx.project, board).await.unwrap();
    assert_eq!(list.state, SourceState::CheckoutGone);
    assert_eq!(list.root.as_deref(), Some("/work/Arches"));
    assert_eq!(list.items, Vec::new());
    assert_eq!(
        code(docs.search(fx.project, board, "ab").await),
        (ErrorKind::Invalid, "checkout-missing")
    );
    assert_eq!(
        code(docs.read(fx.project, board, "docs/adr/a.md").await),
        (ErrorKind::Invalid, "checkout-missing")
    );
}

#[tokio::test]
async fn the_board_must_belong_to_the_project() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    let other = ProjectService::new(
        fx.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    )
    .create("OTH", "Other")
    .await
    .unwrap()
    .id();
    let missing_board = Id::from_uuid(uuid::Uuid::now_v7());
    let missing_project = Id::from_uuid(uuid::Uuid::now_v7());
    let not_board = (ErrorKind::NotFound, "board-not-found");
    let not_project = (ErrorKind::NotFound, "project-not-found");
    for (project, board, expected) in [
        (other, board, not_board),
        (fx.project, missing_board, not_board),
        (missing_project, board, not_project),
    ] {
        assert_eq!(code(fx.docs.list(project, board).await), expected);
        assert_eq!(
            code(fx.docs.read(project, board, "docs/adr/a.md").await),
            expected
        );
        assert_eq!(code(fx.docs.search(project, board, "ab").await), expected);
    }
}

#[tokio::test]
async fn the_list_names_titles_from_the_head_and_asks_the_port_for_the_checkout() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(
        "docs/superpowers/specs/2026-01-02-login-design.md",
        "intro\n\n# Login flow\n",
    );
    fx.put("docs/superpowers/plans/plain.md", "no heading at all\n");
    fx.put(
        "docs/clarification/fenced.md",
        "```\n# not a heading\n```\n\n# Real one\n",
    );
    fx.put("GLOSSARY.md", "\u{feff}# Words\r\n");
    let list = fx.docs.list(fx.project, board).await.unwrap();
    assert_eq!(list.state, SourceState::Ready);
    assert_eq!(list.root.as_deref(), Some("/work/Arches"));
    assert_eq!(list.repository_name.as_deref(), Some("Arches"));
    let titles: Vec<(&str, &str)> = list
        .items
        .iter()
        .map(|item| (item.path.as_str(), item.title.as_str()))
        .collect();
    assert_eq!(
        titles,
        [
            ("GLOSSARY.md", "Words"),
            ("docs/clarification/fenced.md", "Real one"),
            ("docs/superpowers/plans/plain.md", "plain"),
            (
                "docs/superpowers/specs/2026-01-02-login-design.md",
                "Login flow"
            ),
        ]
    );
    assert!(list.items.iter().all(|item| !item.too_large()));
    assert_eq!(fx.files.roots.lock().unwrap().as_slice(), ["/work/Arches"]);
}

#[tokio::test]
async fn a_document_over_the_limit_is_marked_and_refused_on_read() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put("docs/adr/big.md", &"a".repeat(DOC_BYTES_MAX + 1));
    fx.put("docs/adr/ok.md", "# Ok");
    let list = fx.docs.list(fx.project, board).await.unwrap();
    let flags: Vec<(&str, bool)> = list
        .items
        .iter()
        .map(|item| (item.path.as_str(), item.too_large()))
        .collect();
    assert_eq!(
        flags,
        [("docs/adr/big.md", true), ("docs/adr/ok.md", false)]
    );
    assert_eq!(
        code(fx.docs.read(fx.project, board, "docs/adr/big.md").await),
        (ErrorKind::Invalid, "doc-too-large")
    );
}

#[tokio::test]
async fn more_documents_than_the_limit_list_the_limit_and_say_so() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    for number in 0..=DOCS_MAX {
        fx.put(&format!("docs/adr/a{number:04}.md"), "# T");
    }
    let list = fx.docs.list(fx.project, board).await.unwrap();
    assert_eq!(list.items.len(), DOCS_MAX);
    assert!(list.truncated);
}

#[tokio::test]
async fn a_read_gives_normalized_content_its_hash_and_its_sections() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    let text = "\u{feff}# One\r\ntext\r\n## Two\r\n```\r\n# fenced\r\n```\r\n";
    fx.put("docs/superpowers/specs/one.md", text);
    let file = fx
        .docs
        .read(fx.project, board, "docs/superpowers/specs/one.md")
        .await
        .unwrap();
    assert_eq!(file.title, "One");
    assert_eq!(file.content, "# One\ntext\n## Two\n```\n# fenced\n```\n");
    assert_eq!(file.hash, doc_hash(text));
    assert_eq!(file.hash, doc_hash(&file.content));
    let sections: Vec<(&str, usize, usize, usize)> = file
        .sections
        .iter()
        .map(|section| {
            (
                section.heading.as_str(),
                section.level,
                section.start_line,
                section.end_line,
            )
        })
        .collect();
    assert_eq!(sections, [("One", 1, 1, 7), ("Two", 2, 3, 7)]);
    assert!(file.modified_at.as_millis() > 0);
}

#[tokio::test]
async fn paths_that_are_no_documents_or_are_gone_answer_not_found() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put("docs/superpowers/specs/notes.txt", "text");
    fx.put("docs/superpowers/specs/sub/x.md", "# x");
    fx.put("secret.md", "# secret");
    let missing = (ErrorKind::NotFound, "doc-not-found");
    for path in [
        "../secret.md",
        "secret.md",
        "docs/superpowers/specs/missing.md",
        "docs/superpowers/specs/notes.txt",
        "docs/superpowers/specs/sub/x.md",
        "docs\\adr\\a.md",
        "/GLOSSARY.md",
        "",
    ] {
        assert_eq!(
            code(fx.docs.read(fx.project, board, path).await),
            missing,
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_search_finds_lines_with_their_numbers_whatever_the_case() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(
        "docs/superpowers/specs/a.md",
        "# Spec\r\nSo much \u{c4}RGER here\r\nnothing\r\nand \u{e4}rger again\r\n",
    );
    fx.put("docs/adr/b.md", "# B\nan ABacus\n");
    fx.put("docs/adr/c.md", "# C\nonly a b separately\n");
    let found = fx
        .docs
        .search(fx.project, board, "  \u{e4}Rger ")
        .await
        .unwrap();
    let hits: Vec<(&str, usize, &str)> = found
        .items
        .iter()
        .map(|hit| (hit.path.as_str(), hit.line, hit.excerpt.as_str()))
        .collect();
    assert_eq!(
        hits,
        [
            ("docs/superpowers/specs/a.md", 2, "So much \u{c4}RGER here"),
            ("docs/superpowers/specs/a.md", 4, "and \u{e4}rger again"),
        ]
    );
    assert!(!found.truncated);
    let found = fx.docs.search(fx.project, board, "ab").await.unwrap();
    let hits: Vec<(&str, usize)> = found
        .items
        .iter()
        .map(|hit| (hit.path.as_str(), hit.line))
        .collect();
    assert_eq!(hits, [("docs/adr/b.md", 2)]);
}

#[tokio::test]
async fn a_search_stops_at_the_hit_limit_and_says_so() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    let lines = |count: usize| "needle\n".repeat(count);
    fx.put("docs/adr/a.md", &lines(SEARCH_HITS_MAX));
    let found = fx.docs.search(fx.project, board, "needle").await.unwrap();
    assert_eq!(found.items.len(), SEARCH_HITS_MAX);
    assert!(!found.truncated);
    fx.put("docs/adr/a.md", &lines(SEARCH_HITS_MAX + 1));
    let found = fx.docs.search(fx.project, board, "needle").await.unwrap();
    assert_eq!(found.items.len(), SEARCH_HITS_MAX);
    assert!(found.truncated);
}

#[tokio::test]
async fn a_search_skips_documents_over_the_limit() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(
        "docs/adr/big.md",
        &format!("needle\n{}", "a".repeat(DOC_BYTES_MAX)),
    );
    fx.put("docs/adr/small.md", "needle\n");
    let found = fx.docs.search(fx.project, board, "needle").await.unwrap();
    let paths: Vec<&str> = found.items.iter().map(|hit| hit.path.as_str()).collect();
    assert_eq!(paths, ["docs/adr/small.md"]);
}

#[tokio::test]
async fn a_query_needs_two_to_two_hundred_characters_after_trimming() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put("docs/adr/a.md", "# A\n");
    for query in ["", " ", "a", "  a  ", &"x".repeat(201)] {
        let error = fx.docs.search(fx.project, board, query).await.unwrap_err();
        assert_eq!(
            (error.kind(), error.code()),
            (ErrorKind::Invalid, "doc-query-invalid"),
            "{query:?}"
        );
        assert_eq!(error.fields()[0].field, "q");
    }
    for query in ["ab", " ab ", &"x".repeat(200), "\u{e4}\u{e4}"] {
        assert!(fx.docs.search(fx.project, board, query).await.is_ok());
    }
}

#[tokio::test]
async fn reading_never_writes_a_change() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put("docs/adr/a.md", "# A\nneedle\n");
    let before = fx.store.changes_since(0, 1000).await.unwrap().len();
    fx.docs.list(fx.project, board).await.unwrap();
    fx.docs
        .read(fx.project, board, "docs/adr/a.md")
        .await
        .unwrap();
    fx.docs.search(fx.project, board, "needle").await.unwrap();
    assert_eq!(fx.store.changes_since(0, 1000).await.unwrap().len(), before);
}
