#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use nullradix_app::boards::{BoardRepository, BoardService, BoardSummary, local_person};
use nullradix_app::docs::{
    DocFiles, DocListing, DocRead, DocWrite, DocsService, SEARCH_HITS_MAX, SectionWrite,
    SidecarRead, SidecarScan, SidecarWrite, SourceState,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::repositories::{CheckoutRepository, RunnerRepository, RunnerService};
use nullradix_app::{
    AppError, ChangeFeed, ChangeSignal, Clock, ErrorKind, SystemClock, UuidV7Generator,
};
use nullradix_domain::doc::doc_hash;
use nullradix_domain::{
    Actor, Checkout, CheckoutPath, DOC_BYTES_MAX, DOCS_MAX, DocPath, Id, Project, Repository,
    RepositoryName, Runner, RunnerName, RunnerOs, Timestamp, Version,
};
use nullradix_store::Store;
use tokio::sync::Notify;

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

    async fn write(
        &self,
        root: &str,
        path: &DocPath,
        text: String,
        expected_hash: &str,
    ) -> Result<DocWrite, AppError> {
        self.roots.lock().unwrap().push(root.to_owned());
        DocFiles::write(self.inner.as_ref(), &self.real, path, text, expected_hash).await
    }

    async fn read_sidecar(&self, root: &str, path: &DocPath) -> Result<SidecarRead, AppError> {
        self.roots.lock().unwrap().push(root.to_owned());
        DocFiles::read_sidecar(self.inner.as_ref(), &self.real, path).await
    }

    async fn read_sidecars(
        &self,
        root: &str,
        paths: Vec<DocPath>,
        budget: u64,
    ) -> Result<SidecarScan, AppError> {
        self.roots.lock().unwrap().push(root.to_owned());
        DocFiles::read_sidecars(self.inner.as_ref(), &self.real, paths, budget).await
    }

    async fn write_sidecar(
        &self,
        root: &str,
        path: &DocPath,
        text: String,
        expected: Option<&str>,
    ) -> Result<SidecarWrite, AppError> {
        self.roots.lock().unwrap().push(root.to_owned());
        DocFiles::write_sidecar(self.inner.as_ref(), &self.real, path, text, expected).await
    }
}

/// Writes like `Mapped` but reports that the file was gone again by the time its time was read.
struct Vanishing(Arc<Mapped>);

#[async_trait]
impl DocFiles for Vanishing {
    async fn list(&self, root: &str) -> Result<DocListing, AppError> {
        self.0.list(root).await
    }

    async fn read(&self, root: &str, path: &DocPath) -> Result<DocRead, AppError> {
        self.0.read(root, path).await
    }

    async fn read_many(
        &self,
        root: &str,
        paths: Vec<DocPath>,
    ) -> Result<Vec<(DocPath, String)>, AppError> {
        self.0.read_many(root, paths).await
    }

    async fn write(
        &self,
        root: &str,
        path: &DocPath,
        text: String,
        expected_hash: &str,
    ) -> Result<DocWrite, AppError> {
        match self.0.write(root, path, text, expected_hash).await? {
            DocWrite::Written { .. } => Ok(DocWrite::Written { modified_at: None }),
            other => Ok(other),
        }
    }

    async fn read_sidecar(&self, root: &str, path: &DocPath) -> Result<SidecarRead, AppError> {
        self.0.read_sidecar(root, path).await
    }

    async fn read_sidecars(
        &self,
        root: &str,
        paths: Vec<DocPath>,
        budget: u64,
    ) -> Result<SidecarScan, AppError> {
        self.0.read_sidecars(root, paths, budget).await
    }

    async fn write_sidecar(
        &self,
        root: &str,
        path: &DocPath,
        text: String,
        expected: Option<&str>,
    ) -> Result<SidecarWrite, AppError> {
        self.0.write_sidecar(root, path, text, expected).await
    }
}

