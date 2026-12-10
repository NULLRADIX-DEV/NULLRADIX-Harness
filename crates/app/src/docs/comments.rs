//! Comments on passages of documents, kept in a comments file next to each document.

use std::sync::Arc;

use nullradix_domain::{
    Board, COMMENTS_PER_DOC_MAX, CommentStatus, DocComment, DocCommentError, DocCommentId, DocPath,
    Id, NewDocComment, Project, Version,
};

use super::comment_file::{self, Comments, NotACommentsFile};
use super::{DocsService, SidecarRead, SidecarWrite, doc_not_found};
use crate::boards::checkout_missing;
use crate::{AppError, FieldProblem, IdGenerator};

/// Bytes of comments files one scan reads at most; a scan that stops there is truncated.
pub const COMMENTS_SCAN_BYTES_MAX: u64 = 64 * 1024 * 1024;
/// Comments a list of a whole board returns at most.
pub const BOARD_COMMENTS_MAX: usize = 5000;
/// Fresh ids tried before giving up; a clash has a chance of about one in four billion each.
const ID_ATTEMPTS: usize = 16;

#[must_use]
pub fn doc_comment_not_found() -> AppError {
    AppError::not_found(
        "doc-comment-not-found",
        "no comment with this id on a document of the board",
    )
}

#[must_use]
pub fn doc_comments_changed() -> AppError {
    AppError::conflict(
        "doc-comments-changed",
        "the comments of the document changed meanwhile: read them again",
    )
}

#[must_use]
pub fn doc_comments_unreadable(path: &DocPath) -> AppError {
    AppError::invalid(
        "doc-comments-unreadable",
        format!(
            "the comments file of {} cannot be read; it is left as it is",
            path.as_str()
        ),
    )
}

#[must_use]
pub fn doc_comments_full() -> AppError {
    AppError::invalid(
        "doc-comments-full",
        format!(
            "a document holds at most {COMMENTS_PER_DOC_MAX} comments, and its comments file at most {} MiB",
            nullradix_domain::SIDECAR_BYTES_MAX / (1024 * 1024)
        ),
    )
}

fn doc_comment_invalid(error: DocCommentError) -> AppError {
    let field = match error {
        DocCommentError::TextEmpty
        | DocCommentError::TextTooLong
        | DocCommentError::TextControl => "text",
        DocCommentError::ResolutionEmpty
        | DocCommentError::ResolutionTooLong
        | DocCommentError::ResolutionControl => "resolution",
        DocCommentError::StartMissing | DocCommentError::StartBeforeFirst => "startLine",
        DocCommentError::EndMissing
        | DocCommentError::EndBeforeStart
        | DocCommentError::EndTooBig => "endLine",
        DocCommentError::NameEmpty | DocCommentError::NameTooLong => "author",
    };
    let message = format!("{field} {error}");
    AppError::invalid("doc-comment-invalid", message.clone()).with_fields(vec![FieldProblem {
        field: String::from(field),
        message,
    }])
}

/// Which comments a list holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentFilter {
    Open,
    Resolved,
    All,
}

impl CommentFilter {
    fn keeps(self, comment: &DocComment) -> bool {
        match self {
            Self::Open => comment.record().status == CommentStatus::Open,
            Self::Resolved => comment.record().status == CommentStatus::Resolved,
            Self::All => true,
        }
    }
}

/// A comment with the document it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedComment {
    pub path: DocPath,
    pub comment: DocComment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentList {
    /// By document path, then in the order of the file.
    pub items: Vec<LocatedComment>,
    /// Documents whose comments file cannot be read; their comments are left out.
    pub unreadable: Vec<String>,
    /// More comments or comments files than the limits were there.
    pub truncated: bool,
}

/// The passage and the words of a comment to add; lines count as the document read does.
#[derive(Debug, Clone, Copy)]
pub struct NewComment<'a> {
    pub path: &'a str,
    pub text: &'a str,
    pub quote: &'a str,
    pub heading: Option<&'a str>,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
}

/// The comments of one document as read, with the hash a write must prove nothing changed.
struct Loaded {
    comments: Comments,
    /// None when the document has no comments file yet.
    hash: Option<String>,
}

struct ScannedFile {
    path: DocPath,
    hash: String,
    comments: Comments,
}

struct Scan {
    files: Vec<ScannedFile>,
    unreadable: Vec<DocPath>,
    truncated: bool,
}

/// The comment to change, with the file it lives in as read.
struct Target {
    path: DocPath,
    hash: String,
    comments: Comments,
    at: usize,
}

pub struct DocCommentService {
    docs: Arc<DocsService>,
    ids: Arc<dyn IdGenerator>,
}

impl std::fmt::Debug for DocCommentService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocCommentService").finish_non_exhaustive()
    }
}

impl DocCommentService {
    #[must_use]
    pub fn new(docs: Arc<DocsService>, ids: Arc<dyn IdGenerator>) -> Self {
        Self { docs, ids }
    }

