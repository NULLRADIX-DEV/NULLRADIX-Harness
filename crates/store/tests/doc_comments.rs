#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::collections::VecDeque;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::docs::{
    BOARD_COMMENTS_MAX, CommentFilter, DocCommentService, DocFiles, DocListing, DocRead, DocWrite,
    DocsService, NewComment, SidecarRead, SidecarScan, SidecarWrite,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::repositories::RunnerService;
use nullradix_app::{
    AppError, ChangeFeed, ChangeSignal, Entity, ErrorKind, IdGenerator, SystemClock,
    UuidV7Generator,
};
use nullradix_domain::{
    Actor, COMMENT_TEXT_MAX, COMMENTS_PER_DOC_MAX, CommentStatus, DocPath, Id, Project,
    SIDECAR_BYTES_MAX, Version,
};
use nullradix_store::Store;
use tokio::sync::Notify;
use uuid::Uuid;

/// Reads the folder `real` for any root.
struct Mapped {
    inner: Arc<Store>,
    real: String,
}

#[async_trait]
impl DocFiles for Mapped {
    async fn list(&self, _root: &str) -> Result<DocListing, AppError> {
        DocFiles::list(self.inner.as_ref(), &self.real).await
    }

    async fn read(&self, _root: &str, path: &DocPath) -> Result<DocRead, AppError> {
        DocFiles::read(self.inner.as_ref(), &self.real, path).await
    }

    async fn read_many(
        &self,
        _root: &str,
        paths: Vec<DocPath>,
    ) -> Result<Vec<(DocPath, String)>, AppError> {
        DocFiles::read_many(self.inner.as_ref(), &self.real, paths).await
    }

    async fn write(
        &self,
        _root: &str,
        path: &DocPath,
        text: String,
        expected_hash: &str,
    ) -> Result<DocWrite, AppError> {
        DocFiles::write(self.inner.as_ref(), &self.real, path, text, expected_hash).await
    }

    async fn read_sidecar(&self, _root: &str, path: &DocPath) -> Result<SidecarRead, AppError> {
        DocFiles::read_sidecar(self.inner.as_ref(), &self.real, path).await
    }

    async fn read_sidecars(
        &self,
        _root: &str,
        paths: Vec<DocPath>,
        budget: u64,
    ) -> Result<SidecarScan, AppError> {
        DocFiles::read_sidecars(self.inner.as_ref(), &self.real, paths, budget).await
    }

    async fn write_sidecar(
        &self,
        _root: &str,
        path: &DocPath,
        text: String,
        expected: Option<&str>,
    ) -> Result<SidecarWrite, AppError> {
        DocFiles::write_sidecar(self.inner.as_ref(), &self.real, path, text, expected).await
    }
}

/// Holds the first read of one kind after it has the text, until the test lets it go.
struct Gated {
    inner: Mapped,
    on_one: bool,
    armed: AtomicBool,
    reached: Notify,
    release: Notify,
}

impl Gated {
    async fn hold(&self) {
        if self.armed.swap(false, Ordering::SeqCst) {
            self.reached.notify_one();
            self.release.notified().await;
        }
    }
}

#[async_trait]
impl DocFiles for Gated {
    async fn list(&self, root: &str) -> Result<DocListing, AppError> {
        self.inner.list(root).await
    }

    async fn read(&self, root: &str, path: &DocPath) -> Result<DocRead, AppError> {
        self.inner.read(root, path).await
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
        let read = self.inner.read_sidecar(root, path).await;
        if self.on_one {
            self.hold().await;
        }
        read
    }