struct FixedClock(Timestamp);

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        self.0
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
    signal: ChangeSignal,
    dir: nullradix_testkit::TestDir,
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
        signal.clone(),
    );
    let project = projects.create("ARC", "Arches").await.unwrap().id();
    let dir = nullradix_testkit::tempdir();
    let files = Arc::new(Mapped {
        inner: store.clone(),
        real: dir.path().to_str().unwrap().to_owned(),
        roots: Mutex::new(Vec::new()),
    });
    Fixture {
        docs: service(&boards, &runners, &store, &signal, files.clone()),
        files,
        boards,
        runners,
        project,
        person,
        store,
        signal,
        dir,
    }
}

fn service(
    boards: &Arc<BoardService>,
    runners: &Arc<RunnerService>,
    store: &Arc<Store>,
    signal: &ChangeSignal,
    files: Arc<dyn DocFiles>,
) -> DocsService {
    DocsService::new(
        boards.clone(),
        runners.clone(),
        files,
        store.clone(),
        Arc::new(SystemClock),
        signal.clone(),
    )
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
    let docs = service(&fx.boards, &fx.runners, &fx.store, &fx.signal, gone);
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

const SPEC: &str = "docs/superpowers/specs/a.md";

fn lines<'a>(
    path: &'a str,
    (start_line, end_line): (usize, usize),
    content: &'a str,
    expected_hash: &'a str,
) -> SectionWrite<'a> {
    SectionWrite {
        path,
        start_line,
        end_line,
        content,
        expected_hash,
    }
}

impl Fixture {
    async fn hash(&self, board: Id<nullradix_domain::Board>, path: &str) -> String {
        self.docs
            .read(self.project, board, path)
            .await
            .unwrap()
            .hash
    }

    fn text(&self, relative: &str) -> String {
        fs::read_to_string(self.dir.path().join(relative)).unwrap()
    }

    async fn doc_changes(&self) -> Vec<nullradix_app::Change> {
        self.store
            .changes_since(0, 1000)
            .await
            .unwrap()
            .into_iter()
            .filter(|change| change.entity == nullradix_app::Entity::Doc)
            .collect()
    }
}

#[tokio::test]
async fn a_section_is_replaced_and_the_new_document_is_answered() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(SPEC, "# One\ntext\n## Two\nmore\n## Three\nlast\n");
    let hash = fx.hash(board, SPEC).await;
    let written = fx
        .docs
        .write_section(
            fx.project,
            board,
            &lines(SPEC, (3, 4), "## Two\nchanged\nand more", &hash),
        )
        .await
        .unwrap();
    let text = "# One\ntext\n## Two\nchanged\nand more\n## Three\nlast\n";
    assert_eq!(fx.text(SPEC), text);
    assert_eq!(written.content, text);
    assert_eq!(written.hash, doc_hash(text));
    assert_ne!(written.hash, hash);
    let headings: Vec<(&str, usize, usize)> = written
        .sections
        .iter()
        .map(|section| {
            (
                section.heading.as_str(),
                section.start_line,
                section.end_line,
            )
        })
        .collect();
    assert_eq!(headings, [("One", 1, 8), ("Two", 3, 5), ("Three", 6, 8)]);
    let read = fx.docs.read(fx.project, board, SPEC).await.unwrap();
    assert_eq!(read, written);
}

#[tokio::test]
async fn a_written_file_without_a_modification_time_is_answered_at_the_clock() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(
        SPEC,
        "# One
text
",
    );
    let hash = fx.hash(board, SPEC).await;
    let now = Timestamp::from_millis(1_800_000_000_000);
    let docs = DocsService::new(
        fx.boards.clone(),
        fx.runners.clone(),
        Arc::new(Vanishing(fx.files.clone())),
        fx.store.clone(),
        Arc::new(FixedClock(now)),
        fx.signal.clone(),
    );
    let written = docs
        .write_section(fx.project, board, &lines(SPEC, (2, 2), "changed", &hash))
        .await
        .unwrap();
    assert_eq!(written.modified_at, now);
    assert_eq!(
        fx.text(SPEC),
        "# One
changed
"
    );
    assert_eq!(fx.doc_changes().await.len(), 1);
}

