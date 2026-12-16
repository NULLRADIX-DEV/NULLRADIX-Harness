//! Memory: entries agents read and write and the person curates.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Board, CONTEXT_BUDGET_DEFAULT, CodeLink, CodeLinkId, CodeLinkTarget, Id, LinkCheck,
    MemoryChanges, MemoryContext, MemoryDetails, MemoryDraft, MemoryEntry, MemoryError, MemoryKind,
    MemoryOrigin, MemoryQuery, MemoryScope, MemorySource, MemoryState, NewCodeLink, OriginRef,
    Project, Repository, Revision, SectionEntry, SectionLimit, Timestamp, Validity, Version,
    memory_body, memory_context_beyond, memory_description, memory_how_to_apply, memory_note,
    memory_tags, memory_title, memory_why,
};
use uuid::Uuid;

use crate::auth::decision_needs_person;
use crate::boards::BoardRepository;
use crate::dispatch::local_time::{LocalTime, UtcTime};
use crate::memory_secrets::{changes_fields, draft_fields, record_fields, refuse_secrets};
use crate::projects::ProjectRepository;
use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem, IdGenerator};

mod backup;
mod code_links;
mod consolidation;
mod context;
mod duplicates;
mod graph;
mod history;
mod journal;
mod transfer;
mod usage;

pub use backup::{
    BACKUP_BRANCH, BACKUP_FEED_ID, BackupBranch, BackupBranches, BackupFile, BackupFolder,
    BackupParts, BackupSettings, BackupSettingsStore, BackupState, BackupStatus, COMMIT_EMAIL,
    COMMIT_MESSAGE, COMMIT_NAME, DEBOUNCE, DEBOUNCE_MAX, FILE_MAX, FILES_MAX, IMPORT_FIRST,
    MIN_GAP, MemoryBackupService, PUSH_REJECTED, Pushed, REMOTE_DEFAULT, RETRY_AFTER, STOP_GRACE,
    StoredStatus, Synced, Timing, due,
};
pub use code_links::{AgentCodeLink, CODE_MAP_ACTOR, CodeLinkInput, CodeLinked, CodeTarget};
pub use consolidation::{
    CONSOLIDATION_ACTOR, CONSOLIDATION_FEED_ID, CONSOLIDATION_KEY, CONSOLIDATION_QUIET_MINUTE,
    ConsolidationReport, ConsolidationState, ConsolidationStatus, DESCRIBE_BATCH, DESCRIBE_MAX,
    DESCRIBE_SCAN_MAX, REVIEW_YEARS_MAX, UNUSED_DAYS, UPKEEP_LIST_MAX, Undescribed, UpkeepEntry,
    UpkeepList,
};
pub use context::{
    CONTEXT_BUDGET_FEED_ID, ContextBudget, ContextPreview, ContextText, LARGEST_PARTS,
    context_budget_value,
};
pub use duplicates::{
    DUPLICATE_CLUSTERS_MAX, DUPLICATE_ENTRIES_MAX, DUPLICATE_MEMBERS_MAX, DUPLICATE_MIN_TRIGRAMS,
    DUPLICATE_TEXT_MAX, DUPLICATE_THRESHOLD, DuplicateCandidate, DuplicateCandidates,
    DuplicateCluster, DuplicateOutcome, DuplicateRef, DuplicateReport, SCAN_TIME_MAX,
    SCAN_WORK_MAX, ScanLimits, find_clusters, similarity,
};
pub use graph::{
    GRAPH_CODE_LINKS_MAX, GraphCodeLink, GraphCodeRows, GraphFilter, GraphLookup, GraphNode,
    GraphRows, MemoryGraph,
};
pub use history::{
    StoredVersion, SyncAndPrune, VERSION_PAGE_DEFAULT, VERSION_PAGE_MAX, VersionDetail,
    VersionPage, VersionSummary,
};
pub use journal::{JOURNAL_DAY_MAX, JOURNAL_TEXT_MAX, JournalAppend};
pub use transfer::{
    IMPORT_MAX, IMPORT_NAME_MAX, ImportOptions, ImportReport, export_too_large, import_too_large,
};
pub use usage::{GAP_KEEP_DAYS, GAP_QUERY_MAX, GAPS_MAX, GapRow, USAGE_FLUSH_INTERVAL, UsageRow};

/// Entries one page holds at most.
pub const MEMORY_PAGE_MAX: u32 = 500;
pub const MEMORY_PAGE_DEFAULT: u32 = 100;
/// Stored entries per writer a day; archive and reject do not free the cap, a person's delete does.
pub const MEMORY_WRITES_MAX: u64 = 200;
/// Bytes of the current bodies of the stored entries of that writer.
pub const MEMORY_WRITE_BYTES_MAX: u64 = 4 * 1024 * 1024;
/// The day the write limits count over, as a sliding window in milliseconds.
pub const MEMORY_WRITE_WINDOW_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// Stored rows of one writer within the window, archived and rejected ones included.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteTotals {
    pub count: u64,
    pub bytes: u64,
}

/// One write; dropping it without commit rolls back.
#[async_trait]
pub trait MemoryWrite: Send {
    async fn entry(&mut self, id: Id<MemoryEntry>) -> Result<Option<MemoryEntry>, AppError>;
    /// Stored rows of `writer` since `since`; archive, reject keep one, a person's delete frees it.
    async fn written_by(&mut self, writer: &str, since: Timestamp)
    -> Result<WriteTotals, AppError>;
    async fn insert(&mut self, entry: &MemoryEntry) -> Result<Change, AppError>;
    /// Version conflict unless the stored entry is at `previous`; keeps the old state too.
    async fn update(&mut self, entry: &MemoryEntry, previous: Version) -> Result<Change, AppError>;
    /// Removes the entry; `None` when there was none.
    async fn delete(
        &mut self,
        id: Id<MemoryEntry>,
        expected: Version,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;
    /// The entry of the file `path` of a source; none when the file has none yet.
    async fn source_entry(
        &mut self,
        source: Id<MemorySource>,
        path: &str,
    ) -> Result<Option<MemoryEntry>, AppError>;
    /// Whether the source still exists; a sync of a deleted source stops.
    async fn source_exists(&mut self, source: Id<MemorySource>) -> Result<bool, AppError>;
    /// The journal entry of a project day, titled `day`; none when the day has none yet.
    async fn journal_day(
        &mut self,
        project: Id<Project>,
        day: &str,
    ) -> Result<Option<MemoryEntry>, AppError>;
    /// Like `update`, but keeps no old state: a journal append would fill the history.
    async fn append(&mut self, entry: &MemoryEntry, previous: Version) -> Result<Change, AppError>;
    /// Links `keeper` as replacing the archived `replaced`; a link closing a loop is refused.
    async fn supersede(
        &mut self,
        _keeper: Id<MemoryEntry>,
        _replaced: Id<MemoryEntry>,
        _at: Timestamp,
    ) -> Result<(), AppError> {
        Ok(())
    }
    /// How many code links the entry holds.
    async fn code_link_count(&mut self, _entry: Id<MemoryEntry>) -> Result<usize, AppError> {
        Ok(0)
    }
    /// What the code map of `repository` holds for the target, for an entry of `project`.
    async fn code_target(
        &mut self,
        _project: Id<Project>,
        _repository: Id<Repository>,
        _target: &CodeLinkTarget,
    ) -> Result<CodeTarget, AppError> {
        Ok(CodeTarget::NotInProject)
    }
    /// Stores the link; none when the entry has a link to that target already.
    async fn add_code_link(
        &mut self,
        _entry: Id<MemoryEntry>,
        _link: &NewCodeLink,
    ) -> Result<Option<CodeLink>, AppError> {
        Ok(None)
    }
    /// Drops the link of the entry; false when it has none with that id.
    async fn remove_code_link(
        &mut self,
        _entry: Id<MemoryEntry>,
        _link: CodeLinkId,
    ) -> Result<bool, AppError> {
        Ok(false)
    }
    /// The links of the entry into the repository, with what the code map holds for each now.
    async fn code_link_checks(
        &mut self,
        _entry: Id<MemoryEntry>,
        _repository: Id<Repository>,
    ) -> Result<Vec<(CodeLink, CodeTarget)>, AppError> {
        Ok(Vec::new())
    }
    /// Stores what an index run made of the link.
    async fn settle_code_link(
        &mut self,
        _link: CodeLinkId,
        _check: &LinkCheck,
        _now: Timestamp,
    ) -> Result<(), AppError> {
        Ok(())
    }
    /// The repositories the boards of the project work in, by name.
    async fn project_repositories(
        &mut self,
        _project: Id<Project>,
    ) -> Result<Vec<(Id<Repository>, String)>, AppError> {
        Ok(Vec::new())
    }
    async fn commit(self: Box<Self>) -> Result<(), AppError>;
}

/// Which scopes a list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScopeFilter {
    #[default]
    Any,
    Global,
    /// Entries of the project, its boards included.
    Project(Id<Project>),
    Board(Id<Board>),
    /// What applies to work in the project, on the board when known: global ones included.
    AppliesTo {
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryFilter {
    pub query: MemoryQuery,
    pub kind: Option<MemoryKind>,
    /// Entries of this kind are left out; a list with no kind leaves out the journal.
    pub kind_not: Option<MemoryKind>,
    pub state: Option<MemoryState>,
    pub origin: Option<MemoryOrigin>,
    pub tag: Option<String>,
    pub always: Option<bool>,
    pub scope: ScopeFilter,
    /// Only active entries valid at this moment.
    pub in_force_at: Option<Timestamp>,
    pub limit: u32,
    /// Where the page starts: after this entry of the list before.
    pub before: Option<MemoryCursor>,
}

impl MemoryFilter {
    /// Whether an entry read for a page still meets the filter, text aside.
    #[must_use]
    pub fn admits(&self, item: &MemorySummary) -> bool {
        let scope = match self.scope {
            ScopeFilter::Any => true,
            ScopeFilter::Global => item.scope == MemoryScope::Global,
            ScopeFilter::Project(project) => item.scope.project() == Some(project),
            ScopeFilter::Board(board) => item.scope.board() == Some(board),
            ScopeFilter::AppliesTo { project, board } => match item.scope {
                MemoryScope::Global => true,
                MemoryScope::Project(own) => project == Some(own),
                MemoryScope::Board { board: own, .. } => board == Some(own),
            },
        };
        scope
            && self.kind.is_none_or(|kind| item.kind == kind)
            && self.kind_not != Some(item.kind)
            && self.state.is_none_or(|state| item.state == state)
            && self.origin.is_none_or(|origin| item.origin == origin)
            && self.always.is_none_or(|always| item.always == always)
            && self.tag.as_ref().is_none_or(|tag| item.tags.contains(tag))
            && self
                .in_force_at
                .is_none_or(|now| item.state == MemoryState::Active && item.validity.holds_at(now))
    }
}

/// Where the next page starts: after this entry in the order of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryCursor {
    /// A list without search goes newest change first.
    Changed { updated_at: Timestamp, seq: i64 },
    /// A search goes best rank first; the rank is kept as the bits of its float.
    Ranked { rank: u64, seq: i64 },
}

fn cursor_invalid() -> AppError {
    field(
        "memory-cursor-invalid",
        "before",
        String::from("the page cursor is invalid; take it from the page before"),
    )
}

impl MemoryCursor {
    #[must_use]
    pub fn encode(self) -> String {
        match self {
            Self::Changed { updated_at, seq } => format!("c{}-{seq}", updated_at.as_millis()),
            Self::Ranked { rank, seq } => format!("r{rank:x}-{seq}"),
        }
    }

