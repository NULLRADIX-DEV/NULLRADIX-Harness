//! The documents of a board: specs, plans, maps, the glossary and ADRs in its checkout.

mod comment_file;
mod comments;
mod files;
pub mod progress;
mod question_answer;
mod question_drafts;
mod revisions;
mod search;

use std::sync::Arc;

use nullradix_domain::doc::{DocRangeError, doc_hash, normalized, replace_lines, sections, title};
use nullradix_domain::{Board, DOC_BYTES_MAX, DocPath, DocSection, Id, Project, Timestamp};

use crate::boards::{BoardService, BoardSummary, board_repository_missing, checkout_missing};
use crate::repositories::RunnerService;
use crate::{AppError, ChangeOp, ChangeRecorder, ChangeSignal, Clock, Entity, FieldProblem};

pub use comments::{
    BOARD_COMMENTS_MAX, COMMENTS_SCAN_BYTES_MAX, CommentFilter, CommentList, DocCommentService,
    LocatedComment, NewComment, doc_comment_not_found, doc_comments_changed, doc_comments_full,
    doc_comments_unreadable,
};
pub use files::{
    DocEntry, DocFiles, DocListing, DocRead, DocWrite, ListingState, SidecarRead, SidecarScan,
    SidecarWrite,
};
pub use question_drafts::{
    QuestionDraftFailure, QuestionDraftState, QuestionDraftView, QuestionDrafts,
};
pub use revisions::{
    DocRevisions, NewRevision, RevisionFailure, RevisionStart, RevisionState, RevisionView,
};

/// Characters a search query has at least.
pub const SEARCH_QUERY_MIN: usize = 2;
/// Characters a search query has at most.
pub const SEARCH_QUERY_MAX: usize = 200;
/// Hits a search returns at most.
pub const SEARCH_HITS_MAX: usize = 100;
/// Bytes of documents one search reads at most; a search that stops there is truncated.
pub const SEARCH_BYTES_MAX: u64 = 64 * 1024 * 1024;

#[must_use]
pub fn doc_not_found() -> AppError {
    AppError::not_found("doc-not-found", "the path is not a document of this board")
}

#[must_use]
pub fn doc_too_large() -> AppError {
    AppError::invalid(
        "doc-too-large",
        format!("the document is over {} MiB", DOC_BYTES_MAX / (1024 * 1024)),
    )
}

#[must_use]
pub fn doc_query_invalid() -> AppError {
    let message =
        format!("the query has {SEARCH_QUERY_MIN} to {SEARCH_QUERY_MAX} characters after trimming");
    AppError::invalid("doc-query-invalid", message.clone()).with_fields(vec![FieldProblem {
        field: String::from("q"),
        message,
    }])
}

#[must_use]
pub fn doc_not_editable() -> AppError {
    AppError::invalid(
        "doc-not-editable",
        "only specs, plans and maps can be changed through the app",
    )
}

#[must_use]
pub fn doc_changed() -> AppError {
    AppError::conflict(
        "doc-changed",
        "the document changed since it was read: read it again",
    )
}

fn doc_range_invalid(error: DocRangeError) -> AppError {
    let field = match error {
        DocRangeError::StartBeforeFirst => "startLine",
        DocRangeError::EndBeforeStart | DocRangeError::PastEnd(_) => "endLine",
        DocRangeError::TooLarge => return doc_too_large(),
    };
    let message = error.to_string();
    AppError::invalid("doc-range-invalid", message.clone()).with_fields(vec![FieldProblem {
        field: String::from(field),
        message,
    }])
}

/// Where the documents of a board stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Ready,
    /// The board points to no repository.
    NoRepository,
    /// The repository has no checkout on this machine.
    NoCheckout,
    /// The folder of the checkout is gone.
    CheckoutGone,
}

/// A document in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocItem {
    pub path: DocPath,
    pub title: String,
    pub size: u64,
    pub modified_at: Timestamp,
}

impl DocItem {
    /// Over the size the app reads.
    #[must_use]
    pub fn too_large(&self) -> bool {
        self.size > DOC_BYTES_MAX as u64
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocList {
    pub state: SourceState,
    /// The checkout of the board's repository on this machine.
    pub root: Option<String>,
    pub repository_name: Option<String>,
    /// By path.
    pub items: Vec<DocItem>,
    pub truncated: bool,
}

/// A document read: LF line ends, no BOM, as its sections and hash count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocFile {
    pub path: DocPath,
    pub title: String,
    pub content: String,
    pub hash: String,
    pub sections: Vec<DocSection>,
    pub modified_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocHit {
    pub path: String,
    /// From 1, on the normalized text.
    pub line: usize,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocSearch {
    pub items: Vec<DocHit>,
    pub truncated: bool,
}

enum Source {
    NoRepository,
    NoCheckout,
    Root(String),
}

/// Lines of a document to replace, from 1 with the end included.
#[derive(Debug, Clone, Copy)]
pub struct SectionWrite<'a> {
    pub path: &'a str,
    pub start_line: usize,
    pub end_line: usize,
    pub content: &'a str,
    /// The hash of the document the lines were taken from.
    pub expected_hash: &'a str,
}

pub struct DocsService {
    boards: Arc<BoardService>,
    runners: Arc<RunnerService>,
    files: Arc<dyn DocFiles>,
    recorder: Arc<dyn ChangeRecorder>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
}

impl std::fmt::Debug for DocsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocsService").finish_non_exhaustive()
    }
}