#[tokio::test]
async fn an_empty_content_clears_the_lines() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(SPEC, "# One\ntext\nmore\n");
    let hash = fx.hash(board, SPEC).await;
    fx.docs
        .write_section(fx.project, board, &lines(SPEC, (2, 3), "", &hash))
        .await
        .unwrap();
    assert_eq!(fx.text(SPEC), "# One\n\n");
}

#[tokio::test]
async fn the_bom_the_line_ends_and_the_last_newline_of_the_file_stay() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(SPEC, "\u{feff}# One\r\ntext\r\n## Two\r\nmore");
    let hash = fx.hash(board, SPEC).await;
    let written = fx
        .docs
        .write_section(fx.project, board, &lines(SPEC, (2, 2), "a\nb", &hash))
        .await
        .unwrap();
    assert_eq!(fx.text(SPEC), "\u{feff}# One\r\na\r\nb\r\n## Two\r\nmore");
    assert_eq!(written.content, "# One\na\nb\n## Two\nmore");
    assert_eq!(written.hash, doc_hash(&fx.text(SPEC)));
}

#[tokio::test]
async fn only_specs_plans_and_maps_are_written_and_the_others_stay_as_they_are() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    for path in [
        "GLOSSARY.md",
        "docs/adr/0001.md",
        "docs/superpowers/plans/p.md",
        "docs/clarification/m.md",
    ] {
        fx.put(path, "# Old\n");
    }
    let hash = doc_hash("# Old\n");
    let refused = (ErrorKind::Invalid, "doc-not-editable");
    for path in ["GLOSSARY.md", "docs/adr/0001.md", "docs/adr/none.md"] {
        assert_eq!(
            code(
                fx.docs
                    .write_section(fx.project, board, &lines(path, (1, 1), "# New", &hash))
                    .await
            ),
            refused,
            "{path}"
        );
    }
    for path in ["docs/superpowers/plans/p.md", "docs/clarification/m.md"] {
        fx.docs
            .write_section(fx.project, board, &lines(path, (1, 1), "# New", &hash))
            .await
            .unwrap();
        assert_eq!(fx.text(path), "# New\n", "{path}");
    }
    assert_eq!(fx.text("GLOSSARY.md"), "# Old\n");
    assert_eq!(fx.text("docs/adr/0001.md"), "# Old\n");
}

#[tokio::test]
async fn a_path_that_is_no_document_or_is_gone_or_too_large_is_refused() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put("secret.md", "# secret\n");
    fx.put(
        "docs/superpowers/specs/big.md",
        &"a".repeat(DOC_BYTES_MAX + 1),
    );
    let hash = doc_hash("# secret\n");
    for path in [
        "../secret.md",
        "secret.md",
        "docs\\superpowers\\specs\\a.md",
        "docs/superpowers/specs/sub/x.md",
        SPEC,
    ] {
        let written = fx
            .docs
            .write_section(fx.project, board, &lines(path, (1, 1), "x", &hash))
            .await;
        assert_eq!(
            code(written),
            (ErrorKind::NotFound, "doc-not-found"),
            "{path}"
        );
    }
    let written = fx
        .docs
        .write_section(
            fx.project,
            board,
            &lines("docs/superpowers/specs/big.md", (1, 1), "x", &hash),
        )
        .await;
    assert_eq!(code(written), (ErrorKind::Invalid, "doc-too-large"));
    assert_eq!(fx.text("secret.md"), "# secret\n");
    assert!(!fx.dir.path().join(SPEC).exists());
}

#[tokio::test]
async fn a_document_changed_since_the_read_is_refused_and_left_as_it_is() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(SPEC, "# One\ntext\n");
    let hash = fx.hash(board, SPEC).await;
    fx.put(SPEC, "# One\nedited elsewhere\n");
    for stale in [hash.as_str(), "", "not a hash"] {
        let written = fx
            .docs
            .write_section(fx.project, board, &lines(SPEC, (2, 2), "mine", stale))
            .await;
        assert_eq!(
            code(written),
            (ErrorKind::Conflict, "doc-changed"),
            "{stale:?}"
        );
    }
    assert_eq!(fx.text(SPEC), "# One\nedited elsewhere\n");
    assert_eq!(fx.doc_changes().await, Vec::new());
}

