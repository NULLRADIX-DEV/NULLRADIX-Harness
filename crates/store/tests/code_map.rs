#![allow(
    clippy::assert_is_empty,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::code_map::{
    CodeIndexRepository, CodeMapParts, CodeMapService, CodeSource, ExtractorVersions, FORGET_BATCH,
    HeadState, IndexOutcome, IndexReport, SourceError, SourceFile, SourceScan, StoredFile,
};
use nullradix_app::repositories::{CheckoutRepository, RunnerRepository};
use nullradix_app::{ChangeSignal, ErrorKind, SystemClock};
use nullradix_codemap::{FsCodeSource, TreeSitterParser};
use nullradix_domain::{
    Checkout, CheckoutPath, CodeIndex, CodeIndexId, CodeLanguage, CodePackage, Dependency,
    DepsQuery, Direction, EdgeId, EdgeKind, EdgeTarget, EdgeToResolve, FoundSymbol, Id,
    IndexCounts, IndexState, IndexedFile, NewCodeIndex, Repository, RepositoryName, Resolution,
    Runner, RunnerName, RunnerOs, SymbolQuery, SymbolRef, Timestamp, Version,
};
use nullradix_store::Store;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Files kept in memory under a root, with a gate to hold a scan.
struct ScriptedSource {
    files: Mutex<HashMap<String, BTreeMap<String, String>>>,
    heads: Mutex<HashMap<String, String>>,
    scans: Mutex<Vec<String>>,
    entered: UnboundedSender<String>,
    held: Mutex<bool>,
    released: Condvar,
    active: AtomicUsize,
    most_active: AtomicUsize,
    failing: Mutex<bool>,
    /// Paths whose reading fails, as a file another program holds open does.
    unreadable: Mutex<HashSet<String>>,
    packages: Mutex<Vec<CodePackage>>,
}

impl ScriptedSource {
    fn new() -> (Arc<Self>, UnboundedReceiver<String>) {
        let (entered, receiver) = unbounded_channel();
        let source = Arc::new(Self {
            files: Mutex::new(HashMap::new()),
            heads: Mutex::new(HashMap::new()),
            scans: Mutex::new(Vec::new()),
            held: Mutex::new(false),
            released: Condvar::new(),
            entered,
            active: AtomicUsize::new(0),
            most_active: AtomicUsize::new(0),
            failing: Mutex::new(false),
            unreadable: Mutex::new(HashSet::new()),
            packages: Mutex::new(vec![CodePackage {
                dir: String::new(),
                name: "arches".to_owned(),
            }]),
        });
        (source, receiver)
    }

    fn set(&self, root: &str, path: &str, content: &str) {
        self.files
            .lock()
            .unwrap()
            .entry(root.to_owned())
            .or_default()
            .insert(path.to_owned(), content.to_owned());
    }

    fn remove(&self, root: &str, path: &str) {
        self.files
            .lock()
            .unwrap()
            .entry(root.to_owned())
            .or_default()
            .remove(path);
    }

    fn move_head(&self, root: &str, fingerprint: &str) {
        self.heads
            .lock()
            .unwrap()
            .insert(root.to_owned(), fingerprint.to_owned());
    }

    /// Holds every scan from now on until the scans are released.
    fn hold_scans(&self) {
        *self.held.lock().unwrap() = true;
    }

    fn release_scans(&self) {
        *self.held.lock().unwrap() = false;
        self.released.notify_all();
    }

    fn scans(&self) -> Vec<String> {
        self.scans.lock().unwrap().clone()
    }
}

fn root_text(root: &Path) -> String {
    root.to_string_lossy().replace('\\', "/")
}

impl CodeSource for ScriptedSource {
    fn scan(&self, root: &Path) -> Result<SourceScan, SourceError> {
        let root = root_text(root);
        self.scans.lock().unwrap().push(root.clone());
        let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_active.fetch_max(now, Ordering::SeqCst);
        self.entered.send(root.clone()).unwrap();
        let mut held = self.held.lock().unwrap();
        while *held {
            held = self.released.wait(held).unwrap();
        }
        drop(held);
        self.active.fetch_sub(1, Ordering::SeqCst);
        if *self.failing.lock().unwrap() {
            return Err(SourceError {
                what: root,
                message: "the disk is gone".to_owned(),
            });
        }
        let files = self.files.lock().unwrap();
        let listed = files.get(&root).cloned().unwrap_or_default();
        Ok(SourceScan {
            files: listed
                .iter()
                .map(|(path, content)| SourceFile {
                    path: path.clone(),
                    language: CodeLanguage::of_path(path).unwrap(),
                    size: content.len() as u64,
                })
                .collect(),
            packages: self.packages.lock().unwrap().clone(),
            skipped: 2,
            ..SourceScan::default()
        })
    }

    fn read(&self, root: &Path, path: &str) -> Result<Option<Vec<u8>>, SourceError> {
        if self.unreadable.lock().unwrap().contains(path) {
            return Err(SourceError {
                what: path.to_owned(),
                message: "the file is in use".to_owned(),
            });
        }
        let files = self.files.lock().unwrap();
        Ok(files
            .get(&root_text(root))
            .and_then(|files| files.get(path))
            .map(|content| content.as_bytes().to_vec()))
    }

    fn head(&self, root: &Path) -> Result<HeadState, SourceError> {
        let heads = self.heads.lock().unwrap();
        let fingerprint = heads
            .get(&root_text(root))
            .cloned()
            .unwrap_or_else(|| "first".to_owned());
        Ok(HeadState {
            commit: Some("c".repeat(40)),
            fingerprint,
        })
    }
}

struct Harness {
    store: Arc<Store>,
    service: Arc<CodeMapService>,
    source: Arc<ScriptedSource>,
    entered: UnboundedReceiver<String>,
    runner: Id<Runner>,
    shutdown: CancellationToken,
    signal: ChangeSignal,
}

fn id<T>() -> Id<T> {
    Id::from_uuid(Uuid::now_v7())
}

async fn local_runner(store: &Store) -> Id<Runner> {
    let candidate = Runner::new(
        id(),
        RunnerName::parse("local").unwrap(),
        RunnerOs::Linux,
        Timestamp::from_millis(1),
    );
    RunnerRepository::ensure(store, &candidate)
        .await
        .unwrap()
        .0
        .id()
}

async fn harness() -> Harness {
    harness_checking(Duration::from_hours(1)).await
}

async fn harness_checking(check_every: Duration) -> Harness {
    harness_over(Arc::new(Store::in_memory().await.unwrap()), check_every).await
}

async fn harness_over(store: Arc<Store>, check_every: Duration) -> Harness {
    let runner = local_runner(&store).await;
    let (source, entered) = ScriptedSource::new();
    let shutdown = CancellationToken::new();
    let service = Arc::new(CodeMapService::new(CodeMapParts {
        indexes: store.clone(),
        checkouts: store.clone(),
        source: source.clone(),
        parser: Arc::new(TreeSitterParser::default()),
        clock: Arc::new(SystemClock),
        local: runner,
        shutdown: shutdown.clone(),
        check_every,
        extractors: ExtractorVersions::default(),
    }));
    Harness {
        store,
        service,
        source,
        entered,
        runner,
        shutdown,
        signal: ChangeSignal::new(),
    }
}

