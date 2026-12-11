//! Revision runs: Claude proposes new text for lines of a document; nothing is written.

use std::sync::Arc;

use nullradix_domain::doc::line_range;
use nullradix_domain::doc_revision::{self, RevisionError};
use nullradix_domain::{Board, Id, Project, Run};
use uuid::Uuid;

use super::{DocsService, doc_changed, doc_range_invalid};
use crate::dispatch::answer_runs::{AnswerFailureKind, AnswerRuns, AnswerState, new_marker};
use crate::runs::{DOC_REVISION_LABEL_PREFIX, RunService};
use crate::{AppError, FieldProblem};

/// Lines of a document and what a person wants done with them.
#[derive(Debug, Clone, Copy)]
pub struct NewRevision<'a> {
    pub path: &'a str,
    /// From 1.
    pub start_line: usize,
    /// Included.
    pub end_line: usize,
    pub instruction: &'a str,
    /// The hash of the document the lines were taken from.
    pub expected_hash: &'a str,
}

/// A started revision with what it was started on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionStart {
    pub run: Id<Run>,
    pub board: Id<Board>,
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    /// The hash of the document read for the run; the apply sends it back.
    pub hash: String,
    /// The lines as they are now, with LF line ends.
    pub original: String,
}

/// How far a revision run has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionState {
    Running,
    Ready,
    Failed,
    Cancelled,
}

/// Why a revision run gave no proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionFailure {
    pub code: &'static str,
    pub message: String,
}

/// A revision run and, once it is ready, the text Claude proposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionView {
    pub run: Id<Run>,
    pub board: Id<Board>,
    pub state: RevisionState,
    pub proposal: Option<String>,
    pub failure: Option<RevisionFailure>,
}

pub struct DocRevisions {
    docs: Arc<DocsService>,
    answers: Arc<AnswerRuns>,
    runs: Arc<RunService>,
}

impl std::fmt::Debug for DocRevisions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocRevisions").finish_non_exhaustive()
    }
}

fn label_of(board: Id<Board>) -> String {
    format!("{DOC_REVISION_LABEL_PREFIX}{board}")
}

fn not_found(run: Id<Run>) -> AppError {
    AppError::not_found(
        "doc-revision-not-found",
        format!("there is no document revision {run}"),
    )
}

fn running(board: Id<Board>) -> AppError {
    AppError::conflict(
        "doc-revision-running",
        format!("a revision for board {board} is running already"),
    )
}

fn instruction_invalid(error: &RevisionError) -> AppError {
    let message = error.to_string();
    AppError::invalid("doc-revision-invalid", message.clone()).with_fields(vec![FieldProblem {
        field: String::from("instruction"),
        message,
    }])
}

/// Claude cannot answer with more than the answer cap, so lines over it are not revised.
fn original_too_large() -> AppError {
    let message = format!(
        "the lines have more than {} bytes: choose fewer lines",
        doc_revision::ANSWER_MAX
    );
    AppError::invalid("doc-range-invalid", message.clone()).with_fields(vec![FieldProblem {
        field: String::from("endLine"),
        message,
    }])
}

impl DocRevisions {
    #[must_use]
    pub fn new(docs: Arc<DocsService>, answers: Arc<AnswerRuns>, runs: Arc<RunService>) -> Self {
        Self {
            docs,
            answers,
            runs,
        }
    }

    /// Starts a run that proposes new text for the lines; the document stays as it is.
    pub async fn start(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        input: &NewRevision<'_>,
    ) -> Result<RevisionStart, AppError> {
        let file = self.docs.read_editable(project, board, input.path).await?;
        if input.expected_hash != file.hash {
            return Err(doc_changed());
        }
        let original = line_range(&file.content, input.start_line, input.end_line)
            .map_err(doc_range_invalid)?;
        if original.len() > doc_revision::ANSWER_MAX {
            return Err(original_too_large());
        }
        let instruction = doc_revision::revision_text(input.instruction)
            .map_err(|error| instruction_invalid(&error))?;
        let context = doc_revision::context(
            &file.content,
            &file.sections,
            input.start_line,
            input.end_line,
        );
        let prompt = doc_revision::prompt(
            file.path.as_str(),
            &context,
            &original,
            &instruction,
            &new_marker()?,
        );
        let run = self
            .answers
            .start(&label_of(board), prompt, running(board))
            .await?;
        Ok(RevisionStart {
            run: run.id(),
            board,
            path: file.path.as_str().to_owned(),
            start_line: input.start_line,
            end_line: input.end_line,
            hash: file.hash,
            original,
        })
    }

    /// The state of a revision run and, when it is ready, its proposal; never writes.
    pub async fn read(&self, run: Id<Run>) -> Result<RevisionView, AppError> {
        let (run, board) = self.find(run).await?;
        let mut view = RevisionView {
            run: run.id(),
            board,
            state: RevisionState::Running,
            proposal: None,
            failure: None,
        };
        match self.answers.answer(&run).await? {
            AnswerState::Running => {}
            AnswerState::Cancelled => view.state = RevisionState::Cancelled,
            AnswerState::Failed(failure) => {
                view.state = RevisionState::Failed;
                view.failure = Some(RevisionFailure {
                    code: match failure.kind {
                        AnswerFailureKind::Run => "doc-revision-run-failed",
                        AnswerFailureKind::Answer => "doc-revision-answer-invalid",
                    },
                    message: failure.message,
                });
            }
            AnswerState::Answer(text) => match doc_revision::proposal(&text) {
                Ok(proposal) => {
                    view.state = RevisionState::Ready;
                    view.proposal = Some(proposal);
                }
                Err(error) => {
                    view.state = RevisionState::Failed;
                    view.failure = Some(RevisionFailure {
                        code: "doc-revision-answer-invalid",
                        message: error.to_string(),
                    });
                }
            },
        }
        Ok(view)
    }

    /// Asks a running revision to stop; a finished one is `run-finished`.
    pub async fn cancel(&self, run: Id<Run>) -> Result<(), AppError> {
        self.find(run).await?;
        self.answers.cancel(run).await
    }

    /// The revision run with this id and its board; any other run, or none, is not found.
    async fn find(&self, id: Id<Run>) -> Result<(Run, Id<Board>), AppError> {
        let run = match self.runs.get(id).await {
            Ok(run) => run,
            Err(error) if error.code() == "run-not-found" => return Err(not_found(id)),
            Err(error) => return Err(error),
        };
        let board = run
            .label()
            .as_str()
            .strip_prefix(DOC_REVISION_LABEL_PREFIX)
            .and_then(|rest| Uuid::parse_str(rest).ok())
            .map(Id::from_uuid)
            .filter(|_| run.dispatch().is_none())
            .ok_or_else(|| not_found(id))?;
        Ok((run, board))
    }
}
