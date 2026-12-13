//! The code map: keeps what a repository's code defines and how it refers to itself.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{
    CodeFamily, CodeIndex, CodeIndexId, CodeLanguage, CodeMapError, CodePackage, CodeWorkspace,
    Dependency, DepsQuery, EdgeId, EdgeTarget, EdgeToResolve, FoundSymbol, Id, IndexCounts,
    IndexStamp, IndexState, IndexedFile, NewCodeIndex, ParsedFile, PythonRoots, Repository,
    Resolver, Runner, SymbolQuery, SymbolRef, TextError, Timestamp, Version, crate_ident,
    python_roots,
};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use tokio::task;
use tokio_util::sync::CancellationToken;

use crate::auth::hex;
use crate::repositories::CheckoutRepository;
use crate::{AppError, ChangeFeed, ChangeOp, ChangeSignal, Clock, Entity, FieldProblem};

/// Version of what the Rust extraction makes of a file; bump it with every change to it.
pub const RUST_EXTRACTOR_VERSION: u32 = 3;
/// Version of what the TypeScript and JavaScript extraction makes of a file; bump it likewise.
pub const SCRIPT_EXTRACTOR_VERSION: u32 = 3;
/// Version of what the C# extraction makes of a file; bump it likewise.
pub const CSHARP_EXTRACTOR_VERSION: u32 = 4;
/// Version of what the Python extraction makes of a file; bump it likewise.
pub const PYTHON_EXTRACTOR_VERSION: u32 = 4;

/// Version of the rules that pick the files of a checkout; bump it with every change to them.
pub const SCAN_RULES_VERSION: u32 = 1;

/// The versions of the extraction, mixed into the hash of every file stored under them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractorVersions {
    pub rust: u32,
    pub script: u32,
    pub csharp: u32,
    pub python: u32,
    /// Which files are taken in; not part of a file's hash, but of what an index stands on.
    pub scan: u32,
}

impl ExtractorVersions {
    /// The versions as one text, kept with an index to tell when one of them changed.
    #[must_use]
    pub fn key(&self) -> String {
        let Self {
            rust,
            script,
            csharp,
            python,
            scan,
        } = self;
        format!("rust={rust};script={script};csharp={csharp};python={python};scan={scan}")
    }
}

impl Default for ExtractorVersions {
    fn default() -> Self {
        Self {
            rust: RUST_EXTRACTOR_VERSION,
            script: SCRIPT_EXTRACTOR_VERSION,
            csharp: CSHARP_EXTRACTOR_VERSION,
            python: PYTHON_EXTRACTOR_VERSION,
            scan: SCAN_RULES_VERSION,
        }
    }
}

/// What a file's hash is mixed with besides its content, per language family, as digests.
struct HashKeys {
    rust: [u8; 32],
    script: [u8; 32],
    csharp: [u8; 32],
    python: [u8; 32],
}

impl HashKeys {
    /// Hashes the whole layout once for all files, so it runs on a blocking thread.
    fn new(versions: ExtractorVersions, layout: &Layout) -> Self {
        let digest = |text: String| -> [u8; 32] { Sha256::digest(text.as_bytes()).into() };
        Self {
            rust: digest(format!(
                "{}\n{}\n{}",
                versions.rust,
                package_key(&layout.packages),
                rename_key(&layout.workspace, &layout.packages)
            )),
            script: digest(format!(
                "{}\n{}",
                versions.script,
                npm_key(&layout.workspace)
            )),
            csharp: digest(versions.csharp.to_string()),
            python: digest(format!(
                "{}\n{}",
                versions.python,
                package_key(&layout.python_roots)
            )),
        }
    }
}

/// How the files of a checkout are grouped into packages, which decides what a path is called.
#[derive(Debug, Default)]
struct Layout {
    /// Cargo packages, for Rust files.
    packages: Vec<CodePackage>,
    /// Top-level Python packages, for Python files.
    python_roots: PythonRoots,
    /// Renamed Cargo dependencies and npm workspace packages.
    workspace: CodeWorkspace,
}

/// How often the checkouts are looked at for a moved `HEAD` or git index.
pub const CHECK_EVERY: Duration = Duration::from_secs(30);
/// Files read, parsed and stored in one step.
const CHUNK: usize = 200;
/// Files dropped in one write when an index moves to another folder.
pub const FORGET_BATCH: u32 = 100;
/// References matched and written in one step.
const RESOLVE_PAGE: u32 = 5000;
/// Changes read from the change feed in one step.
const FEED_PAGE: u32 = 500;

/// A file the source offers for indexing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// Relative to the root with forward slashes.
    pub path: String,
    pub language: CodeLanguage,
    pub size: u64,
}

/// What a walk of a checkout found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceScan {
    pub files: Vec<SourceFile>,
    pub packages: Vec<CodePackage>,
    /// What the Cargo and npm manifests say about names the code uses.
    pub workspace: CodeWorkspace,
    /// Files of a known language left out: too big, generated or beyond the file limit.
    pub skipped: u64,
}

/// Where a checkout's history stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadState {
    pub commit: Option<String>,
    /// Differs whenever `HEAD` or the git index moved.
    pub fingerprint: String,
}

#[derive(Debug, thiserror::Error)]
#[error("{what}: {message}")]
pub struct SourceError {
    pub what: String,
    pub message: String,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ParseError(pub String);

/// The files of a checkout; its calls block and run on a blocking thread.
pub trait CodeSource: Send + Sync {
    /// The files to index, the packages among them and how many were left out.
    fn scan(&self, root: &Path) -> Result<SourceScan, SourceError>;
    /// The content of a file, none when it is gone.
    fn read(&self, root: &Path, path: &str) -> Result<Option<Vec<u8>>, SourceError>;
    fn head(&self, root: &Path) -> Result<HeadState, SourceError>;
}

/// A file handed to a parser.
#[derive(Debug, Clone, Copy)]
pub struct ParseInput<'a> {
    pub path: &'a str,
    pub language: CodeLanguage,
    pub source: &'a [u8],
    pub packages: &'a [CodePackage],
    /// The top-level Python packages of the checkout, with the folders they lie in.
    pub python_roots: &'a PythonRoots,
    /// Renamed Cargo dependencies and npm workspace packages of the checkout.
    pub workspace: &'a CodeWorkspace,
}

