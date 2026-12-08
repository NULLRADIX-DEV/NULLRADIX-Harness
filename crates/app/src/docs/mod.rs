//! The documents of a board: specs, plans, maps, the glossary and ADRs in its checkout.

mod files;
mod search;

use std::sync::Arc;

use nullradix_domain::doc::{doc_hash, normalized, sections, title};
use nullradix_domain::{Board, DOC_BYTES_MAX, DocPath, DocSection, Id, Project, Timestamp};

use crate::boards::{BoardService, BoardSummary, board_repository_missing, checkout_missing};
use crate::repositories::RunnerService;
use crate::{AppError, FieldProblem};

pub use files::{DocEntry, DocFiles, DocListing, DocRead, ListingState};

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

pub struct DocsService {
    boards: Arc<BoardService>,
    runners: Arc<RunnerService>,
    files: Arc<dyn DocFiles>,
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
    ) -> Self {
        Self {
            boards,
            runners,
            files,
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
        match self.files.read(&root, &path).await? {
            DocRead::Text { text, modified_at } => Ok(doc_file(path, &text, modified_at)),
            DocRead::TooLarge => Err(doc_too_large()),
            DocRead::RootMissing => Err(checkout_missing(&name)),
            DocRead::Gone => Err(doc_not_found()),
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