    /// The comments of one document, or of every document of the board when `path` is none.
    pub async fn list(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        path: Option<&str>,
        filter: CommentFilter,
    ) -> Result<CommentList, AppError> {
        let (root, name) = self.docs.ready(project, board).await?;
        let Some(path) = path else {
            return self.list_board(&root, &name, filter).await;
        };
        let path = DocPath::parse(path).map_err(|_| doc_not_found())?;
        let loaded = self.load(&root, &name, &path).await?;
        let items = loaded
            .comments
            .into_items()
            .into_iter()
            .filter(|comment| filter.keeps(comment))
            .map(|comment| LocatedComment {
                path: path.clone(),
                comment,
            })
            .collect();
        Ok(CommentList {
            items,
            unreadable: Vec::new(),
            truncated: false,
        })
    }

    async fn list_board(
        &self,
        root: &str,
        name: &str,
        filter: CommentFilter,
    ) -> Result<CommentList, AppError> {
        let scan = self.scan(root, name).await?;
        let mut items = Vec::new();
        for file in scan.files {
            for comment in file.comments.into_items() {
                if filter.keeps(&comment) {
                    items.push(LocatedComment {
                        path: file.path.clone(),
                        comment,
                    });
                }
            }
        }
        let mut truncated = scan.truncated;
        if items.len() > BOARD_COMMENTS_MAX {
            items.truncate(BOARD_COMMENTS_MAX);
            truncated = true;
        }
        Ok(CommentList {
            items,
            unreadable: scan
                .unreadable
                .iter()
                .map(|path| path.as_str().to_owned())
                .collect(),
            truncated,
        })
    }

    pub async fn get(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        id: &str,
    ) -> Result<LocatedComment, AppError> {
        let (root, name) = self.docs.ready(project, board).await?;
        let target = self.locate(&root, &name, id).await?;
        target.into_located()
    }

    /// Adds an open comment to a document; `author` is the name of the person writing it.
    pub async fn create(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        input: &NewComment<'_>,
        author: &str,
    ) -> Result<LocatedComment, AppError> {
        let (root, name) = self.docs.ready(project, board).await?;
        let path = DocPath::parse(input.path).map_err(|_| doc_not_found())?;
        let loaded = self.load(&root, &name, &path).await?;
        if loaded.comments.items().len() >= COMMENTS_PER_DOC_MAX {
            return Err(doc_comments_full());
        }
        let scan = self.scan(&root, &name).await?;
        let id = self.fresh_id(loaded.comments.items(), &scan)?;
        let comment = DocComment::new(
            id,
            &NewDocComment {
                text: input.text,
                quote: input.quote,
                heading: input.heading,
                start_line: input.start_line,
                end_line: input.end_line,
            },
            author,
            self.docs.clock.now(),
        )
        .map_err(doc_comment_invalid)?;
        let mut comments = loaded.comments;
        comments.push(comment.clone());
        self.commit(
            &root,
            &name,
            board,
            &path,
            &comments,
            loaded.hash.as_deref(),
        )
        .await?;
        Ok(LocatedComment { path, comment })
    }

    /// Replaces the words of a comment that still has `version`.
    pub async fn edit(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        id: &str,
        version: Version,
        text: &str,
    ) -> Result<LocatedComment, AppError> {
        let (root, name) = self.docs.ready(project, board).await?;
        let mut target = self.locate(&root, &name, id).await?;
        let changed = target
            .current(version, id)?
            .edit(text)
            .map_err(doc_comment_invalid)?;
        target.replace(changed);
        self.commit_target(&root, &name, board, &target).await?;
        target.into_located()
    }

    /// Resolves a comment that still has `version`; `by` names the person or agent.
    pub async fn resolve(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        id: &str,
        version: Version,
        resolution: Option<&str>,
        by: &str,
    ) -> Result<LocatedComment, AppError> {
        let (root, name) = self.docs.ready(project, board).await?;
        let mut target = self.locate(&root, &name, id).await?;
        let changed = target
            .current(version, id)?
            .resolve(resolution, by, self.docs.clock.now())
            .map_err(doc_comment_invalid)?;
        target.replace(changed);
        self.commit_target(&root, &name, board, &target).await?;
        target.into_located()
    }

    pub async fn reopen(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        id: &str,
        version: Version,
    ) -> Result<LocatedComment, AppError> {
        let (root, name) = self.docs.ready(project, board).await?;
        let mut target = self.locate(&root, &name, id).await?;
        let changed = target.current(version, id)?.reopen();
        target.replace(changed);
        self.commit_target(&root, &name, board, &target).await?;
        target.into_located()
    }

    pub async fn delete(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        id: &str,
        version: Version,
    ) -> Result<(), AppError> {
        let (root, name) = self.docs.ready(project, board).await?;
        let mut target = self.locate(&root, &name, id).await?;
        target.current(version, id)?;
        target.remove();
        self.commit_target(&root, &name, board, &target).await
    }