/// Reads definitions and references out of a file; blocks, so it runs on a blocking thread.
pub trait CodeParser: Send + Sync {
    fn parse(&self, input: &ParseInput<'_>) -> Result<ParsedFile, ParseError>;
}

/// A file as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    pub path: String,
    pub hash: String,
}

#[async_trait]
pub trait CodeIndexRepository: Send + Sync {
    async fn find(&self, repository: Id<Repository>) -> Result<Option<CodeIndex>, AppError>;
    /// The index of the repository, created from `new` when it has none.
    async fn ensure(&self, new: &NewCodeIndex) -> Result<CodeIndex, AppError>;
    /// Writes `next` when the stored version is still `expected`; false when it moved.
    async fn save(&self, next: &CodeIndex, expected: Version) -> Result<bool, AppError>;
    /// Drops up to `limit` files of the index, and with them symbols and references; how many.
    async fn forget_files(&self, index: CodeIndexId, limit: u32) -> Result<u64, AppError>;
    async fn files(&self, index: CodeIndexId) -> Result<Vec<StoredFile>, AppError>;
    /// Swaps the files at `removed` and the paths of `files` for `files`; dropped names come back.
    async fn replace_files(
        &self,
        index: CodeIndexId,
        removed: &[String],
        files: &[IndexedFile],
    ) -> Result<Vec<String>, AppError>;
    async fn symbols(&self, index: CodeIndexId) -> Result<Vec<SymbolRef>, AppError>;
    /// References without a target after `after`, oldest first.
    async fn unresolved(
        &self,
        index: CodeIndexId,
        after: Option<EdgeId>,
        limit: u32,
    ) -> Result<Vec<EdgeToResolve>, AppError>;
    /// Gives the references of `targets` their symbol; those without one are left alone.
    async fn set_targets(&self, targets: &[EdgeTarget]) -> Result<(), AppError>;
    /// Takes the by-name target from references to one of `names`, so they are matched again.
    async fn release_by_name(&self, index: CodeIndexId, names: &[String]) -> Result<u64, AppError>;
    /// Files, symbols and references the index holds; `skipped` is zero.
    async fn counts(&self, index: CodeIndexId) -> Result<IndexCounts, AppError>;
    /// Marks every index a gone daemon left indexing as failed.
    async fn interrupted(&self, now: Timestamp) -> Result<u64, AppError>;
    async fn find_symbols(
        &self,
        index: CodeIndexId,
        query: &SymbolQuery,
    ) -> Result<Vec<FoundSymbol>, AppError>;
    async fn dependencies(
        &self,
        index: CodeIndexId,
        query: &DepsQuery,
    ) -> Result<Vec<Dependency>, AppError>;
}

#[must_use]
pub fn index_missing() -> AppError {
    AppError::not_found(
        "code-index-missing",
        "the repository has not been indexed yet",
    )
}

#[must_use]
pub fn source_failed(error: &SourceError) -> AppError {
    AppError::unavailable("code-source-failed", error.to_string())
}

/// A refused query as the field problem of the input it came from.
#[must_use]
pub fn invalid_query(error: &CodeMapError) -> AppError {
    let (code, field) = match error {
        CodeMapError::Query(TextError::Empty) => ("query-empty", "query"),
        CodeMapError::Query(TextError::TooLong(_)) => ("value-too-long", "query"),
        CodeMapError::QueryControl => ("query-control", "query"),
        CodeMapError::Path(TextError::Empty) => ("path-empty", "path"),
        CodeMapError::Path(TextError::TooLong(_)) => ("value-too-long", "path"),
        CodeMapError::PathControl => ("path-control", "path"),
        CodeMapError::After(TextError::Empty) => ("path-empty", "after"),
        CodeMapError::After(TextError::TooLong(_)) => ("value-too-long", "after"),
        CodeMapError::AfterControl => ("path-control", "after"),
        CodeMapError::Limit => ("limit-invalid", "limit"),
        CodeMapError::Depth => ("depth-invalid", "depth"),
        CodeMapError::Root(_) | CodeMapError::AlreadyIndexing | CodeMapError::Invalid(_) => {
            ("code-map-invalid", "repository")
        }
    };
    AppError::invalid(code, error.to_string()).with_fields(vec![FieldProblem {
        field: field.to_owned(),
        message: error.to_string(),
    }])
}

/// What an indexing run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexReport {
    pub parsed: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub skipped: u64,
    /// Files that could not be read; an index with any is not stamped.
    pub unreadable: usize,
    /// References that found a target.
    pub resolved: usize,
    pub counts: IndexCounts,
    pub commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexOutcome {
    Indexed(IndexReport),
    /// Another run holds the repository.
    Busy,
    /// The local runner has no checkout of the repository.
    NoCheckout,
}

/// What the service is built from.
pub struct CodeMapParts {
    pub indexes: Arc<dyn CodeIndexRepository>,
    pub checkouts: Arc<dyn CheckoutRepository>,
    pub source: Arc<dyn CodeSource>,
    pub parser: Arc<dyn CodeParser>,
    pub clock: Arc<dyn Clock>,
    /// The runner whose checkouts are indexed.
    pub local: Id<Runner>,
    pub shutdown: CancellationToken,
    /// How often the checkouts are looked at for a moved `HEAD` or git index.
    pub check_every: Duration,
    pub extractors: ExtractorVersions,
}

/// Told when an index run of a repository finished and was stored.
#[async_trait]
pub trait IndexListener: Send + Sync {
    async fn indexed(&self, repository: Id<Repository>);
}