    async fn read_sidecars(
        &self,
        root: &str,
        paths: Vec<DocPath>,
        budget: u64,
    ) -> Result<SidecarScan, AppError> {
        let read = self.inner.read_sidecars(root, paths, budget).await;
        if !self.on_one {
            self.hold().await;
        }
        read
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

/// Hands out the given ids in turn and repeats the last one.
struct Ids(Mutex<VecDeque<Uuid>>);

impl Ids {
    fn of(bits: &[u32]) -> Arc<Self> {
        Arc::new(Self(Mutex::new(
            bits.iter()
                .map(|bits| Uuid::from_u64_pair(0, u64::from(*bits)))
                .collect(),
        )))
    }
}

impl IdGenerator for Ids {
    fn next_uuid(&self) -> Uuid {
        let mut left = self.0.lock().unwrap();
        if left.len() > 1 {
            left.pop_front().unwrap()
        } else {
            *left.front().unwrap()
        }
    }
}

struct Fixture {
    docs: Arc<DocsService>,
    comments: DocCommentService,
    boards: Arc<BoardService>,
    runners: Arc<RunnerService>,
    store: Arc<Store>,
    signal: ChangeSignal,
    project: Id<Project>,
    person: Actor,
    board: Id<nullradix_domain::Board>,
    dir: nullradix_testkit::TestDir,
}

fn docs_service(
    fx: &(
        Arc<BoardService>,
        Arc<RunnerService>,
        Arc<Store>,
        ChangeSignal,
    ),
    files: Arc<dyn DocFiles>,
) -> Arc<DocsService> {
    Arc::new(DocsService::new(
        fx.0.clone(),
        fx.1.clone(),
        files,
        fx.2.clone(),
        Arc::new(SystemClock),
        fx.3.clone(),
    ))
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
    let board = boards.create(project, "Main", &person).await.unwrap();
    boards
        .set_repository(
            project,
            board.board.id(),
            runners.local().id(),
            "/work/Arches",
            Version::INITIAL,
        )
        .await
        .unwrap();
    let dir = nullradix_testkit::tempdir();
    let files = Arc::new(Mapped {
        inner: store.clone(),
        real: dir.path().to_str().unwrap().to_owned(),
    });
    let docs = docs_service(
        &(
            boards.clone(),
            runners.clone(),
            store.clone(),
            signal.clone(),
        ),
        files,
    );
    Fixture {
        comments: DocCommentService::new(docs.clone(), Arc::new(UuidV7Generator)),
        docs,
        boards,
        runners,
        store,
        signal,
        project,
        person,
        board: board.board.id(),
        dir,
    }
}

impl Fixture {
    fn put(&self, relative: &str, text: &str) {
        let path = self.dir.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn text(&self, relative: &str) -> String {
        fs::read_to_string(self.dir.path().join(relative)).unwrap()
    }

    fn comments_with(
        &self,
        files: Arc<dyn DocFiles>,
        ids: Arc<dyn IdGenerator>,
    ) -> DocCommentService {
        let docs = docs_service(
            &(
                self.boards.clone(),
                self.runners.clone(),
                self.store.clone(),
                self.signal.clone(),
            ),
            files,
        );
        DocCommentService::new(docs, ids)
    }

    fn mapped(&self) -> Mapped {
        Mapped {
            inner: self.store.clone(),
            real: self.dir.path().to_str().unwrap().to_owned(),
        }
    }

    async fn add(&self, path: &str, text: &str) -> nullradix_app::docs::LocatedComment {
        self.comments
            .create(self.project, self.board, &new(path, text), "anna")
            .await
            .unwrap()
    }

    async fn doc_changes(&self) -> Vec<nullradix_app::Change> {
        self.store
            .changes_since(0, 1000)
            .await
            .unwrap()
            .into_iter()
            .filter(|change| change.entity == Entity::Doc)
            .collect()
    }
}

const SPEC: &str = "docs/superpowers/specs/a.md";
const SPEC_COMMENTS: &str = "docs/superpowers/specs/a.comments.json";
const OTHER: &str = "docs/adr/0001.md";
const OTHER_COMMENTS: &str = "docs/adr/0001.comments.json";

fn new<'a>(path: &'a str, text: &'a str) -> NewComment<'a> {
    NewComment {
        path,
        text,
        quote: "the passage",
        heading: Some("Goal"),
        start_line: Some(2),
        end_line: Some(3),
    }
}

fn code<T: std::fmt::Debug>(result: Result<T, AppError>) -> (ErrorKind, &'static str) {
    let error = result.unwrap_err();
    (error.kind(), error.code())
}

fn ids(list: &nullradix_app::docs::CommentList) -> Vec<String> {
    list.items
        .iter()
        .map(|item| item.comment.record().id.to_string())
        .collect()
}

fn version(number: i64) -> Version {
    Version::parse(number).unwrap()
}

/// A comments file of the legacy shape with `count` open comments.
fn legacy_file(count: usize, first: u32) -> String {
    sized_file(count, first, "words")
}

fn sized_file(count: usize, first: u32, text: &str) -> String {
    let comments: Vec<serde_json::Value> = (0..count)
        .map(|index| {
            serde_json::json!({
                "id": format!("K-{:08x}", first as usize + index),
                "status": "open",
                "text": text,
                "createdAt": "2026-01-02T03:04:05.000Z",
                "quote": "",
                "heading": null,
                "lines": null,
                "resolution": null,
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({ "comments": comments })).unwrap() + "\n"
}

#[tokio::test]
async fn a_comment_is_added_to_a_spec_and_to_the_read_only_glossary() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\ntext\nmore\n");
    fx.put("GLOSSARY.md", "# Words\n");
    let spec = fx.add(SPEC, "  Why this?  ").await;
    let record = spec.comment.record();
    assert_eq!(spec.path.as_str(), SPEC);
    assert_eq!(record.text, "Why this?");
    assert_eq!(record.status, CommentStatus::Open);
    assert_eq!(record.version, Version::INITIAL);
    assert_eq!(record.author.as_deref(), Some("anna"));
    assert_eq!(record.lines, Some((2, 3)));
    assert_eq!(record.heading.as_deref(), Some("Goal"));
    assert_eq!(record.quote, "the passage");
    let glossary = fx.add("GLOSSARY.md", "A word is missing").await;
    assert_eq!(glossary.path.as_str(), "GLOSSARY.md");
    let sidecar = fx.text(SPEC_COMMENTS);
    assert!(sidecar.ends_with("}\n"), "{sidecar}");
    assert!(sidecar.contains(&record.id.to_string()));
    assert!(fx.dir.path().join("GLOSSARY.comments.json").is_file());
    // the document itself is not touched
    assert_eq!(fx.text(SPEC), "# A\ntext\nmore\n");
}

#[tokio::test]
async fn a_path_that_is_no_document_or_is_gone_has_no_comments() {
    let fx = fixture().await;
    fx.put("secret.md", "# secret");
    fx.put("secret.comments.json", "{}");
    for path in ["../secret.md", "secret.md", "docs\\adr\\a.md", SPEC, ""] {
        assert_eq!(
            code(
                fx.comments
                    .create(fx.project, fx.board, &new(path, "x"), "anna")
                    .await
            ),
            (ErrorKind::NotFound, "doc-not-found"),
            "{path}"
        );
        assert_eq!(
            code(
                fx.comments
                    .list(fx.project, fx.board, Some(path), CommentFilter::All)
                    .await
            ),
            (ErrorKind::NotFound, "doc-not-found"),
            "{path}"
        );
    }
    assert!(!fx.dir.path().join("docs").exists());
}

async fn refuse(fx: &Fixture, input: NewComment<'_>, field: &str) {
    let error = fx
        .comments
        .create(fx.project, fx.board, &input, "anna")
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::Invalid, "doc-comment-invalid")
    );
    assert_eq!(error.fields()[0].field, field);
}

#[tokio::test]
async fn the_input_is_checked_and_a_refused_comment_writes_nothing() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    refuse(&fx, new(SPEC, "  "), "text").await;
    refuse(&fx, new(SPEC, &"x".repeat(COMMENT_TEXT_MAX + 1)), "text").await;
    refuse(&fx, new(SPEC, "a\u{1b}b"), "text").await;
    let lines = |start, end| NewComment {
        start_line: start,
        end_line: end,
        ..new(SPEC, "x")
    };
    refuse(&fx, lines(Some(0), Some(1)), "startLine").await;
    refuse(&fx, lines(Some(3), Some(2)), "endLine").await;
    refuse(&fx, lines(Some(3), None), "endLine").await;
    refuse(&fx, lines(None, Some(3)), "startLine").await;
    assert!(!fx.dir.path().join(SPEC_COMMENTS).exists());
    assert_eq!(fx.doc_changes().await, Vec::new());
    let at_limit = "x".repeat(COMMENT_TEXT_MAX);
    fx.add(SPEC, &at_limit).await;
}

#[tokio::test]
async fn a_document_holds_five_hundred_comments_and_not_one_more() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.put(SPEC_COMMENTS, &legacy_file(COMMENTS_PER_DOC_MAX - 1, 1));
    fx.add(SPEC, "the last one").await;
    let before = fx.text(SPEC_COMMENTS);
    assert_eq!(
        code(
            fx.comments
                .create(fx.project, fx.board, &new(SPEC, "too many"), "anna")
                .await
        ),
        (ErrorKind::Invalid, "doc-comments-full")
    );
    assert_eq!(fx.text(SPEC_COMMENTS), before);
}

#[tokio::test]
async fn a_comments_file_never_grows_over_its_size_limit() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    // 4 bytes per character, so the file fills long before 500 comments
    let heavy = "\u{1f600}".repeat(COMMENT_TEXT_MAX);
    let seeded = 250;
    fx.put(SPEC_COMMENTS, &sized_file(seeded, 1, &heavy));
    let mut count = seeded;
    loop {
        match fx
            .comments
            .create(fx.project, fx.board, &new(SPEC, &heavy), "anna")
            .await
        {
            Ok(_) => count += 1,
            Err(error) => {
                assert_eq!(
                    (error.kind(), error.code()),
                    (ErrorKind::Invalid, "doc-comments-full")
                );
                break;
            }
        }
        assert!(count < COMMENTS_PER_DOC_MAX, "the size limit never came");
    }
    assert!(count < COMMENTS_PER_DOC_MAX);
    let size = fs::metadata(fx.dir.path().join(SPEC_COMMENTS))
        .unwrap()
        .len();
    assert!(size <= SIDECAR_BYTES_MAX as u64, "{size}");
    let listed = fx
        .comments
        .list(fx.project, fx.board, Some(SPEC), CommentFilter::All)
        .await
        .unwrap();
    assert_eq!(listed.items.len(), count);
}