impl Harness {
    async fn repository(&self, name: &str, path: &str) -> Id<Repository> {
        let now = Timestamp::from_millis(1);
        let repository = Repository::new(id(), RepositoryName::parse(name).unwrap(), now);
        let path = CheckoutPath::parse(path).unwrap();
        let checkout = Checkout::new(id(), repository.id(), self.runner, path.clone(), path, now);
        let change = self.store.insert(&repository, &checkout).await.unwrap();
        self.signal.notify(&change);
        repository.id()
    }

    async fn indexed(&self, repository: Id<Repository>) -> IndexReport {
        match self.service.index(repository).await.unwrap() {
            IndexOutcome::Indexed(report) => report,
            other => panic!("not indexed: {other:?}"),
        }
    }

    /// Where `from` leads for a reference to `name`: the symbol and how it was found.
    async fn target(
        &self,
        repository: Id<Repository>,
        from: &str,
        name: &str,
    ) -> Option<(String, Resolution)> {
        let id = self.symbol(repository, from).await;
        let index = self.service.state(repository).await.unwrap().unwrap();
        let query = DepsQuery::parse(id, Direction::Out, Vec::new(), None, None).unwrap();
        let found = self.store.dependencies(index.id(), &query).await.unwrap();
        let edge = found
            .into_iter()
            .find(|dependency| dependency.target_name == name)
            .unwrap_or_else(|| panic!("no reference to {name} from {from}"));
        edge.to.map(|to| to.qualified_name).zip(edge.resolution)
    }

    async fn symbol(
        &self,
        repository: Id<Repository>,
        qualified: &str,
    ) -> nullradix_domain::SymbolId {
        let query = SymbolQuery::parse(qualified, Vec::new(), Some(200)).unwrap();
        self.service
            .find_symbols(repository, &query)
            .await
            .unwrap()
            .into_iter()
            .find(|found| found.site.qualified_name == qualified)
            .unwrap_or_else(|| panic!("no symbol {qualified}"))
            .site
            .id
    }

    /// Yields to the runtime until `done` holds; a run that never gets there fails the test.
    async fn until<F, Fut>(&self, mut done: F)
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        let waiting = async {
            while !done().await {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(GIVE_UP, waiting)
            .await
            .expect("the condition never held");
    }

    /// The root of the next scan that starts.
    async fn next_scan(&mut self) -> String {
        tokio::time::timeout(GIVE_UP, self.entered.recv())
            .await
            .expect("no scan started")
            .unwrap()
    }

    async fn state_of(&self, repository: Id<Repository>) -> Option<IndexState> {
        self.service
            .state(repository)
            .await
            .unwrap()
            .map(|index| index.state())
    }
}

const ROOT: &str = "/work/arches";
/// How long a test waits for something that should happen at once.
const GIVE_UP: Duration = Duration::from_secs(120);

const A: &str = "use crate::b;\nuse crate::b::*;\npub fn top() { b::mid(); helper_unique(); }\n";
const B: &str = "pub fn mid() { leaf(); }\nfn leaf() {}\npub fn helper_unique() {}\n";

async fn arches(h: &Harness) -> Id<Repository> {
    h.source.set(ROOT, "src/a.rs", A);
    h.source.set(ROOT, "src/b.rs", B);
    h.repository("arches", ROOT).await
}

#[tokio::test]
async fn a_checkout_is_indexed_end_to_end() {
    let h = harness().await;
    let repository = arches(&h).await;
    let report = h.indexed(repository).await;
    assert_eq!((report.parsed, report.unchanged, report.removed), (2, 0, 0));
    assert_eq!(report.skipped, 2);
    assert_eq!(report.counts.files, 2);
    assert_eq!(report.counts.skipped, 2);
    let index = h.service.state(repository).await.unwrap().unwrap();
    assert_eq!(index.state(), IndexState::Idle);
    assert_eq!(
        index.record().commit.as_deref(),
        Some("c".repeat(40).as_str())
    );
    assert!(index.record().indexed_at.is_some());
    assert_eq!(index.counts(), report.counts);
    assert!(report.counts.symbols >= 6 && report.counts.edges >= 4);

    assert_eq!(
        h.target(repository, "arches::a::top", "mid").await,
        Some(("arches::b::mid".to_owned(), Resolution::Exact))
    );
    assert_eq!(
        h.target(repository, "arches::a::top", "helper_unique")
            .await,
        Some(("arches::b::helper_unique".to_owned(), Resolution::ByName))
    );
    // who calls mid, and what does top depend on
    let mid = h.symbol(repository, "arches::b::mid").await;
    let callers = DepsQuery::parse(mid, Direction::In, vec![EdgeKind::Calls], None, None).unwrap();
    let found = h.service.dependencies(repository, &callers).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].from.qualified_name, "arches::a::top");
    assert_eq!(
        (found[0].from.path.as_str(), found[0].line),
        ("src/a.rs", 3)
    );
}

