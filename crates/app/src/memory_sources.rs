//! Memory sources: files and folders synced into memory entries.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{
    DiscoveredSource, FolderRules, Id, MemoryChanges, MemoryDraft, MemoryEntry, MemoryScope,
    MemorySource, MemorySourceChanges, MemorySourceKind, MemoryState, Revision, SOURCE_FILES_MAX,
    SourceError, Timestamp, Validity, Version, content_hash, parse_source_file_in,
    source_error_text, source_path, source_path_key,
};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::memory::{
    MemoryActor, MemoryRepository, MemoryService, ScopeInput, SourceFileState, memory_invalid,
};
use crate::memory_secrets::{details_fields, scan_blocking};
use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem, IdGenerator};

mod discovery;

pub use discovery::{
    BoardTargets, ClaudeFolder, DISCOVERY_FEED_ID, DISCOVERY_KEY, Discovery, DiscoveryEdit,
    DiscoveryEnvironment, DiscoveryFiles, DiscoveryReport, DiscoveryRepository, DiscoveryTargets,
    FoundFiles, ProjectRoots, SkippedSource, source_discovered, source_not_discovered,
};

/// Rounds a sync repeats when the person flipped the switch of its source meanwhile.
const SWITCH_ROUNDS_MAX: usize = 3;

/// Time between two syncs of every source.
pub const SYNC_INTERVAL: Duration = Duration::from_mins(10);

/// Entries made from one source by state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceCounts {
    pub active: u64,
    pub archived: u64,
}

/// The sources with what discovery says about them, and whether its saved switches are damaged.
#[derive(Debug, Clone)]
pub struct SourceOverview {
    pub states: Vec<SourceState>,
    pub discovery_damaged: bool,
}

/// A source with what discovery and its entries say about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceState {
    pub view: SourceView,
    /// Set for a source discovery found; the person switches those instead of editing them.
    pub discovered: Option<DiscoveredSource>,
    pub counts: SourceCounts,
}

/// A source with the key of its project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceView {
    pub source: MemorySource,
    pub project_key: Option<String>,
}

#[async_trait]
pub trait MemorySourceRepository: Send + Sync {
    /// Oldest first.
    async fn list(&self) -> Result<Vec<SourceView>, AppError>;
    async fn get(&self, id: Id<MemorySource>) -> Result<Option<SourceView>, AppError>;
    /// Fails with a conflict when another source has the path.
    async fn insert(&self, source: &MemorySource) -> Result<Change, AppError>;
    /// Fails with a version conflict when the stored source is not at `previous`.
    async fn update(&self, source: &MemorySource, previous: Version) -> Result<Change, AppError>;
    /// Removes the source; its entries stay and lose the link to it. `None` when there was none.
    async fn delete(
        &self,
        id: Id<MemorySource>,
        expected: Version,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;
    /// Entries made from each source that has some, by state.
    async fn counts(&self) -> Result<HashMap<Id<MemorySource>, SourceCounts>, AppError>;
    /// Keeps what a sync found without a new version; none when the source is gone.
    async fn record_sync(
        &self,
        id: Id<MemorySource>,
        outcome: &SyncRecord,
    ) -> Result<Option<Change>, AppError>;
}

/// What a sync leaves on its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncRecord {
    /// When the sync ended.
    pub at: Timestamp,
    /// Whether it went through, which sets the time of the last sync.
    pub synced: bool,
    pub error: Option<String>,
}

/// Why a source cannot be read at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceProblem {
    #[error("the path does not exist")]
    Missing,
    #[error("the path is not a file")]
    NotAFile,
    #[error("the path is not a folder")]
    NotAFolder,
    #[error("the path is a link, which is not followed")]
    Link,
    #[error("the path cannot be read: {0}")]
    Unreadable(String),
}

/// The Markdown files a walk found; paths are relative with `/` between folders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileListing {
    pub files: Vec<String>,
    /// Files above the size limit, by their paths; their entries stay as they are.
    pub skipped: Vec<String>,
    /// Entries left out because their name is not text.
    pub unnamed: u64,
    /// Folders and entries that could not be read or vanished during the walk.
    pub problems: u64,
    /// The walk stopped at a limit before it saw everything.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileText {
    Text(String),
    /// Too large or not UTF-8 text.
    Skipped,
    /// A link, a folder or nothing any more.
    Gone,
}