impl DocsService {
    #[must_use]
    pub fn new(
        boards: Arc<BoardService>,
        runners: Arc<RunnerService>,
        files: Arc<dyn DocFiles>,
        recorder: Arc<dyn ChangeRecorder>,
        clock: Arc<dyn Clock>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            boards,
            runners,
            files,
            recorder,
            clock,
            signal,
        }
    }

    /// The board checked to belong to `project`, with where its documents come from.
    async fn source(
        &self,
        project: Id<Project>,
        board: Id<Board>,
    ) -> Result<(BoardSummary, Source), AppError> {
        let summary = self.boards.get(project, board).await?;
        let Some(repository) = summary.board.repository() else {
            return Ok((summary, Source::NoRepository));
        };
        let local = self.runners.local().id();
        let source = match self.runners.root(local, repository).await? {
            Some(root) => Source::Root(root),
            None => Source::NoCheckout,
        };
        Ok((summary, source))
    }

    /// The root of the checkout and the board's name, or the refusal of a board without one.
    async fn ready(
        &self,
        project: Id<Project>,
        board: Id<Board>,
    ) -> Result<(String, String), AppError> {
        let (summary, source) = self.source(project, board).await?;
        let name = summary.board.name().as_str().to_owned();
        match source {
            Source::NoRepository => Err(board_repository_missing(&name)),
            Source::NoCheckout => Err(checkout_missing(&name)),
            Source::Root(root) => Ok((root, name)),
        }
    }

    pub async fn list(&self, project: Id<Project>, board: Id<Board>) -> Result<DocList, AppError> {
        let (summary, source) = self.source(project, board).await?;
        let empty = |state, root| DocList {
            state,
            root,
            repository_name: summary.repository_name.clone(),
            items: Vec::new(),
            truncated: false,
        };
        let root = match source {
            Source::NoRepository => return Ok(empty(SourceState::NoRepository, None)),
            Source::NoCheckout => return Ok(empty(SourceState::NoCheckout, None)),
            Source::Root(root) => root,
        };
        let listing = self.files.list(&root).await?;
        if listing.state == ListingState::Missing {
            return Ok(empty(SourceState::CheckoutGone, Some(root)));
        }
        let mut items: Vec<DocItem> = listing
            .entries
            .into_iter()
            .map(|entry| DocItem {
                title: title(&entry.head, entry.path.file_name()),
                path: entry.path,
                size: entry.size,
                modified_at: entry.modified_at,
            })
            .collect();
        items.sort_by(|left, right| left.path.as_str().cmp(right.path.as_str()));
        Ok(DocList {
            state: SourceState::Ready,
            root: Some(root),
            repository_name: summary.repository_name,
            items,
            truncated: listing.truncated,
        })
    }

    pub async fn read(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        path: &str,
    ) -> Result<DocFile, AppError> {
        let (root, name) = self.ready(project, board).await?;
        let path = DocPath::parse(path).map_err(|_| doc_not_found())?;
        let (text, modified_at) = self.text(&root, &name, &path).await?;
        Ok(doc_file(path, &text, modified_at))
    }

    /// The text of a document as the disk has it, and its modification time.
    async fn text(
        &self,
        root: &str,
        board_name: &str,
        path: &DocPath,
    ) -> Result<(String, Timestamp), AppError> {
        match self.files.read(root, path).await? {
            DocRead::Text { text, modified_at } => Ok((text, modified_at)),
            DocRead::TooLarge => Err(doc_too_large()),
            DocRead::RootMissing => Err(checkout_missing(board_name)),
            DocRead::Gone => Err(doc_not_found()),
        }
    }

    /// A document that can be changed through the app, as the disk has it now.
    pub async fn read_editable(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        path: &str,
    ) -> Result<DocFile, AppError> {
        let (root, name) = self.ready(project, board).await?;
        let path = DocPath::parse(path).map_err(|_| doc_not_found())?;
        if !path.group().editable() {
            return Err(doc_not_editable());
        }
        let (text, modified_at) = self.text(&root, &name, &path).await?;
        Ok(doc_file(path, &text, modified_at))
    }

    /// Replaces lines of an editable document that still has the hash the lines were taken from.
    pub async fn write_section(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        input: &SectionWrite<'_>,
    ) -> Result<DocFile, AppError> {
        let (root, name) = self.ready(project, board).await?;
        let path = DocPath::parse(input.path).map_err(|_| doc_not_found())?;
        if !path.group().editable() {
            return Err(doc_not_editable());
        }
        let (text, _) = self.text(&root, &name, &path).await?;
        let current = doc_hash(&text);
        if input.expected_hash != current {
            return Err(doc_changed());
        }
        let updated = replace_lines(&text, input.start_line, input.end_line, input.content)
            .map_err(doc_range_invalid)?;
        // the port compares again under its lock: another writer may have come in since the read
        let modified_at = match self
            .files
            .write(&root, &path, updated.clone(), &current)
            .await?
        {
            DocWrite::Written { modified_at } => modified_at.unwrap_or_else(|| self.clock.now()),
            DocWrite::Stale => return Err(doc_changed()),
            DocWrite::RootMissing => return Err(checkout_missing(&name)),
            DocWrite::Gone => return Err(doc_not_found()),
        };
        self.record_change(board).await;
        Ok(doc_file(path, &updated, modified_at))
    }

    /// The file is written already, so a failure here is logged and does not fail the request.
    async fn record_change(&self, board: Id<Board>) {
        match self
            .recorder
            .record(
                Entity::Doc,
                board.as_uuid(),
                ChangeOp::Update,
                self.clock.now(),
            )
            .await
        {
            Ok(change) => self.signal.notify(&change),
            Err(error) => tracing::warn!(%error, "cannot record the change of a document"),
        }
    }

    pub async fn search(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        query: &str,
    ) -> Result<DocSearch, AppError> {
        let (root, name) = self.ready(project, board).await?;
        let query = query.trim();
        if !(SEARCH_QUERY_MIN..=SEARCH_QUERY_MAX).contains(&query.chars().count()) {
            return Err(doc_query_invalid());
        }
        let needle = search::Needle::new(query);
        let listing = self.files.list(&root).await?;
        if listing.state == ListingState::Missing {
            return Err(checkout_missing(&name));
        }
        let mut entries = listing.entries;
        entries.sort_by(|left, right| left.path.as_str().cmp(right.path.as_str()));
        let (paths, mut truncated) = within_budget(&entries, SEARCH_BYTES_MAX);
        let mut items = Vec::new();
        for (path, text) in self.files.read_many(&root, paths).await? {
            for (index, line) in normalized(&text).split('\n').enumerate() {
                let Some(excerpt) = needle.excerpt(line) else {
                    continue;
                };
                if items.len() == SEARCH_HITS_MAX {
                    truncated = true;
                    return Ok(DocSearch { items, truncated });
                }
                items.push(DocHit {
                    path: path.as_str().to_owned(),
                    line: index + 1,
                    excerpt,
                });
            }
        }
        Ok(DocSearch { items, truncated })
    }
}