#[tokio::test]
async fn only_changed_removed_and_added_files_are_parsed_again() {
    let h = harness().await;
    let repository = arches(&h).await;
    h.indexed(repository).await;
    let nothing = h.indexed(repository).await;
    assert_eq!(
        (nothing.parsed, nothing.unchanged, nothing.removed),
        (0, 2, 0)
    );
    assert_eq!(nothing.counts.files, 2);

    h.source
        .set(ROOT, "src/a.rs", &format!("{A}pub fn extra() {{}}\n"));
    let changed = h.indexed(repository).await;
    assert_eq!(
        (changed.parsed, changed.unchanged, changed.removed),
        (1, 1, 0)
    );
    assert!(h.symbol(repository, "arches::a::extra").await.value() > 0);

    h.source.set(ROOT, "src/c.rs", "pub fn fresh() {}\n");
    let added = h.indexed(repository).await;
    assert_eq!((added.parsed, added.unchanged, added.removed), (1, 2, 0));
    assert_eq!(added.counts.files, 3);

    h.source.remove(ROOT, "src/c.rs");
    let removed = h.indexed(repository).await;
    assert_eq!(
        (removed.parsed, removed.unchanged, removed.removed),
        (0, 2, 1)
    );
    assert_eq!(removed.counts.files, 2);
    let query = SymbolQuery::parse("fresh", Vec::new(), None).unwrap();
    assert!(
        h.service
            .find_symbols(repository, &query)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn references_into_a_changed_file_are_matched_again() {
    let h = harness().await;
    let repository = arches(&h).await;
    h.indexed(repository).await;
    let exact = Some(("arches::b::mid".to_owned(), Resolution::Exact));
    assert_eq!(h.target(repository, "arches::a::top", "mid").await, exact);

    // the callee changes its body: the reference lands on the new symbol
    h.source.set(ROOT, "src/b.rs", &format!("{B}// touched\n"));
    h.indexed(repository).await;
    assert_eq!(h.target(repository, "arches::a::top", "mid").await, exact);

    // the callee is renamed: the reference has nothing to land on
    h.source.set(ROOT, "src/b.rs", &B.replace("mid", "middle"));
    h.indexed(repository).await;
    assert_eq!(h.target(repository, "arches::a::top", "mid").await, None);

    // and back: it is matched again without the caller changing
    h.source.set(ROOT, "src/b.rs", B);
    let back = h.indexed(repository).await;
    assert_eq!(back.parsed, 1);
    assert_eq!(h.target(repository, "arches::a::top", "mid").await, exact);
}

#[tokio::test]
async fn a_unique_name_stops_matching_when_a_second_one_appears() {
    let h = harness().await;
    let repository = arches(&h).await;
    h.indexed(repository).await;
    let by_name = Some(("arches::b::helper_unique".to_owned(), Resolution::ByName));
    assert_eq!(
        h.target(repository, "arches::a::top", "helper_unique")
            .await,
        by_name
    );
    // a file that does not touch the caller or the callee now owns the name too
    h.source
        .set(ROOT, "src/d.rs", "pub fn helper_unique() {}\n");
    h.indexed(repository).await;
    assert_eq!(
        h.target(repository, "arches::a::top", "helper_unique")
            .await,
        None
    );
    h.source.remove(ROOT, "src/d.rs");
    h.indexed(repository).await;
    assert_eq!(
        h.target(repository, "arches::a::top", "helper_unique")
            .await,
        by_name
    );
}

#[tokio::test]
async fn a_name_that_appears_later_finds_the_references_waiting_for_it() {
    let h = harness().await;
    h.source.set(
        ROOT,
        "src/a.rs",
        "use crate::z::*;\npub fn top() { later_defined(); }\n",
    );
    let repository = h.repository("arches", ROOT).await;
    h.indexed(repository).await;
    assert_eq!(
        h.target(repository, "arches::a::top", "later_defined")
            .await,
        None
    );
    h.source
        .set(ROOT, "src/z.rs", "pub fn later_defined() {}\n");
    h.indexed(repository).await;
    assert_eq!(
        h.target(repository, "arches::a::top", "later_defined")
            .await,
        Some(("arches::z::later_defined".to_owned(), Resolution::ByName))
    );
}

#[tokio::test]
async fn a_second_trigger_leaves_a_repository_to_the_run_that_holds_it() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    h.source.hold_scans();
    let first = tokio::spawn({
        let service = h.service.clone();
        async move { service.index(repository).await.unwrap() }
    });
    // the first run holds the repository and waits inside the scan
    assert_eq!(h.next_scan().await, ROOT);
    assert_eq!(h.state_of(repository).await, Some(IndexState::Indexing));
    // a second run would sit in the held scan, so it only gets a short while
    let second = tokio::time::timeout(Duration::from_secs(10), h.service.index(repository))
        .await
        .expect("the second trigger went into the scan");
    assert_eq!(second.unwrap(), IndexOutcome::Busy);
    assert_eq!(
        h.source.scans().len(),
        1,
        "the second trigger never scanned"
    );
    h.source.release_scans();
    assert!(matches!(first.await.unwrap(), IndexOutcome::Indexed(_)));
    assert_eq!(h.state_of(repository).await, Some(IndexState::Idle));
    // released, the next trigger indexes again
    assert!(matches!(
        h.service.index(repository).await.unwrap(),
        IndexOutcome::Indexed(_)
    ));
    assert_eq!(h.source.scans().len(), 2);
}

/// The store, with matching references failing while `fail_matching` is set.
struct Flaky {
    inner: Arc<Store>,
    fail_matching: Mutex<bool>,
    /// Saving an index as finished fails while set.
    fail_finish: Mutex<bool>,
    largest_removal: AtomicUsize,
    matching_threads: Mutex<Vec<std::thread::ThreadId>>,
    /// The limit of every forgetting call.
    forgets: Mutex<Vec<u32>>,
    /// Stops the service once the first batch of files is gone.
    stop_after_forget: Mutex<Option<CancellationToken>>,
}

impl Flaky {
    fn over(inner: &Arc<Store>) -> Arc<Self> {
        Arc::new(Self {
            inner: inner.clone(),
            fail_matching: Mutex::new(false),
            fail_finish: Mutex::new(false),
            largest_removal: AtomicUsize::new(0),
            matching_threads: Mutex::new(Vec::new()),
            forgets: Mutex::new(Vec::new()),
            stop_after_forget: Mutex::new(None),
        })
    }
}

#[async_trait]
impl CodeIndexRepository for Flaky {
    async fn find(&self, repository: Id<Repository>) -> Result<Option<CodeIndex>, AppError> {
        CodeIndexRepository::find(self.inner.as_ref(), repository).await
    }

    async fn ensure(&self, new: &NewCodeIndex) -> Result<CodeIndex, AppError> {
        CodeIndexRepository::ensure(self.inner.as_ref(), new).await
    }

    async fn save(&self, next: &CodeIndex, expected: Version) -> Result<bool, AppError> {
        if next.state() == IndexState::Idle && *self.fail_finish.lock().unwrap() {
            return Err(AppError::unavailable("flaky", "the database went away"));
        }
        self.inner.save(next, expected).await
    }

    async fn forget_files(&self, index: CodeIndexId, limit: u32) -> Result<u64, AppError> {
        self.forgets.lock().unwrap().push(limit);
        let gone = self.inner.forget_files(index, limit).await?;
        if let Some(stop) = self.stop_after_forget.lock().unwrap().as_ref() {
            stop.cancel();
        }
        Ok(gone)
    }

    async fn files(&self, index: CodeIndexId) -> Result<Vec<StoredFile>, AppError> {
        self.inner.files(index).await
    }

    async fn replace_files(
        &self,
        index: CodeIndexId,
        removed: &[String],
        files: &[IndexedFile],
    ) -> Result<Vec<String>, AppError> {
        self.largest_removal
            .fetch_max(removed.len(), Ordering::SeqCst);
        self.inner.replace_files(index, removed, files).await
    }

    async fn symbols(&self, index: CodeIndexId) -> Result<Vec<SymbolRef>, AppError> {
        if *self.fail_matching.lock().unwrap() {
            return Err(AppError::unavailable("flaky", "the database went away"));
        }
        self.inner.symbols(index).await
    }

    async fn unresolved(
        &self,
        index: CodeIndexId,
        after: Option<EdgeId>,
        limit: u32,
    ) -> Result<Vec<EdgeToResolve>, AppError> {
        self.inner.unresolved(index, after, limit).await
    }

    async fn set_targets(&self, targets: &[EdgeTarget]) -> Result<(), AppError> {
        self.matching_threads
            .lock()
            .unwrap()
            .push(std::thread::current().id());
        self.inner.set_targets(targets).await
    }

    async fn release_by_name(&self, index: CodeIndexId, names: &[String]) -> Result<u64, AppError> {
        self.inner.release_by_name(index, names).await
    }

    async fn counts(&self, index: CodeIndexId) -> Result<IndexCounts, AppError> {
        self.inner.counts(index).await
    }

    async fn interrupted(&self, now: Timestamp) -> Result<u64, AppError> {
        self.inner.interrupted(now).await
    }

    async fn find_symbols(
        &self,
        index: CodeIndexId,
        query: &SymbolQuery,
    ) -> Result<Vec<FoundSymbol>, AppError> {
        self.inner.find_symbols(index, query).await
    }

    async fn dependencies(
        &self,
        index: CodeIndexId,
        query: &DepsQuery,
    ) -> Result<Vec<Dependency>, AppError> {
        self.inner.dependencies(index, query).await
    }
}

#[tokio::test]
async fn a_run_that_failed_while_matching_is_finished_by_the_next_one_with_no_file_changed() {
    let mut h = harness().await;
    let flaky = Flaky::over(&h.store);
    *flaky.fail_matching.lock().unwrap() = true;
    h.service = Arc::new(CodeMapService::new(CodeMapParts {
        indexes: flaky.clone(),
        checkouts: h.store.clone(),
        source: h.source.clone(),
        parser: Arc::new(TreeSitterParser::default()),
        clock: Arc::new(SystemClock),
        local: h.runner,
        shutdown: h.shutdown.clone(),
        check_every: Duration::from_hours(1),
        extractors: ExtractorVersions::default(),
    }));
    let repository = arches(&h).await;
    let error = h.service.index(repository).await.unwrap_err();
    assert_eq!(error.code(), "flaky");
    assert_eq!(h.state_of(repository).await, Some(IndexState::Failed));
    assert_eq!(h.target(repository, "arches::a::top", "mid").await, None);

    *flaky.fail_matching.lock().unwrap() = false;
    let again = h.indexed(repository).await;
    assert_eq!((again.parsed, again.unchanged), (0, 2), "no file changed");
    assert!(again.resolved > 0);
    assert_eq!(
        h.target(repository, "arches::a::top", "mid").await,
        Some(("arches::b::mid".to_owned(), Resolution::Exact))
    );
}

#[tokio::test]
async fn a_failed_run_records_its_error_and_the_next_one_recovers() {
    let h = harness().await;
    let repository = arches(&h).await;
    *h.source.failing.lock().unwrap() = true;
    let error = h.service.index(repository).await.unwrap_err();
    assert_eq!(
        (error.code(), error.kind()),
        ("code-source-failed", ErrorKind::Unavailable)
    );
    let index = h.service.state(repository).await.unwrap().unwrap();
    assert_eq!(index.state(), IndexState::Failed);
    assert!(
        index
            .record()
            .last_error
            .as_deref()
            .unwrap()
            .contains("the disk is gone")
    );
    *h.source.failing.lock().unwrap() = false;
    h.indexed(repository).await;
    let index = h.service.state(repository).await.unwrap().unwrap();
    assert_eq!(index.state(), IndexState::Idle);
    assert_eq!(index.record().last_error, None);
}

#[tokio::test]
async fn a_repository_without_a_local_checkout_is_not_indexed() {
    let h = harness().await;
    let unknown = id::<Repository>();
    assert_eq!(
        h.service.index(unknown).await.unwrap(),
        IndexOutcome::NoCheckout
    );
    assert!(h.service.state(unknown).await.unwrap().is_none());
    let query = SymbolQuery::parse("x", Vec::new(), None).unwrap();
    let error = h.service.find_symbols(unknown, &query).await.unwrap_err();
    assert_eq!(error.code(), "code-index-missing");
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn a_checkout_that_moved_is_indexed_from_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&database).await.unwrap());
    let runner = local_runner(&store).await;
    let (source, _entered) = ScriptedSource::new();
    let service = CodeMapService::new(CodeMapParts {
        indexes: store.clone(),
        checkouts: store.clone(),
        source: source.clone(),
        parser: Arc::new(TreeSitterParser::default()),
        clock: Arc::new(SystemClock),
        local: runner,
        shutdown: CancellationToken::new(),
        check_every: Duration::from_hours(1),
        extractors: ExtractorVersions::default(),
    });
    source.set("/work/old", "src/a.rs", A);
    source.set("/work/new", "src/n.rs", "pub fn only_new() {}\n");
    let now = Timestamp::from_millis(1);
    let repository = Repository::new(id(), RepositoryName::parse("arches").unwrap(), now);
    let path = CheckoutPath::parse("/work/old").unwrap();
    let checkout = Checkout::new(id(), repository.id(), runner, path.clone(), path, now);
    store.insert(&repository, &checkout).await.unwrap();
    let report = match service.index(repository.id()).await.unwrap() {
        IndexOutcome::Indexed(report) => report,
        other => panic!("not indexed: {other:?}"),
    };
    assert_eq!(report.counts.files, 1);
    let mut connection = sqlx::sqlite::SqliteConnectOptions::new().filename(&database);
    connection = connection.foreign_keys(true);
    let mut connection = sqlx::ConnectOptions::connect(&connection).await.unwrap();
    sqlx::query("UPDATE checkouts SET path = '/work/new', path_key = '/work/new'")
        .execute(&mut connection)
        .await
        .unwrap();
    let report = match service.index(repository.id()).await.unwrap() {
        IndexOutcome::Indexed(report) => report,
        other => panic!("not indexed: {other:?}"),
    };
    assert_eq!((report.parsed, report.unchanged, report.removed), (1, 0, 0));
    assert_eq!(report.counts.files, 1);
    let index = service.state(repository.id()).await.unwrap().unwrap();
    assert_eq!(index.root(), "/work/new");
    let query = SymbolQuery::parse("top", Vec::new(), None).unwrap();
    assert!(
        service
            .find_symbols(repository.id(), &query)
            .await
            .unwrap()
            .is_empty()
    );
    store.close().await;
}