/// Files on disk; the real one never follows links and works off the async runtime.
#[async_trait]
pub trait SourceFiles: Send + Sync {
    /// The files of a source: `rules` walk a folder, none means `path` is the one file.
    async fn list(
        &self,
        path: &str,
        rules: Option<FolderRules>,
    ) -> Result<FileListing, SourceProblem>;
    /// The text of one file below the source; a bigger one than the file limit is skipped.
    async fn read(
        &self,
        path: &str,
        rules: Option<FolderRules>,
        relative: &str,
    ) -> Result<FileText, AppError>;
}

/// The note for files left out for a secret: how many, and the first few by path, never by text.
fn secret_files_note(paths: &[String]) -> String {
    let shown: Vec<&str> = paths
        .iter()
        .take(SECRET_FILES_LISTED)
        .map(String::as_str)
        .collect();
    let more = paths.len() - shown.len();
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!(
        "{} files skipped, they look like they hold a secret: {}{tail}.",
        paths.len(),
        shown.join(", ")
    )
}

/// Paths of files with a secret a sync names in its note.
const SECRET_FILES_LISTED: usize = 5;
/// Characters of a path a note shows at most.
const NOTE_PATH_MAX: usize = 80;

/// The note for files that are no valid entry: the first few by path, each with its reason.
fn invalid_files_note(files: &[(String, String)]) -> String {
    let shown: Vec<String> = files
        .iter()
        .take(SECRET_FILES_LISTED)
        .map(|(path, reason)| format!("{} ({reason})", note_path(path)))
        .collect();
    let more = files.len() - shown.len();
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!("Not valid entries: {}{tail}.", shown.join(", "))
}

/// A path as a note shows it: odd characters become `?`, a long one is cut.
fn note_path(path: &str) -> String {
    path.chars()
        .take(NOTE_PATH_MAX)
        .map(|letter| {
            if letter.is_alphanumeric() || letter.is_ascii_graphic() || letter == ' ' {
                letter
            } else {
                '?'
            }
        })
        .collect()
}

/// What a sync did, file by file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub added: u64,
    pub updated: u64,
    pub unchanged: u64,
    /// Entries archived because their file left the source.
    pub archived: u64,
    /// Archived entries whose file came back.
    pub restored: u64,
    /// Files too large, not text or with a title or body that fails the entry rules.
    pub skipped: u64,
    /// Files whose title or text seem to hold a secret; their entries stay as they are.
    pub skipped_secrets: u64,
    /// The walk stopped at a limit; nothing is archived then.
    pub truncated: bool,
}

/// A sync with the source as it is afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOutcome {
    pub report: SyncReport,
    pub source: SourceView,
}

/// A source as a request names it; the scope as for entries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceInput {
    pub kind: String,
    pub path: String,
    pub scope: ScopeInput,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourcePatch {
    pub kind: Option<String>,
    pub path: Option<String>,
    pub scope: Option<ScopeInput>,
}

fn field(code: &'static str, name: &str, message: String) -> AppError {
    AppError::invalid(code, message.clone()).with_fields(vec![FieldProblem {
        field: name.to_owned(),
        message,
    }])
}

#[must_use]
pub fn source_invalid(error: &SourceError) -> AppError {
    let message = error.to_string();
    match error {
        SourceError::InvalidKind(_) => field("memory-source-kind-invalid", "kind", message),
        _ => field("memory-source-path-invalid", "path", message),
    }
}

#[must_use]
pub fn source_missing(id: impl std::fmt::Display) -> AppError {
    AppError::not_found(
        "memory-source-not-found",
        format!("there is no memory source {id}"),
    )
}

#[must_use]
pub fn path_taken(path: &str) -> AppError {
    AppError::conflict(
        "memory-source-exists",
        format!("there is already a memory source for {path}"),
    )
}

fn running(id: Id<MemorySource>) -> AppError {
    AppError::conflict(
        "memory-sync-running",
        format!("memory source {id} is being synced right now"),
    )
}

fn parse_id(text: &str) -> Result<Id<MemorySource>, AppError> {
    text.trim()
        .parse::<uuid::Uuid>()
        .map(Id::from_uuid)
        .map_err(|_| source_missing(text))
}

/// Holds one source's place among the running syncs until it is dropped.
struct Running {
    set: Arc<Mutex<HashSet<Id<MemorySource>>>>,
    id: Id<MemorySource>,
}