    pub fn parse(text: &str) -> Result<Self, AppError> {
        let (head, seq) = text.rsplit_once('-').ok_or_else(cursor_invalid)?;
        let seq = seq.parse::<i64>().map_err(|_| cursor_invalid())?;
        if let Some(millis) = head.strip_prefix('c') {
            let millis = millis.parse::<i64>().map_err(|_| cursor_invalid())?;
            return Ok(Self::Changed {
                updated_at: Timestamp::from_millis(millis),
                seq,
            });
        }
        let bits = head.strip_prefix('r').ok_or_else(cursor_invalid)?;
        let rank = u64::from_str_radix(bits, 16).map_err(|_| cursor_invalid())?;
        Ok(Self::Ranked { rank, seq })
    }
}

pub use nullradix_domain::{MATCH_END, MATCH_START};

/// An entry with the key of its project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryView {
    pub entry: MemoryEntry,
    pub project_key: Option<String>,
}

/// An entry as a list shows it: the start of its body instead of all of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySummary {
    pub id: Id<MemoryEntry>,
    pub scope: MemoryScope,
    pub project_key: Option<String>,
    pub kind: MemoryKind,
    pub state: MemoryState,
    pub title: String,
    /// The first characters of the body.
    pub excerpt: String,
    /// Front matter description or first text line, at most 200 characters.
    pub summary: String,
    pub tags: Vec<String>,
    pub always: bool,
    pub origin: MemoryOrigin,
    pub proposed_by: Option<String>,
    /// The file of a sync source the entry comes from, relative to the source.
    pub source_path: Option<String>,
    pub validity: Validity,
    pub updated_at: Timestamp,
    pub version: Version,
    /// Text around a search hit, matches between [`MATCH_START`] and [`MATCH_END`].
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryPage {
    pub items: Vec<MemorySummary>,
    /// Where the next page starts; none when this is the last.
    pub next: Option<MemoryCursor>,
}

/// The entries of one area: General, or a project with its boards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaCount {
    /// The key of the project; none for General.
    pub project_key: Option<String>,
    pub count: u64,
}

/// What a sync knows of the entry of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFileState {
    pub entry: Id<MemoryEntry>,
    /// Relative to the source, `/` between folders.
    pub path: String,
    pub hash: String,
    pub state: MemoryState,
    /// Active although the file was gone: the person restored it.
    pub kept: bool,
}

#[async_trait]
pub trait MemoryRepository: Send + Sync {
    /// Starts a write whose updates keep the old state of the entry under `revision`.
    async fn begin(&self, revision: &Revision) -> Result<Box<dyn MemoryWrite>, AppError>;
    async fn get(&self, id: Id<MemoryEntry>) -> Result<Option<MemoryView>, AppError>;
    /// Best hits first for a search, else the newest change first.
    async fn list(&self, filter: &MemoryFilter) -> Result<MemoryPage, AppError>;
    /// The entries a list of `filter` shows, counted per area: General first, then by project key.
    async fn count_by_area(&self, filter: &MemoryFilter) -> Result<Vec<AreaCount>, AppError>;
    /// Entries a prompt may carry, always or not, in force at `now` and covering the place.
    async fn prompt_entries(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        now: Timestamp,
    ) -> Result<Vec<MemoryView>, AppError>;
    /// Entries `prompt_entries` leaves out because its cap on index lines is reached.
    async fn prompt_unlisted(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        now: Timestamp,
    ) -> Result<usize, AppError>;
    /// Tokens the project lets the full entries of its context take; none when it sets none.
    async fn context_budget(&self, project: Id<Project>) -> Result<Option<usize>, AppError>;
    /// Sets the budget of the project, or clears it with none; the change when it differs.
    async fn set_context_budget(
        &self,
        project: Id<Project>,
        budget: Option<usize>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;
    /// What the store holds of every file entry of a source.
    async fn source_files(
        &self,
        source: Id<MemorySource>,
    ) -> Result<Vec<SourceFileState>, AppError>;
    /// Every entry of `scope` that is not rejected, oldest first, for the Markdown export.
    async fn export_entries(&self, scope: ScopeFilter) -> Result<Vec<MemoryView>, AppError>;
    /// The newest `limit` entries of the filter without their text, and whether more matched.
    async fn graph_nodes(&self, filter: &GraphFilter, limit: usize) -> Result<GraphRows, AppError>;
    /// Like `graph_nodes`, but only id, scope, title and file; no front matter name is read.
    async fn graph_lookup(
        &self,
        filter: &GraphFilter,
        limit: usize,
    ) -> Result<GraphLookup, AppError>;
    /// The bodies of the entries; one that is gone is left out.
    async fn bodies(
        &self,
        ids: &[Id<MemoryEntry>],
    ) -> Result<Vec<(Id<MemoryEntry>, String)>, AppError>;
    /// The history of an entry, newest change first, older than `before` when given.
    async fn versions(
        &self,
        id: Id<MemoryEntry>,
        before: Option<Version>,
        limit: u32,
    ) -> Result<VersionPage, AppError>;
    /// One version with the state its change produced; none when it is gone.
    async fn version(
        &self,
        id: Id<MemoryEntry>,
        version: Version,
    ) -> Result<Option<VersionDetail>, AppError>;
    /// Drops the versions the keep rules no longer hold, for every entry; counts them.
    async fn prune_history(&self, now: Timestamp) -> Result<u64, AppError>;
    /// The code links of the entry, oldest first.
    async fn code_links(&self, _id: Id<MemoryEntry>) -> Result<Vec<CodeLink>, AppError> {
        Ok(Vec::new())
    }
    /// The code links of the entries, at most `limit`, by entry and link.
    async fn graph_code_links(
        &self,
        _ids: &[Id<MemoryEntry>],
        _limit: usize,
    ) -> Result<GraphCodeRows, AppError> {
        Ok(GraphCodeRows::default())
    }
    /// The entries with a code link into the repository.
    async fn code_linked_entries(
        &self,
        _repository: Id<Repository>,
    ) -> Result<Vec<Id<MemoryEntry>>, AppError> {
        Ok(Vec::new())
    }
    /// Adds the counts to the use of their entries; entries that are gone are skipped.
    async fn add_usage(&self, _rows: &[UsageRow]) -> Result<(), AppError> {
        Ok(())
    }
    /// The use of every entry that has any.
    async fn usage(&self) -> Result<Vec<UsageRow>, AppError> {
        Ok(Vec::new())
    }
    /// Adds the counts to the gaps, then keeps only the newest `cap`.
    async fn add_gaps(&self, _rows: &[GapRow], _cap: u32) -> Result<(), AppError> {
        Ok(())
    }
    /// The newest `limit` gaps.
    async fn gaps(&self, _limit: u32) -> Result<Vec<GapRow>, AppError> {
        Ok(Vec::new())
    }
    /// Drops one gap; false when there was none.
    async fn delete_gap(&self, _query: &str, _scope: &str) -> Result<bool, AppError> {
        Ok(false)
    }
    /// Drops every gap; counts them.
    async fn clear_gaps(&self) -> Result<u64, AppError> {
        Ok(0)
    }
    /// Drops the gaps last seen before `older_than` and all but the newest `cap`; counts them.
    async fn prune_gaps(&self, _older_than: Timestamp, _cap: u32) -> Result<u64, AppError> {
        Ok(0)
    }
    /// The newest `limit` active entries but journal days and skills or scripts, cut to `text_max`.
    async fn duplicate_candidates(
        &self,
        _limit: usize,
        _text_max: usize,
    ) -> Result<DuplicateCandidates, AppError> {
        Ok(DuplicateCandidates::default())
    }
    /// Pairs of entries the person marked as not duplicates, the smaller id first.
    async fn duplicate_dismissals(
        &self,
    ) -> Result<Vec<(Id<MemoryEntry>, Id<MemoryEntry>)>, AppError> {
        Ok(Vec::new())
    }
    /// Changes with the entries a scan reads or the dismissed pairs; none runs every scan.
    async fn duplicate_stamp(&self) -> Result<Option<String>, AppError> {
        Ok(None)
    }
    /// Remembers the pairs, the smaller id first; a pair already there stays.
    async fn dismiss_duplicates(
        &self,
        _pairs: &[(Id<MemoryEntry>, Id<MemoryEntry>)],
        _at: Timestamp,
    ) -> Result<(), AppError> {
        Ok(())
    }
    /// The saved switch and last report of the consolidation; none until one is saved.
    async fn consolidation_state(&self) -> Result<Option<String>, AppError> {
        Ok(None)
    }
    /// Saves the text of the consolidation state.
    async fn set_consolidation_state(
        &self,
        _text: &str,
        _at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        Ok(None)
    }
    /// Active entries, journal days aside, whose review date is at or before `now`, oldest first.
    async fn upkeep_stale(&self, _now: Timestamp, _limit: usize) -> Result<UpkeepList, AppError> {
        Ok(UpkeepList::default())
    }
    /// Active entries created before `before` that no agent ever used, oldest first.
    async fn upkeep_unused(
        &self,
        _before: Timestamp,
        _limit: usize,
    ) -> Result<UpkeepList, AppError> {
        Ok(UpkeepList::default())
    }
    /// Active entries without a description after sequence `after`, in sequence order.
    async fn upkeep_undescribed(
        &self,
        _after: i64,
        _limit: usize,
    ) -> Result<Vec<Undescribed>, AppError> {
        Ok(Vec::new())
    }
}

/// Who writes: the person, or an agent whose writes count at once but who decides nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryActor {
    Person,
    /// The run, session or Claude Code project it names; none when its request names none.
    Agent {
        writer: Option<String>,
    },
}

impl MemoryActor {
    /// Refuses decisions of agents.
    pub fn require_person(&self, action: &str) -> Result<(), AppError> {
        match self {
            Self::Person => Ok(()),
            Self::Agent { .. } => Err(decision_needs_person(action)),
        }
    }
}

/// A scope as a request names it: the project by id or key, the board by id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeInput {
    pub scope: String,
    pub project: Option<String>,
    pub board: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryInput {
    pub scope: ScopeInput,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub always: bool,
    pub valid_from: Option<i64>,
    pub valid_until: Option<i64>,
    pub why: Option<String>,
    pub how_to_apply: Option<String>,
    pub description: Option<String>,
}

/// What an edit changes; `None` keeps a field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryPatch {
    pub scope: Option<ScopeInput>,
    pub kind: Option<String>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub tags: Option<Vec<String>>,
    pub always: Option<bool>,
    /// Replaces both ends of the validity.
    pub validity: Option<(Option<i64>, Option<i64>)>,
    /// Blank text clears a field; none keeps it.
    pub why: Option<String>,
    pub how_to_apply: Option<String>,
    pub description: Option<String>,
}

/// A scope or scope filter refused for the field it names.
#[must_use]
pub fn scope_refused(name: &str, message: &str) -> AppError {
    field("memory-scope-invalid", name, message.to_owned())
}

/// A tag filter naming no valid tag.
#[must_use]
pub fn tag_filter_invalid(error: &MemoryError) -> AppError {
    field("memory-tags-invalid", "tag", error.to_string())
}

fn field(code: &'static str, name: &str, message: String) -> AppError {
    AppError::invalid(code, message.clone()).with_fields(vec![FieldProblem {
        field: name.to_owned(),
        message,
    }])
}