/// Runs the worker until the returned token ends it.
fn spawn_worker(h: &Harness) -> tokio::task::JoinHandle<()> {
    let service = h.service.clone();
    let store = h.store.clone();
    let signal = h.signal.clone();
    tokio::spawn(async move { service.run_worker(store.as_ref(), &signal).await })
}

#[tokio::test]
async fn the_worker_indexes_every_checkout_at_start_and_stops_on_shutdown() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    let worker = spawn_worker(&h);
    assert_eq!(h.next_scan().await, ROOT);
    h.until(|| async { h.state_of(repository).await == Some(IndexState::Idle) })
        .await;
    h.shutdown.cancel();
    worker.await.unwrap();
    assert_eq!(h.source.scans().len(), 1);
}

#[tokio::test]
async fn the_worker_resets_indexing_a_gone_daemon_left_behind() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    let new = CodeIndex::initial(repository, ROOT, Timestamp::from_millis(1)).unwrap();
    let stale = CodeIndexRepository::ensure(h.store.as_ref(), &new)
        .await
        .unwrap();
    let held = stale.claimed(ROOT, Timestamp::from_millis(2)).unwrap();
    assert!(h.store.save(&held, stale.version()).await.unwrap());
    let worker = spawn_worker(&h);
    // without the reset the stale claim would keep every run out
    assert_eq!(h.next_scan().await, ROOT);
    h.until(|| async { h.state_of(repository).await == Some(IndexState::Idle) })
        .await;
    h.shutdown.cancel();
    worker.await.unwrap();
}

#[tokio::test]
async fn the_worker_indexes_a_checkout_added_later() {
    let mut h = harness().await;
    let worker = spawn_worker(&h);
    // let the worker settle into waiting
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(h.source.scans().is_empty());
    h.source.set("/work/other", "src/o.rs", "pub fn o() {}\n");
    let repository = h.repository("other", "/work/other").await;
    assert_eq!(h.next_scan().await, "/work/other");
    h.until(|| async { h.state_of(repository).await == Some(IndexState::Idle) })
        .await;
    h.shutdown.cancel();
    worker.await.unwrap();
}

#[tokio::test]
async fn only_checkouts_whose_head_or_git_index_moved_are_queued_by_a_check() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    h.source.set("/work/other", "src/o.rs", "pub fn o() {}\n");
    let other = h.repository("other", "/work/other").await;
    // never indexed: both are queued
    assert_eq!(h.service.queue_moved().await.len(), 2);
    h.indexed(repository).await;
    h.indexed(other).await;
    assert!(h.service.queue_moved().await.is_empty());
    h.source.move_head(ROOT, "second");
    assert_eq!(h.service.queue_moved().await, vec![repository]);
    h.indexed(repository).await;
    assert!(h.service.queue_moved().await.is_empty());
    // a move while a run is under way is seen by the next check
    while h.entered.try_recv().is_ok() {}
    h.source.hold_scans();
    let running = tokio::spawn({
        let service = h.service.clone();
        async move { service.index(other).await.unwrap() }
    });
    assert_eq!(h.next_scan().await, "/work/other");
    h.source.move_head("/work/other", "third");
    h.source.release_scans();
    running.await.unwrap();
    assert_eq!(h.service.queue_moved().await, vec![other]);
}