impl Running {
    fn acquire(set: &Arc<Mutex<HashSet<Id<MemorySource>>>>, id: Id<MemorySource>) -> Option<Self> {
        set.lock().insert(id).then(|| Self {
            set: set.clone(),
            id,
        })
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.set.lock().remove(&self.id);
    }
}

/// Orders what the syncs of one source leave on it: a later sync records after an earlier one.
#[derive(Default)]
struct Records {
    turns: Mutex<HashMap<Id<MemorySource>, Arc<tokio::sync::Mutex<()>>>>,
}

/// Holds one source's turn to record a sync until it is dropped; an idle turn leaves no entry.
struct Turn {
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
    records: Arc<Records>,
    id: Id<MemorySource>,
}

impl Records {
    async fn turn(self: &Arc<Self>, id: Id<MemorySource>) -> Turn {
        let lock = Arc::clone(self.turns.lock().entry(id).or_default());
        Turn {
            guard: Some(lock.lock_owned().await),
            records: self.clone(),
            id,
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.guard.take();
        let mut turns = self.records.turns.lock();
        if turns
            .get(&self.id)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            turns.remove(&self.id);
        }
    }
}

pub struct MemorySourceService {
    sources: Arc<dyn MemorySourceRepository>,
    entries: Arc<dyn MemoryRepository>,
    files: Arc<dyn SourceFiles>,
    memory: Arc<MemoryService>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
    running: Arc<Mutex<HashSet<Id<MemorySource>>>>,
    records: Arc<Records>,
    discovery: Option<Discovery>,
}

impl std::fmt::Debug for MemorySourceService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemorySourceService")
            .finish_non_exhaustive()
    }
}