    /// The comments of one document; a document without a comments file has none.
    async fn load(&self, root: &str, name: &str, path: &DocPath) -> Result<Loaded, AppError> {
        match self.docs.files.read_sidecar(root, path).await? {
            SidecarRead::Missing => Ok(Loaded {
                comments: Comments::default(),
                hash: None,
            }),
            SidecarRead::Text { text, hash } => Ok(Loaded {
                comments: comment_file::parse(&text)
                    .map_err(|NotACommentsFile| doc_comments_unreadable(path))?,
                hash: Some(hash),
            }),
            SidecarRead::Unreadable => Err(doc_comments_unreadable(path)),
            SidecarRead::DocGone => Err(doc_not_found()),
            SidecarRead::RootMissing => Err(checkout_missing(name)),
        }
    }

    /// The comments files of the listed documents, by path; one that cannot be read is named.
    async fn scan(&self, root: &str, name: &str) -> Result<Scan, AppError> {
        let listing = self.docs.files.list(root).await?;
        if listing.state == super::ListingState::Missing {
            return Err(checkout_missing(name));
        }
        let mut paths: Vec<DocPath> = listing
            .entries
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        paths.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        let read = self
            .docs
            .files
            .read_sidecars(root, paths, COMMENTS_SCAN_BYTES_MAX)
            .await?;
        let mut scan = Scan {
            files: Vec::new(),
            unreadable: Vec::new(),
            truncated: read.truncated,
        };
        for (path, file) in read.files {
            let read = match file {
                SidecarRead::Text { text, hash } => comment_file::parse(&text)
                    .ok()
                    .map(|comments| (hash, comments)),
                _ => None,
            };
            if let Some((hash, comments)) = read {
                scan.files.push(ScannedFile {
                    path,
                    hash,
                    comments,
                });
            } else {
                tracing::warn!(
                    path = path.as_str(),
                    "comments file cannot be read, left out"
                );
                scan.unreadable.push(path);
            }
        }
        Ok(scan)
    }

    /// The comment with this id on any document of the board.
    async fn locate(&self, root: &str, name: &str, id: &str) -> Result<Target, AppError> {
        let id = DocCommentId::parse(id).map_err(|_| doc_comment_not_found())?;
        let scan = self.scan(root, name).await?;
        for file in scan.files {
            if let Some(at) = file
                .comments
                .items()
                .iter()
                .position(|comment| comment.record().id == id)
            {
                return Ok(Target {
                    path: file.path,
                    hash: file.hash,
                    comments: file.comments,
                    at,
                });
            }
        }
        Err(doc_comment_not_found())
    }

    /// An id no comment of the board's documents has.
    fn fresh_id(&self, own: &[DocComment], scan: &Scan) -> Result<DocCommentId, AppError> {
        for _ in 0..ID_ATTEMPTS {
            let (_, low) = self.ids.next_uuid().as_u64_pair();
            let id = DocCommentId::from_bits(u32::try_from(low & 0xffff_ffff).unwrap_or_default());
            let taken = own
                .iter()
                .chain(
                    scan.files
                        .iter()
                        .flat_map(|file| file.comments.items().iter()),
                )
                .any(|comment| comment.record().id == id);
            if !taken {
                return Ok(id);
            }
        }
        Err(AppError::internal(std::io::Error::other(
            "no unused comment id",
        )))
    }

    async fn commit_target(
        &self,
        root: &str,
        name: &str,
        board: Id<Board>,
        target: &Target,
    ) -> Result<(), AppError> {
        self.commit(
            root,
            name,
            board,
            &target.path,
            &target.comments,
            Some(&target.hash),
        )
        .await
    }

    /// Writes the comments of a document if its comments file still has the hash they came from.
    async fn commit(
        &self,
        root: &str,
        name: &str,
        board: Id<Board>,
        path: &DocPath,
        comments: &Comments,
        expected: Option<&str>,
    ) -> Result<(), AppError> {
        let text = comment_file::render(comments)?;
        match self
            .docs
            .files
            .write_sidecar(root, path, text, expected)
            .await?
        {
            SidecarWrite::Written => {}
            SidecarWrite::Stale => return Err(doc_comments_changed()),
            SidecarWrite::TooLarge => return Err(doc_comments_full()),
            SidecarWrite::DocGone => return Err(doc_not_found()),
            SidecarWrite::RootMissing => return Err(checkout_missing(name)),
        }
        self.docs.record_change(board).await;
        Ok(())
    }
}

impl Target {
    /// The comment, if it still has `version`.
    fn current(&self, version: Version, id: &str) -> Result<&DocComment, AppError> {
        let comment = self
            .comments
            .items()
            .get(self.at)
            .ok_or_else(doc_comment_not_found)?;
        if comment.record().version == version {
            Ok(comment)
        } else {
            Err(AppError::version_conflict("doc comment", id))
        }
    }

    fn replace(&mut self, comment: DocComment) {
        self.comments.replace(self.at, comment);
    }

    fn remove(&mut self) {
        self.comments.remove(self.at);
    }

    fn into_located(self) -> Result<LocatedComment, AppError> {
        let comment = self
            .comments
            .into_items()
            .into_iter()
            .nth(self.at)
            .ok_or_else(doc_comment_not_found)?;
        Ok(LocatedComment {
            path: self.path,
            comment,
        })
    }
}