/// Indexes repositories one at a time and keeps them current.
pub struct CodeMapService {
    indexes: Arc<dyn CodeIndexRepository>,
    checkouts: Arc<dyn CheckoutRepository>,
    source: Arc<dyn CodeSource>,
    parser: Arc<dyn CodeParser>,
    clock: Arc<dyn Clock>,
    local: Id<Runner>,
    shutdown: CancellationToken,
    check_every: Duration,
    extractors: ExtractorVersions,
    pending: Mutex<BTreeSet<Id<Repository>>>,
    fingerprints: Mutex<HashMap<Id<Repository>, String>>,
    retries: Mutex<Retries>,
    /// The state of the checkout each running or failed run started from.
    started: Mutex<HashMap<Id<Repository>, String>>,
    wake: Notify,
    listener: Option<Arc<dyn IndexListener>>,
}

impl std::fmt::Debug for CodeMapService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeMapService").finish_non_exhaustive()
    }
}

impl crate::code_query::IndexRequests for CodeMapService {
    fn request(&self, repository: Id<Repository>) {
        CodeMapService::request(self, repository);
    }
}

/// Checks passed and the repositories whose last run failed, with when to try again.
#[derive(Default)]
struct Retries {
    ticks: u64,
    failed: HashMap<Id<Repository>, Failure>,
}

/// A repository whose last runs failed.
struct Failure {
    /// Failures in a row.
    attempts: u32,
    /// The check before which the repository is left alone, unless its checkout moved.
    next: u64,
    /// The state of the checkout the failed run started from.
    at: Option<String>,
}

/// Checks a failing repository waits at most before it is tried again.
const BACKOFF_MAX: u64 = 120;

/// What one indexing run has done so far.
struct Pass {
    report: IndexReport,
    /// Names of the symbols dropped and of those stored, for what a name match depends on.
    old_names: BTreeSet<String>,
    new_names: BTreeSet<String>,
    changed: bool,
    /// The state of the checkout the run started from.
    fingerprint: Option<String>,
}

/// What reading one file came to.
enum Processed {
    Unchanged,
    Changed(Box<IndexedFile>),
    /// The file vanished or could not be taken in; the index must not keep what it held.
    Dropped {
        path: String,
        skipped: bool,
    },
    /// The file exists but could not be read, which a later run may well manage.
    Unreadable {
        path: String,
    },
}

impl CodeMapService {
    #[must_use]
    pub fn new(parts: CodeMapParts) -> Self {
        Self {
            indexes: parts.indexes,
            checkouts: parts.checkouts,
            source: parts.source,
            parser: parts.parser,
            clock: parts.clock,
            local: parts.local,
            shutdown: parts.shutdown,
            check_every: parts.check_every,
            extractors: parts.extractors,
            pending: Mutex::new(BTreeSet::new()),
            fingerprints: Mutex::new(HashMap::new()),
            retries: Mutex::new(Retries::default()),
            started: Mutex::new(HashMap::new()),
            wake: Notify::new(),
            listener: None,
        }
    }

    /// The service that tells `listener` of every finished run.
    #[must_use]
    pub fn with_listener(mut self, listener: Arc<dyn IndexListener>) -> Self {
        self.listener = Some(listener);
        self
    }

    /// The index of a repository with its state and counts.
    pub async fn state(&self, repository: Id<Repository>) -> Result<Option<CodeIndex>, AppError> {
        self.indexes.find(repository).await
    }

    /// Symbols of the repository by name.
    pub async fn find_symbols(
        &self,
        repository: Id<Repository>,
        query: &SymbolQuery,
    ) -> Result<Vec<FoundSymbol>, AppError> {
        let index = self.state(repository).await?.ok_or_else(index_missing)?;
        self.indexes.find_symbols(index.id(), query).await
    }

    /// What refers to a symbol of the repository, or what it refers to.
    pub async fn dependencies(
        &self,
        repository: Id<Repository>,
        query: &DepsQuery,
    ) -> Result<Vec<Dependency>, AppError> {
        let index = self.state(repository).await?.ok_or_else(index_missing)?;
        self.indexes.dependencies(index.id(), query).await
    }

    /// Asks the worker to index a repository; returns at once.
    pub fn request(&self, repository: Id<Repository>) {
        self.pending.lock().insert(repository);
        self.wake.notify_one();
    }

    /// The root of the repository's main checkout on the local runner.
    async fn root_of(&self, repository: Id<Repository>) -> Result<Option<String>, AppError> {
        Ok(self
            .local_roots()
            .await?
            .into_iter()
            .find(|(own, _)| *own == repository)
            .map(|(_, root)| root))
    }

    async fn local_roots(&self) -> Result<Vec<(Id<Repository>, String)>, AppError> {
        let summaries = self.checkouts.list().await?;
        Ok(summaries
            .into_iter()
            .flat_map(|summary| summary.checkouts)
            .filter(|checkout| checkout.runner() == self.local)
            .map(|checkout| (checkout.repository(), checkout.path().as_str().to_owned()))
            .collect())
    }

    /// Indexes one repository now; a repository another run holds is left to that run.
    pub async fn index(&self, repository: Id<Repository>) -> Result<IndexOutcome, AppError> {
        let Some(root) = self.root_of(repository).await? else {
            return Ok(IndexOutcome::NoCheckout);
        };
        let now = self.clock.now();
        let new = CodeIndex::initial(repository, &root, now)
            .map_err(|error| AppError::invalid("code-root-invalid", error.to_string()))?;
        let stored = self.indexes.ensure(&new).await?;
        let Ok(claimed) = stored.claimed(&root, now) else {
            return Ok(IndexOutcome::Busy);
        };
        if !self.indexes.save(&claimed, stored.version()).await? {
            return Ok(IndexOutcome::Busy);
        }
        let elsewhere = stored.is_elsewhere(&root);
        let complete = stored.state() == IndexState::Idle && !elsewhere;
        let outcome = self
            .run(&claimed, &root, repository, complete, elsewhere)
            .await;
        let error = match outcome {
            Ok((report, fingerprint)) => {
                // a file that could not be read may work next time, so then nothing is stamped
                let stamp = fingerprint
                    .as_deref()
                    .filter(|_| report.unreadable == 0)
                    .and_then(|state| IndexStamp::new(state, &self.extractors.key()));
                let finished = claimed.finished(
                    report.commit.as_deref(),
                    report.counts,
                    stamp,
                    self.clock.now(),
                );
                match self.settle(&finished, claimed.version()).await {
                    Ok(()) => {
                        self.succeeded(repository, fingerprint);
                        if let Some(listener) = &self.listener {
                            listener.indexed(repository).await;
                        }
                        tracing::info!(
                            %repository,
                            parsed = report.parsed,
                            unchanged = report.unchanged,
                            removed = report.removed,
                            skipped = report.skipped,
                            unreadable = report.unreadable,
                            files = report.counts.files,
                            symbols = report.counts.symbols,
                            edges = report.counts.edges,
                            "code map updated"
                        );
                        return Ok(IndexOutcome::Indexed(report));
                    }
                    Err(error) => error,
                }
            }
            Err(error) => error,
        };
        self.failed(&claimed, repository, &error).await;
        Err(error)
    }