impl MemorySourceService {
    #[must_use]
    pub fn new(
        sources: Arc<dyn MemorySourceRepository>,
        entries: Arc<dyn MemoryRepository>,
        files: Arc<dyn SourceFiles>,
        memory: Arc<MemoryService>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            sources,
            entries,
            files,
            memory,
            clock,
            ids,
            signal,
            running: Arc::new(Mutex::new(HashSet::new())),
            records: Arc::new(Records::default()),
            discovery: None,
        }
    }

    /// The service with sources that find themselves.
    #[must_use]
    pub fn with_discovery(mut self, discovery: Discovery) -> Self {
        self.discovery = Some(discovery);
        self
    }

    pub async fn list(&self, actor: &MemoryActor) -> Result<Vec<SourceView>, AppError> {
        actor.require_person("listing memory sources")?;
        self.sources.list().await
    }

    async fn stored(&self, id: Id<MemorySource>) -> Result<SourceView, AppError> {
        self.sources
            .get(id)
            .await?
            .ok_or_else(|| source_missing(id))
    }

    pub async fn create(
        self: &Arc<Self>,
        actor: &MemoryActor,
        input: &SourceInput,
    ) -> Result<SourceView, AppError> {
        Ok(self.create_described(actor, input).await?.view)
    }

    /// Like [`Self::create`], with the counts as they stand at creation, before any sync starts.
    pub async fn create_described(
        self: &Arc<Self>,
        actor: &MemoryActor,
        input: &SourceInput,
    ) -> Result<SourceState, AppError> {
        actor.require_person("adding a memory source")?;
        let view = self.insert_source(input).await?;
        let id = view.source.id();
        // the counts are read before the first sync starts: the answer never depends on timing
        let state = self.describe(view).await?;
        // the first sync runs on its own: the answer does not wait for the files
        let service = self.clone();
        tokio::spawn(async move {
            if let Err(error) = service.sync_source(id).await {
                tracing::warn!(%error, source = %id, "cannot sync a new memory source");
            }
        });
        Ok(state)
    }

    /// Stores a new source without syncing it.
    async fn insert_source(&self, input: &SourceInput) -> Result<SourceView, AppError> {
        let kind = MemorySourceKind::parse(&input.kind).map_err(|error| source_invalid(&error))?;
        let path = source_path(&input.path).map_err(|error| source_invalid(&error))?;
        let scope = self.memory.scope(&input.scope).await?;
        self.refuse_known_path(&path, None).await?;
        let source = MemorySource::new(self.ids.next(), kind, path, scope, self.clock.now());
        let id = source.id();
        let change = self.sources.insert(&source).await?;
        self.signal.notify(&change);
        self.stored(id).await
    }

    /// Refuses a path another source has, with Windows paths compared without letter case.
    async fn refuse_known_path(
        &self,
        path: &str,
        own: Option<Id<MemorySource>>,
    ) -> Result<(), AppError> {
        let key = source_path_key(path);
        let taken = self.sources.list().await?.into_iter().any(|view| {
            let record = view.source.record();
            Some(record.id) != own && source_path_key(&record.path) == key
        });
        if taken {
            return Err(path_taken(path));
        }
        Ok(())
    }

    pub async fn update(
        &self,
        actor: &MemoryActor,
        id: &str,
        patch: &SourcePatch,
        expected: Version,
    ) -> Result<SourceView, AppError> {
        actor.require_person("editing a memory source")?;
        let id = parse_id(id)?;
        let changes = MemorySourceChanges {
            kind: patch
                .kind
                .as_deref()
                .map(|kind| MemorySourceKind::parse(kind).map_err(|error| source_invalid(&error)))
                .transpose()?,
            path: patch
                .path
                .as_deref()
                .map(|path| source_path(path).map_err(|error| source_invalid(&error)))
                .transpose()?,
            scope: match &patch.scope {
                Some(scope) => Some(self.memory.scope(scope).await?),
                None => None,
            },
        };
        let current = self.stored(id).await?.source;
        self.refuse_discovered(&current.record().path, false)
            .await?;
        if current.record().version != expected {
            return Err(AppError::version_conflict("memory source", id));
        }
        if let Some(path) = &changes.path {
            self.refuse_known_path(path, Some(id)).await?;
        }
        let next = current.edited(changes, self.clock.now());
        if next != current {
            let change = self.sources.update(&next, expected).await?;
            self.signal.notify(&change);
        }
        self.stored(id).await
    }

    /// Entries stay as they are, but those of skills and scripts are archived.
    pub async fn delete(
        &self,
        actor: &MemoryActor,
        id: &str,
        expected: Version,
    ) -> Result<(), AppError> {
        actor.require_person("deleting a memory source")?;
        let id = parse_id(id)?;
        // a source that left its files is no longer found: it may go, a found one is switched off
        let record = self.stored(id).await?.source;
        let (path, kind) = (record.record().path.clone(), record.record().kind);
        self.refuse_discovered(&path, true).await?;
        if record.record().version != expected {
            return Err(AppError::version_conflict("memory source", id));
        }
        if matches!(kind, MemorySourceKind::Skills | MemorySourceKind::Scripts) {
            // without the source they would turn into plain entries, the kept ones too
            self.archive_active(id).await?;
        }
        let change = self
            .sources
            .delete(id, expected, self.clock.now())
            .await?
            .ok_or_else(|| source_missing(id))?;
        self.signal.notify(&change);
        Ok(())
    }

    /// A discovered source is switched, not edited; one that is not found any more may be removed.
    async fn refuse_discovered(&self, path: &str, removing: bool) -> Result<(), AppError> {
        let Some(discovery) = &self.discovery else {
            return Ok(());
        };
        match discovery.state_or_plain().await?.get(path) {
            Some(found) if !removing || found.found => Err(source_discovered(path)),
            _ => Ok(()),
        }
    }

    /// Every source with what discovery says about it and the entries made from it.
    pub async fn list_states(&self, actor: &MemoryActor) -> Result<Vec<SourceState>, AppError> {
        Ok(self.list_overview(actor).await?.states)
    }

    /// The same, and whether the saved switches of discovered sources are damaged.
    pub async fn list_overview(&self, actor: &MemoryActor) -> Result<SourceOverview, AppError> {
        actor.require_person("listing memory sources")?;
        let views = self.sources.list().await?;
        let counts = self.sources.counts().await?;
        let (state, discovery_damaged) = match &self.discovery {
            Some(discovery) => discovery.view().await?,
            None => (nullradix_domain::DiscoveryState::default(), false),
        };
        let states = views
            .into_iter()
            .map(|view| SourceState {
                counts: counts.get(&view.source.id()).copied().unwrap_or_default(),
                discovered: state.get(&view.source.record().path).cloned(),
                view,
            })
            .collect();
        Ok(SourceOverview {
            states,
            discovery_damaged,
        })
    }

    /// One source with what discovery says about it and the entries made from it.
    pub async fn describe(&self, view: SourceView) -> Result<SourceState, AppError> {
        let counts = self.sources.counts().await?;
        let state = self.discovered().await?;
        Ok(SourceState {
            counts: counts.get(&view.source.id()).copied().unwrap_or_default(),
            discovered: state.get(&view.source.record().path).cloned(),
            view,
        })
    }

    async fn discovered(&self) -> Result<nullradix_domain::DiscoveryState, AppError> {
        match &self.discovery {
            Some(discovery) => discovery.state_or_plain().await,
            None => Ok(nullradix_domain::DiscoveryState::default()),
        }
    }

    /// Moves a source to another scope; the entries it made follow unless the person moved them.
    async fn rescope(
        &self,
        revision: &Revision,
        id: Id<MemorySource>,
        scope: MemoryScope,
    ) -> Result<(), AppError> {
        let current = self.stored(id).await?.source;
        let (old, version) = (current.record().scope, current.record().version);
        let now = self.clock.now();
        // the entries go first and the row last: a failure midway is mended by the next search
        for state in self.entries.source_files(id).await? {
            let mut write = self.entries.begin(revision).await?;
            let Some(entry) = write.source_entry(id, &state.path).await? else {
                continue;
            };
            if entry.record().scope != old {
                continue;
            }
            let changes = MemoryChanges {
                scope: Some(scope),
                ..MemoryChanges::default()
            };
            let Ok(moved) = entry.edited(changes, now) else {
                continue;
            };
            let change = write.update(&moved, entry.record().version).await?;
            write.commit().await?;
            self.signal.notify(&change);
        }
        let changes = MemorySourceChanges {
            scope: Some(scope),
            ..MemorySourceChanges::default()
        };
        let next = current.edited(changes, now);
        if next != current {
            let change = self.sources.update(&next, version).await?;
            self.signal.notify(&change);
        }
        Ok(())
    }

    /// Syncs the source now; a sync already running for it is a conflict.
    pub async fn sync(&self, actor: &MemoryActor, id: &str) -> Result<SyncOutcome, AppError> {
        actor.require_person("syncing a memory source")?;
        self.sync_source(parse_id(id)?).await
    }

    async fn sync_source(&self, id: Id<MemorySource>) -> Result<SyncOutcome, AppError> {
        let mark = Running::acquire(&self.running, id).ok_or_else(|| running(id))?;
        let view = self.stored(id).await?;
        // a switch the person flips while the files are read is applied by one more round
        let path = view.source.record().path.clone();
        let mut counting = self.counts_files(&path).await?;
        let mut rounds = 0;
        let ran = loop {
            let ran = self.run(&view.source, counting).await;
            let now = self.counts_files(&path).await?;
            if now == counting || rounds >= SWITCH_ROUNDS_MAX {
                break ran;
            }
            counting = now;
            rounds += 1;
        };
        // the turn is taken first: a sync that starts once the mark is gone records after this one
        let turn = self.records.turn(id).await;
        // the mark goes before the record shows, so a source that shows as synced is free to sync
        drop(mark);
        let ran = match ran {
            Ok(ran) => ran,
            Err(error) => {
                // a failed sync leaves its mark on the source too
                let record = SyncRecord {
                    at: self.clock.now(),
                    synced: false,
                    error: Some(source_error_text(&format!(
                        "The sync failed: {}",
                        error.code()
                    ))),
                };
                if let Err(next) = self.finish(id, &record).await {
                    tracing::warn!(error = %next, source = %id, "cannot record a failed sync");
                }
                return Err(error);
            }
        };
        let (report, warning) = match ran {
            Ok(done) => done,
            Err(problem) => {
                let record = SyncRecord {
                    at: self.clock.now(),
                    synced: false,
                    error: Some(source_error_text(&problem.to_string())),
                };
                self.finish(id, &record).await?;
                drop(turn);
                return Ok(SyncOutcome {
                    report: SyncReport::default(),
                    source: self.stored(id).await?,
                });
            }
        };
        let record = SyncRecord {
            at: self.clock.now(),
            synced: true,
            error: warning.map(|text| source_error_text(&text)),
        };
        self.finish(id, &record).await?;
        drop(turn);
        Ok(SyncOutcome {
            report,
            source: self.stored(id).await?,
        })
    }

    /// Whether the files of the source count: not switched off and not lost by discovery.
    async fn counts_files(&self, path: &str) -> Result<bool, AppError> {
        // a damaged row refuses: a sync would count the files of a source the person switched off
        match &self.discovery {
            Some(discovery) => Ok(discovery.state().await?.active(path)),
            None => Ok(true),
        }
    }

    async fn finish(&self, id: Id<MemorySource>, record: &SyncRecord) -> Result<(), AppError> {
        if let Some(change) = self.sources.record_sync(id, record).await? {
            self.signal.notify(&change);
        }
        Ok(())
    }

    /// Reads the source and writes what changed; the inner error is the files.
    async fn run(
        &self,
        source: &MemorySource,
        counting: bool,
    ) -> Result<Result<(SyncReport, Option<String>), SourceProblem>, AppError> {
        let record = source.record();
        let rules = record.kind.folder_rules();
        // a switched-off or lost discovered source has no files: its entries leave like gone ones
        let listing = if counting {
            match self.files.list(&record.path, rules).await {
                Ok(listing) => listing,
                Err(problem) => return Ok(Err(problem)),
            }
        } else {
            FileListing::default()
        };
        let known: HashMap<String, SourceFileState> = self
            .entries
            .source_files(record.id)
            .await?
            .into_iter()
            .map(|state| (state.path.clone(), state))
            .collect();
        let mut report = SyncReport {
            skipped: listing.skipped.len() as u64 + listing.unnamed,
            // a walk with unread parts saw as little as one cut short
            truncated: listing.truncated || listing.problems > 0,
            ..SyncReport::default()
        };
        let mut seen: HashSet<&str> = listing.skipped.iter().map(String::as_str).collect();
        // a file left out as too large is still the file of its entry
        for relative in &listing.skipped {
            self.follow_again(record.id, relative, known.get(relative))
                .await?;
        }
        // listed files that were gone when they were read
        let mut vanished = 0u64;
        let mut secret_files: Vec<String> = Vec::new();
        let mut invalid_files: Vec<(String, String)> = Vec::new();
        for relative in &listing.files {
            match self.files.read(&record.path, rules, relative).await? {
                FileText::Gone => vanished += 1,
                FileText::Skipped => {
                    seen.insert(relative.as_str());
                    report.skipped += 1;
                    self.follow_again(record.id, relative, known.get(relative))
                        .await?;
                }
                FileText::Text(text) => {
                    seen.insert(relative.as_str());
                    let held_secret = self
                        .apply_file(
                            source,
                            relative,
                            &text,
                            known.get(relative),
                            (&mut report, &mut invalid_files),
                        )
                        .await?;
                    if held_secret {
                        secret_files.push(relative.clone());
                    }
                }
            }
        }
        // what could not be read leaves the sync incomplete: nothing is archived
        let unread = listing.problems + vanished;
        report.truncated |= unread > 0;
        if !report.truncated {
            for state in known.values() {
                if state.state == MemoryState::Active
                    && !state.kept
                    && !seen.contains(state.path.as_str())
                {
                    self.archive_gone(record.id, &state.path, &mut report)
                        .await?;
                }
            }
        }
        let mut notes = Vec::new();
        if listing.truncated {
            notes.push(format!(
                "More than {SOURCE_FILES_MAX} files or folders: the rest is ignored."
            ));
        }
        if unread > 0 {
            notes.push(format!(
                "{unread} folders or files could not be read: nothing was archived."
            ));
        }
        if report.skipped > 0 {
            notes.push(format!(
                "{} files skipped: too large, not plain text or not valid entries.",
                report.skipped
            ));
        }
        if !invalid_files.is_empty() {
            notes.push(invalid_files_note(&invalid_files));
        }
        if report.skipped_secrets > 0 {
            notes.push(secret_files_note(&secret_files));
        }
        let warning = (!notes.is_empty()).then(|| notes.join(" "));
        Ok(Ok((report, warning)))
    }

    /// Writes one file and says whether a secret kept it out; the person's edits stay.
    async fn apply_file(
        &self,
        source: &MemorySource,
        relative: &str,
        text: &str,
        known: Option<&SourceFileState>,
        (report, invalid): (&mut SyncReport, &mut Vec<(String, String)>),
    ) -> Result<bool, AppError> {
        let hash = content_hash(text);
        let unchanged = |state: &SourceFileState| {
            state.hash == hash && state.state == MemoryState::Active && !state.kept
        };
        if known.is_some_and(unchanged) {
            report.unchanged += 1;
            return Ok(false);
        }
        let record = source.record();
        let file = match parse_source_file_in(record.kind, &record.path, relative, text) {
            Ok(file) => file,
            Err(error) => {
                report.skipped += 1;
                invalid.push((relative.to_owned(), error.to_string()));
                self.follow_again(record.id, relative, known).await?;
                return Ok(false);
            }
        };
        let mut fields = vec![("title", file.title.clone()), ("body", file.body.clone())];
        fields.extend(details_fields(&file.details));
        if let Some(hit) = scan_blocking(fields).await? {
            tracing::info!(
                source = %record.id,
                path = relative,
                field = hit.field,
                kind = hit.kind.as_str(),
                "sync skips a file with a secret"
            );
            report.skipped_secrets += 1;
            self.follow_again(record.id, relative, known).await?;
            return Ok(true);
        }
        let now = self.clock.now();
        let mut write = self.entries.begin(&Revision::sync(record.id)).await?;
        if !write.source_exists(record.id).await? {
            return Err(source_missing(record.id));
        }
        let change = match write.source_entry(record.id, relative).await? {
            None => {
                let draft = match draft_of(record.scope, &file) {
                    Ok(draft) => draft,
                    Err(error) => {
                        report.skipped += 1;
                        invalid.push((relative.to_owned(), error.message().to_owned()));
                        return Ok(false);
                    }
                };
                let from = nullradix_domain::EntrySource {
                    source: record.id,
                    path: relative.to_owned(),
                    hash,
                };
                let entry = MemoryEntry::from_file(self.ids.next(), draft, from, now);
                report.added += 1;
                write.insert(&entry).await?
            }
            Some(current) => {
                let next = current.synced(&file, &hash, now);
                if next == current {
                    report.unchanged += 1;
                    return Ok(false);
                }
                if current.is_gone() {
                    report.restored += 1;
                } else {
                    report.updated += 1;
                }
                write.update(&next, current.record().version).await?
            }
        };
        write.commit().await?;
        self.signal.notify(&change);
        Ok(false)
    }

    /// A kept entry whose file is back but not taken follows the file again.
    async fn follow_again(
        &self,
        source: Id<MemorySource>,
        relative: &str,
        known: Option<&SourceFileState>,
    ) -> Result<(), AppError> {
        if !known.is_some_and(|state| state.kept) {
            return Ok(());
        }
        let mut write = self.entries.begin(&Revision::sync(source)).await?;
        let Some(current) = write.source_entry(source, relative).await? else {
            return Ok(());
        };
        let next = current.seen_again(self.clock.now());
        if next == current {
            return Ok(());
        }
        let change = write.update(&next, current.record().version).await?;
        write.commit().await?;
        self.signal.notify(&change);
        Ok(())
    }

    async fn archive_gone(
        &self,
        source: Id<MemorySource>,
        relative: &str,
        report: &mut SyncReport,
    ) -> Result<(), AppError> {
        let now = self.clock.now();
        let mut write = self.entries.begin(&Revision::sync(source)).await?;
        let Some(current) = write.source_entry(source, relative).await? else {
            return Ok(());
        };
        let Some(next) = current.gone(now) else {
            return Ok(());
        };
        let change = write.update(&next, current.record().version).await?;
        write.commit().await?;
        report.archived += 1;
        self.signal.notify(&change);
        Ok(())
    }

    /// Archives every entry of the source that is still active, the kept ones too.
    async fn archive_active(&self, id: Id<MemorySource>) -> Result<(), AppError> {
        for state in self.entries.source_files(id).await? {
            if state.state != MemoryState::Active {
                continue;
            }
            let mut write = self.entries.begin(&Revision::person()).await?;
            let Some(current) = write.source_entry(id, &state.path).await? else {
                continue;
            };
            let Ok(next) = current.archived(self.clock.now()) else {
                continue;
            };
            let change = write.update(&next, current.record().version).await?;
            write.commit().await?;
            self.signal.notify(&change);
        }
        Ok(())
    }

    /// Finds sources, then syncs every source; a failing or busy one does not block the others.
    pub async fn sync_all(&self) {
        match self.discover().await {
            Ok(_) => {}
            Err(error) if error.code() == "memory-discovery-running" => {}
            Err(error) => tracing::warn!(%error, "cannot find memory sources"),
        }
        let sources = match self.sources.list().await {
            Ok(sources) => sources,
            Err(error) => {
                tracing::warn!(%error, "cannot list the memory sources");
                return;
            }
        };
        for view in sources {
            let id = view.source.id();
            match self.sync_source(id).await {
                Ok(_) => {}
                Err(error) if error.code() == "memory-sync-running" => {}
                Err(error) => tracing::warn!(%error, source = %id, "cannot sync a memory source"),
            }
        }
    }
}