#[tokio::test]
async fn ids_are_unique_across_the_documents_of_the_board() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.put(OTHER, "# B\n");
    // the second document is offered the id of the first once
    let comments = fx.comments_with(
        Arc::new(fx.mapped()),
        Ids::of(&[0xdead_beef, 0xdead_beef, 0x1234]),
    );
    let first = comments
        .create(fx.project, fx.board, &new(SPEC, "one"), "anna")
        .await
        .unwrap();
    let second = comments
        .create(fx.project, fx.board, &new(OTHER, "two"), "anna")
        .await
        .unwrap();
    assert_eq!(first.comment.record().id.to_string(), "K-deadbeef");
    assert_eq!(second.comment.record().id.to_string(), "K-00001234");
}

#[tokio::test]
async fn an_id_source_that_only_repeats_ends_in_an_error_and_writes_nothing() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.put(OTHER, "# B\n");
    let comments = fx.comments_with(Arc::new(fx.mapped()), Ids::of(&[7]));
    comments
        .create(fx.project, fx.board, &new(SPEC, "one"), "anna")
        .await
        .unwrap();
    assert_eq!(
        code(
            comments
                .create(fx.project, fx.board, &new(OTHER, "two"), "anna")
                .await
        ),
        (ErrorKind::Internal, "internal")
    );
    assert!(!fx.dir.path().join(OTHER_COMMENTS).exists());
}