#[must_use]
pub fn memory_invalid(error: &MemoryError) -> AppError {
    let message = error.to_string();
    match error {
        MemoryError::TitleEmpty
        | MemoryError::TitleMultiline
        | MemoryError::TitleControl
        | MemoryError::TitleTooLong(_) => field("memory-title-invalid", "title", message),
        MemoryError::BodyEmpty
        | MemoryError::BodyTooLong
        | MemoryError::BodyControl
        | MemoryError::ScriptName => field("memory-body-invalid", "body", message),
        MemoryError::TooManyTags | MemoryError::InvalidTag(_) => {
            field("memory-tags-invalid", "tags", message)
        }
        MemoryError::InvalidKind(_) => field("memory-kind-invalid", "kind", message),
        MemoryError::InvalidState(_) => field("memory-state-invalid", "state", message),
        MemoryError::InvalidOrigin(_) => field("memory-origin-invalid", "origin", message),
        MemoryError::InvalidScope(_) => field("memory-scope-invalid", "scope", message),
        MemoryError::ValidityReversed => field("memory-validity-invalid", "validUntil", message),
        MemoryError::NoteTooLong | MemoryError::NoteControl => {
            field("memory-note-invalid", "note", message)
        }
        MemoryError::QueryTooLong
        | MemoryError::QueryTooManyTerms
        | MemoryError::QueryTooManyShortTerms
        | MemoryError::QueryControl => field("memory-query-invalid", "q", message),
        MemoryError::WhyTooLong | MemoryError::WhyControl => {
            field("memory-why-invalid", "why", message)
        }
        MemoryError::HowToApplyTooLong | MemoryError::HowToApplyControl => {
            field("memory-how-to-apply-invalid", "howToApply", message)
        }
        MemoryError::DescriptionMultiline
        | MemoryError::DescriptionControl
        | MemoryError::DescriptionTooLong(_) => {
            field("memory-description-invalid", "description", message)
        }
        MemoryError::InvalidOriginRef(_) => {
            field("memory-origin-ref-invalid", "originRef", message)
        }
        MemoryError::InvalidLinkKind(_) | MemoryError::InvalidLinkTarget => {
            field("memory-link-invalid", "link", message)
        }
        MemoryError::InvalidCodeLinkPath => field("memory-code-link-invalid", "path", message),
        MemoryError::InvalidCodeLinkSymbol => field("memory-code-link-invalid", "symbol", message),
        MemoryError::NotACodeLinkKind(_) => field("memory-code-link-invalid", "kind", message),
        MemoryError::CodeLinkGeneral => field("memory-code-link-scope", "scope", message),
        MemoryError::TooManyCodeLinks => field("memory-code-links-full", "entry", message),
        MemoryError::WriterUnknown => AppError::forbidden("memory-writer-unknown", message),
        MemoryError::NotProposed(_)
        | MemoryError::NotActive(_)
        | MemoryError::NotArchived(_)
        | MemoryError::Rejected => AppError::conflict("memory-state-conflict", message),
    }
}

#[must_use]
pub fn missing(id: impl std::fmt::Display) -> AppError {
    AppError::not_found("memory-not-found", format!("there is no memory entry {id}"))
}

/// An agent asked to write the journal in any way but `memory_journal_append`.
fn journal_append_only() -> AppError {
    AppError::forbidden(
        "memory-journal-append-only",
        "agents only add lines to the journal with memory_journal_append",
    )
}

fn write_limit(message: String) -> AppError {
    AppError::conflict("memory-write-limit", message)
}

/// Refuses a write past what one writer may write within the window.
fn check_totals(totals: WriteTotals, body: &str) -> Result<(), AppError> {
    if totals.count >= MEMORY_WRITES_MAX {
        return Err(write_limit(format!(
            "this run or session wrote {MEMORY_WRITES_MAX} entries in the last day; wait, or \
             ask the person to write the rest"
        )));
    }
    let bytes = totals.bytes + body.len() as u64;
    if bytes > MEMORY_WRITE_BYTES_MAX {
        return Err(write_limit(format!(
            "the entries of this run or session would pass {MEMORY_WRITE_BYTES_MAX} bytes of \
             text in a day; keep entries short"
        )));
    }
    Ok(())
}

/// How an agent reads where an entry applies, such as `project ARC`.
pub fn scope_label(
    id: Id<MemoryEntry>,
    scope: MemoryScope,
    project_key: Option<&str>,
) -> Result<String, AppError> {
    if scope == MemoryScope::Global {
        return Ok(String::from("global"));
    }
    let key = project_key.ok_or_else(|| {
        AppError::internal(std::io::Error::other(format!(
            "memory entry {id} names a project without a key"
        )))
    })?;
    Ok(match scope {
        MemoryScope::Board { board, .. } => format!("board {board} of project {key}"),
        _ => format!("project {key}"),
    })
}

/// Tags as a request gives them, scanned before the tag checks echo one back.
async fn refuse_tags(tags: &[String]) -> Result<(), AppError> {
    refuse_secrets(vec![("tags", tags.join(" "))]).await
}

async fn refuse_note_secrets(note: Option<&str>) -> Result<(), AppError> {
    match note {
        Some(note) => refuse_secrets(vec![("note", note.to_owned())]).await,
        None => Ok(()),
    }
}

fn invalid<T>(result: Result<T, MemoryError>) -> Result<T, AppError> {
    result.map_err(|error| memory_invalid(&error))
}

pub fn parse_id(text: &str) -> Result<Id<MemoryEntry>, AppError> {
    text.trim()
        .parse::<Uuid>()
        .map(Id::from_uuid)
        .map_err(|_| missing(text))
}

fn validity(from: Option<i64>, until: Option<i64>) -> Result<Validity, AppError> {
    invalid(Validity::new(
        from.map(Timestamp::from_millis),
        until.map(Timestamp::from_millis),
    ))
}

pub struct MemoryService {
    repository: Arc<dyn MemoryRepository>,
    projects: Arc<dyn ProjectRepository>,
    boards: Arc<dyn BoardRepository>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
    usage: usage::UsageTracker,
    /// The clock the journal days are read in.
    local: Arc<dyn LocalTime>,
    /// The last duplicate report and the stamp it was made at; holding it keeps one scan at a time.
    scan: tokio::sync::Mutex<Option<(String, DuplicateReport)>>,
    /// Limits of a scan in place of the standard ones.
    scan_limits: Option<ScanLimits>,
    /// Held while a consolidation runs, so there is one at a time.
    consolidating: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for MemoryService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryService").finish_non_exhaustive()
    }
}

