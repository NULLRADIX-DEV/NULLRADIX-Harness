//! Question draft runs: Claude finds the open questions of a document; the person creates them.

use std::sync::Arc;

use nullradix_domain::doc_draft::numbered_lines;
use nullradix_domain::question_draft::{
    self, DroppedQuestion, QuestionDraft, QuestionDraftError, document_text_fits,
};
use nullradix_domain::{Board, Id, Project, Run};
use uuid::Uuid;

use super::DocsService;
use super::question_answer::parse_answer;
use crate::dispatch::answer_runs::{AnswerFailureKind, AnswerRuns, AnswerState, new_marker};
use crate::runs::{QUESTION_DRAFT_LABEL_PREFIX, RunService};
use crate::{AppError, FieldProblem};

/// Characters of a run label at most.
const LABEL_MAX: usize = 200;

/// How far a question draft run has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionDraftState {
    Running,
    Ready,
    Failed,
    Cancelled,
}

/// Why a question draft run gave no drafts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionDraftFailure {
    pub code: &'static str,
    pub message: String,
}

/// A question draft run and, once it is ready, the questions it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionDraftView {
    pub run: Id<Run>,
    pub board: Id<Board>,
    pub path: String,
    pub state: QuestionDraftState,
    pub drafts: Vec<QuestionDraft>,
    pub dropped: Vec<DroppedQuestion>,
    pub failure: Option<QuestionDraftFailure>,
}

pub struct QuestionDrafts {
    docs: Arc<DocsService>,
    answers: Arc<AnswerRuns>,
    runs: Arc<RunService>,
}

impl std::fmt::Debug for QuestionDrafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuestionDrafts").finish_non_exhaustive()
    }
}

/// What the labels of the runs of one board start with.
fn prefix_of(board: Id<Board>) -> String {
    format!("{QUESTION_DRAFT_LABEL_PREFIX}{board} ")
}

fn label_of(board: Id<Board>, path: &str) -> String {
    format!("{}{path}", prefix_of(board))
}

fn not_found(run: Id<Run>) -> AppError {
    AppError::not_found(
        "question-draft-not-found",
        format!("there is no question draft {run}"),
    )
}

fn running(board: Id<Board>) -> AppError {
    AppError::conflict(
        "question-draft-running",
        format!("a question draft for board {board} is running already"),
    )
}

fn document_too_large(error: &QuestionDraftError) -> AppError {
    AppError::invalid("doc-too-large", error.to_string())
}

fn path_too_long() -> AppError {
    let message = String::from("the path is too long to name a question draft run");
    AppError::invalid("doc-path-too-long", message.clone()).with_fields(vec![FieldProblem {
        field: String::from("path"),
        message,
    }])
}

impl QuestionDrafts {
    #[must_use]
    pub fn new(docs: Arc<DocsService>, answers: Arc<AnswerRuns>, runs: Arc<RunService>) -> Self {
        Self {
            docs,
            answers,
            runs,
        }
    }

    /// Starts a run that finds the open questions of a document of the board.
    pub async fn start(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        path: &str,
    ) -> Result<QuestionDraftView, AppError> {
        // the text comes from the checkout of the board, never from the request
        let file = self.docs.read(project, board, path).await?;
        let label = label_of(board, file.path.as_str());
        if label.chars().count() > LABEL_MAX {
            return Err(path_too_long());
        }
        document_text_fits(&file.content).map_err(|error| document_too_large(&error))?;
        let prompt = question_draft::prompt(
            file.path.as_str(),
            &numbered_lines(&file.content),
            &new_marker()?,
        );
        let run = self
            .answers
            .start_under(&prefix_of(board), &label, prompt, running(board))
            .await?;
        Ok(QuestionDraftView {
            run: run.id(),
            board,
            path: file.path.as_str().to_owned(),
            state: QuestionDraftState::Running,
            drafts: Vec::new(),
            dropped: Vec::new(),
            failure: None,
        })
    }

    /// The state of a question draft run and, when it is ready, its drafts; never writes.
    pub async fn read(&self, run: Id<Run>) -> Result<QuestionDraftView, AppError> {
        let (run, board, path) = self.find(run).await?;
        let mut view = QuestionDraftView {
            run: run.id(),
            board,
            path,
            state: QuestionDraftState::Running,
            drafts: Vec::new(),
            dropped: Vec::new(),
            failure: None,
        };
        match self.answers.answer(&run).await? {
            AnswerState::Running => {}
            AnswerState::Cancelled => view.state = QuestionDraftState::Cancelled,
            AnswerState::Failed(failure) => {
                view.state = QuestionDraftState::Failed;
                view.failure = Some(QuestionDraftFailure {
                    code: match failure.kind {
                        AnswerFailureKind::Run => "question-draft-run-failed",
                        AnswerFailureKind::Answer => "question-draft-answer-invalid",
                    },
                    message: failure.message,
                });
            }
            AnswerState::Answer(text) => match parse_answer(&text) {
                Ok(set) => {
                    view.state = QuestionDraftState::Ready;
                    view.drafts = set.drafts;
                    view.dropped = set.dropped;
                }
                Err(error) => {
                    view.state = QuestionDraftState::Failed;
                    view.failure = Some(QuestionDraftFailure {
                        code: "question-draft-answer-invalid",
                        message: error.to_string(),
                    });
                }
            },
        }
        Ok(view)
    }

    /// Asks a running question draft run to stop; a finished one is `run-finished`.
    pub async fn cancel(&self, run: Id<Run>) -> Result<(), AppError> {
        self.find(run).await?;
        self.answers.cancel(run).await
    }

    /// The question draft run with this id, its board and the path its label names.
    async fn find(&self, id: Id<Run>) -> Result<(Run, Id<Board>, String), AppError> {
        let run = match self.runs.get(id).await {
            Ok(run) => run,
            Err(error) if error.code() == "run-not-found" => return Err(not_found(id)),
            Err(error) => return Err(error),
        };
        let place = run
            .label()
            .as_str()
            .strip_prefix(QUESTION_DRAFT_LABEL_PREFIX)
            .and_then(|rest| rest.split_once(' '))
            .and_then(|(board, path)| {
                let board = Uuid::parse_str(board).ok().map(Id::from_uuid)?;
                (!path.is_empty()).then(|| (board, path.to_owned()))
            })
            .filter(|_| run.dispatch().is_none());
        let (board, path) = place.ok_or_else(|| not_found(id))?;
        Ok((run, board, path))
    }
}