#[tokio::test]
async fn an_id_in_the_comments_file_of_the_same_document_is_not_offered_again() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.put(SPEC_COMMENTS, &legacy_file(1, 0x42));
    let comments = fx.comments_with(Arc::new(fx.mapped()), Ids::of(&[0x42, 0x43]));
    let made = comments
        .create(fx.project, fx.board, &new(SPEC, "one"), "anna")
        .await
        .unwrap();
    assert_eq!(made.comment.record().id.to_string(), "K-00000043");
}

#[tokio::test]
async fn a_legacy_file_reads_as_version_one_and_the_first_change_keeps_its_comments() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.put(SPEC_COMMENTS, &legacy_file(2, 1));
    let list = fx
        .comments
        .list(fx.project, fx.board, Some(SPEC), CommentFilter::All)
        .await
        .unwrap();
    assert_eq!(ids(&list), ["K-00000001", "K-00000002"]);
    let first = list.items[0].comment.record();
    assert_eq!(
        (first.version, first.author.clone()),
        (Version::INITIAL, None)
    );
    let edited = fx
        .comments
        .edit(
            fx.project,
            fx.board,
            "K-00000002",
            Version::INITIAL,
            "changed",
        )
        .await
        .unwrap();
    assert_eq!(edited.comment.record().version, version(2));
    let list = fx
        .comments
        .list(fx.project, fx.board, Some(SPEC), CommentFilter::All)
        .await
        .unwrap();
    assert_eq!(ids(&list), ["K-00000001", "K-00000002"]);
    assert_eq!(list.items[0].comment.record().text, "words");
    assert_eq!(list.items[1].comment.record().text, "changed");
}

#[tokio::test]
async fn the_list_filters_by_status_and_reads_one_document_or_the_whole_board() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.put(OTHER, "# B\n");
    let open = fx.add(SPEC, "open one").await;
    let done = fx.add(SPEC, "done one").await;
    let elsewhere = fx.add(OTHER, "elsewhere").await;
    let done_id = done.comment.record().id.to_string();
    fx.comments
        .resolve(
            fx.project,
            fx.board,
            &done_id,
            Version::INITIAL,
            Some("fixed"),
            "claude",
        )
        .await
        .unwrap();
    let id =
        |located: &nullradix_app::docs::LocatedComment| located.comment.record().id.to_string();
    let listed = |path: Option<&'static str>, filter| {
        let fx = &fx;
        async move {
            ids(&fx
                .comments
                .list(fx.project, fx.board, path, filter)
                .await
                .unwrap())
        }
    };
    assert_eq!(listed(Some(SPEC), CommentFilter::Open).await, [id(&open)]);
    assert_eq!(
        listed(Some(SPEC), CommentFilter::Resolved).await,
        std::slice::from_ref(&done_id)
    );
    assert_eq!(
        listed(Some(SPEC), CommentFilter::All).await,
        [id(&open), done_id.clone()]
    );
    // by document path across the board
    assert_eq!(
        listed(None, CommentFilter::Open).await,
        [id(&elsewhere), id(&open)]
    );
    assert_eq!(
        listed(None, CommentFilter::Resolved).await,
        std::slice::from_ref(&done_id)
    );
    assert_eq!(listed(None, CommentFilter::All).await.len(), 3);
    assert_eq!(
        listed(Some(OTHER), CommentFilter::Resolved).await,
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn a_board_list_stops_at_the_limit_and_says_so() {
    let fx = fixture().await;
    let documents = BOARD_COMMENTS_MAX / COMMENTS_PER_DOC_MAX + 1;
    for index in 0..documents {
        fx.put(&format!("docs/adr/{index:04}.md"), "# A\n");
        fx.put(
            &format!("docs/adr/{index:04}.comments.json"),
            &legacy_file(COMMENTS_PER_DOC_MAX, u32::try_from(index * 1000).unwrap()),
        );
    }
    let list = fx
        .comments
        .list(fx.project, fx.board, None, CommentFilter::Open)
        .await
        .unwrap();
    assert_eq!(list.items.len(), BOARD_COMMENTS_MAX);
    assert!(list.truncated);
    // a limit exactly reached is not truncated
    fs::remove_file(fx.dir.path().join("docs/adr/0010.comments.json")).unwrap();
    fs::remove_file(fx.dir.path().join("docs/adr/0010.md")).unwrap();
    let list = fx
        .comments
        .list(fx.project, fx.board, None, CommentFilter::Open)
        .await
        .unwrap();
    assert_eq!(list.items.len(), BOARD_COMMENTS_MAX);
    assert!(!list.truncated);
}

#[tokio::test]
async fn an_unreadable_comments_file_is_never_overwritten_and_the_board_list_names_it() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.put(OTHER, "# B\n");
    fx.put(SPEC_COMMENTS, "{ this is not json");
    fx.put(OTHER_COMMENTS, &legacy_file(1, 5));
    for result in [
        code(
            fx.comments
                .create(fx.project, fx.board, &new(SPEC, "x"), "anna")
                .await,
        ),
        code(
            fx.comments
                .list(fx.project, fx.board, Some(SPEC), CommentFilter::All)
                .await,
        ),
    ] {
        assert_eq!(result, (ErrorKind::Invalid, "doc-comments-unreadable"));
    }
    assert_eq!(fx.text(SPEC_COMMENTS), "{ this is not json");
    let list = fx
        .comments
        .list(fx.project, fx.board, None, CommentFilter::All)
        .await
        .unwrap();
    assert_eq!(ids(&list), ["K-00000005"]);
    assert_eq!(list.unreadable, [SPEC]);
    // the others can still be changed
    fx.comments
        .edit(fx.project, fx.board, "K-00000005", Version::INITIAL, "ok")
        .await
        .unwrap();
    assert_eq!(fx.text(SPEC_COMMENTS), "{ this is not json");
}