    /// Every way out of a claimed run ends here or in `finished`, so no index stays indexing.
    async fn failed(&self, claimed: &CodeIndex, repository: Id<Repository>, error: &AppError) {
        let counts = self
            .indexes
            .counts(claimed.id())
            .await
            .unwrap_or_else(|_| claimed.counts());
        let failed = claimed.failed(&error.to_string(), counts, self.clock.now());
        if let Err(second) = self.settle(&failed, claimed.version()).await {
            tracing::warn!(%second, "cannot record the failed indexing");
        }
        // forgetting the state it was seen at makes the next check try again, after a pause
        self.fingerprints.lock().remove(&repository);
        let mut retries = self.retries.lock();
        let attempts = retries
            .failed
            .get(&repository)
            .map_or(0, |failure| failure.attempts);
        let pause = (2_u64 << attempts.min(6)).min(BACKOFF_MAX);
        let next = retries.ticks + pause;
        let at = self.started.lock().get(&repository).cloned();
        retries.failed.insert(
            repository,
            Failure {
                attempts: attempts + 1,
                next,
                at,
            },
        );
    }

    fn succeeded(&self, repository: Id<Repository>, fingerprint: Option<String>) {
        self.retries.lock().failed.remove(&repository);
        if let Some(fingerprint) = fingerprint {
            self.fingerprints.lock().insert(repository, fingerprint);
        }
    }

    async fn settle(&self, next: &CodeIndex, expected: Version) -> Result<(), AppError> {
        if self.indexes.save(next, expected).await? {
            Ok(())
        } else {
            Err(AppError::conflict(
                "code-index-moved",
                "the index was changed while it was being built",
            ))
        }
    }

    async fn run(
        &self,
        index: &CodeIndex,
        root: &str,
        repository: Id<Repository>,
        complete: bool,
        elsewhere: bool,
    ) -> Result<(IndexReport, Option<String>), AppError> {
        if elsewhere {
            self.forget_files(index.id()).await?;
        }
        let root_path = PathBuf::from(root);
        let head = self.read_head(&root_path, repository).await?;
        let folder = root_path.clone();
        let source = Arc::clone(&self.source);
        let scan = task::spawn_blocking(move || source.scan(&folder))
            .await
            .map_err(AppError::internal)?
            .map_err(|error| source_failed(&error))?;
        let known: HashMap<String, String> = self
            .indexes
            .files(index.id())
            .await?
            .into_iter()
            .map(|file| (file.path, file.hash))
            .collect();
        let present: HashSet<&str> = scan.files.iter().map(|file| file.path.as_str()).collect();
        let mut vanished: Vec<String> = known
            .keys()
            .filter(|path| !present.contains(path.as_str()))
            .cloned()
            .collect();
        vanished.sort_unstable();
        let mut pass = Pass {
            fingerprint: head.as_ref().map(|head| head.fingerprint.clone()),
            report: IndexReport {
                skipped: scan.skipped,
                commit: head.and_then(|head| head.commit),
                ..IndexReport::default()
            },
            old_names: BTreeSet::new(),
            new_names: BTreeSet::new(),
            changed: !vanished.is_empty(),
        };
        if !vanished.is_empty() {
            pass.report.removed = vanished.len();
            // one write at a time stays short, so a branch switch does not hold the writer
            for part in vanished.chunks(CHUNK) {
                let dropped = self.indexes.replace_files(index.id(), part, &[]).await?;
                pass.old_names.extend(dropped);
            }
        }
        let extractors = self.extractors;
        let (files, packages, workspace) = (scan.files, scan.packages, scan.workspace);
        // the layout and its keys are read over every file and manifest, so not on the runtime
        let (files, layout, keys) = task::spawn_blocking(move || {
            let python_roots = python_roots(
                files
                    .iter()
                    .filter(|file| file.language == CodeLanguage::Python)
                    .map(|file| file.path.as_str()),
            );
            let layout = Layout {
                packages,
                python_roots,
                workspace,
            };
            let keys = HashKeys::new(extractors, &layout);
            (files, layout, keys)
        })
        .await
        .map_err(AppError::internal)?;
        let (layout, keys) = (Arc::new(layout), Arc::new(keys));
        let known = Arc::new(known);
        for chunk in files.chunks(CHUNK) {
            if self.shutdown.is_cancelled() {
                return Err(stopped());
            }
            let processed = self
                .process(&root_path, chunk.to_vec(), &layout, &keys, &known)
                .await?;
            self.take_in(index.id(), processed, &known, &mut pass)
                .await?;
        }
        if pass.changed || !complete {
            let touched: Vec<String> = pass
                .old_names
                .symmetric_difference(&pass.new_names)
                .cloned()
                .collect();
            pass.report.resolved = self.resolve(index.id(), &touched).await?;
        }
        pass.report.counts = IndexCounts {
            skipped: pass.report.skipped,
            ..self.indexes.counts(index.id()).await?
        };
        Ok((pass.report, pass.fingerprint))
    }

    /// Empties the index a batch at a time; a stop in between leaves it claimed, never complete.
    async fn forget_files(&self, index: CodeIndexId) -> Result<(), AppError> {
        loop {
            if self.shutdown.is_cancelled() {
                return Err(stopped());
            }
            if self.indexes.forget_files(index, FORGET_BATCH).await? < u64::from(FORGET_BATCH) {
                return Ok(());
            }
        }
    }