/// The documents a search reads, in order, while their sizes fit the budget; whether it stopped.
fn within_budget(entries: &[DocEntry], budget: u64) -> (Vec<DocPath>, bool) {
    let mut left = budget;
    let mut paths = Vec::new();
    for entry in entries {
        if entry.size > DOC_BYTES_MAX as u64 {
            continue;
        }
        if entry.size > left {
            return (paths, true);
        }
        left -= entry.size;
        paths.push(entry.path.clone());
    }
    (paths, false)
}

fn doc_file(path: DocPath, text: &str, modified_at: Timestamp) -> DocFile {
    let content = normalized(text);
    DocFile {
        title: title(&content, path.file_name()),
        hash: doc_hash(&content),
        sections: sections(&content),
        path,
        content,
        modified_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, size: u64) -> DocEntry {
        DocEntry {
            path: DocPath::parse(&format!("docs/adr/{name}.md")).unwrap(),
            size,
            modified_at: Timestamp::from_millis(0),
            head: String::new(),
        }
    }

    fn names(paths: &[DocPath]) -> Vec<&str> {
        paths.iter().map(DocPath::file_name).collect()
    }

    #[test]
    fn a_search_reads_documents_until_the_budget_is_spent() {
        let entries = [
            entry("a", 40),
            entry("b", 40),
            entry("c", 20),
            entry("d", 1),
        ];
        let (paths, stopped) = within_budget(&entries, 101);
        assert_eq!(names(&paths), ["a.md", "b.md", "c.md", "d.md"]);
        assert!(!stopped);
        let (paths, stopped) = within_budget(&entries, 100);
        assert_eq!(names(&paths), ["a.md", "b.md", "c.md"]);
        assert!(stopped);
    }

    #[test]
    fn a_search_leaves_out_a_document_over_the_size_limit_without_spending_on_it() {
        let big = DOC_BYTES_MAX as u64 + 1;
        let (paths, stopped) = within_budget(&[entry("a", big), entry("b", 5)], 5);
        assert_eq!(names(&paths), ["b.md"]);
        assert!(!stopped);
    }
}