#[tokio::test]
async fn files_that_are_valid_json_but_no_comments_file_are_unreadable_too() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    for bad in [
        "[]",
        "null",
        "\"x\"",
        "{\"comments\": 3}",
        "{\"comments\": [{\"id\": \"x\"}]}",
    ] {
        fx.put(SPEC_COMMENTS, bad);
        assert_eq!(
            code(
                fx.comments
                    .create(fx.project, fx.board, &new(SPEC, "x"), "anna")
                    .await
            ),
            (ErrorKind::Invalid, "doc-comments-unreadable"),
            "{bad}"
        );
        assert_eq!(fx.text(SPEC_COMMENTS), bad);
    }
    // legacy read a file without the key as no comments
    fx.put(SPEC_COMMENTS, "{}");
    fx.add(SPEC, "fine").await;
}

#[tokio::test]
async fn a_comments_file_that_is_a_folder_is_unreadable_and_left_alone() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fs::create_dir_all(fx.dir.path().join(SPEC_COMMENTS)).unwrap();
    assert_eq!(
        code(
            fx.comments
                .create(fx.project, fx.board, &new(SPEC, "x"), "anna")
                .await
        ),
        (ErrorKind::Invalid, "doc-comments-unreadable")
    );
    assert!(fx.dir.path().join(SPEC_COMMENTS).is_dir());
}

#[tokio::test]
async fn a_writer_that_read_before_another_added_a_comment_is_refused_and_the_other_stays() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.add(SPEC, "first").await;
    let gated = Arc::new(Gated {
        inner: fx.mapped(),
        on_one: true,
        armed: AtomicBool::new(true),
        reached: Notify::new(),
        release: Notify::new(),
    });
    let slow = Arc::new(fx.comments_with(gated.clone(), Arc::new(UuidV7Generator)));
    let a = tokio::spawn({
        let (slow, project, board) = (slow.clone(), fx.project, fx.board);
        async move {
            slow.create(project, board, &new(SPEC, "from A"), "anna")
                .await
        }
    });
    // A has read the comments file; now B adds a comment
    gated.reached.notified().await;
    fx.add(SPEC, "from B").await;
    gated.release.notify_one();
    assert_eq!(
        code(a.await.unwrap()),
        (ErrorKind::Conflict, "doc-comments-changed")
    );
    let list = fx
        .comments
        .list(fx.project, fx.board, Some(SPEC), CommentFilter::All)
        .await
        .unwrap();
    let texts: Vec<&str> = list
        .items
        .iter()
        .map(|item| item.comment.record().text.as_str())
        .collect();
    assert_eq!(texts, ["first", "from B"]);
    assert_eq!(fx.doc_changes().await.len(), 2);
}

#[tokio::test]
async fn a_change_to_a_comment_found_before_another_change_to_its_file_is_refused() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    let target = fx.add(SPEC, "first").await;
    let id = target.comment.record().id.to_string();
    let gated = Arc::new(Gated {
        inner: fx.mapped(),
        on_one: false,
        armed: AtomicBool::new(true),
        reached: Notify::new(),
        release: Notify::new(),
    });
    let slow = Arc::new(fx.comments_with(gated.clone(), Arc::new(UuidV7Generator)));
    let a = tokio::spawn({
        let (slow, project, board, id) = (slow.clone(), fx.project, fx.board, id.clone());
        async move {
            slow.edit(project, board, &id, Version::INITIAL, "from A")
                .await
        }
    });
    // A has found the comment; now B adds another comment to the same file
    gated.reached.notified().await;
    fx.add(SPEC, "from B").await;
    gated.release.notify_one();
    assert_eq!(
        code(a.await.unwrap()),
        (ErrorKind::Conflict, "doc-comments-changed")
    );
    let got = fx.comments.get(fx.project, fx.board, &id).await.unwrap();
    assert_eq!(got.comment.record().text, "first");
    assert_eq!(got.comment.record().version, Version::INITIAL);
    assert_eq!(fx.doc_changes().await.len(), 2);
}