#[tokio::test]
async fn the_worker_checks_for_moved_checkouts_every_interval() {
    let mut h = harness_checking(Duration::from_millis(5)).await;
    let repository = arches(&h).await;
    let worker = spawn_worker(&h);
    assert_eq!(h.next_scan().await, ROOT);
    h.until(|| async { h.state_of(repository).await == Some(IndexState::Idle) })
        .await;
    h.source.move_head(ROOT, "second");
    assert_eq!(h.next_scan().await, ROOT);
    h.shutdown.cancel();
    worker.await.unwrap();
}

#[tokio::test]
async fn requests_are_served_one_repository_at_a_time() {
    let mut h = harness().await;
    let first = arches(&h).await;
    h.source.set("/work/other", "src/o.rs", "pub fn o() {}\n");
    let second = h.repository("other", "/work/other").await;
    h.source.hold_scans();
    let worker = spawn_worker(&h);
    // the first repository is in its scan; the second waits behind it
    let started = h.next_scan().await;
    h.service.request(second);
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
    assert_eq!(h.source.scans(), vec![started.clone()]);
    h.source.release_scans();
    // the second index exists before its run claims it, so wait for its scan too
    h.until(|| async {
        h.source.scans().len() == 2
            && h.state_of(first).await == Some(IndexState::Idle)
            && h.state_of(second).await == Some(IndexState::Idle)
    })
    .await;
    assert_eq!(h.source.most_active.load(Ordering::SeqCst), 1);
    h.shutdown.cancel();
    worker.await.unwrap();
}

#[tokio::test]
async fn the_real_walker_and_parser_index_a_checkout_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"arches\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        "pub mod util;\npub fn run() { util::help(); }\n",
    )
    .unwrap();
    std::fs::write(root.join("src/util.rs"), "pub fn help() {}\n").unwrap();
    std::fs::write(root.join("README.md"), "# readme").unwrap();
    std::fs::write(root.join(".gitignore"), "ignored.rs\n").unwrap();
    std::fs::write(root.join("ignored.rs"), "pub fn ignored() {}\n").unwrap();

    let store = Arc::new(Store::in_memory().await.unwrap());
    let runner = local_runner(&store).await;
    let service = CodeMapService::new(CodeMapParts {
        indexes: store.clone(),
        checkouts: store.clone(),
        source: Arc::new(FsCodeSource::default()),
        parser: Arc::new(TreeSitterParser::default()),
        clock: Arc::new(SystemClock),
        local: runner,
        shutdown: CancellationToken::new(),
        check_every: Duration::from_hours(1),
        extractors: ExtractorVersions::default(),
    });
    let now = Timestamp::from_millis(1);
    let repository = Repository::new(id(), RepositoryName::parse("arches").unwrap(), now);
    let path = CheckoutPath::parse(&root.to_string_lossy()).unwrap();
    let checkout = Checkout::new(id(), repository.id(), runner, path.clone(), path, now);
    store.insert(&repository, &checkout).await.unwrap();
    let report = match service.index(repository.id()).await.unwrap() {
        IndexOutcome::Indexed(report) => report,
        other => panic!("not indexed: {other:?}"),
    };
    assert_eq!(report.counts.files, 2);
    let query = SymbolQuery::parse("help", Vec::new(), None).unwrap();
    let found = service.find_symbols(repository.id(), &query).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].site.qualified_name, "arches::util::help");
    assert_eq!(found[0].site.path, "src/util.rs");
    let ignored = SymbolQuery::parse("ignored", Vec::new(), None).unwrap();
    assert!(
        service
            .find_symbols(repository.id(), &ignored)
            .await
            .unwrap()
            .is_empty()
    );
    let callers =
        DepsQuery::parse(found[0].site.id, Direction::In, Vec::new(), None, None).unwrap();
    let who = service
        .dependencies(repository.id(), &callers)
        .await
        .unwrap();
    assert_eq!(who.len(), 1);
    assert_eq!(who[0].from.qualified_name, "arches::run");
    assert_eq!(who[0].resolution, Some(Resolution::Exact));
}

/// Times reading and parsing alone, without the store.
fn time_parse_only(root: &Path) {
    use nullradix_app::code_map::{CodeParser, ParseInput};
    let source = FsCodeSource::default();
    let parser = TreeSitterParser::default();
    let started = std::time::Instant::now();
    let scan = source.scan(root).unwrap();
    let python_roots = nullradix_domain::python_roots(
        scan.files
            .iter()
            .filter(|file| file.language == CodeLanguage::Python)
            .map(|file| file.path.as_str()),
    );
    println!("scan: {:?} {} files", started.elapsed(), scan.files.len());
    let started = std::time::Instant::now();
    let mut edges = 0;
    for file in &scan.files {
        let bytes = source.read(root, &file.path).unwrap().unwrap();
        let parsed = parser
            .parse(&ParseInput {
                path: &file.path,
                language: file.language,
                source: &bytes,
                packages: &scan.packages,
                python_roots: &python_roots,
                workspace: &scan.workspace,
            })
            .unwrap();
        edges += parsed.edges.len();
    }
    println!("read and parse only: {:?} {edges} edges", started.elapsed());
}

/// Indexes the repository this test lives in and prints what it found, for a manual timing run.
#[tokio::test]
#[ignore = "manual run: cargo test -p nullradix-store --test code_map --release -- --ignored --nocapture"]
async fn this_repository_can_be_indexed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let runner = local_runner(&store).await;
    let service = CodeMapService::new(CodeMapParts {
        indexes: store.clone(),
        checkouts: store.clone(),
        source: Arc::new(FsCodeSource::default()),
        parser: Arc::new(TreeSitterParser::default()),
        clock: Arc::new(SystemClock),
        local: runner,
        shutdown: CancellationToken::new(),
        check_every: Duration::from_hours(1),
        extractors: ExtractorVersions::default(),
    });
    let now = Timestamp::from_millis(1);
    let repository = Repository::new(id(), RepositoryName::parse("harness").unwrap(), now);
    let path = CheckoutPath::parse(&root.to_string_lossy()).unwrap();
    let checkout = Checkout::new(id(), repository.id(), runner, path.clone(), path, now);
    store.insert(&repository, &checkout).await.unwrap();
    time_parse_only(&root);
    for round in ["first", "second"] {
        let started = std::time::Instant::now();
        let IndexOutcome::Indexed(report) = service.index(repository.id()).await.unwrap() else {
            panic!("not indexed");
        };
        println!("{round}: {:?} {report:?}", started.elapsed());
    }
    let query = SymbolQuery::parse("MemoryService", Vec::new(), None).unwrap();
    for found in service.find_symbols(repository.id(), &query).await.unwrap() {
        println!(
            "{} {} {}:{}",
            found.site.kind.as_str(),
            found.site.qualified_name,
            found.site.path,
            found.site.line
        );
    }
    let mut connection = sqlx::ConnectOptions::connect(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(dir.path().join("nullradix.db"))
            .read_only(true),
    )
    .await
    .unwrap();
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT kind,
                CASE WHEN to_symbol IS NOT NULL THEN resolution
                     WHEN match_mode = 2 THEN 'name-only'
                     WHEN match_mode = 1 THEN 'external'
                     ELSE 'open' END,
                count(*)
         FROM code_edges GROUP BY 1, 2 ORDER BY 1, 2",
    )
    .fetch_all(&mut connection)
    .await
    .unwrap();
    for (kind, how, total) in rows {
        println!("edges {kind} {how}: {total}");
    }
    {
        use nullradix_app::backups::BackupFiles;
        use nullradix_domain::backup::{BackupName, BackupReason};
        let folder = dir.path().join("backups");
        let name = BackupName::new(
            Timestamp::from_millis(1_764_411_300_000),
            BackupReason::Manual,
        )
        .to_string();
        let started = std::time::Instant::now();
        store.snapshot(&folder, &name).await.unwrap();
        println!("backup snapshot: {:?}", started.elapsed());
    }
    let sample: Vec<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT e.kind, e.target_path, s.qualified_name FROM code_edges e
         JOIN code_symbols s ON s.id = e.to_symbol
         WHERE e.resolution = 'by-name' ORDER BY random() LIMIT 20",
    )
    .fetch_all(&mut connection)
    .await
    .unwrap();
    for (kind, path, symbol) in sample {
        println!("by-name {kind} | {} | {symbol}", path.unwrap_or_default());
    }
    let size = std::fs::metadata(dir.path().join("nullradix.db"))
        .unwrap()
        .len();
    println!("database bytes: {size}");
}