    /// The state of the checkout.
    async fn read_head(
        &self,
        root: &Path,
        repository: Id<Repository>,
    ) -> Result<Option<HeadState>, AppError> {
        let (source, folder) = (Arc::clone(&self.source), root.to_path_buf());
        let head = task::spawn_blocking(move || source.head(&folder))
            .await
            .map_err(AppError::internal)?;
        self.started.lock().remove(&repository);
        match head {
            Ok(head) => {
                self.started
                    .lock()
                    .insert(repository, head.fingerprint.clone());
                Ok(Some(head))
            }
            Err(error) => {
                tracing::debug!(%repository, %error, "cannot read the state of the checkout");
                Ok(None)
            }
        }
    }

    /// Stores what one chunk of files came to and counts it in the pass.
    async fn take_in(
        &self,
        index: CodeIndexId,
        processed: Vec<Processed>,
        known: &HashMap<String, String>,
        pass: &mut Pass,
    ) -> Result<(), AppError> {
        let mut files = Vec::new();
        let mut dropped = Vec::new();
        for item in processed {
            let (path, skipped, unreadable) = match item {
                Processed::Unchanged => {
                    pass.report.unchanged += 1;
                    continue;
                }
                Processed::Changed(file) => {
                    files.push(*file);
                    continue;
                }
                Processed::Dropped { path, skipped } => (path, skipped, false),
                Processed::Unreadable { path } => (path, true, true),
            };
            pass.report.skipped += u64::from(skipped);
            pass.report.unreadable += usize::from(unreadable);
            if known.contains_key(&path) {
                dropped.push(path);
            }
        }
        if files.is_empty() && dropped.is_empty() {
            return Ok(());
        }
        pass.changed = true;
        pass.report.parsed += files.len();
        pass.report.removed += dropped.len();
        for file in &files {
            pass.new_names
                .extend(file.parsed.symbols.iter().map(|symbol| symbol.name.clone()));
        }
        let replaced = self.indexes.replace_files(index, &dropped, &files).await?;
        pass.old_names.extend(replaced);
        Ok(())
    }

    /// Reads, hashes and parses one chunk of files off the async runtime.
    async fn process(
        &self,
        root: &Path,
        files: Vec<SourceFile>,
        layout: &Arc<Layout>,
        keys: &Arc<HashKeys>,
        known: &Arc<HashMap<String, String>>,
    ) -> Result<Vec<Processed>, AppError> {
        let (source, parser) = (Arc::clone(&self.source), Arc::clone(&self.parser));
        let (root, layout, known) = (root.to_path_buf(), Arc::clone(layout), Arc::clone(known));
        let (keys, shutdown) = (Arc::clone(keys), self.shutdown.clone());
        let processed = task::spawn_blocking(move || {
            let mut processed = Vec::with_capacity(files.len());
            for file in files {
                // a stop is seen between files, not only between chunks
                if shutdown.is_cancelled() {
                    return None;
                }
                processed.push(read_and_parse(
                    source.as_ref(),
                    parser.as_ref(),
                    &root,
                    &layout,
                    &keys,
                    &known,
                    file,
                ));
            }
            Some(processed)
        })
        .await
        .map_err(AppError::internal)?;
        processed.ok_or_else(stopped)
    }

    /// Matches every reference still without a target; how many found one.
    async fn resolve(&self, index: CodeIndexId, touched: &[String]) -> Result<usize, AppError> {
        if !touched.is_empty() {
            self.indexes.release_by_name(index, touched).await?;
        }
        let symbols = self.indexes.symbols(index).await?;
        let indexes = Arc::clone(&self.indexes);
        let runtime = tokio::runtime::Handle::current();
        // the matching is CPU work over every symbol, so it runs off the async runtime
        task::spawn_blocking(move || {
            let matcher = Resolver::new(&symbols);
            let mut after = None;
            let mut linked = 0;
            loop {
                let page = runtime.block_on(indexes.unresolved(index, after, RESOLVE_PAGE))?;
                let Some(last) = page.last() else {
                    break;
                };
                after = Some(last.id);
                let found: Vec<EdgeTarget> = matcher
                    .resolve_all(&page)
                    .into_iter()
                    .filter(|target| target.target.is_some())
                    .collect();
                linked += found.len();
                if !found.is_empty() {
                    runtime.block_on(indexes.set_targets(&found))?;
                }
                if page.len() < RESOLVE_PAGE as usize {
                    break;
                }
            }
            Ok(linked)
        })
        .await
        .map_err(AppError::internal)?
    }

    /// Queues the repositories whose checkout moved since they were last indexed; the ones queued.
    pub async fn queue_moved(&self) -> Vec<Id<Repository>> {
        let roots = match self.local_roots().await {
            Ok(roots) => roots,
            Err(error) => {
                tracing::warn!(%error, "cannot list the checkouts");
                return Vec::new();
            }
        };
        let mut queued = Vec::new();
        let ticks = {
            let mut retries = self.retries.lock();
            retries.ticks += 1;
            retries.ticks
        };
        for (repository, root) in roots {
            let source = Arc::clone(&self.source);
            let state = task::spawn_blocking(move || source.head(Path::new(&root))).await;
            let Ok(Ok(head)) = state else {
                continue;
            };
            // a failing repository rests, unless its checkout moved since the failed run
            let waiting = self
                .retries
                .lock()
                .failed
                .get(&repository)
                .is_some_and(|failure| {
                    ticks < failure.next
                        && failure
                            .at
                            .as_deref()
                            .is_none_or(|at| at == head.fingerprint.as_str())
                });
            if waiting {
                continue;
            }
            let seen = self.fingerprints.lock().get(&repository).cloned();
            if seen.as_deref() != Some(head.fingerprint.as_str()) {
                self.request(repository);
                queued.push(repository);
            }
        }
        queued
    }