impl MemoryService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn MemoryRepository>,
        projects: Arc<dyn ProjectRepository>,
        boards: Arc<dyn BoardRepository>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            projects,
            boards,
            clock,
            ids,
            signal,
            usage: usage::UsageTracker::default(),
            local: Arc::new(UtcTime),
            scan: tokio::sync::Mutex::new(None),
            scan_limits: None,
            consolidating: tokio::sync::Mutex::new(()),
        }
    }

    /// Limits every duplicate scan, for tests of the limits.
    #[must_use]
    pub fn with_scan_limits(mut self, limits: ScanLimits) -> Self {
        self.scan_limits = Some(limits);
        self
    }

    /// Reads the days of the journal in the machine's local time instead of UTC.
    #[must_use]
    pub fn with_local_time(mut self, local: Arc<dyn LocalTime>) -> Self {
        self.local = local;
        self
    }

    /// A project by its id or key.
    pub async fn project(&self, text: &str) -> Result<Id<Project>, AppError> {
        let text = text.trim();
        let unknown = || {
            field(
                "memory-scope-invalid",
                "project",
                format!("there is no project {text}"),
            )
        };
        if let Ok(uuid) = text.parse::<Uuid>() {
            return match self.projects.get(Id::from_uuid(uuid)).await? {
                Some(project) => Ok(project.id()),
                None => Err(unknown()),
            };
        }
        let projects = self.projects.list().await?;
        projects
            .iter()
            .find(|project| project.key().as_str().eq_ignore_ascii_case(text))
            .map(nullradix_domain::Project::id)
            .ok_or_else(unknown)
    }

    pub async fn board(&self, text: &str) -> Result<(Id<Project>, Id<Board>), AppError> {
        let text = text.trim();
        let unknown = || {
            field(
                "memory-scope-invalid",
                "board",
                format!("there is no board {text}"),
            )
        };
        let uuid = text.parse::<Uuid>().map_err(|_| unknown())?;
        let summary = self
            .boards
            .get(Id::from_uuid(uuid))
            .await?
            .ok_or_else(unknown)?;
        Ok((summary.board.project(), summary.board.id()))
    }

    /// A board by its id; text naming none is `board-not-found` as on the routes, echoed cut.
    pub async fn named_board(&self, text: &str) -> Result<(Id<Project>, Id<Board>), AppError> {
        const ECHO_MAX: usize = 64;
        let text = text.trim();
        let missing = || {
            let echoed: String = text.chars().take(ECHO_MAX).collect();
            let more = if text.chars().count() > ECHO_MAX {
                "..."
            } else {
                ""
            };
            AppError::not_found(
                "board-not-found",
                format!("there is no board {echoed:?}{more}"),
            )
        };
        let uuid = text.parse::<Uuid>().map_err(|_| missing())?;
        let summary = self
            .boards
            .get(Id::from_uuid(uuid))
            .await?
            .ok_or_else(missing)?;
        Ok((summary.board.project(), summary.board.id()))
    }

    pub async fn scope(&self, input: &ScopeInput) -> Result<MemoryScope, AppError> {
        let project = input
            .project
            .as_deref()
            .filter(|text| !text.trim().is_empty());
        let board = input
            .board
            .as_deref()
            .filter(|text| !text.trim().is_empty());
        let refused = |name: &str, message: &str| Err(scope_refused(name, message));
        match (input.scope.as_str(), project, board) {
            ("global", None, None) => Ok(MemoryScope::Global),
            ("global", _, _) => refused("scope", "a global scope names no project or board"),
            ("project", Some(project), None) => {
                Ok(MemoryScope::Project(self.project(project).await?))
            }
            ("project", None, _) => refused("project", "a project scope needs a project"),
            ("project", Some(_), Some(_)) => refused("scope", "a project scope names no board"),
            ("board", project, Some(board)) => {
                let (owner, board) = self.board(board).await?;
                if let Some(project) = project
                    && self.project(project).await? != owner
                {
                    return refused("board", "the board belongs to another project");
                }
                Ok(MemoryScope::Board {
                    project: owner,
                    board,
                })
            }
            ("board", _, None) => refused("board", "a board scope needs a board"),
            (other, _, _) => Err(memory_invalid(&MemoryError::InvalidScope(other.to_owned()))),
        }
    }

    /// Agents see only entries in force, whatever the filter asks for.
    pub async fn list(
        &self,
        actor: &MemoryActor,
        filter: &MemoryFilter,
    ) -> Result<MemoryPage, AppError> {
        let ranked = filter.query.fts_match().is_some();
        if let Some(cursor) = filter.before
            && matches!(cursor, MemoryCursor::Ranked { .. }) != ranked
        {
            return Err(cursor_invalid());
        }
        let mut filter = filter.clone();
        filter.limit = filter.limit.clamp(1, MEMORY_PAGE_MAX);
        if filter.kind.is_none() {
            filter.kind_not = Some(MemoryKind::Journal);
        }
        if let MemoryActor::Agent { .. } = actor {
            filter.state = Some(MemoryState::Active);
            filter.in_force_at = Some(self.clock.now());
        }
        let page = self.repository.list(&filter).await?;
        if matches!(actor, MemoryActor::Agent { .. }) && !filter.query.is_empty() {
            self.note_uses(page.items.iter().map(|item| item.id));
            if page.items.is_empty() && filter.before.is_none() {
                self.note_gap(&filter.query, filter.scope);
            }
        }
        Ok(page)
    }

    /// The entries `list` shows for `actor` in `state`, counted per area.
    pub async fn counts(
        &self,
        actor: &MemoryActor,
        state: MemoryState,
    ) -> Result<Vec<AreaCount>, AppError> {
        let mut filter = MemoryFilter {
            state: Some(state),
            kind_not: Some(MemoryKind::Journal),
            ..MemoryFilter::default()
        };
        if let MemoryActor::Agent { .. } = actor {
            filter.state = Some(MemoryState::Active);
            filter.in_force_at = Some(self.clock.now());
        }
        self.repository.count_by_area(&filter).await
    }

    /// Agents read entries in force; the person reads every entry.
    pub async fn get(&self, actor: &MemoryActor, id: &str) -> Result<MemoryView, AppError> {
        let id = parse_id(id)?;
        let view = self.repository.get(id).await?.ok_or_else(|| missing(id))?;
        let visible = match actor {
            MemoryActor::Person => true,
            MemoryActor::Agent { .. } => view.entry.in_force(self.clock.now()),
        };
        if !visible {
            return Err(missing(id));
        }
        if matches!(actor, MemoryActor::Agent { .. }) {
            self.note_uses([id]);
        }
        Ok(view)
    }

    async fn stored(&self, id: Id<MemoryEntry>) -> Result<MemoryView, AppError> {
        self.repository.get(id).await?.ok_or_else(|| missing(id))
    }

    async fn draft(&self, input: &MemoryInput) -> Result<MemoryDraft, AppError> {
        // before the checks: a tag they refuse is named in their error
        refuse_tags(&input.tags).await?;
        let scope = self.scope(&input.scope).await?;
        let kind = invalid(MemoryKind::parse(&input.kind))?;
        let details = invalid(MemoryDetails::new(
            input.why.as_deref(),
            input.how_to_apply.as_deref(),
            input.description.as_deref(),
            None,
            None,
        ))?;
        let draft = invalid(MemoryDraft::new(
            scope,
            kind,
            &input.title,
            &input.body,
            &input.tags,
            input.always,
            validity(input.valid_from, input.valid_until)?,
        ))?;
        Ok(draft.with_details(details))
    }

    /// Entries of the person and of agents are active at once; agents write within a daily limit.
    pub async fn create(
        &self,
        actor: &MemoryActor,
        input: &MemoryInput,
    ) -> Result<MemoryView, AppError> {
        let mut draft = self.draft(input).await?;
        if draft.kind == MemoryKind::Journal && matches!(actor, MemoryActor::Agent { .. }) {
            return Err(journal_append_only());
        }
        refuse_secrets(draft_fields(&draft)).await?;
        let now = self.clock.now();
        let id = self.ids.next();
        let mut write = self.repository.begin(&actor.revision()).await?;
        let entry = match actor {
            MemoryActor::Person => MemoryEntry::by_person(id, draft, now),
            MemoryActor::Agent { writer } => {
                let writer = writer
                    .clone()
                    .ok_or_else(|| memory_invalid(&MemoryError::WriterUnknown))?;
                let since = Timestamp::from_millis(
                    now.as_millis().saturating_sub(MEMORY_WRITE_WINDOW_MILLIS),
                );
                // counted in the write: parallel writes cannot pass the limit together
                check_totals(write.written_by(&writer, since).await?, &draft.body)?;
                draft.details.origin_ref = OriginRef::from_writer(&writer);
                MemoryEntry::by_agent(id, draft, writer, now)
            }
        };
        let change = write.insert(&entry).await?;
        write.commit().await?;
        self.signal.notify(&change);
        self.stored(id).await
    }

    /// Applies `next` to the stored entry at `expected`; callers check the person first.
    async fn change(
        &self,
        actor: &MemoryActor,
        id: &str,
        expected: Version,
        next: impl FnOnce(&MemoryEntry, Timestamp) -> Result<MemoryEntry, AppError> + Send,
    ) -> Result<MemoryView, AppError> {
        let id = parse_id(id)?;
        let mut write = self.repository.begin(&actor.revision()).await?;
        let current = write.entry(id).await?.ok_or_else(|| missing(id))?;
        if current.record().version != expected {
            return Err(AppError::version_conflict("memory entry", id));
        }
        let updated = next(&current, self.clock.now())?;
        if updated != current {
            let change = write.update(&updated, expected).await?;
            write.commit().await?;
            self.signal.notify(&change);
        }
        self.stored(id).await
    }

    pub async fn update(
        &self,
        actor: &MemoryActor,
        id: &str,
        patch: &MemoryPatch,
        expected: Version,
    ) -> Result<MemoryView, AppError> {
        actor.require_person("editing a memory entry")?;
        if let Some(tags) = &patch.tags {
            refuse_tags(tags).await?;
        }
        let details = self.patched_details(id, patch).await?;
        let changes = MemoryChanges {
            scope: match &patch.scope {
                Some(scope) => Some(self.scope(scope).await?),
                None => None,
            },
            kind: patch
                .kind
                .as_deref()
                .map(|kind| invalid(MemoryKind::parse(kind)))
                .transpose()?,
            title: patch
                .title
                .as_deref()
                .map(|title| invalid(memory_title(title)))
                .transpose()?,
            body: patch
                .body
                .as_deref()
                .map(|body| invalid(memory_body(body)))
                .transpose()?,
            tags: patch
                .tags
                .as_deref()
                .map(|tags| invalid(memory_tags(tags)))
                .transpose()?,
            always: patch.always,
            validity: patch
                .validity
                .map(|(from, until)| validity(from, until))
                .transpose()?,
            details,
        };
        let fields = self.fields_to_scan(id, &changes).await?;
        refuse_secrets(fields).await?;
        self.change(actor, id, expected, |entry, now| {
            invalid(entry.edited(changes, now))
        })
        .await
    }

    /// The details after an edit that names some of them; none when it names none.
    async fn patched_details(
        &self,
        id: &str,
        patch: &MemoryPatch,
    ) -> Result<Option<MemoryDetails>, AppError> {
        if patch.why.is_none() && patch.how_to_apply.is_none() && patch.description.is_none() {
            return Ok(None);
        }
        let current = self.stored(parse_id(id)?).await?;
        let kept = &current.entry.record().details;
        let why = match &patch.why {
            Some(text) => invalid(memory_why(Some(text)))?,
            None => kept.why.clone(),
        };
        let how_to_apply = match &patch.how_to_apply {
            Some(text) => invalid(memory_how_to_apply(Some(text)))?,
            None => kept.how_to_apply.clone(),
        };
        let description = match &patch.description {
            Some(text) => invalid(memory_description(Some(text)))?,
            None => kept.description.clone(),
        };
        Ok(Some(MemoryDetails {
            why,
            how_to_apply,
            description,
            review_at: kept.review_at,
            origin_ref: kept.origin_ref.clone(),
        }))
    }

    /// The fields an edit scans: its own, or the whole entry when it reaches more readers.
    async fn fields_to_scan(
        &self,
        id: &str,
        changes: &MemoryChanges,
    ) -> Result<Vec<(&'static str, String)>, AppError> {
        let wider = changes.always == Some(true) || changes.scope.is_some();
        if wider {
            let current = self.stored(parse_id(id)?).await?;
            // an edit that fails its rules is reported by the write itself
            if let Ok(next) = current.entry.edited(changes.clone(), self.clock.now()) {
                return Ok(record_fields(next.record()));
            }
        }
        Ok(changes_fields(changes))
    }

    pub async fn confirm(
        &self,
        actor: &MemoryActor,
        id: &str,
        note: Option<&str>,
        expected: Version,
    ) -> Result<MemoryView, AppError> {
        let note = invalid(memory_note(note))?;
        actor.require_person("confirming a memory entry")?;
        refuse_note_secrets(note.as_deref()).await?;
        self.change(actor, id, expected, |entry, now| {
            invalid(entry.confirmed(note, now))
        })
        .await
    }

    pub async fn reject(
        &self,
        actor: &MemoryActor,
        id: &str,
        note: Option<&str>,
        expected: Version,
    ) -> Result<MemoryView, AppError> {
        let note = invalid(memory_note(note))?;
        actor.require_person("rejecting a memory entry")?;
        refuse_note_secrets(note.as_deref()).await?;
        self.change(actor, id, expected, |entry, now| {
            invalid(entry.rejected(note, now))
        })
        .await
    }

    pub async fn archive(
        &self,
        actor: &MemoryActor,
        id: &str,
        expected: Version,
    ) -> Result<MemoryView, AppError> {
        actor.require_person("archiving a memory entry")?;
        self.change(actor, id, expected, |entry, now| {
            invalid(entry.archived(now))
        })
        .await
    }

    pub async fn restore(
        &self,
        actor: &MemoryActor,
        id: &str,
        expected: Version,
    ) -> Result<MemoryView, AppError> {
        actor.require_person("restoring a memory entry")?;
        self.change(actor, id, expected, |entry, now| {
            invalid(entry.restored(now))
        })
        .await
    }

    pub async fn delete(
        &self,
        actor: &MemoryActor,
        id: &str,
        expected: Version,
    ) -> Result<(), AppError> {
        actor.require_person("deleting a memory entry")?;
        let id = parse_id(id)?;
        let mut write = self.repository.begin(&Revision::person()).await?;
        let change = write
            .delete(id, expected, self.clock.now())
            .await?
            .ok_or_else(|| missing(id))?;
        write.commit().await?;
        self.signal.notify(&change);
        Ok(())
    }

    /// The memory section of a run prompt for work in the project, on the board when known.
    pub async fn prompt_section(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
    ) -> Result<Option<String>, AppError> {
        self.section_within(project, board, SectionLimit::PROMPT)
            .await
    }

    /// The section a preview shows; it counts no use.
    pub async fn preview_section(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
    ) -> Result<Option<String>, AppError> {
        Ok(self
            .context_within(project, board, SectionLimit::PROMPT)
            .await?
            .text)
    }

    /// Like `prompt_section`, for a reader with another size limit, such as a hook.
    pub async fn section_within(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        limit: SectionLimit,
    ) -> Result<Option<String>, AppError> {
        let context = self.context_within(project, board, limit).await?;
        self.note_included(&context);
        Ok(context.text)
    }

    /// The tokens the full entries of the project's context may take.
    pub async fn budget_of(&self, project: Option<Id<Project>>) -> Result<usize, AppError> {
        Ok(match project {
            Some(project) => self.repository.context_budget(project).await?,
            None => None,
        }
        .unwrap_or(CONTEXT_BUDGET_DEFAULT))
    }

    /// The section with what went into it, built under the budget of the project.
    pub async fn context_within(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        limit: SectionLimit,
    ) -> Result<MemoryContext, AppError> {
        let now = self.clock.now();
        let budget = self.budget_of(project).await?;
        let views = self.repository.prompt_entries(project, board, now).await?;
        let unlisted = self.repository.prompt_unlisted(project, board, now).await?;
        let labels = views
            .iter()
            .map(|view| {
                let record = view.entry.record();
                scope_label(record.id, record.scope, view.project_key.as_deref())
            })
            .collect::<Result<Vec<String>, AppError>>()?;
        let entries: Vec<SectionEntry<'_>> = views
            .iter()
            .zip(&labels)
            .map(|(view, scope)| SectionEntry {
                entry: &view.entry,
                scope,
            })
            .collect();
        Ok(memory_context_beyond(
            &entries, now, limit, budget, unlisted,
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicI64, Ordering};

    use nullradix_domain::{
        Board, BoardName, CheckoutPath, Project, ProjectKey, ProjectName, Runner, Timestamp,
    };
    use parking_lot::Mutex;

    use super::*;
    use crate::boards::BoardSummary;
    use crate::{ChangeOp, Entity, ErrorKind};

    #[test]
    fn cursors_of_both_orders_read_back_as_written() {
        let cursors = [
            MemoryCursor::Changed {
                updated_at: Timestamp::from_millis(1_764_000_000_123),
                seq: 42,
            },
            MemoryCursor::Changed {
                updated_at: Timestamp::from_millis(-5),
                seq: 1,
            },
            MemoryCursor::Ranked {
                rank: (-1.5_f64).to_bits(),
                seq: 7,
            },
            MemoryCursor::Ranked {
                rank: 0.25_f64.to_bits(),
                seq: i64::MAX,
            },
        ];
        for cursor in cursors {
            assert_eq!(MemoryCursor::parse(&cursor.encode()).unwrap(), cursor);
        }
        assert_eq!(
            MemoryCursor::Ranked {
                rank: (-1.5_f64).to_bits(),
                seq: 7
            }
            .encode(),
            "rbff8000000000000-7"
        );
        for bad in ["", "c12", "x1-2", "c-2", "rzz-1", "r1-", "c1-2.5"] {
            assert_eq!(
                MemoryCursor::parse(bad).unwrap_err().code(),
                "memory-cursor-invalid",
                "{bad:?}"
            );
        }
    }

    /// A clock the test moves.
    struct TestClock(Arc<AtomicI64>);

    impl Clock for TestClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    struct Counter(Mutex<u128>);

    impl IdGenerator for Counter {
        fn next_uuid(&self) -> Uuid {
            let mut next = self.0.lock();
            *next += 1;
            Uuid::from_u128(*next)
        }
    }

    #[derive(Default)]
    struct Rows {
        entries: Mutex<BTreeMap<Id<MemoryEntry>, MemoryEntry>>,
        seq: Mutex<i64>,
        /// The entries changed through `append`, which keeps no history.
        appends: Mutex<Vec<Id<MemoryEntry>>>,
    }

    impl Rows {
        fn change(&self, id: Id<MemoryEntry>, op: ChangeOp) -> Change {
            let mut seq = self.seq.lock();
            *seq += 1;
            Change {
                seq: *seq,
                entity: Entity::Memory,
                entity_id: id.as_uuid(),
                op,
                at: Timestamp::from_millis(1_000),
            }
        }
    }

    struct Write(Arc<Rows>, Vec<MemoryEntry>, Vec<Id<MemoryEntry>>);

    #[async_trait]
    impl MemoryWrite for Write {
        async fn entry(&mut self, id: Id<MemoryEntry>) -> Result<Option<MemoryEntry>, AppError> {
            Ok(self.0.entries.lock().get(&id).cloned())
        }

        async fn written_by(
            &mut self,
            writer: &str,
            since: Timestamp,
        ) -> Result<WriteTotals, AppError> {
            let entries = self.0.entries.lock();
            let mine = entries.values().filter(|entry| {
                let record = entry.record();
                record.proposed_by.as_deref() == Some(writer) && record.created_at > since
            });
            Ok(
                mine.fold(WriteTotals::default(), |totals, entry| WriteTotals {
                    count: totals.count + 1,
                    bytes: totals.bytes + entry.record().body.len() as u64,
                }),
            )
        }

        async fn insert(&mut self, entry: &MemoryEntry) -> Result<Change, AppError> {
            self.1.push(entry.clone());
            Ok(self.0.change(entry.id(), ChangeOp::Insert))
        }

        async fn update(
            &mut self,
            entry: &MemoryEntry,
            previous: Version,
        ) -> Result<Change, AppError> {
            let stored = self.0.entries.lock().get(&entry.id()).cloned();
            if stored.map(|stored| stored.record().version) != Some(previous) {
                return Err(AppError::version_conflict("memory entry", entry.id()));
            }
            self.1.push(entry.clone());
            Ok(self.0.change(entry.id(), ChangeOp::Update))
        }

        async fn delete(
            &mut self,
            id: Id<MemoryEntry>,
            _expected: Version,
            _at: Timestamp,
        ) -> Result<Option<Change>, AppError> {
            if !self.0.entries.lock().contains_key(&id) {
                return Ok(None);
            }
            self.2.push(id);
            Ok(Some(self.0.change(id, ChangeOp::Delete)))
        }

        async fn source_entry(
            &mut self,
            _source: Id<MemorySource>,
            _path: &str,
        ) -> Result<Option<MemoryEntry>, AppError> {
            unreachable!()
        }

        async fn source_exists(&mut self, _source: Id<MemorySource>) -> Result<bool, AppError> {
            unreachable!()
        }

        async fn journal_day(
            &mut self,
            project: Id<Project>,
            day: &str,
        ) -> Result<Option<MemoryEntry>, AppError> {
            Ok(self
                .0
                .entries
                .lock()
                .values()
                .find(|entry| {
                    let record = entry.record();
                    record.kind == MemoryKind::Journal
                        && record.scope == MemoryScope::Project(project)
                        && record.title == day
                })
                .cloned())
        }

        async fn append(
            &mut self,
            entry: &MemoryEntry,
            previous: Version,
        ) -> Result<Change, AppError> {
            self.0.appends.lock().push(entry.id());
            self.update(entry, previous).await
        }

        async fn commit(self: Box<Self>) -> Result<(), AppError> {
            let mut entries = self.0.entries.lock();
            for entry in self.1 {
                entries.insert(entry.id(), entry);
            }
            for id in self.2 {
                entries.remove(&id);
            }
            Ok(())
        }
    }

    struct Repo(Arc<Rows>);

    #[async_trait]
    impl MemoryRepository for Repo {
        async fn begin(&self, _revision: &Revision) -> Result<Box<dyn MemoryWrite>, AppError> {
            Ok(Box::new(Write(self.0.clone(), Vec::new(), Vec::new())))
        }

        async fn get(&self, id: Id<MemoryEntry>) -> Result<Option<MemoryView>, AppError> {
            Ok(self
                .0
                .entries
                .lock()
                .get(&id)
                .cloned()
                .map(|entry| MemoryView {
                    entry,
                    project_key: None,
                }))
        }

        async fn list(&self, filter: &MemoryFilter) -> Result<MemoryPage, AppError> {
            let items: Vec<MemorySummary> = self
                .0
                .entries
                .lock()
                .values()
                .filter(|entry| {
                    filter
                        .state
                        .is_none_or(|state| entry.record().state == state)
                        && filter.in_force_at.is_none_or(|now| entry.in_force(now))
                })
                .take(filter.limit as usize)
                .map(|entry| {
                    let record = entry.record();
                    MemorySummary {
                        id: record.id,
                        scope: record.scope,
                        project_key: None,
                        kind: record.kind,
                        state: record.state,
                        title: record.title.clone(),
                        excerpt: record.body.clone(),
                        summary: nullradix_domain::memory_summary(&record.body),
                        tags: record.tags.clone(),
                        always: record.always,
                        origin: record.origin,
                        proposed_by: record.proposed_by.clone(),
                        source_path: record.source.as_ref().map(|source| source.path.clone()),
                        validity: record.validity,
                        updated_at: record.updated_at,
                        version: record.version,
                        snippet: None,
                    }
                })
                .collect();
            Ok(MemoryPage { items, next: None })
        }

        async fn count_by_area(&self, filter: &MemoryFilter) -> Result<Vec<AreaCount>, AppError> {
            let count = self
                .0
                .entries
                .lock()
                .values()
                .filter(|entry| {
                    filter
                        .state
                        .is_none_or(|state| entry.record().state == state)
                        && filter.in_force_at.is_none_or(|now| entry.in_force(now))
                })
                .count() as u64;
            Ok(vec![AreaCount {
                project_key: None,
                count,
            }])
        }

        async fn context_budget(&self, _project: Id<Project>) -> Result<Option<usize>, AppError> {
            Ok(None)
        }

        async fn set_context_budget(
            &self,
            _project: Id<Project>,
            _budget: Option<usize>,
            _at: Timestamp,
        ) -> Result<Option<Change>, AppError> {
            unreachable!()
        }

        async fn prompt_entries(
            &self,
            project: Option<Id<Project>>,
            board: Option<Id<Board>>,
            _now: Timestamp,
        ) -> Result<Vec<MemoryView>, AppError> {
            Ok(self
                .0
                .entries
                .lock()
                .values()
                .filter(|entry| match entry.record().scope {
                    MemoryScope::Global => true,
                    MemoryScope::Project(own) => project == Some(own),
                    MemoryScope::Board { board: own, .. } => board == Some(own),
                })
                .map(|entry| MemoryView {
                    entry: entry.clone(),
                    project_key: Some(String::from("ARC")),
                })
                .collect())
        }

        async fn prompt_unlisted(
            &self,
            _project: Option<Id<Project>>,
            _board: Option<Id<Board>>,
            _now: Timestamp,
        ) -> Result<usize, AppError> {
            Ok(0)
        }

        async fn source_files(
            &self,
            _source: Id<MemorySource>,
        ) -> Result<Vec<SourceFileState>, AppError> {
            unreachable!()
        }

        async fn export_entries(&self, _scope: ScopeFilter) -> Result<Vec<MemoryView>, AppError> {
            unreachable!()
        }

        async fn graph_nodes(
            &self,
            _filter: &GraphFilter,
            _limit: usize,
        ) -> Result<GraphRows, AppError> {
            unreachable!()
        }

        async fn graph_lookup(
            &self,
            _filter: &GraphFilter,
            _limit: usize,
        ) -> Result<GraphLookup, AppError> {
            unreachable!()
        }

        async fn bodies(
            &self,
            _ids: &[Id<MemoryEntry>],
        ) -> Result<Vec<(Id<MemoryEntry>, String)>, AppError> {
            unreachable!()
        }

        async fn versions(
            &self,
            _id: Id<MemoryEntry>,
            _before: Option<Version>,
            _limit: u32,
        ) -> Result<VersionPage, AppError> {
            unreachable!()
        }

        async fn version(
            &self,
            _id: Id<MemoryEntry>,
            _version: Version,
        ) -> Result<Option<VersionDetail>, AppError> {
            unreachable!()
        }

        async fn prune_history(&self, _now: Timestamp) -> Result<u64, AppError> {
            unreachable!()
        }
    }

    struct Projects(Project);

    #[async_trait]
    impl ProjectRepository for Projects {
        async fn insert(&self, _project: &Project) -> Result<Change, AppError> {
            unreachable!()
        }
        async fn list(&self) -> Result<Vec<Project>, AppError> {
            Ok(vec![self.0.clone()])
        }
        async fn get(&self, id: Id<Project>) -> Result<Option<Project>, AppError> {
            Ok((id == self.0.id()).then(|| self.0.clone()))
        }
        async fn update(&self, _project: &Project, _expected: Version) -> Result<Change, AppError> {
            unreachable!()
        }
        async fn set_remote_url(
            &self,
            _id: Id<Project>,
            _remote_url: &str,
            _at: Timestamp,
        ) -> Result<Option<Change>, AppError> {
            unreachable!()
        }
        async fn delete(
            &self,
            _id: Id<Project>,
            _expected: Version,
            _at: Timestamp,
        ) -> Result<Change, AppError> {
            unreachable!()
        }
    }

    struct Boards(Board);

    #[async_trait]
    impl BoardRepository for Boards {
        async fn insert(&self, _board: &Board) -> Result<Change, AppError> {
            unreachable!()
        }
        async fn list(&self, _project: Option<Id<Project>>) -> Result<Vec<BoardSummary>, AppError> {
            unreachable!()
        }
        async fn get(&self, id: Id<Board>) -> Result<Option<BoardSummary>, AppError> {
            Ok((id == self.0.id()).then(|| BoardSummary {
                board: self.0.clone(),
                project_key: String::from("ARC"),
                owner_name: String::from("me"),
                repository_name: None,
                open_tickets: 0,
            }))
        }
        async fn update(&self, _board: &Board, _expected: Version) -> Result<Change, AppError> {
            unreachable!()
        }
        async fn list_by_checkout(
            &self,
            _runner: Id<Runner>,
            _key: &CheckoutPath,
        ) -> Result<Vec<BoardSummary>, AppError> {
            unreachable!()
        }
    }

    const PROJECT: u128 = 0x100;
    const BOARD: u128 = 0x200;

    const START: i64 = 1_000;

    fn service() -> MemoryService {
        service_over(Arc::new(Rows::default()), Arc::new(AtomicI64::new(START)))
    }

    /// A service over `rows` whose clock reads `clock`.
    fn service_over(rows: Arc<Rows>, clock: Arc<AtomicI64>) -> MemoryService {
        let now = Timestamp::from_millis(1);
        let project = Project::new(
            Id::from_uuid(Uuid::from_u128(PROJECT)),
            ProjectKey::parse("ARC").unwrap(),
            ProjectName::parse("Arc").unwrap(),
            now,
        );
        let board = Board::new(
            Id::from_uuid(Uuid::from_u128(BOARD)),
            project.id(),
            BoardName::parse("Main").unwrap(),
            Id::from_uuid(Uuid::from_u128(0x300)),
            now,
        );
        MemoryService::new(
            Arc::new(Repo(rows)),
            Arc::new(Projects(project)),
            Arc::new(Boards(board)),
            Arc::new(TestClock(clock)),
            Arc::new(Counter(Mutex::new(0))),
            ChangeSignal::new(),
        )
    }

    fn input(kind: &str, always: bool) -> MemoryInput {
        MemoryInput {
            scope: ScopeInput {
                scope: String::from("global"),
                ..ScopeInput::default()
            },
            kind: kind.to_owned(),
            title: String::from("Use WAL"),
            body: String::from("Always WAL mode."),
            tags: vec![String::from("Store")],
            always,
            ..MemoryInput::default()
        }
    }

    fn agent() -> MemoryActor {
        agent_named("run:r1")
    }

    fn agent_named(writer: &str) -> MemoryActor {
        MemoryActor::Agent {
            writer: Some(writer.to_owned()),
        }
    }

    /// Puts an entry into `rows` as agents proposed them before they wrote at once.
    fn leave_a_proposal(rows: &Rows, writer: &str) -> Id<MemoryEntry> {
        let draft = MemoryDraft::new(
            MemoryScope::Global,
            MemoryKind::Rule,
            "Left over",
            "Waits for a decision.",
            &[] as &[&str],
            false,
            Validity::default(),
        )
        .unwrap();
        let id = Id::from_uuid(Uuid::from_u128(0xdead));
        let mut record =
            MemoryEntry::by_agent(id, draft, writer.to_owned(), Timestamp::from_millis(1))
                .record()
                .clone();
        record.state = MemoryState::Proposed;
        rows.entries.lock().insert(id, MemoryEntry::restore(record));
        id
    }

    #[tokio::test]
    async fn the_person_writes_active_entries() {
        let memory = service();
        let view = memory
            .create(&MemoryActor::Person, &input("rule", true))
            .await
            .unwrap();
        let record = view.entry.record();
        assert_eq!(record.state, MemoryState::Active);
        assert_eq!(record.origin, MemoryOrigin::Person);
        assert_eq!(record.tags, ["store"]);
    }

    #[tokio::test]
    async fn agents_write_entries_of_every_kind_active_at_once_also_always_ones() {
        let memory = service();
        for kind in [
            "rule",
            "constraint",
            "decision",
            "knowledge",
            "doc",
            "experience",
        ] {
            for always in [false, true] {
                let view = memory.create(&agent(), &input(kind, always)).await.unwrap();
                let record = view.entry.record();
                assert_eq!(record.state, MemoryState::Active, "{kind} {always}");
                assert_eq!(record.always, always, "{kind} {always}");
                assert_eq!(record.origin, MemoryOrigin::Agent);
                assert_eq!(record.proposed_by.as_deref(), Some("run:r1"));
            }
        }
        let section = memory.prompt_section(None, None).await.unwrap().unwrap();
        assert!(section.contains("Use WAL"), "{section}");
    }

    #[tokio::test]
    async fn agents_cannot_decide_edit_or_delete() {
        let memory = service();
        let view = memory
            .create(&agent(), &input("rule", false))
            .await
            .unwrap();
        let id = view.entry.id().to_string();
        let version = view.entry.record().version;
        let refusals = [
            memory.confirm(&agent(), &id, None, version).await.err(),
            memory.reject(&agent(), &id, None, version).await.err(),
            memory
                .update(&agent(), &id, &MemoryPatch::default(), version)
                .await
                .err(),
            memory.archive(&agent(), &id, version).await.err(),
            memory.restore(&agent(), &id, version).await.err(),
            memory.delete(&agent(), &id, version).await.err(),
        ];
        for refusal in refusals {
            assert_eq!(refusal.unwrap().code(), "decision-needs-person");
        }
        let stored = memory.get(&MemoryActor::Person, &id).await.unwrap();
        assert_eq!(stored.entry.record().state, MemoryState::Active);
        assert_eq!(stored.entry.record().version, version);
    }

    #[tokio::test]
    async fn the_person_edits_archives_and_restores_what_an_agent_wrote() {
        let memory = service();
        let view = memory.create(&agent(), &input("rule", true)).await.unwrap();
        let id = view.entry.id().to_string();
        let edited = memory
            .update(
                &MemoryActor::Person,
                &id,
                &MemoryPatch {
                    title: Some(String::from("Better")),
                    always: Some(false),
                    ..MemoryPatch::default()
                },
                view.entry.record().version,
            )
            .await
            .unwrap();
        assert_eq!(edited.entry.record().title, "Better");
        assert!(!edited.entry.record().always);
        let archived = memory
            .archive(&MemoryActor::Person, &id, edited.entry.record().version)
            .await
            .unwrap();
        assert_eq!(archived.entry.record().state, MemoryState::Archived);
        assert_eq!(
            memory.get(&agent(), &id).await.unwrap_err().code(),
            "memory-not-found"
        );
        let restored = memory
            .restore(&MemoryActor::Person, &id, archived.entry.record().version)
            .await
            .unwrap();
        assert_eq!(restored.entry.record().state, MemoryState::Active);
        assert_eq!(
            restored.entry.record().proposed_by.as_deref(),
            Some("run:r1")
        );
        assert!(memory.get(&agent(), &id).await.is_ok());
    }

    #[tokio::test]
    async fn a_proposal_left_from_before_is_still_decided_by_the_person_only() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows.clone(), Arc::new(AtomicI64::new(START)));
        let id = leave_a_proposal(&rows, "run:r1").to_string();
        let version = Version::INITIAL;
        // neither its writer nor another agent reads it
        for reader in [agent(), agent_named("run:r2")] {
            assert_eq!(
                memory.get(&reader, &id).await.unwrap_err().code(),
                "memory-not-found"
            );
        }
        assert_eq!(
            memory
                .confirm(&agent(), &id, None, version)
                .await
                .unwrap_err()
                .code(),
            "decision-needs-person"
        );
        let confirmed = memory
            .confirm(&MemoryActor::Person, &id, Some("ok"), version)
            .await
            .unwrap();
        assert_eq!(confirmed.entry.record().state, MemoryState::Active);
        assert_eq!(
            confirmed.entry.record().decision_note.as_deref(),
            Some("ok")
        );
        assert!(memory.get(&agent_named("run:r2"), &id).await.is_ok());
    }

    #[tokio::test]
    async fn decisions_check_version_and_state() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows.clone(), Arc::new(AtomicI64::new(START)));
        let id = leave_a_proposal(&rows, "run:r1").to_string();
        let stale = memory
            .confirm(&MemoryActor::Person, &id, None, Version::INITIAL.next())
            .await
            .unwrap_err();
        assert_eq!(stale.code(), "version-conflict");
        let rejected = memory
            .reject(&MemoryActor::Person, &id, None, Version::INITIAL)
            .await
            .unwrap();
        let again = memory
            .confirm(
                &MemoryActor::Person,
                &id,
                None,
                rejected.entry.record().version,
            )
            .await
            .unwrap_err();
        assert_eq!(again.code(), "memory-state-conflict");
        assert_eq!(again.kind(), ErrorKind::Conflict);
    }

    #[tokio::test]
    async fn scopes_resolve_projects_by_key_or_id_and_boards_by_id() {
        let memory = service();
        let project = Id::<Project>::from_uuid(Uuid::from_u128(PROJECT));
        let board = Id::<Board>::from_uuid(Uuid::from_u128(BOARD));
        let scope = |scope: &str, project: Option<&str>, board: Option<&str>| ScopeInput {
            scope: scope.to_owned(),
            project: project.map(str::to_owned),
            board: board.map(str::to_owned),
        };
        assert_eq!(
            memory
                .scope(&scope("project", Some("arc"), None))
                .await
                .unwrap(),
            MemoryScope::Project(project)
        );
        assert_eq!(
            memory
                .scope(&scope("project", Some(&project.to_string()), None))
                .await
                .unwrap(),
            MemoryScope::Project(project)
        );
        assert_eq!(
            memory
                .scope(&scope("board", None, Some(&board.to_string())))
                .await
                .unwrap(),
            MemoryScope::Board { project, board }
        );
        for (input, field_name) in [
            (scope("project", None, None), "project"),
            (scope("project", Some("NOPE"), None), "project"),
            (scope("board", None, Some("x")), "board"),
            (scope("global", Some("ARC"), None), "scope"),
            (scope("team", None, None), "scope"),
        ] {
            let error = memory.scope(&input).await.unwrap_err();
            assert_eq!(error.code(), "memory-scope-invalid", "{input:?}");
            assert_eq!(error.fields()[0].field, field_name, "{input:?}");
        }
    }

    #[tokio::test]
    async fn bad_fields_name_the_field() {
        let memory = service();
        let mut bad = input("rule", false);
        bad.title = String::from(" ");
        let error = memory.create(&MemoryActor::Person, &bad).await.unwrap_err();
        assert_eq!(error.code(), "memory-title-invalid");
        assert_eq!(error.fields()[0].field, "title");
        let mut bad = input("idea", false);
        bad.kind = String::from("idea");
        assert_eq!(
            memory
                .create(&MemoryActor::Person, &bad)
                .await
                .unwrap_err()
                .code(),
            "memory-kind-invalid"
        );
        let mut bad = input("rule", false);
        bad.valid_from = Some(5);
        bad.valid_until = Some(5);
        assert_eq!(
            memory
                .create(&MemoryActor::Person, &bad)
                .await
                .unwrap_err()
                .code(),
            "memory-validity-invalid"
        );
    }

    #[tokio::test]
    async fn agents_read_the_entries_in_force_of_every_writer() {
        let memory = service();
        let own = memory
            .create(&agent(), &input("rule", false))
            .await
            .unwrap();
        let own_id = own.entry.id().to_string();
        assert!(memory.get(&agent(), &own_id).await.is_ok());
        let other = agent_named("run:r2");
        assert!(memory.get(&other, &own_id).await.is_ok());
        let active = memory
            .create(&MemoryActor::Person, &input("doc", false))
            .await
            .unwrap();
        let active_id = active.entry.id().to_string();
        assert!(memory.get(&other, &active_id).await.is_ok());
        memory
            .archive(
                &MemoryActor::Person,
                &active_id,
                active.entry.record().version,
            )
            .await
            .unwrap();
        assert_eq!(
            memory.get(&other, &active_id).await.unwrap_err().code(),
            "memory-not-found"
        );
        assert!(memory.get(&MemoryActor::Person, &active_id).await.is_ok());
    }

    #[tokio::test]
    async fn agents_list_only_entries_in_force() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows.clone(), Arc::new(AtomicI64::new(START)));
        leave_a_proposal(&rows, "run:r1");
        memory
            .create(&agent(), &input("rule", false))
            .await
            .unwrap();
        memory
            .create(&MemoryActor::Person, &input("doc", false))
            .await
            .unwrap();
        let everything = MemoryFilter {
            limit: 50,
            ..MemoryFilter::default()
        };
        let person = memory
            .list(&MemoryActor::Person, &everything)
            .await
            .unwrap();
        assert_eq!(person.items.len(), 3);
        let asking = MemoryFilter {
            state: Some(MemoryState::Proposed),
            ..everything
        };
        let seen = memory.list(&agent(), &asking).await.unwrap();
        let states: Vec<MemoryState> = seen.items.iter().map(|item| item.state).collect();
        assert_eq!(states, [MemoryState::Active, MemoryState::Active]);
    }

    #[tokio::test]
    async fn counts_follow_what_the_actor_may_list() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows.clone(), Arc::new(AtomicI64::new(START)));
        leave_a_proposal(&rows, "run:r1");
        memory
            .create(&agent(), &input("rule", false))
            .await
            .unwrap();
        memory
            .create(&MemoryActor::Person, &input("doc", false))
            .await
            .unwrap();
        let counted = |actor: MemoryActor, state: MemoryState| {
            let memory = &memory;
            async move {
                let counts = memory.counts(&actor, state).await.unwrap();
                counts.iter().map(|area| area.count).sum::<u64>()
            }
        };
        assert_eq!(counted(MemoryActor::Person, MemoryState::Active).await, 2);
        assert_eq!(counted(MemoryActor::Person, MemoryState::Proposed).await, 1);
        assert_eq!(counted(MemoryActor::Person, MemoryState::Archived).await, 0);
        // an agent sees only entries in force, whatever it asks for
        assert_eq!(counted(agent(), MemoryState::Proposed).await, 2);
        assert_eq!(counted(agent(), MemoryState::Archived).await, 2);
    }

    #[tokio::test]
    async fn an_agent_without_a_run_or_session_reads_but_cannot_write() {
        let memory = service();
        let nobody = MemoryActor::Agent { writer: None };
        let refused = memory
            .create(&nobody, &input("experience", false))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "memory-writer-unknown");
        assert_eq!(refused.kind(), ErrorKind::Forbidden);
        let active = memory
            .create(&MemoryActor::Person, &input("doc", false))
            .await
            .unwrap();
        let id = active.entry.id().to_string();
        assert!(memory.get(&nobody, &id).await.is_ok());
        let own = memory
            .create(&agent(), &input("rule", false))
            .await
            .unwrap();
        assert!(
            memory
                .get(&nobody, &own.entry.id().to_string())
                .await
                .is_ok()
        );
    }

    async fn write_to_the_limit(memory: &MemoryService, writer: &MemoryActor) {
        for _ in 0..MEMORY_WRITES_MAX {
            memory.create(writer, &input("rule", false)).await.unwrap();
        }
    }

    #[tokio::test]
    async fn writes_stop_at_the_count_of_a_writer_per_day() {
        let memory = service();
        write_to_the_limit(&memory, &agent()).await;
        let refused = memory
            .create(&agent(), &input("rule", false))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "memory-write-limit");
        assert_eq!(refused.kind(), ErrorKind::Conflict);
        // other writers and the person are not held by it, a session of Claude Code counts as one
        for other in [
            agent_named("run:r2"),
            agent_named("session:s1"),
            agent_named("claude-code:ARC"),
            MemoryActor::Person,
        ] {
            assert!(memory.create(&other, &input("rule", false)).await.is_ok());
        }
    }

    #[tokio::test]
    async fn archiving_or_rejecting_entries_does_not_free_the_day() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows, Arc::new(AtomicI64::new(START)));
        let first = memory
            .create(&agent(), &input("rule", false))
            .await
            .unwrap();
        for _ in 1..MEMORY_WRITES_MAX {
            memory
                .create(&agent(), &input("rule", false))
                .await
                .unwrap();
        }
        memory
            .archive(
                &MemoryActor::Person,
                &first.entry.id().to_string(),
                first.entry.record().version,
            )
            .await
            .unwrap();
        assert_eq!(
            memory
                .create(&agent(), &input("rule", false))
                .await
                .unwrap_err()
                .code(),
            "memory-write-limit"
        );
    }

    #[tokio::test]
    async fn the_day_slides_and_frees_a_writer_after_twenty_four_hours() {
        let clock = Arc::new(AtomicI64::new(START));
        let memory = service_over(Arc::new(Rows::default()), clock.clone());
        write_to_the_limit(&memory, &agent()).await;
        // a write counts for a whole day: one millisecond short of it the writer is still held
        clock.store(START + MEMORY_WRITE_WINDOW_MILLIS - 1, Ordering::SeqCst);
        assert_eq!(
            memory
                .create(&agent(), &input("rule", false))
                .await
                .unwrap_err()
                .code(),
            "memory-write-limit"
        );
        clock.store(START + MEMORY_WRITE_WINDOW_MILLIS, Ordering::SeqCst);
        assert!(memory.create(&agent(), &input("rule", false)).await.is_ok());
    }

    #[tokio::test]
    async fn writes_stop_at_the_size_of_a_writer_per_day() {
        let memory = service();
        let big = agent_named("run:big");
        let mut large = input("doc", false);
        large.body = "x".repeat(nullradix_domain::MEMORY_BODY_MAX);
        let fit = usize::try_from(MEMORY_WRITE_BYTES_MAX).unwrap() / large.body.len();
        for _ in 0..fit {
            memory.create(&big, &large).await.unwrap();
        }
        let over = memory.create(&big, &large).await.unwrap_err();
        assert_eq!(over.code(), "memory-write-limit");
        assert_eq!(over.kind(), ErrorKind::Conflict);
        // the byte limit is met exactly, so no text is left to write
        let short = memory
            .create(&big, &input("rule", false))
            .await
            .unwrap_err();
        assert_eq!(short.code(), "memory-write-limit");
    }

    /// A GitHub token built from parts, so that no source line looks like one.
    fn token() -> String {
        ["ghp", "_", "R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx"].concat()
    }

    fn with_secret(field: &str) -> MemoryInput {
        let mut write = input("rule", false);
        match field {
            "title" => write.title = format!("Use {}", token()),
            "body" => write.body = format!("The token is {}", token()),
            _ => write.tags = vec![token()],
        }
        write
    }

    fn mentions_the_token(error: &AppError) -> bool {
        let shown = format!("{error} {error:?} {:?}", error.fields()).to_ascii_lowercase();
        shown.contains("r7kp2mxq9")
    }

    #[tokio::test]
    async fn a_secret_is_refused_for_the_person_and_for_agents_naming_the_field() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows.clone(), Arc::new(AtomicI64::new(START)));
        for actor in [MemoryActor::Person, agent()] {
            for field in ["title", "body", "tags"] {
                let error = memory
                    .create(&actor, &with_secret(field))
                    .await
                    .unwrap_err();
                assert_eq!(error.code(), "memory-secret", "{field}");
                assert_eq!(error.fields()[0].field, field);
                assert!(!mentions_the_token(&error), "{field}");
            }
        }
        assert!(rows.entries.lock().is_empty());
    }

    fn detailed(why: &str, how: &str, description: &str) -> MemoryInput {
        MemoryInput {
            why: Some(why.to_owned()),
            how_to_apply: Some(how.to_owned()),
            description: Some(description.to_owned()),
            ..input("rule", false)
        }
    }

    #[tokio::test]
    async fn a_write_keeps_why_how_to_apply_and_description_and_a_person_names_no_origin() {
        let memory = service();
        let view = memory
            .create(
                &MemoryActor::Person,
                &detailed(" Reads block \n", "On new stores.", "WAL for every store"),
            )
            .await
            .unwrap();
        let details = &view.entry.record().details;
        assert_eq!(details.why.as_deref(), Some("Reads block"));
        assert_eq!(details.how_to_apply.as_deref(), Some("On new stores."));
        assert_eq!(details.description.as_deref(), Some("WAL for every store"));
        assert_eq!(details.origin_ref, None);
        let blank = memory
            .create(&MemoryActor::Person, &detailed(" ", "", "  "))
            .await
            .unwrap();
        assert_eq!(blank.entry.record().details, MemoryDetails::default());
    }

    #[tokio::test]
    async fn an_agent_write_records_its_run_or_session_as_the_origin() {
        let memory = service();
        for (writer, origin) in [
            ("run:r1", Some("run:r1")),
            ("session:s9", Some("session:s9")),
            ("claude-code:ARC", None),
        ] {
            let view = memory
                .create(&agent_named(writer), &detailed("w", "h", "d"))
                .await
                .unwrap();
            let record = view.entry.record();
            assert_eq!(
                record.details.origin_ref.as_ref().map(ToString::to_string),
                origin.map(str::to_owned),
                "{writer}"
            );
            assert_eq!(record.details.why.as_deref(), Some("w"));
        }
    }

    #[tokio::test]
    async fn bad_why_how_to_apply_and_description_are_named_field_problems() {
        let memory = service();
        let cases = [
            (
                detailed(&"w".repeat(4097), "", ""),
                "memory-why-invalid",
                "why",
            ),
            (
                detailed("", &"h".repeat(4097), ""),
                "memory-how-to-apply-invalid",
                "howToApply",
            ),
            (
                detailed("", "", "two\nlines"),
                "memory-description-invalid",
                "description",
            ),
            (
                detailed("", "", &"d".repeat(301)),
                "memory-description-invalid",
                "description",
            ),
        ];
        for (write, code, field) in cases {
            let error = memory
                .create(&MemoryActor::Person, &write)
                .await
                .unwrap_err();
            assert_eq!(error.code(), code);
            assert_eq!(error.fields()[0].field, field);
        }
    }

    #[tokio::test]
    async fn an_edit_sets_clears_and_keeps_the_details_one_by_one() {
        let memory = service();
        let view = memory
            .create(
                &agent_named("run:r1"),
                &detailed("why one", "how one", "desc one"),
            )
            .await
            .unwrap();
        let id = view.entry.id().to_string();
        let version = view.entry.record().version;
        let patch = MemoryPatch {
            why: Some(String::from("why two")),
            how_to_apply: Some(String::from("  ")),
            ..MemoryPatch::default()
        };
        let edited = memory
            .update(&MemoryActor::Person, &id, &patch, version)
            .await
            .unwrap();
        let details = &edited.entry.record().details;
        assert_eq!(details.why.as_deref(), Some("why two"));
        assert_eq!(details.how_to_apply, None);
        assert_eq!(details.description.as_deref(), Some("desc one"));
        // the origin of the agent stays with the entry
        assert_eq!(
            details.origin_ref.as_ref().map(ToString::to_string),
            Some(String::from("run:r1"))
        );
        let bad = MemoryPatch {
            description: Some(String::from("a\nb")),
            ..MemoryPatch::default()
        };
        let error = memory
            .update(
                &MemoryActor::Person,
                &id,
                &bad,
                edited.entry.record().version,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-description-invalid");
        // an edit of other fields leaves the details alone
        let other = MemoryPatch {
            title: Some(String::from("Renamed")),
            ..MemoryPatch::default()
        };
        let renamed = memory
            .update(
                &MemoryActor::Person,
                &id,
                &other,
                edited.entry.record().version,
            )
            .await
            .unwrap();
        assert_eq!(renamed.entry.record().details, *details);
    }

    #[tokio::test]
    async fn a_secret_in_why_how_to_apply_or_description_is_refused_on_write_and_edit() {
        let memory = service();
        let secret = format!("the token is {}", token());
        for (write, field) in [
            (detailed(&secret, "", ""), "why"),
            (detailed("", &secret, ""), "howToApply"),
            (detailed("", "", &secret), "description"),
        ] {
            let error = memory.create(&agent(), &write).await.unwrap_err();
            assert_eq!(error.code(), "memory-secret", "{field}");
            assert_eq!(error.fields()[0].field, field);
            assert!(!mentions_the_token(&error), "{field}");
        }
        let view = memory
            .create(&MemoryActor::Person, &input("rule", false))
            .await
            .unwrap();
        let patch = MemoryPatch {
            why: Some(secret),
            ..MemoryPatch::default()
        };
        let error = memory
            .update(
                &MemoryActor::Person,
                &view.entry.id().to_string(),
                &patch,
                view.entry.record().version,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-secret");
        assert_eq!(error.fields()[0].field, "why");
    }

    #[tokio::test]
    async fn an_edit_that_widens_an_entry_scans_the_details_it_keeps() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows.clone(), Arc::new(AtomicI64::new(START)));
        let view = memory
            .create(&MemoryActor::Person, &input("rule", false))
            .await
            .unwrap();
        // a secret that was stored before the scan existed
        let mut record = view.entry.record().clone();
        record.details.why = Some(format!("old key {}", token()));
        let id = record.id;
        rows.entries.lock().insert(id, MemoryEntry::restore(record));
        let widen = MemoryPatch {
            always: Some(true),
            ..MemoryPatch::default()
        };
        let error = memory
            .update(
                &MemoryActor::Person,
                &id.to_string(),
                &widen,
                view.entry.record().version,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-secret");
        assert_eq!(error.fields()[0].field, "why");
    }

    #[tokio::test]
    async fn an_edit_or_a_note_with_a_secret_is_refused_one_without_is_not() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows.clone(), Arc::new(AtomicI64::new(START)));
        let view = memory
            .create(&MemoryActor::Person, &input("rule", false))
            .await
            .unwrap();
        let id = view.entry.id().to_string();
        let version = view.entry.record().version;
        let patch = MemoryPatch {
            body: Some(format!("see {}", token())),
            ..MemoryPatch::default()
        };
        let error = memory
            .update(&MemoryActor::Person, &id, &patch, version)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-secret");
        assert_eq!(error.fields()[0].field, "body");
        assert!(!mentions_the_token(&error));
        let stored = memory.get(&MemoryActor::Person, &id).await.unwrap();
        assert_eq!(stored.entry.record().body, "Always WAL mode.");
        assert_eq!(stored.entry.record().version, version);
        // a field the edit leaves alone is not scanned again
        let kept = MemoryPatch {
            always: Some(true),
            ..MemoryPatch::default()
        };
        assert!(
            memory
                .update(&MemoryActor::Person, &id, &kept, version)
                .await
                .is_ok()
        );
        let proposal = leave_a_proposal(&rows, "run:r1").to_string();
        let note = format!("fine, key {}", token());
        for error in [
            memory
                .confirm(
                    &MemoryActor::Person,
                    &proposal,
                    Some(&note),
                    Version::INITIAL,
                )
                .await
                .unwrap_err(),
            memory
                .reject(
                    &MemoryActor::Person,
                    &proposal,
                    Some(&note),
                    Version::INITIAL,
                )
                .await
                .unwrap_err(),
        ] {
            assert_eq!(error.code(), "memory-secret");
            assert_eq!(error.fields()[0].field, "note");
            assert!(!mentions_the_token(&error));
        }
        // an agent still gets the refusal that it may not decide
        assert_eq!(
            memory
                .confirm(&agent(), &proposal, Some(&note), Version::INITIAL)
                .await
                .unwrap_err()
                .code(),
            "decision-needs-person"
        );
    }

    #[tokio::test]
    async fn a_tag_the_checks_refuse_is_not_echoed_when_it_holds_a_secret() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows.clone(), Arc::new(AtomicI64::new(START)));
        let leaky = vec![String::from("password=Tr0ub4dor&3xKq")];
        let mut write = input("rule", false);
        write.tags.clone_from(&leaky);
        let error = memory
            .create(&MemoryActor::Person, &write)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-secret");
        assert_eq!(error.fields()[0].field, "tags");
        assert!(
            !format!("{error} {error:?}")
                .to_ascii_lowercase()
                .contains("tr0ub4dor")
        );
        // a tag that is only invalid is still reported as invalid
        write.tags = vec![String::from("two words")];
        let error = memory
            .create(&MemoryActor::Person, &write)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-tags-invalid");
        let view = memory
            .create(&MemoryActor::Person, &input("rule", false))
            .await
            .unwrap();
        let patch = MemoryPatch {
            tags: Some(leaky),
            ..MemoryPatch::default()
        };
        let error = memory
            .update(
                &MemoryActor::Person,
                &view.entry.id().to_string(),
                &patch,
                view.entry.record().version,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-secret");
        assert!(
            !format!("{error} {error:?}")
                .to_ascii_lowercase()
                .contains("tr0ub4dor")
        );
    }

    #[tokio::test]
    async fn an_edit_that_shows_an_entry_to_more_readers_scans_the_whole_entry() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows.clone(), Arc::new(AtomicI64::new(START)));
        // stored before the scan existed
        let draft = MemoryDraft::new(
            MemoryScope::Global,
            MemoryKind::Rule,
            "Old entry",
            &format!("The token is {}", token()),
            &[] as &[&str],
            false,
            Validity::default(),
        )
        .unwrap();
        let id = Id::from_uuid(Uuid::from_u128(0xbeef));
        let entry = MemoryEntry::by_person(id, draft, Timestamp::from_millis(1));
        let version = entry.record().version;
        rows.entries.lock().insert(id, entry);
        let id = id.to_string();
        for (label, patch) in [
            (
                "always",
                MemoryPatch {
                    always: Some(true),
                    ..MemoryPatch::default()
                },
            ),
            (
                "scope",
                MemoryPatch {
                    scope: Some(ScopeInput {
                        scope: String::from("global"),
                        ..ScopeInput::default()
                    }),
                    ..MemoryPatch::default()
                },
            ),
        ] {
            let error = memory
                .update(&MemoryActor::Person, &id, &patch, version)
                .await
                .unwrap_err();
            assert_eq!(error.code(), "memory-secret", "{label}");
            assert_eq!(error.fields()[0].field, "body", "{label}");
            assert!(!mentions_the_token(&error), "{label}");
        }
        // edits that do not show it to more readers leave the old text alone
        for patch in [
            MemoryPatch {
                title: Some(String::from("Renamed")),
                ..MemoryPatch::default()
            },
            MemoryPatch {
                always: Some(false),
                ..MemoryPatch::default()
            },
        ] {
            let current = memory.get(&MemoryActor::Person, &id).await.unwrap();
            let version = current.entry.record().version;
            memory
                .update(&MemoryActor::Person, &id, &patch, version)
                .await
                .unwrap();
        }
    }

    /// Local time a fixed number of minutes ahead of UTC.
    struct Ahead(i32);

    #[async_trait]
    impl LocalTime for Ahead {
        async fn offset_minutes(&self, _at: Timestamp) -> i32 {
            self.0
        }
    }

    const DAY_MS: i64 = 24 * 60 * 60 * 1000;

    #[tokio::test]
    async fn journal_lines_of_a_day_go_into_one_entry_without_history() {
        let rows = Arc::new(Rows::default());
        let clock = Arc::new(AtomicI64::new(START + 13 * 3_600_000 + 5 * 60_000));
        let memory = service_over(rows.clone(), clock.clone());
        let first = memory
            .append_journal(&agent(), "ARC", "started the\nmigration")
            .await
            .unwrap();
        assert!(first.created);
        let record = first.view.entry.record();
        assert_eq!(record.kind, MemoryKind::Journal);
        assert_eq!(record.title, "1970-01-01");
        assert_eq!(
            record.scope,
            MemoryScope::Project(Id::from_uuid(Uuid::from_u128(PROJECT)))
        );
        assert_eq!(record.proposed_by.as_deref(), Some("run:r1"));
        assert!(!record.always);
        assert_eq!(record.body, "- 13:05 run:r1: started the migration");
        clock.fetch_add(60_000, Ordering::SeqCst);
        let second = memory
            .append_journal(&agent_named("session:s2"), "arc", "tests green")
            .await
            .unwrap();
        assert!(!second.created);
        let record = second.view.entry.record();
        assert_eq!(record.id, first.view.entry.id());
        assert_eq!(
            record.body,
            "- 13:05 run:r1: started the migration\n- 13:06 session:s2: tests green"
        );
        // the writer of the day stays the first one; the version moves so an edit sees it
        assert_eq!(record.proposed_by.as_deref(), Some("run:r1"));
        assert_eq!(record.version, first.view.entry.record().version.next());
        assert_eq!(rows.appends.lock().len(), 1);
        // the next day makes a new entry
        clock.fetch_add(DAY_MS, Ordering::SeqCst);
        let next = memory
            .append_journal(&agent(), "ARC", "a new day")
            .await
            .unwrap();
        assert!(next.created);
        assert_ne!(next.view.entry.id(), first.view.entry.id());
        assert_eq!(next.view.entry.record().title, "1970-01-02");
    }

    #[tokio::test]
    async fn the_journal_day_is_the_local_day() {
        let rows = Arc::new(Rows::default());
        // 23:30 UTC is 01:30 of the next day two hours ahead
        let clock = Arc::new(AtomicI64::new(23 * 3_600_000 + 30 * 60_000));
        let memory = service_over(rows, clock).with_local_time(Arc::new(Ahead(120)));
        let appended = memory
            .append_journal(&agent(), "ARC", "late")
            .await
            .unwrap();
        let record = appended.view.entry.record();
        assert_eq!(record.title, "1970-01-02");
        assert_eq!(record.body, "- 01:30 run:r1: late");
    }

    #[tokio::test]
    async fn journal_lines_are_checked_and_scanned_and_a_day_has_a_size_cap() {
        let memory = service();
        for (text, code) in [
            ("", "memory-journal-text-invalid"),
            ("  \n ", "memory-journal-text-invalid"),
            ("bad\u{7}bell", "memory-journal-text-invalid"),
            (
                &"x".repeat(JOURNAL_TEXT_MAX + 1),
                "memory-journal-text-invalid",
            ),
            (&format!("the token is {}", token()), "memory-secret"),
        ] {
            let error = memory
                .append_journal(&agent(), "ARC", text)
                .await
                .unwrap_err();
            assert_eq!(error.code(), code, "{text:?}");
        }
        assert!(
            memory
                .append_journal(&agent(), "ARC", &"y".repeat(JOURNAL_TEXT_MAX))
                .await
                .is_ok()
        );
        let nobody = MemoryActor::Agent { writer: None };
        assert_eq!(
            memory
                .append_journal(&nobody, "ARC", "hi")
                .await
                .unwrap_err()
                .code(),
            "memory-writer-unknown"
        );
        assert_eq!(
            memory
                .append_journal(&agent(), "NOPE", "hi")
                .await
                .unwrap_err()
                .code(),
            "memory-scope-invalid"
        );
        let mut lines = 1;
        let full = loop {
            match memory
                .append_journal(&agent(), "ARC", &"z".repeat(JOURNAL_TEXT_MAX))
                .await
            {
                Ok(_) => lines += 1,
                Err(error) => break error,
            }
            assert!(lines < 100, "the cap never came");
        };
        assert_eq!(full.code(), "memory-journal-full");
        assert!(lines * (JOURNAL_TEXT_MAX + 1) <= JOURNAL_DAY_MAX + JOURNAL_TEXT_MAX);
    }

    #[tokio::test]
    async fn agents_cannot_create_journal_entries_the_normal_way_but_the_person_can() {
        let memory = service();
        let mut journal = input("journal", false);
        journal.scope = ScopeInput {
            scope: String::from("project"),
            project: Some(String::from("ARC")),
            board: None,
        };
        let refused = memory.create(&agent(), &journal).await.unwrap_err();
        assert_eq!(refused.code(), "memory-journal-append-only");
        assert_eq!(refused.kind(), ErrorKind::Forbidden);
        let by_session = memory
            .create(&agent_named("claude-code:ARC"), &journal)
            .await
            .unwrap_err();
        assert_eq!(by_session.code(), "memory-journal-append-only");
        assert!(memory.create(&MemoryActor::Person, &journal).await.is_ok());
    }

    #[tokio::test]
    async fn a_journal_day_the_person_archived_takes_no_more_lines() {
        let rows = Arc::new(Rows::default());
        let memory = service_over(rows, Arc::new(AtomicI64::new(START)));
        let first = memory.append_journal(&agent(), "ARC", "one").await.unwrap();
        let id = first.view.entry.id().to_string();
        let version = first.view.entry.record().version;
        memory
            .archive(&MemoryActor::Person, &id, version)
            .await
            .unwrap();
        let refused = memory
            .append_journal(&agent(), "ARC", "two")
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "memory-state-conflict");
    }

    #[tokio::test]
    async fn the_prompt_section_takes_always_entries_of_the_scope() {
        let memory = service();
        assert_eq!(memory.prompt_section(None, None).await.unwrap(), None);
        memory
            .create(&MemoryActor::Person, &input("rule", true))
            .await
            .unwrap();
        let section = memory.prompt_section(None, None).await.unwrap().unwrap();
        assert!(
            section.contains("kind=\"rule\" scope=\"global\">\nTitle: Use WAL"),
            "{section}"
        );
    }
}