fn with_flaky(h: &mut Harness) -> Arc<Flaky> {
    let flaky = Flaky::over(&h.store);
    h.service = Arc::new(CodeMapService::new(CodeMapParts {
        indexes: flaky.clone(),
        checkouts: h.store.clone(),
        source: h.source.clone(),
        parser: Arc::new(TreeSitterParser::default()),
        clock: Arc::new(SystemClock),
        local: h.runner,
        shutdown: h.shutdown.clone(),
        check_every: Duration::from_hours(1),
        extractors: ExtractorVersions::default(),
    }));
    flaky
}

#[tokio::test]
async fn a_run_that_cannot_record_its_end_does_not_leave_the_index_indexing() {
    let mut h = harness().await;
    let flaky = with_flaky(&mut h);
    let repository = arches(&h).await;
    *flaky.fail_finish.lock().unwrap() = true;
    let error = h.service.index(repository).await.unwrap_err();
    assert_eq!(error.code(), "flaky");
    assert_eq!(h.state_of(repository).await, Some(IndexState::Failed));
    *flaky.fail_finish.lock().unwrap() = false;
    // not Busy: the next trigger indexes
    h.indexed(repository).await;
    assert_eq!(h.state_of(repository).await, Some(IndexState::Idle));
}

#[tokio::test]
async fn matching_references_runs_off_the_async_runtime() {
    let mut h = harness().await;
    let flaky = with_flaky(&mut h);
    let repository = arches(&h).await;
    h.indexed(repository).await;
    let here = std::thread::current().id();
    let threads = flaky.matching_threads.lock().unwrap().clone();
    assert!(!threads.is_empty());
    assert!(threads.iter().all(|thread| *thread != here));
}

#[tokio::test]
async fn files_that_vanished_are_removed_in_parts() {
    let mut h = harness().await;
    let flaky = with_flaky(&mut h);
    for number in 0..450 {
        h.source
            .set(ROOT, &format!("src/f{number}.rs"), "pub fn f() {}\n");
    }
    let repository = h.repository("arches", ROOT).await;
    h.indexed(repository).await;
    assert_eq!(flaky.largest_removal.load(Ordering::SeqCst), 0);
    h.source.files.lock().unwrap().clear();
    let report = h.indexed(repository).await;
    assert_eq!(report.removed, 450);
    assert_eq!(report.counts.files, 0);
    let largest = flaky.largest_removal.load(Ordering::SeqCst);
    assert!(largest > 0 && largest < 450, "{largest}");
}

#[tokio::test]
async fn a_renamed_or_added_package_names_the_rust_files_again() {
    let h = harness().await;
    h.source.set(ROOT, "src/a.rs", "pub fn top() {}\n");
    h.source
        .set(ROOT, "web/b.ts", "export function view() {}\n");
    let repository = h.repository("arches", ROOT).await;
    h.indexed(repository).await;
    h.symbol(repository, "arches::a::top").await;
    assert_eq!(h.indexed(repository).await.parsed, 0);

    *h.source.packages.lock().unwrap() = vec![CodePackage {
        dir: String::new(),
        name: "renamed".to_owned(),
    }];
    let renamed = h.indexed(repository).await;
    assert_eq!(
        (renamed.parsed, renamed.unchanged),
        (1, 1),
        "only the Rust file"
    );
    h.symbol(repository, "renamed::a::top").await;
    let old = SymbolQuery::parse("arches::a", Vec::new(), None).unwrap();
    assert!(
        h.service
            .find_symbols(repository, &old)
            .await
            .unwrap()
            .is_empty()
    );

    // a Cargo.toml nearer to the file takes it over
    h.source.packages.lock().unwrap().push(CodePackage {
        dir: "src".to_owned(),
        name: "inner".to_owned(),
    });
    assert_eq!(h.indexed(repository).await.parsed, 1);
    h.symbol(repository, "inner::a::top").await;
}

#[tokio::test]
async fn a_failed_run_is_tried_again_at_a_later_check_with_a_growing_pause() {
    let h = harness().await;
    let repository = arches(&h).await;
    *h.source.failing.lock().unwrap() = true;
    // check 1 queues it, the run fails; check 2 is inside the pause, check 3 is not
    assert_eq!(h.service.queue_moved().await, vec![repository]);
    assert!(h.service.index(repository).await.is_err());
    assert!(h.service.queue_moved().await.is_empty());
    assert_eq!(h.service.queue_moved().await, vec![repository]);
    assert!(h.service.index(repository).await.is_err());
    // the second failure waits longer: checks 4 to 6 pass over it
    for _ in 0..3 {
        assert!(h.service.queue_moved().await.is_empty());
    }
    assert_eq!(h.service.queue_moved().await, vec![repository]);
    *h.source.failing.lock().unwrap() = false;
    h.indexed(repository).await;
    // done: no more retries once the head is the one indexed
    assert!(h.service.queue_moved().await.is_empty());
}

#[tokio::test]
async fn a_repository_resting_after_a_failure_is_tried_again_at_once_when_its_checkout_moves() {
    let h = harness().await;
    let repository = arches(&h).await;
    *h.source.failing.lock().unwrap() = true;
    assert_eq!(h.service.queue_moved().await, vec![repository]);
    assert!(h.service.index(repository).await.is_err());
    // check 2 is inside the pause, so only the moved head can bring it back
    h.source.move_head(ROOT, "second");
    assert_eq!(
        h.service.queue_moved().await,
        vec![repository],
        "a moved head ends the rest"
    );
}