#[tokio::test]
async fn resolving_twice_keeps_the_newer_resolution_and_a_stale_version_is_refused() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    let id = fx.add(SPEC, "q").await.comment.record().id.to_string();
    let first = fx
        .comments
        .resolve(
            fx.project,
            fx.board,
            &id,
            Version::INITIAL,
            Some("one"),
            "claude",
        )
        .await
        .unwrap();
    assert_eq!(first.comment.record().status, CommentStatus::Resolved);
    assert_eq!(first.comment.record().version, version(2));
    assert_eq!(
        first.comment.record().resolved_by.as_deref(),
        Some("claude")
    );
    assert!(first.comment.record().resolved_at.is_some());
    // the same version again: somebody else already resolved it
    assert_eq!(
        code(
            fx.comments
                .resolve(
                    fx.project,
                    fx.board,
                    &id,
                    Version::INITIAL,
                    Some("late"),
                    "anna"
                )
                .await
        ),
        (ErrorKind::Conflict, "version-conflict")
    );
    let second = fx
        .comments
        .resolve(fx.project, fx.board, &id, version(2), Some("two"), "anna")
        .await
        .unwrap();
    assert_eq!(second.comment.record().resolution.as_deref(), Some("two"));
    assert_eq!(second.comment.record().resolved_by.as_deref(), Some("anna"));
    assert_eq!(second.comment.record().version, version(3));
    let got = fx.comments.get(fx.project, fx.board, &id).await.unwrap();
    assert_eq!(got, second);
}

#[tokio::test]
async fn a_resolution_is_checked_reopening_clears_it_and_edit_and_delete_need_the_version() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    let id = fx.add(SPEC, "q").await.comment.record().id.to_string();
    let refused = fx
        .comments
        .resolve(
            fx.project,
            fx.board,
            &id,
            Version::INITIAL,
            Some(" "),
            "claude",
        )
        .await
        .unwrap_err();
    assert_eq!(
        (refused.code(), refused.fields()[0].field.as_str()),
        ("doc-comment-invalid", "resolution")
    );
    let too_long = "r".repeat(COMMENT_TEXT_MAX + 1);
    assert!(
        fx.comments
            .resolve(
                fx.project,
                fx.board,
                &id,
                Version::INITIAL,
                Some(&too_long),
                "claude"
            )
            .await
            .is_err()
    );
    let bare = fx
        .comments
        .resolve(fx.project, fx.board, &id, Version::INITIAL, None, "claude")
        .await
        .unwrap();
    assert_eq!(bare.comment.record().resolution, None);
    let reopened = fx
        .comments
        .reopen(fx.project, fx.board, &id, version(2))
        .await
        .unwrap();
    let record = reopened.comment.record();
    assert_eq!(record.status, CommentStatus::Open);
    assert_eq!(
        (record.resolved_at, record.resolved_by.clone()),
        (None, None)
    );
    assert_eq!(record.version, version(3));
    for stale in [Version::INITIAL, version(2), version(4)] {
        assert_eq!(
            code(
                fx.comments
                    .edit(fx.project, fx.board, &id, stale, "x")
                    .await
            ),
            (ErrorKind::Conflict, "version-conflict")
        );
        assert_eq!(
            code(fx.comments.reopen(fx.project, fx.board, &id, stale).await),
            (ErrorKind::Conflict, "version-conflict")
        );
        assert_eq!(
            code(fx.comments.delete(fx.project, fx.board, &id, stale).await),
            (ErrorKind::Conflict, "version-conflict")
        );
    }
    let edited = fx
        .comments
        .edit(fx.project, fx.board, &id, version(3), " better ")
        .await
        .unwrap();
    assert_eq!(edited.comment.record().text, "better");
    fx.comments
        .delete(fx.project, fx.board, &id, version(4))
        .await
        .unwrap();
    assert_eq!(
        code(fx.comments.get(fx.project, fx.board, &id).await),
        (ErrorKind::NotFound, "doc-comment-not-found")
    );
    assert_eq!(fx.text(SPEC_COMMENTS), "{\n  \"comments\": []\n}\n");
}