#[tokio::test]
async fn a_range_outside_the_document_names_its_field_and_writes_nothing() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(SPEC, "# One\ntext\n");
    let hash = fx.hash(board, SPEC).await;
    for (range, field) in [
        ((0, 1), "startLine"),
        ((2, 1), "endLine"),
        ((1, 4), "endLine"),
    ] {
        let error = fx
            .docs
            .write_section(fx.project, board, &lines(SPEC, range, "x", &hash))
            .await
            .unwrap_err();
        assert_eq!(
            (error.kind(), error.code()),
            (ErrorKind::Invalid, "doc-range-invalid"),
            "{range:?}"
        );
        assert_eq!(error.fields()[0].field, field, "{range:?}");
    }
    assert_eq!(fx.text(SPEC), "# One\ntext\n");
    assert_eq!(fx.doc_changes().await, Vec::new());
}

#[tokio::test]
async fn a_result_over_the_size_limit_is_refused_and_one_at_the_limit_is_written() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(SPEC, "# A\n");
    let hash = fx.hash(board, SPEC).await;
    // the content plus the trailing newline of the file
    let at_limit = "a".repeat(DOC_BYTES_MAX - 1);
    let over = format!("{at_limit}a");
    let written = fx
        .docs
        .write_section(fx.project, board, &lines(SPEC, (1, 2), &over, &hash))
        .await;
    assert_eq!(code(written), (ErrorKind::Invalid, "doc-too-large"));
    assert_eq!(fx.text(SPEC), "# A\n");
    fx.docs
        .write_section(fx.project, board, &lines(SPEC, (1, 2), &at_limit, &hash))
        .await
        .unwrap();
    assert_eq!(fx.text(SPEC).len(), DOC_BYTES_MAX);
}

#[tokio::test]
async fn a_result_that_only_grows_over_the_limit_through_crlf_is_refused() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(SPEC, "# A\r\n");
    let hash = fx.hash(board, SPEC).await;
    // under the limit as it is, over it with CRLF
    let newlines = "\n".repeat(DOC_BYTES_MAX / 2 + 1);
    let written = fx
        .docs
        .write_section(fx.project, board, &lines(SPEC, (1, 2), &newlines, &hash))
        .await;
    assert_eq!(code(written), (ErrorKind::Invalid, "doc-too-large"));
    assert_eq!(fx.text(SPEC), "# A\r\n");
}

#[tokio::test]
async fn a_board_without_a_repository_or_checkout_or_of_another_project_refuses_a_write() {
    let fx = fixture().await;
    let bare = fx.board("Bare").await.board.id();
    let hash = doc_hash("# A\n");
    let written = fx
        .docs
        .write_section(fx.project, bare, &lines(SPEC, (1, 1), "x", &hash))
        .await;
    assert_eq!(
        code(written),
        (ErrorKind::Invalid, "board-repository-missing")
    );
    let ready = fx.ready_board().await;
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
    let written = fx
        .docs
        .write_section(other, ready, &lines(SPEC, (1, 1), "x", &hash))
        .await;
    assert_eq!(code(written), (ErrorKind::NotFound, "board-not-found"));
    let gone = Arc::new(Mapped {
        inner: fx.store.clone(),
        real: fx.dir.path().join("missing").to_str().unwrap().to_owned(),
        roots: Mutex::new(Vec::new()),
    });
    let docs = service(&fx.boards, &fx.runners, &fx.store, &fx.signal, gone);
    fx.put(SPEC, "# A\n");
    let written = docs
        .write_section(fx.project, ready, &lines(SPEC, (1, 1), "x", &hash))
        .await;
    assert_eq!(code(written), (ErrorKind::Invalid, "checkout-missing"));
    assert_eq!(fx.text(SPEC), "# A\n");
}