#[tokio::test]
async fn a_new_extractor_version_parses_files_that_did_not_change() {
    let h = harness().await;
    let repository = arches(&h).await;
    let report = h.indexed(repository).await;
    assert_eq!((report.parsed, report.unchanged), (2, 0));
    assert_eq!(h.indexed(repository).await.parsed, 0);
    let base = ExtractorVersions::default();
    let with = |versions| {
        Arc::new(CodeMapService::new(CodeMapParts {
            indexes: h.store.clone(),
            checkouts: h.store.clone(),
            source: h.source.clone(),
            parser: Arc::new(TreeSitterParser::default()),
            clock: Arc::new(SystemClock),
            local: h.runner,
            shutdown: h.shutdown.clone(),
            check_every: Duration::from_hours(1),
            extractors: versions,
        }))
    };
    // a release that extracts Rust differently: the Rust files are read again, nothing else
    let bumped = with(ExtractorVersions {
        rust: base.rust + 1,
        ..base
    });
    match bumped.index(repository).await.unwrap() {
        IndexOutcome::Indexed(report) => assert_eq!((report.parsed, report.unchanged), (2, 0)),
        other => panic!("not indexed: {other:?}"),
    }
    match bumped.index(repository).await.unwrap() {
        IndexOutcome::Indexed(report) => assert_eq!((report.parsed, report.unchanged), (0, 2)),
        other => panic!("not indexed: {other:?}"),
    }
}

const INVOICE_CS: &str =
    "namespace Acme.Billing;\npublic class Invoice { public void Total() { } }\n";
const BILLER_CS: &str = "using System;\nusing Acme.Core;\nnamespace Acme.Billing;\npublic class Biller\n{\n    public void Bill(Other o)\n    {\n        new Invoice();\n        o.Total();\n        Console.WriteLine();\n    }\n}\n";
const BILLING_PY: &str = "class Invoice:\n    def total(self): pass\n";
const TEST_PY: &str = "import os\nfrom acme.billing import Invoice\n\n\ndef test_it(x):\n    Invoice()\n    os.getcwd()\n    x.total()\n";

async fn polyglot(h: &Harness) -> Id<Repository> {
    h.source.set(ROOT, "src/Billing/Invoice.cs", INVOICE_CS);
    h.source.set(ROOT, "src/Billing/Biller.cs", BILLER_CS);
    h.source.set(ROOT, "src/acme/__init__.py", "");
    h.source.set(ROOT, "src/acme/billing.py", BILLING_PY);
    h.source.set(ROOT, "tests/test_billing.py", TEST_PY);
    h.repository("polyglot", ROOT).await
}

#[tokio::test]
async fn csharp_and_python_files_are_indexed_and_their_references_matched() {
    let h = harness().await;
    let repository = polyglot(&h).await;
    let report = h.indexed(repository).await;
    assert_eq!((report.parsed, report.unchanged), (5, 0));
    assert_eq!(
        h.target(repository, "Acme.Billing::Biller::Bill", "Invoice")
            .await,
        Some(("Acme.Billing::Invoice".to_owned(), Resolution::Exact)),
        "a constructor of the namespace"
    );
    assert_eq!(
        h.target(repository, "tests.test_billing::test_it", "Invoice")
            .await,
        Some(("acme.billing::Invoice".to_owned(), Resolution::Exact)),
        "a class reached by its absolute name from outside the package"
    );
    // a method on an unknown receiver and anything outside the repository are never offered
    let index = h.service.state(repository).await.unwrap().unwrap().id();
    let offered = h.store.unresolved(index, None, 1000).await.unwrap();
    let names: Vec<&str> = offered
        .iter()
        .map(|edge| edge.target_name.as_str())
        .collect();
    for never in ["Total", "total", "WriteLine", "System", "os", "os::getcwd"] {
        assert!(!names.contains(&never), "{never} is offered: {names:?}");
    }
    assert!(
        offered
            .iter()
            .any(|edge| { edge.language == CodeLanguage::CSharp && edge.target_name == "Other" })
    );
}

#[tokio::test]
async fn a_new_python_package_reads_the_python_files_again_and_nothing_else() {
    let h = harness().await;
    let repository = polyglot(&h).await;
    h.indexed(repository).await;
    assert_eq!(h.indexed(repository).await.parsed, 0);
    h.source.set(ROOT, "lib/zeta/__init__.py", "");
    let report = h.indexed(repository).await;
    // the three Python files and the new one; the C# files and the package alone keep their rows
    assert_eq!((report.parsed, report.unchanged), (4, 2));
    assert_eq!(h.indexed(repository).await.parsed, 0);
}

#[tokio::test]
async fn python_packages_of_one_name_in_two_services_are_matched_each_within_its_service() {
    let h = harness().await;
    let model = "class User:\n    pass\n";
    let views = "from app.models import User\n\n\ndef index():\n    User()\n";
    for service in ["a", "b"] {
        h.source
            .set(ROOT, &format!("services/{service}/app/__init__.py"), "");
        h.source
            .set(ROOT, &format!("services/{service}/app/models.py"), model);
        h.source
            .set(ROOT, &format!("services/{service}/app/views.py"), views);
    }
    let repository = h.repository("services", ROOT).await;
    h.indexed(repository).await;
    for service in ["a", "b"] {
        assert_eq!(
            h.target(
                repository,
                &format!("services/{service}/app.views::index"),
                "User"
            )
            .await,
            Some((
                format!("services/{service}/app.models::User"),
                Resolution::Exact
            ))
        );
    }
}

/// A service over the same store and source, as a restarted daemon builds it.
fn restarted(h: &mut Harness, extractors: ExtractorVersions) {
    h.shutdown = CancellationToken::new();
    h.service = Arc::new(CodeMapService::new(CodeMapParts {
        indexes: h.store.clone(),
        checkouts: h.store.clone(),
        source: h.source.clone(),
        parser: Arc::new(TreeSitterParser::default()),
        clock: Arc::new(SystemClock),
        local: h.runner,
        shutdown: h.shutdown.clone(),
        check_every: Duration::from_hours(1),
        extractors,
    }));
}

/// The roots a worker scans at start, up to a fresh repository it always scans.
async fn scans_at_start(h: &mut Harness) -> Vec<String> {
    let probe = format!("/work/probe{}", h.source.scans().len());
    h.source.set(&probe, "src/p.rs", "pub fn p() {}\n");
    h.repository(&probe[6..], &probe).await;
    while h.entered.try_recv().is_ok() {}
    let worker = spawn_worker(h);
    let mut scans = Vec::new();
    loop {
        let root = h.next_scan().await;
        if root == probe {
            break;
        }
        // probes of earlier starts were stopped midway and are scanned again
        if !root.starts_with("/work/probe") {
            scans.push(root);
        }
    }
    h.shutdown.cancel();
    worker.await.unwrap();
    scans
}

async fn move_checkout(database: &Path, to: &str) {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(database)
        .foreign_keys(true);
    let mut connection = sqlx::ConnectOptions::connect(&options).await.unwrap();
    sqlx::query("UPDATE checkouts SET path = ?1, path_key = ?1")
        .bind(to)
        .execute(&mut connection)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_restart_with_nothing_moved_skips_the_walk() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    h.indexed(repository).await;
    restarted(&mut h, ExtractorVersions::default());
    assert!(scans_at_start(&mut h).await.is_empty());
    // the state is remembered; a check sees a move and only a move
    assert!(!h.service.queue_moved().await.contains(&repository));
    h.source.move_head(ROOT, "second");
    assert!(h.service.queue_moved().await.contains(&repository));
}