#[tokio::test]
async fn unknown_and_malformed_ids_are_not_found() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.add(SPEC, "q").await;
    let missing = (ErrorKind::NotFound, "doc-comment-not-found");
    for id in ["K-ffffffff", "K-1", "k-00000001", "", "../x", "K-0000000g"] {
        assert_eq!(
            code(fx.comments.get(fx.project, fx.board, id).await),
            missing,
            "{id}"
        );
        assert_eq!(
            code(
                fx.comments
                    .edit(fx.project, fx.board, id, Version::INITIAL, "x")
                    .await
            ),
            missing
        );
        assert_eq!(
            code(
                fx.comments
                    .resolve(fx.project, fx.board, id, Version::INITIAL, None, "claude")
                    .await
            ),
            missing
        );
        assert_eq!(
            code(
                fx.comments
                    .reopen(fx.project, fx.board, id, Version::INITIAL)
                    .await
            ),
            missing
        );
        assert_eq!(
            code(
                fx.comments
                    .delete(fx.project, fx.board, id, Version::INITIAL)
                    .await
            ),
            missing
        );
    }
}

#[tokio::test]
async fn a_comment_is_found_on_any_document_of_the_board_by_its_id() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.put("GLOSSARY.md", "# Words\n");
    fx.put(OTHER, "# B\n");
    fx.add(SPEC, "on the spec").await;
    let on_glossary = fx.add("GLOSSARY.md", "on the glossary").await;
    let id = on_glossary.comment.record().id.to_string();
    let got = fx.comments.get(fx.project, fx.board, &id).await.unwrap();
    assert_eq!(got.path.as_str(), "GLOSSARY.md");
    assert_eq!(got.comment.record().text, "on the glossary");
    fx.comments
        .resolve(
            fx.project,
            fx.board,
            &id,
            Version::INITIAL,
            Some("done"),
            "claude",
        )
        .await
        .unwrap();
    assert!(fx.text("GLOSSARY.comments.json").contains("\"resolved\""));
    assert!(!fx.text(SPEC_COMMENTS).contains("\"resolved\""));
}

#[tokio::test]
async fn every_write_records_one_doc_change_with_the_board_and_reads_write_nothing() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    let mut head = fx.signal.subscribe();
    head.borrow_and_update();
    let made = fx.add(SPEC, "q").await;
    let id = made.comment.record().id.to_string();
    let changes = fx.doc_changes().await;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].entity_id, fx.board.as_uuid());
    assert_eq!(*head.borrow_and_update(), changes[0].seq);
    let before = fx.store.changes_since(0, 1000).await.unwrap().len();
    let file = fx.text(SPEC_COMMENTS);
    fx.comments.get(fx.project, fx.board, &id).await.unwrap();
    fx.comments
        .list(fx.project, fx.board, None, CommentFilter::All)
        .await
        .unwrap();
    fx.comments
        .list(fx.project, fx.board, Some(SPEC), CommentFilter::All)
        .await
        .unwrap();
    assert_eq!(fx.store.changes_since(0, 1000).await.unwrap().len(), before);
    assert_eq!(fx.text(SPEC_COMMENTS), file);
    fx.comments
        .edit(fx.project, fx.board, &id, Version::INITIAL, "x")
        .await
        .unwrap();
    fx.comments
        .resolve(fx.project, fx.board, &id, version(2), None, "claude")
        .await
        .unwrap();
    fx.comments
        .reopen(fx.project, fx.board, &id, version(3))
        .await
        .unwrap();
    fx.comments
        .delete(fx.project, fx.board, &id, version(4))
        .await
        .unwrap();
    assert_eq!(fx.doc_changes().await.len(), 5);
    // a refused change records nothing
    assert!(
        fx.comments
            .edit(fx.project, fx.board, &id, Version::INITIAL, "x")
            .await
            .is_err()
    );
    assert_eq!(fx.doc_changes().await.len(), 5);
}

#[tokio::test]
async fn a_board_of_another_project_or_without_a_checkout_has_no_comments() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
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
    assert_eq!(
        code(
            fx.comments
                .list(other, fx.board, None, CommentFilter::All)
                .await
        ),
        (ErrorKind::NotFound, "board-not-found")
    );
    assert_eq!(
        code(
            fx.comments
                .create(other, fx.board, &new(SPEC, "x"), "anna")
                .await
        ),
        (ErrorKind::NotFound, "board-not-found")
    );
    let bare = fx
        .boards
        .create(fx.project, "Bare", &fx.person)
        .await
        .unwrap();
    for result in [
        code(
            fx.comments
                .list(fx.project, bare.board.id(), None, CommentFilter::All)
                .await,
        ),
        code(
            fx.comments
                .create(fx.project, bare.board.id(), &new(SPEC, "x"), "anna")
                .await,
        ),
        code(
            fx.comments
                .get(fx.project, bare.board.id(), "K-00000001")
                .await,
        ),
    ] {
        assert_eq!(result, (ErrorKind::Invalid, "board-repository-missing"));
    }
    let gone = Arc::new(Mapped {
        inner: fx.store.clone(),
        real: fx.dir.path().join("missing").to_str().unwrap().to_owned(),
    });
    let comments = fx.comments_with(gone, Arc::new(UuidV7Generator));
    for result in [
        code(
            comments
                .list(fx.project, fx.board, None, CommentFilter::All)
                .await,
        ),
        code(
            comments
                .create(fx.project, fx.board, &new(SPEC, "x"), "anna")
                .await,
        ),
        code(
            comments
                .list(fx.project, fx.board, Some(SPEC), CommentFilter::All)
                .await,
        ),
    ] {
        assert_eq!(result, (ErrorKind::Invalid, "checkout-missing"));
    }
}