#[tokio::test]
async fn every_write_records_one_doc_change_with_the_board_and_wakes_the_streams() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(SPEC, "# One\ntext\n");
    let mut head = fx.signal.subscribe();
    head.borrow_and_update();
    assert_eq!(fx.doc_changes().await, Vec::new());
    let hash = fx.hash(board, SPEC).await;
    let first = fx
        .docs
        .write_section(fx.project, board, &lines(SPEC, (2, 2), "one", &hash))
        .await
        .unwrap();
    let changes = fx.doc_changes().await;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].entity_id, board.as_uuid());
    assert_eq!(changes[0].op, nullradix_app::ChangeOp::Update);
    assert_eq!(*head.borrow_and_update(), changes[0].seq);
    fx.docs
        .write_section(fx.project, board, &lines(SPEC, (2, 2), "two", &first.hash))
        .await
        .unwrap();
    assert_eq!(fx.doc_changes().await.len(), 2);
}

/// Holds the first read after it has the text, until the test lets it go.
struct Gated {
    inner: Arc<Mapped>,
    armed: AtomicBool,
    reached: Notify,
    release: Notify,
}

#[async_trait]
impl DocFiles for Gated {
    async fn list(&self, root: &str) -> Result<DocListing, AppError> {
        self.inner.list(root).await
    }

    async fn read(&self, root: &str, path: &DocPath) -> Result<DocRead, AppError> {
        let read = self.inner.read(root, path).await;
        if self.armed.swap(false, Ordering::SeqCst) {
            self.reached.notify_one();
            self.release.notified().await;
        }
        read
    }

    async fn read_many(
        &self,
        root: &str,
        paths: Vec<DocPath>,
    ) -> Result<Vec<(DocPath, String)>, AppError> {
        self.inner.read_many(root, paths).await
    }

    async fn write(
        &self,
        root: &str,
        path: &DocPath,
        text: String,
        expected_hash: &str,
    ) -> Result<DocWrite, AppError> {
        self.inner.write(root, path, text, expected_hash).await
    }

    async fn read_sidecar(&self, root: &str, path: &DocPath) -> Result<SidecarRead, AppError> {
        self.inner.read_sidecar(root, path).await
    }

    async fn read_sidecars(
        &self,
        root: &str,
        paths: Vec<DocPath>,
        budget: u64,
    ) -> Result<SidecarScan, AppError> {
        self.inner.read_sidecars(root, paths, budget).await
    }

    async fn write_sidecar(
        &self,
        root: &str,
        path: &DocPath,
        text: String,
        expected: Option<&str>,
    ) -> Result<SidecarWrite, AppError> {
        self.inner.write_sidecar(root, path, text, expected).await
    }
}

#[tokio::test]
async fn a_writer_that_read_before_another_wrote_with_the_same_hash_is_refused() {
    let fx = fixture().await;
    let board = fx.ready_board().await;
    fx.put(SPEC, "# One\ntext\n");
    let hash = fx.hash(board, SPEC).await;
    let gated = Arc::new(Gated {
        inner: fx.files.clone(),
        armed: AtomicBool::new(true),
        reached: Notify::new(),
        release: Notify::new(),
    });
    let docs = Arc::new(service(
        &fx.boards,
        &fx.runners,
        &fx.store,
        &fx.signal,
        gated.clone(),
    ));
    let project = fx.project;
    let first = tokio::spawn({
        let (docs, hash) = (docs.clone(), hash.clone());
        async move {
            docs.write_section(project, board, &lines(SPEC, (2, 2), "from A", &hash))
                .await
        }
    });
    // A has read the text and its hash matched; now B gets in with the same hash
    gated.reached.notified().await;
    docs.write_section(project, board, &lines(SPEC, (2, 2), "from B", &hash))
        .await
        .unwrap();
    gated.release.notify_one();
    assert_eq!(
        code(first.await.unwrap()),
        (ErrorKind::Conflict, "doc-changed")
    );
    assert_eq!(fx.text(SPEC), "# One\nfrom B\n");
    assert_eq!(fx.doc_changes().await.len(), 1);
}