    /// Queues every checkout except those whose last run ended well on the state they are in now.
    async fn request_all(&self) {
        match self.local_roots().await {
            Ok(roots) => {
                for (repository, root) in roots {
                    if !self.untouched(repository, &root).await {
                        self.request(repository);
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "cannot list the checkouts"),
        }
    }

    /// Whether the stored index stands on the checkout as it is now; keeps the state when so.
    async fn untouched(&self, repository: Id<Repository>, root: &str) -> bool {
        let stored = match self.indexes.find(repository).await {
            Ok(Some(stored)) => stored,
            Ok(None) => return false,
            Err(error) => {
                tracing::debug!(%repository, %error, "cannot read the stored index");
                return false;
            }
        };
        let (source, folder) = (Arc::clone(&self.source), PathBuf::from(root));
        let head = match task::spawn_blocking(move || source.head(&folder)).await {
            Ok(Ok(head)) => head,
            Ok(Err(error)) => {
                tracing::debug!(%repository, %error, "cannot read the state of the checkout");
                return false;
            }
            Err(error) => {
                tracing::debug!(%repository, %error, "the check of the checkout did not finish");
                return false;
            }
        };
        let Some(stamp) = IndexStamp::new(&head.fingerprint, &self.extractors.key()) else {
            return false;
        };
        if !stored.is_unchanged(root, &stamp) {
            return false;
        }
        self.fingerprints
            .lock()
            .insert(repository, head.fingerprint);
        true
    }

    /// Queues repositories that were added since `cursor`; the feed position after them.
    async fn request_added(&self, feed: &dyn ChangeFeed, mut cursor: i64) -> i64 {
        loop {
            let changes = match feed.changes_since(cursor, FEED_PAGE).await {
                Ok(changes) => changes,
                Err(error) => {
                    tracing::warn!(%error, "cannot read the change feed");
                    return cursor;
                }
            };
            for change in &changes {
                cursor = cursor.max(change.seq);
                if change.entity == Entity::Repository && change.op == ChangeOp::Insert {
                    self.request(Id::from_uuid(change.entity_id));
                }
            }
            if changes.len() < FEED_PAGE as usize {
                return cursor;
            }
        }
    }

    /// Indexes what was asked, one repository after the other, until nothing is left.
    async fn drain(&self) {
        while !self.shutdown.is_cancelled() {
            let Some(next) = self.pending.lock().pop_first() else {
                return;
            };
            match self.index(next).await {
                Ok(IndexOutcome::Indexed(_)) => {}
                Ok(IndexOutcome::Busy) => {
                    tracing::debug!(repository = %next, "the repository is being indexed");
                }
                Ok(IndexOutcome::NoCheckout) => {
                    tracing::debug!(repository = %next, "no checkout on this runner to index");
                }
                Err(error) => {
                    tracing::warn!(repository = %next, %error, "cannot index the repository");
                }
            }
        }
    }

    /// Runs until shutdown: indexes at start, for new and moved checkouts and on request.
    pub async fn run_worker(&self, feed: &dyn ChangeFeed, signal: &ChangeSignal) {
        match self.indexes.interrupted(self.clock.now()).await {
            Ok(0) => {}
            Ok(count) => tracing::warn!(count, "indexing left over from the last run was dropped"),
            Err(error) => tracing::warn!(%error, "cannot reset interrupted indexing"),
        }
        let mut cursor = feed.head().await.unwrap_or_default();
        let mut changes = signal.subscribe();
        changes.mark_unchanged();
        self.request_all().await;
        let mut ticker = tokio::time::interval(self.check_every);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            self.drain().await;
            tokio::select! {
                () = self.shutdown.cancelled() => return,
                () = self.wake.notified() => {}
                moved = changes.changed() => {
                    if moved.is_err() {
                        return;
                    }
                    cursor = self.request_added(feed, cursor).await;
                }
                _ = ticker.tick() => {
                    self.queue_moved().await;
                }
            }
        }
    }
}

fn stopped() -> AppError {
    AppError::unavailable(
        "code-index-stopped",
        "the daemon stopped before the indexing finished",
    )
}

/// The packages as one text, so a change of any of them shows in the hash of their files.
fn package_key(packages: &[CodePackage]) -> String {
    let mut entries: Vec<String> = packages
        .iter()
        .map(|package| format!("{}={}", package.dir, package.name))
        .collect();
    entries.sort_unstable();
    entries.join("\n")
}

/// The Cargo dependencies renamed to a crate of the repository as text, in a fixed order.
fn rename_key(workspace: &CodeWorkspace, packages: &[CodePackage]) -> String {
    let local: HashSet<String> = packages
        .iter()
        .map(|package| crate_ident(&package.name))
        .collect();
    workspace
        .renames()
        .iter()
        .filter(|rename| local.contains(&rename.package))
        .map(|rename| format!("{}:{}={}", rename.dir, rename.alias, rename.package))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The npm workspace packages as text, in a fixed order.
fn npm_key(workspace: &CodeWorkspace) -> String {
    workspace
        .npm_packages()
        .iter()
        .map(|package| {
            let subpaths: Vec<String> = package
                .subpaths
                .iter()
                .map(|(key, module)| format!("{key}={module}"))
                .collect();
            format!("{}={}|{}", package.name, package.entry, subpaths.join(","))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a file is stored under: its content, the extraction version, for some the packages too.
fn content_hash(language: CodeLanguage, bytes: &[u8], keys: &HashKeys) -> String {
    let key = match language.family() {
        CodeFamily::Rust => &keys.rust,
        CodeFamily::Script => &keys.script,
        CodeFamily::CSharp => &keys.csharp,
        CodeFamily::Python => &keys.python,
    };
    let mut digest = Sha256::new();
    digest.update(bytes);
    digest.update(b"\0");
    digest.update(key);
    hex(&digest.finalize())
}

/// One file: hashed, and parsed when its hash is new.
fn read_and_parse(
    source: &dyn CodeSource,
    parser: &dyn CodeParser,
    root: &Path,
    layout: &Layout,
    keys: &HashKeys,
    known: &HashMap<String, String>,
    file: SourceFile,
) -> Processed {
    let bytes = match source.read(root, &file.path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Processed::Dropped {
                path: file.path,
                skipped: false,
            };
        }
        Err(error) => {
            tracing::debug!(path = %file.path, %error, "cannot read the file");
            return Processed::Unreadable { path: file.path };
        }
    };
    let hash = content_hash(file.language, &bytes, keys);
    if known.get(&file.path) == Some(&hash) {
        return Processed::Unchanged;
    }
    let input = ParseInput {
        path: &file.path,
        language: file.language,
        source: &bytes,
        packages: &layout.packages,
        python_roots: &layout.python_roots,
        workspace: &layout.workspace,
    };
    let indexed = parser
        .parse(&input)
        .map_err(|error| error.to_string())
        .and_then(|parsed| {
            let indexed = IndexedFile {
                path: file.path.clone(),
                language: file.language,
                hash,
                size: bytes.len() as u64,
                parsed,
            };
            indexed
                .validate()
                .map(|()| indexed)
                .map_err(|error| error.to_string())
        });
    match indexed {
        Ok(indexed) => Processed::Changed(Box::new(indexed)),
        Err(error) => {
            tracing::debug!(path = %file.path, %error, "cannot take the file in");
            Processed::Dropped {
                path: file.path,
                skipped: true,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorKind;

    #[test]
    fn refused_queries_name_their_field() {
        let error = invalid_query(&CodeMapError::Query(TextError::Empty));
        assert_eq!(error.code(), "query-empty");
        assert_eq!(error.kind(), ErrorKind::Invalid);
        assert_eq!(error.fields()[0].field, "query");
        assert_eq!(
            invalid_query(&CodeMapError::Query(TextError::TooLong(200))).code(),
            "value-too-long"
        );
        let control = invalid_query(&CodeMapError::QueryControl);
        assert_eq!(control.code(), "query-control");
        assert_eq!(control.kind(), ErrorKind::Invalid);
        assert_eq!(control.fields()[0].field, "query");
        let path = invalid_query(&CodeMapError::PathControl);
        assert_eq!(
            (path.code(), path.fields()[0].field.as_str()),
            ("path-control", "path")
        );
        let after = invalid_query(&CodeMapError::AfterControl);
        assert_eq!(
            (after.code(), after.fields()[0].field.as_str()),
            ("path-control", "after")
        );
        let limit = invalid_query(&CodeMapError::Limit);
        assert_eq!(
            (limit.code(), limit.fields()[0].field.as_str()),
            ("limit-invalid", "limit")
        );
        let depth = invalid_query(&CodeMapError::Depth);
        assert_eq!(
            (depth.code(), depth.fields()[0].field.as_str()),
            ("depth-invalid", "depth")
        );
        assert_eq!(
            invalid_query(&CodeMapError::AlreadyIndexing).code(),
            "code-map-invalid"
        );
        assert_eq!(index_missing().kind(), ErrorKind::NotFound);
    }

    struct Fixed(Vec<u8>);

    impl CodeSource for Fixed {
        fn scan(&self, _: &Path) -> Result<SourceScan, SourceError> {
            Ok(SourceScan::default())
        }

        fn read(&self, _: &Path, path: &str) -> Result<Option<Vec<u8>>, SourceError> {
            match path {
                "gone.rs" => Ok(None),
                "denied.rs" => Err(SourceError {
                    what: path.to_owned(),
                    message: "denied".to_owned(),
                }),
                _ => Ok(Some(self.0.clone())),
            }
        }

        fn head(&self, _: &Path) -> Result<HeadState, SourceError> {
            Ok(HeadState {
                commit: None,
                fingerprint: String::new(),
            })
        }
    }

    struct Empty;

    impl CodeParser for Empty {
        fn parse(&self, input: &ParseInput<'_>) -> Result<ParsedFile, ParseError> {
            if input.source.starts_with(b"fail") {
                return Err(ParseError("broken".to_owned()));
            }
            Ok(ParsedFile::default())
        }
    }

    fn file(path: &str) -> SourceFile {
        SourceFile {
            path: path.to_owned(),
            language: CodeLanguage::Rust,
            size: 1,
        }
    }

    fn read(content: &[u8], known: &HashMap<String, String>, path: &str) -> Processed {
        read_and_parse(
            &Fixed(content.to_vec()),
            &Empty,
            Path::new("/root"),
            &Layout::default(),
            &keys(ExtractorVersions::default(), &[]),
            known,
            file(path),
        )
    }

    #[test]
    fn a_file_with_a_known_hash_is_not_parsed_again() {
        let hash = content_hash(
            CodeLanguage::Rust,
            b"fn a() {}",
            &keys(ExtractorVersions::default(), &[]),
        );
        let known = HashMap::from([("a.rs".to_owned(), hash)]);
        assert!(matches!(
            read(b"fn a() {}", &known, "a.rs"),
            Processed::Unchanged
        ));
        assert!(matches!(
            read(b"fn b() {}", &known, "a.rs"),
            Processed::Changed(_)
        ));
        assert!(matches!(
            read(b"fn a() {}", &HashMap::new(), "a.rs"),
            Processed::Changed(_)
        ));
    }

    #[test]
    fn vanished_unreadable_and_unparsable_files_are_dropped() {
        let known = HashMap::new();
        assert!(matches!(
            read(b"x", &known, "gone.rs"),
            Processed::Dropped { skipped: false, .. }
        ));
        assert!(matches!(
            read(b"x", &known, "denied.rs"),
            Processed::Unreadable { .. }
        ));
        assert!(matches!(
            read(b"fail", &known, "a.rs"),
            Processed::Dropped { skipped: true, .. }
        ));
    }

    fn keys(versions: ExtractorVersions, packages: &[CodePackage]) -> HashKeys {
        let layout = Layout {
            packages: packages.to_vec(),
            ..Layout::default()
        };
        HashKeys::new(versions, &layout)
    }

    fn python_keys(versions: ExtractorVersions, python_roots: &[CodePackage]) -> HashKeys {
        let layout = Layout {
            python_roots: PythonRoots::new(python_roots.to_vec()),
            ..Layout::default()
        };
        HashKeys::new(versions, &layout)
    }

    #[test]
    fn every_extractor_version_shows_in_the_key_kept_with_an_index() {
        let base = ExtractorVersions::default();
        let bumped = [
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
        ];
        for versions in bumped {
            assert_ne!(versions.key(), base.key());
        }
        assert_eq!(base.key(), ExtractorVersions::default().key());
    }

    #[test]
    fn bumping_an_extractor_version_changes_the_hash_of_its_language_family_only() {
        let bytes = b"fn a() {}";
        let base = ExtractorVersions::default();
        let hash = |language| move |versions| content_hash(language, bytes, &keys(versions, &[]));
        let bumped = |family: CodeFamily| {
            let mut versions = base;
            match family {
                CodeFamily::Rust => versions.rust += 1,
                CodeFamily::Script => versions.script += 1,
                CodeFamily::CSharp => versions.csharp += 1,
                CodeFamily::Python => versions.python += 1,
            }
            versions
        };
        let languages = [
            CodeLanguage::Rust,
            CodeLanguage::Tsx,
            CodeLanguage::CSharp,
            CodeLanguage::Python,
        ];
        for language in languages {
            for family in [
                CodeFamily::Rust,
                CodeFamily::Script,
                CodeFamily::CSharp,
                CodeFamily::Python,
            ] {
                let of = hash(language);
                if family == language.family() {
                    assert_ne!(
                        of(base),
                        of(bumped(family)),
                        "{language:?} after {family:?}"
                    );
                } else {
                    assert_eq!(
                        of(base),
                        of(bumped(family)),
                        "{language:?} after {family:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn only_the_hash_of_rust_files_depends_on_the_packages_and_of_python_files_on_their_roots() {
        let bytes = b"fn a() {}";
        let versions = ExtractorVersions::default();
        let one_package = [CodePackage {
            dir: String::new(),
            name: "x".to_owned(),
        }];
        let rust = |packages: &[CodePackage]| {
            content_hash(CodeLanguage::Rust, bytes, &keys(versions, packages))
        };
        let script = |packages: &[CodePackage]| {
            content_hash(CodeLanguage::Tsx, bytes, &keys(versions, packages))
        };
        assert_ne!(rust(&[]), rust(&one_package));
        assert_eq!(script(&[]), script(&one_package));
        let python = |roots: &[CodePackage]| {
            content_hash(CodeLanguage::Python, bytes, &python_keys(versions, roots))
        };
        let csharp = |roots: &[CodePackage]| {
            content_hash(CodeLanguage::CSharp, bytes, &python_keys(versions, roots))
        };
        assert_ne!(python(&[]), python(&one_package));
        assert_eq!(csharp(&[]), csharp(&one_package));
        assert_eq!(
            content_hash(CodeLanguage::Python, bytes, &keys(versions, &one_package)),
            python(&[])
        );
        let package = |dir: &str, name: &str| CodePackage {
            dir: dir.to_owned(),
            name: name.to_owned(),
        };
        let one = [package("a", "x"), package("b", "y")];
        let swapped = [package("b", "y"), package("a", "x")];
        assert_eq!(package_key(&one), package_key(&swapped));
        assert_ne!(package_key(&one), package_key(&one[..1]));
    }

    #[test]
    fn the_hash_follows_renamed_dependencies_for_rust_and_workspace_packages_for_scripts() {
        use nullradix_domain::{CodeRename, NpmPackage};

        let bytes = b"fn a() {}";
        let renamed = |package: &str| {
            CodeWorkspace::new(
                vec![CodeRename {
                    dir: "crates/a".to_owned(),
                    alias: "x".to_owned(),
                    package: package.to_owned(),
                }],
                Vec::new(),
            )
        };
        let sdk = |entry: &str, subpath: &str| {
            CodeWorkspace::new(
                Vec::new(),
                vec![NpmPackage {
                    name: "@x/sdk".to_owned(),
                    entry: entry.to_owned(),
                    subpaths: vec![("parts".to_owned(), subpath.to_owned())],
                }],
            )
        };
        let hash = |language, workspace: CodeWorkspace| {
            let package = |name: &str| CodePackage {
                dir: format!("crates/{name}"),
                name: name.to_owned(),
            };
            let layout = Layout {
                packages: vec![package("b"), package("c")],
                workspace,
                ..Layout::default()
            };
            let keys = HashKeys::new(ExtractorVersions::default(), &layout);
            content_hash(language, bytes, &keys)
        };
        let none = CodeWorkspace::default;
        assert_eq!(
            hash(CodeLanguage::Rust, none()),
            hash(CodeLanguage::Rust, renamed("outside")),
            "a rename to a crate outside the repository changes no extraction"
        );
        assert_ne!(
            hash(CodeLanguage::Rust, none()),
            hash(CodeLanguage::Rust, renamed("b"))
        );
        assert_ne!(
            hash(CodeLanguage::Rust, renamed("b")),
            hash(CodeLanguage::Rust, renamed("c"))
        );
        assert_ne!(
            hash(CodeLanguage::Tsx, none()),
            hash(CodeLanguage::Tsx, sdk("s", "p"))
        );
        assert_ne!(
            hash(CodeLanguage::Tsx, sdk("s", "p")),
            hash(CodeLanguage::Tsx, sdk("t", "p"))
        );
        assert_ne!(
            hash(CodeLanguage::Tsx, sdk("s", "p")),
            hash(CodeLanguage::Tsx, sdk("s", "q"))
        );
        for language in [CodeLanguage::CSharp, CodeLanguage::Python] {
            assert_eq!(
                hash(language, none()),
                hash(language, sdk("s", "p")),
                "{language:?}"
            );
            assert_eq!(
                hash(language, none()),
                hash(language, renamed("b")),
                "{language:?}"
            );
        }
        assert_eq!(
            hash(CodeLanguage::Rust, none()),
            hash(CodeLanguage::Rust, sdk("s", "p"))
        );
        assert_eq!(
            hash(CodeLanguage::Tsx, none()),
            hash(CodeLanguage::Tsx, renamed("b"))
        );
    }
}