#[tokio::test]
async fn the_doc_list_and_search_skip_nothing_because_of_a_comments_file() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\nneedle\n");
    fx.put(SPEC_COMMENTS, "{ not json");
    let list = fx.docs.list(fx.project, fx.board).await.unwrap();
    let paths: Vec<&str> = list.items.iter().map(|item| item.path.as_str()).collect();
    assert_eq!(paths, [SPEC]);
    let found = fx
        .docs
        .search(fx.project, fx.board, "needle")
        .await
        .unwrap();
    assert_eq!(found.items.len(), 1);
}

#[tokio::test]
async fn keys_of_other_writers_in_a_comments_file_survive_a_change_to_it() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    let text = r#"{
  "schema": 3,
  "comments": [
    {"id": "K-00000001", "status": "open", "text": "one", "createdAt": "2026-01-02T03:04:05.000Z", "tags": ["a"]},
    {"id": "K-00000002", "status": "open", "text": "two", "createdAt": "2026-01-02T03:04:05.000Z", "pinned": true}
  ],
  "owner": "someone"
}"#;
    fx.put(SPEC_COMMENTS, text);
    fx.comments
        .edit(
            fx.project,
            fx.board,
            "K-00000001",
            Version::INITIAL,
            "one, edited",
        )
        .await
        .unwrap();
    fx.add(SPEC, "three").await;
    fx.comments
        .resolve(
            fx.project,
            fx.board,
            "K-00000002",
            Version::INITIAL,
            None,
            "claude",
        )
        .await
        .unwrap();
    let file: serde_json::Value = serde_json::from_str(&fx.text(SPEC_COMMENTS)).unwrap();
    assert_eq!(file["schema"], 3);
    assert_eq!(file["owner"], "someone");
    assert_eq!(file["comments"][0]["tags"], serde_json::json!(["a"]));
    assert_eq!(file["comments"][0]["text"], "one, edited");
    assert_eq!(file["comments"][1]["pinned"], true);
    assert_eq!(file["comments"][1]["status"], "resolved");
    assert_eq!(file["comments"][2].get("tags"), None);
    fx.comments
        .delete(fx.project, fx.board, "K-00000001", version(2))
        .await
        .unwrap();
    let file: serde_json::Value = serde_json::from_str(&fx.text(SPEC_COMMENTS)).unwrap();
    assert_eq!(file["comments"][0]["pinned"], true);
    assert_eq!(file["owner"], "someone");
}

#[tokio::test]
async fn resolving_again_without_an_answer_keeps_the_answer_in_the_file() {
    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    let id = fx.add(SPEC, "q").await.comment.record().id.to_string();
    fx.comments
        .resolve(
            fx.project,
            fx.board,
            &id,
            Version::INITIAL,
            Some("answer"),
            "claude",
        )
        .await
        .unwrap();
    let again = fx
        .comments
        .resolve(fx.project, fx.board, &id, version(2), None, "anna")
        .await
        .unwrap();
    assert_eq!(again.comment.record().resolution.as_deref(), Some("answer"));
    assert!(
        fx.text(SPEC_COMMENTS)
            .contains("\"resolution\": \"answer\"")
    );
}

/// A comments file another program holds open exclusively cannot be opened by anyone else.
#[cfg(windows)]
#[tokio::test]
async fn a_comments_file_held_open_by_another_program_is_unreadable_not_a_failure() {
    use std::os::windows::fs::OpenOptionsExt;

    let fx = fixture().await;
    fx.put(SPEC, "# A\n");
    fx.put(OTHER, "# B\n");
    fx.put(SPEC_COMMENTS, &legacy_file(1, 1));
    fx.put(OTHER_COMMENTS, &legacy_file(1, 9));
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(fx.dir.path().join(SPEC_COMMENTS))
        .unwrap();
    let unreadable = (ErrorKind::Invalid, "doc-comments-unreadable");
    assert_eq!(
        code(
            fx.comments
                .list(fx.project, fx.board, Some(SPEC), CommentFilter::All)
                .await
        ),
        unreadable
    );
    assert_eq!(
        code(
            fx.comments
                .create(fx.project, fx.board, &new(SPEC, "x"), "anna")
                .await
        ),
        unreadable
    );
    let board = fx
        .comments
        .list(fx.project, fx.board, None, CommentFilter::All)
        .await
        .unwrap();
    assert_eq!(board.unreadable, [SPEC]);
    assert_eq!(ids(&board), ["K-00000009"]);
    drop(held);
    assert_eq!(fx.text(SPEC_COMMENTS), legacy_file(1, 1));
    let list = fx
        .comments
        .list(fx.project, fx.board, Some(SPEC), CommentFilter::All)
        .await
        .unwrap();
    assert_eq!(ids(&list), ["K-00000001"]);
}