fn draft_of(
    scope: MemoryScope,
    file: &nullradix_domain::SourceEntry,
) -> Result<MemoryDraft, AppError> {
    MemoryDraft::new::<String>(
        scope,
        file.kind,
        &file.title,
        &file.body,
        &file.tags,
        file.always,
        Validity::default(),
    )
    .map(|draft| draft.with_details(file.details.clone()))
    .map_err(|error| memory_invalid(&error))
}

/// Something that syncs every source; the schedule drives it.
#[async_trait]
pub trait SyncAll: Send + Sync {
    async fn sync_all(&self);
}

#[async_trait]
impl SyncAll for MemorySourceService {
    async fn sync_all(&self) {
        Self::sync_all(self).await;
    }
}

/// Syncs at start and then every `period` until `stop` fires.
pub fn spawn_schedule(
    all: Arc<dyn SyncAll>,
    stop: CancellationToken,
    period: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(period);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => return,
                _ = tick.tick() => {}
            }
            tokio::select! {
                biased;
                () = stop.cancelled() => return,
                () = all.sync_all() => {}
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct Counting(AtomicUsize);

    #[async_trait]
    impl SyncAll for Counting {
        async fn sync_all(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_schedule_syncs_at_start_and_then_every_period() {
        let counting = Arc::new(Counting(AtomicUsize::new(0)));
        let stop = CancellationToken::new();
        let task = spawn_schedule(counting.clone(), stop.clone(), SYNC_INTERVAL);
        tokio::task::yield_now().await;
        assert_eq!(counting.0.load(Ordering::SeqCst), 1);
        tokio::time::advance(Duration::from_secs(599)).await;
        tokio::task::yield_now().await;
        assert_eq!(counting.0.load(Ordering::SeqCst), 1);
        tokio::time::advance(Duration::from_secs(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(counting.0.load(Ordering::SeqCst), 2);
        tokio::time::advance(SYNC_INTERVAL).await;
        tokio::task::yield_now().await;
        assert_eq!(counting.0.load(Ordering::SeqCst), 3);
        stop.cancel();
        task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_ends_the_schedule_without_another_sync() {
        let counting = Arc::new(Counting(AtomicUsize::new(0)));
        let stop = CancellationToken::new();
        stop.cancel();
        let task = spawn_schedule(counting.clone(), stop, SYNC_INTERVAL);
        task.await.unwrap();
        assert_eq!(counting.0.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_source_runs_once_at_a_time() {
        let set = Arc::new(Mutex::new(HashSet::new()));
        let id = Id::from_uuid(uuid::Uuid::from_u128(1));
        let other = Id::from_uuid(uuid::Uuid::from_u128(2));
        let first = Running::acquire(&set, id).unwrap();
        assert!(Running::acquire(&set, id).is_none());
        assert!(Running::acquire(&set, other).is_some());
        drop(first);
        assert!(Running::acquire(&set, id).is_some());
    }

    fn polled_once<T>(future: &mut std::pin::Pin<Box<impl Future<Output = T>>>) -> Option<T> {
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => Some(value),
            std::task::Poll::Pending => None,
        }
    }

    #[test]
    fn records_of_one_source_take_turns_and_leave_no_entry_behind() {
        let records = Arc::new(Records::default());
        let id = Id::from_uuid(uuid::Uuid::from_u128(1));
        let other = Id::from_uuid(uuid::Uuid::from_u128(2));
        let mut first = Box::pin(records.turn(id));
        let first = polled_once(&mut first).unwrap();
        let mut second = Box::pin(records.turn(id));
        assert!(polled_once(&mut second).is_none());
        let mut elsewhere = Box::pin(records.turn(other));
        let elsewhere = polled_once(&mut elsewhere).unwrap();
        drop(first);
        let second = polled_once(&mut second).unwrap();
        drop(elsewhere);
        assert_eq!(records.turns.lock().len(), 1);
        drop(second);
        assert!(records.turns.lock().is_empty());
    }

    #[test]
    fn source_problems_name_the_field_that_caused_them() {
        let path = source_invalid(&SourceError::PathRelative);
        assert_eq!(path.code(), "memory-source-path-invalid");
        assert_eq!(path.fields()[0].field, "path");
        let kind = source_invalid(&SourceError::InvalidKind(String::from("zip")));
        assert_eq!(kind.code(), "memory-source-kind-invalid");
        assert_eq!(kind.fields()[0].field, "kind");
    }
}