#[tokio::test]
async fn a_restart_walks_again_when_the_checkout_moved_meanwhile() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    h.indexed(repository).await;
    h.source.move_head(ROOT, "second");
    restarted(&mut h, ExtractorVersions::default());
    assert_eq!(scans_at_start(&mut h).await, vec![ROOT.to_owned()]);
    assert_eq!(h.state_of(repository).await, Some(IndexState::Idle));
}

#[tokio::test]
async fn a_restart_walks_again_when_an_extractor_or_the_scan_rules_changed() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    h.indexed(repository).await;
    let base = ExtractorVersions::default();
    for bumped in [
        ExtractorVersions {
            rust: base.rust + 1,
            ..base
        },
        ExtractorVersions {
            script: base.script + 1,
            ..base
        },
        ExtractorVersions {
            csharp: base.csharp + 1,
            ..base
        },
        ExtractorVersions {
            python: base.python + 1,
            ..base
        },
        ExtractorVersions {
            scan: base.scan + 1,
            ..base
        },
    ] {
        restarted(&mut h, bumped);
        assert_eq!(
            scans_at_start(&mut h).await,
            vec![ROOT.to_owned()],
            "{}",
            bumped.key()
        );
        // the walk stamped the index with the new versions
        restarted(&mut h, bumped);
        assert!(scans_at_start(&mut h).await.is_empty(), "{}", bumped.key());
        assert!(h.service.state(repository).await.unwrap().is_some());
    }
}

#[tokio::test]
async fn a_restart_walks_again_while_a_file_could_not_be_read() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    h.source
        .unreadable
        .lock()
        .unwrap()
        .insert("src/b.rs".into());
    let report = h.indexed(repository).await;
    assert_eq!((report.unreadable, report.counts.files), (1, 1));
    assert_eq!(h.state_of(repository).await, Some(IndexState::Idle));
    // the same trouble leaves the index unstamped, and a start that finds it gone repairs it
    restarted(&mut h, ExtractorVersions::default());
    assert_eq!(scans_at_start(&mut h).await, vec![ROOT.to_owned()]);
    h.source.unreadable.lock().unwrap().clear();
    restarted(&mut h, ExtractorVersions::default());
    assert_eq!(scans_at_start(&mut h).await, vec![ROOT.to_owned()]);
    restarted(&mut h, ExtractorVersions::default());
    assert!(scans_at_start(&mut h).await.is_empty());
    let index = h.service.state(repository).await.unwrap().unwrap();
    assert_eq!(index.counts().files, 2);
}

#[tokio::test]
async fn a_restart_walks_again_when_the_checkout_moved_during_the_run() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    h.source.hold_scans();
    let run = tokio::spawn({
        let service = h.service.clone();
        async move { service.index(repository).await.unwrap() }
    });
    assert_eq!(h.next_scan().await, ROOT);
    // a commit lands after the run read the state it stands on
    h.source.move_head(ROOT, "second");
    h.source.release_scans();
    assert!(matches!(run.await.unwrap(), IndexOutcome::Indexed(_)));
    restarted(&mut h, ExtractorVersions::default());
    assert_eq!(scans_at_start(&mut h).await, vec![ROOT.to_owned()]);
}

#[tokio::test]
async fn a_restart_walks_again_after_a_failed_run() {
    let mut h = harness().await;
    let repository = arches(&h).await;
    h.indexed(repository).await;
    *h.source.failing.lock().unwrap() = true;
    h.service.index(repository).await.unwrap_err();
    *h.source.failing.lock().unwrap() = false;
    assert_eq!(h.state_of(repository).await, Some(IndexState::Failed));
    restarted(&mut h, ExtractorVersions::default());
    assert_eq!(scans_at_start(&mut h).await, vec![ROOT.to_owned()]);
}

#[tokio::test]
async fn a_restart_walks_again_when_the_checkout_lies_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&database).await.unwrap());
    let mut h = harness_over(store, Duration::from_hours(1)).await;
    let repository = arches(&h).await;
    h.source.set("/work/new", "src/a.rs", A);
    h.indexed(repository).await;
    move_checkout(&database, "/work/new").await;
    restarted(&mut h, ExtractorVersions::default());
    // the scripted state is the same for every root; only the folder differs
    assert_eq!(scans_at_start(&mut h).await, vec!["/work/new".to_owned()]);
    h.store.close().await;
}

/// Files under `ROOT`, enough for a move to drop them in several parts.
const MANY: u32 = 250;

async fn many_files(h: &Harness) -> Id<Repository> {
    for number in 0..MANY {
        let source = format!("pub fn f{number}() {{}}\n");
        h.source.set(ROOT, &format!("src/f{number}.rs"), &source);
    }
    h.source.set("/work/new", "src/f0.rs", "pub fn f0() {}\n");
    h.source
        .set("/work/new", "src/n.rs", "pub fn only_new() {}\n");
    h.repository("arches", ROOT).await
}

async fn file_harness(dir: &Path) -> (Harness, std::path::PathBuf) {
    let database = dir.join("nullradix.db");
    let store = Arc::new(Store::open(&database).await.unwrap());
    (harness_over(store, Duration::from_hours(1)).await, database)
}

#[tokio::test]
async fn an_index_moved_to_another_folder_drops_its_files_in_bounded_parts() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, database) = file_harness(dir.path()).await;
    let flaky = with_flaky(&mut h);
    let repository = many_files(&h).await;
    assert_eq!(h.indexed(repository).await.counts.files, u64::from(MANY));
    assert!(flaky.forgets.lock().unwrap().is_empty());
    move_checkout(&database, "/work/new").await;
    let report = h.indexed(repository).await;
    assert_eq!((report.parsed, report.counts.files), (2, 2));
    let forgets = flaky.forgets.lock().unwrap().clone();
    assert!(forgets.len() >= 3, "{forgets:?}");
    assert!(
        forgets.iter().all(|limit| *limit <= FORGET_BATCH),
        "{forgets:?}"
    );
    h.store.close().await;
}

#[tokio::test]
async fn a_stop_while_an_index_is_emptied_leaves_it_unfinished_and_the_next_run_completes_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, database) = file_harness(dir.path()).await;
    let flaky = with_flaky(&mut h);
    let repository = many_files(&h).await;
    h.indexed(repository).await;
    move_checkout(&database, "/work/new").await;
    *flaky.stop_after_forget.lock().unwrap() = Some(h.shutdown.clone());
    let error = h.service.index(repository).await.unwrap_err();
    assert_eq!(error.code(), "code-index-stopped");
    let index = h.service.state(repository).await.unwrap().unwrap();
    assert_eq!(index.state(), IndexState::Failed);
    assert_eq!(index.record().commit, None);
    assert_eq!(index.record().stamp, None);
    let left = h.store.counts(index.id()).await.unwrap().files;
    assert!(left > 0 && left < u64::from(MANY), "{left}");
    // the next daemon finishes what the stopped one began
    restarted(&mut h, ExtractorVersions::default());
    let report = h.indexed(repository).await;
    assert_eq!(report.counts.files, 2);
    assert_eq!(h.state_of(repository).await, Some(IndexState::Idle));
    h.symbol(repository, "arches::n::only_new").await;
    let query = SymbolQuery::parse("f7", Vec::new(), None).unwrap();
    let stale = h.service.find_symbols(repository, &query).await.unwrap();
    assert!(stale.is_empty(), "{stale:?}");
    h.store.close().await;
}
