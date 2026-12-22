//! Draft runs: tickets from a rough text, started on a board, read from the output, cancelled.

use std::path::PathBuf;
use std::sync::Arc;

use nullradix_domain::doc::{DocSource, line_count, source_line};
use nullradix_domain::ticket_draft::{self, DraftError, DroppedDraft, TicketDraft};
use nullradix_domain::{
    Actor, Board, DOC_BYTES_MAX, DOC_PATH_MAX, Id, Project, ProjectKey, Run, SPEC_MAX, TicketKey,
    Timestamp,
};
use uuid::Uuid;

use super::accounts::AccountPicker;
use super::answer_runs::{AnswerFailureKind, AnswerParts, AnswerRuns, AnswerState, new_marker};
use super::draft_answer::parse_answer;
use crate::accounts::AccountService;
use crate::boards::{self, BoardRepository, BoardSummary};
use crate::dispatcher_config::DispatcherConfigService;
use crate::docs::DocsService;
use crate::projects::ProjectRepository;
use crate::runs::{DRAFT_LABEL_PREFIX, RunService};
use crate::tickets::{
    Kind, NewTicket, Placement, Reach, TicketService, TicketView, TicketWrite, WriteOptions,
    refuse_open_title,
};
use crate::usage::CodexAccounts;
use crate::{AppError, Change, ChangeSignal, ErrorKind, FieldProblem};

/// Prefix of the label of a draft run; the board id follows.
const LABEL_PREFIX: &str = DRAFT_LABEL_PREFIX;

/// How far a draft run has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftState {
    Running,
    Ready,
    Failed,
    Cancelled,
}

/// Why a draft run gave no drafts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFailure {
    pub code: &'static str,
    pub message: String,
}

/// A draft run and, once it is ready, what it suggested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketDraftView {
    pub run: Id<Run>,
    pub project: Id<Project>,
    pub board: Id<Board>,
    pub state: DraftState,
    pub created_at: Timestamp,
    pub drafts: Vec<TicketDraft>,
    pub dropped: Vec<DroppedDraft>,
    pub failure: Option<DraftFailure>,
}

/// Everything the draft runs work with.
pub struct DraftParts {
    pub runs: Arc<RunService>,
    pub config: Arc<DispatcherConfigService>,
    pub accounts: Arc<AccountService>,
    pub picker: Arc<AccountPicker>,
    /// Where the models of a Codex home are read.
    pub codex: Option<Arc<dyn CodexAccounts>>,
    pub boards: Arc<dyn BoardRepository>,
    pub projects: Arc<dyn ProjectRepository>,
    /// Writes the tickets of an accepted draft.
    pub tickets: Arc<TicketService>,
    pub signal: ChangeSignal,
    /// The plugin serving the memory tools, whose tools the run is denied.
    pub memory_plugin: String,
    /// The empty folder the runs work in.
    pub folder: PathBuf,
}

pub struct TicketDrafts {
    parts: DraftParts,
    answers: Arc<AnswerRuns>,
}

impl std::fmt::Debug for TicketDrafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TicketDrafts").finish_non_exhaustive()
    }
}

fn label_of(board: Id<Board>) -> String {
    format!("{LABEL_PREFIX}{board}")
}

fn not_found(run: Id<Run>) -> AppError {
    AppError::not_found(
        "ticket-draft-not-found",
        format!("there is no ticket draft {run}"),
    )
}

fn running(board: Id<Board>) -> AppError {
    AppError::conflict(
        "ticket-draft-running",
        format!("a draft for board {board} is running already"),
    )
}

fn text_invalid(error: &ticket_draft::DraftError) -> AppError {
    let message = error.to_string();
    AppError::invalid("ticket-draft-text-invalid", message.clone()).with_fields(vec![
        FieldProblem {
            field: String::from("text"),
            message,
        },
    ])
}

/// A start or accept that names neither or both of a text and a document.
#[must_use]
pub fn source_invalid() -> AppError {
    AppError::invalid(
        "ticket-draft-source-invalid",
        "give either a text or a document, not both and not neither",
    )
}

fn document_too_large() -> AppError {
    AppError::invalid(
        "doc-too-large",
        format!(
            "the document has more than {} characters",
            nullradix_domain::doc_draft::DOC_DRAFT_TEXT_MAX
        ),
    )
}

fn document_path_invalid(message: impl Into<String>) -> AppError {
    let message = message.into();
    AppError::invalid("ticket-draft-invalid", message.clone()).with_fields(vec![FieldProblem {
        field: String::from("document.path"),
        message,
    }])
}

// a listed document path always fits a spec
const _: () = assert!(DOC_PATH_MAX <= SPEC_MAX);

fn not_ready(state: DraftState) -> AppError {
    let state = match state {
        DraftState::Running => "still running",
        DraftState::Ready => "ready",
        DraftState::Failed => "failed",
        DraftState::Cancelled => "cancelled",
    };
    AppError::conflict(
        "ticket-draft-not-ready",
        format!("the draft is {state} and has no tickets to create"),
    )
}

/// The path of a field of the accepted drafts, such as `drafts.3.title`.
fn field_path(index: Option<usize>, field: &str) -> String {
    index.map_or_else(
        || field.to_owned(),
        |index| format!("drafts.{index}.{field}"),
    )
}

fn drafts_invalid(problems: Vec<ticket_draft::DraftProblem>) -> AppError {
    let message = problems.first().map_or_else(
        || String::from("the drafts are not valid"),
        |problem| match problem.index {
            Some(index) => format!("draft {}: {}", index + 1, problem.message),
            None => problem.message.clone(),
        },
    );
    AppError::invalid("ticket-draft-invalid", message).with_fields(
        problems
            .into_iter()
            .map(|problem| FieldProblem {
                field: field_path(problem.index, problem.field),
                message: problem.message,
            })
            .collect(),
    )
}

fn drafts_cycle(error: &DraftError) -> AppError {
    AppError::invalid("ticket-draft-cycle", error.to_string())
}

/// The title field of one draft with a problem message.
fn title_field(index: usize, message: String) -> Vec<FieldProblem> {
    vec![FieldProblem {
        field: field_path(Some(index), "title"),
        message,
    }]
}

/// Two drafts of one batch with the same title.
fn repeated(again: usize, first: usize) -> AppError {
    let message = format!(
        "draft {} has the same title as draft {}",
        again + 1,
        first + 1
    );
    AppError::conflict("ticket-duplicate", message.clone()).with_fields(title_field(again, message))
}

/// The keys of the tickets already created for `depends_on`, which the order puts first.
fn created_keys(
    depends_on: &[usize],
    created: &[Option<(TicketKey, TicketView)>],
) -> Result<Vec<String>, AppError> {
    depends_on
        .iter()
        .map(|at| match created.get(*at) {
            Some(Some((key, _))) => Ok(key.to_string()),
            _ => Err(AppError::new(
                ErrorKind::Internal,
                "ticket-draft-order",
                format!("draft {} was not created before its dependent", at + 1),
            )),
        })
        .collect()
}

fn answer_invalid(message: impl Into<String>) -> DraftFailure {
    DraftFailure {
        code: "ticket-draft-answer-invalid",
        message: message.into(),
    }
}

/// Checks drafts as a batch and gives the order that creates every ticket after its dependencies.
pub(super) fn checked(drafts: &[TicketDraft]) -> Result<Vec<usize>, AppError> {
    let problems = ticket_draft::check_drafts(drafts);
    if !problems.is_empty() {
        return Err(drafts_invalid(problems));
    }
    let order = ticket_draft::creation_order(drafts).map_err(|error| drafts_cycle(&error))?;
    if let Some((first, again)) = ticket_draft::repeated_title(drafts) {
        return Err(repeated(again, first));
    }
    Ok(order)
}

/// Where a batch of drafts goes and what each of its tickets takes on top of its draft.
pub(super) struct Batch<'a> {
    pub board: &'a Board,
    pub project_key: &'a ProjectKey,
    pub actor: &'a Actor,
    /// Labels added to every ticket.
    pub labels: &'a [String],
    /// Keys every ticket depends on besides those of its draft.
    pub depends_on: &'a [String],
    /// The priority of every ticket; normal when left out.
    pub priority: Option<&'a str>,
}

/// The tickets a batch wrote, in the order of its drafts, and the newest change.
pub(super) struct Written {
    pub tickets: Vec<TicketView>,
    pub newest: Option<Change>,
}

/// Writes the drafts as tickets in an open write, each after its dependencies; commits nothing.
pub(super) async fn write_drafts(
    tickets: &TicketService,
    write: &mut dyn TicketWrite,
    batch: &Batch<'_>,
    drafts: &[TicketDraft],
    order: &[usize],
    link: Option<&DocumentLink>,
) -> Result<Written, AppError> {
    for (index, draft) in drafts.iter().enumerate() {
        refuse_open_title(&mut *write, batch.board.id(), &draft.title)
            .await
            .map_err(|error| {
                if error.code() != "ticket-duplicate" {
                    return error;
                }
                let message = format!("draft {} has the title of an open ticket", index + 1);
                error.with_fields(title_field(index, message))
            })?;
    }
    let mut created: Vec<Option<(TicketKey, TicketView)>> = vec![None; drafts.len()];
    let mut newest: Option<Change> = None;
    for &index in order {
        let draft = &drafts[index];
        let mut depends_on = created_keys(&draft.depends_on, &created)?;
        depends_on.extend(batch.depends_on.iter().cloned());
        let mut labels = draft.labels.clone();
        labels.extend(batch.labels.iter().cloned());
        let input = NewTicket {
            title: draft.title.clone(),
            description: described(draft, link),
            spec: link.map(|link| link.path.clone()),
            acceptance: draft.acceptance.clone(),
            labels,
            depends_on,
            needs_planning: Some(true),
            steps: draft.steps.clone(),
            priority: batch.priority.map(str::to_owned),
            ..NewTicket::default()
        };
        let placement = Placement {
            board: batch.board,
            project_key: batch.project_key.clone(),
            kind: Kind::of(&input)?,
        };
        let (ticket, change) = tickets
            .insert_new(
                &mut *write,
                placement,
                &input,
                batch.actor,
                WriteOptions::default(),
            )
            .await?;
        newest = Some(change);
        created[index] = Some((ticket.ticket.key().clone(), ticket));
    }
    // the first tickets were built before their dependents existed
    let keys: Vec<TicketKey> = created
        .iter()
        .flatten()
        .map(|(key, _)| key.clone())
        .collect();
    let index = write.dependency_index(&keys, Reach::Direct).await?;
    Ok(Written {
        tickets: created
            .into_iter()
            .flatten()
            .map(|(_, ticket)| ticket.reindexed(&index))
            .collect(),
        newest,
    })
}

/// The document accepted drafts belong to, as it is when they are accepted.
pub(super) struct DocumentLink {
    path: String,
    lines: usize,
}

/// The listed document at `path` and its length; anything else is a problem of `document.path`.
async fn document_link(
    docs: &DocsService,
    project: Id<Project>,
    board: Id<Board>,
    path: &str,
) -> Result<DocumentLink, AppError> {
    match docs.read(project, board, path).await {
        Ok(file) => Ok(DocumentLink {
            path: file.path.as_str().to_owned(),
            lines: line_count(&file.content),
        }),
        Err(error) if error.code() == "doc-not-found" => Err(document_path_invalid(
            "the path is not a document of this board",
        )),
        Err(error) if error.code() == "doc-too-large" => Err(document_path_invalid(format!(
            "the document is over {} MiB",
            DOC_BYTES_MAX / (1024 * 1024)
        ))),
        Err(error) => Err(error),
    }
}

/// The text without the lines that read as the place of a ticket in a document.
fn without_source_lines(text: &str) -> String {
    let kept: Vec<&str> = text
        .split('\n')
        .filter(|line| {
            let line = line.trim();
            !(line.starts_with("Source: ") || line.starts_with("Quelle: "))
        })
        .collect();
    kept.join("\n").trim_end().to_owned()
}

/// The text of a ticket for a document: source lines dropped, then the draft's own source line.
fn described(draft: &TicketDraft, link: Option<&DocumentLink>) -> Option<String> {
    let Some(link) = link else {
        return draft.description.clone();
    };
    let text = draft
        .description
        .as_deref()
        .map(without_source_lines)
        .filter(|text| !text.trim().is_empty());
    let Some(source) = draft.source.as_ref() else {
        return text;
    };
    let place = source_line(&DocSource {
        path: link.path.clone(),
        heading: source.heading.clone(),
        start_line: source.start_line.min(link.lines),
        end_line: source.end_line.min(link.lines),
    });
    Some(match text {
        Some(text) => format!("{text}\n\n{place}"),
        None => place,
    })
}

/// A draft run found by id: the run and the board its label names.
struct Found {
    run: Run,
    board: Id<Board>,
}

impl TicketDrafts {
    #[must_use]
    pub fn new(parts: DraftParts) -> Arc<Self> {
        let answers = AnswerRuns::new(AnswerParts {
            runs: parts.runs.clone(),
            config: parts.config.clone(),
            accounts: parts.accounts.clone(),
            picker: parts.picker.clone(),
            codex: parts.codex.clone(),
            memory_plugin: parts.memory_plugin.clone(),
            folder: parts.folder.clone(),
        });
        Arc::new(Self { parts, answers })
    }

    /// The runs that answer one prompt; other kinds of runs start through the same ones.
    #[must_use]
    pub fn answers(&self) -> Arc<AnswerRuns> {
        self.answers.clone()
    }

    /// Starts a draft run for `text` on a board; the run answers in its output.
    pub async fn start(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        text: &str,
    ) -> Result<TicketDraftView, AppError> {
        let found = self.board_of(project, board).await?;
        let text = ticket_draft::draft_text(text).map_err(|error| text_invalid(&error))?;
        let prompt = ticket_draft::prompt(
            found.board.name().as_str(),
            &found.project_key,
            &text,
            &new_marker()?,
        );
        self.begin(project, board, prompt).await
    }

    /// Starts a draft run over a document of the board, read from its checkout now.
    pub async fn start_document(
        &self,
        docs: &DocsService,
        project: Id<Project>,
        board: Id<Board>,
        path: &str,
    ) -> Result<TicketDraftView, AppError> {
        let found = self.board_of(project, board).await?;
        let file = docs.read(project, board, path).await?;
        ticket_draft::document_text_fits(&file.content).map_err(|_| document_too_large())?;
        let prompt = ticket_draft::document_prompt(
            found.board.name().as_str(),
            &found.project_key,
            file.path.as_str(),
            &file.content,
            &new_marker()?,
        );
        self.begin(project, board, prompt).await
    }

    /// The board, checked to belong to `project`.
    async fn board_of(
        &self,
        project: Id<Project>,
        board: Id<Board>,
    ) -> Result<BoardSummary, AppError> {
        let found = self
            .parts
            .boards
            .get(board)
            .await?
            .filter(|found| found.board.project() == project);
        match found {
            Some(found) => Ok(found),
            None => Err(boards::missing(self.parts.projects.as_ref(), project, board).await),
        }
    }

    async fn begin(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        prompt: String,
    ) -> Result<TicketDraftView, AppError> {
        let run = self
            .answers
            .start(&label_of(board), prompt, running(board))
            .await?;
        Ok(TicketDraftView {
            run: run.id(),
            project,
            board,
            state: DraftState::Running,
            created_at: run.created_at(),
            drafts: Vec::new(),
            dropped: Vec::new(),
            failure: None,
        })
    }

    /// The state of a draft run and, when it is ready, its drafts; never writes.
    pub async fn read(&self, run: Id<Run>) -> Result<TicketDraftView, AppError> {
        let Found { run, board } = self.find(run).await?;
        let project = self.project_of(run.id(), board).await?;
        let mut view = TicketDraftView {
            run: run.id(),
            project,
            board,
            state: DraftState::Running,
            created_at: run.created_at(),
            drafts: Vec::new(),
            dropped: Vec::new(),
            failure: None,
        };
        match self.answers.answer(&run).await? {
            AnswerState::Running => {}
            AnswerState::Cancelled => view.state = DraftState::Cancelled,
            AnswerState::Failed(failure) => {
                view.state = DraftState::Failed;
                view.failure = Some(DraftFailure {
                    code: match failure.kind {
                        AnswerFailureKind::Run => "ticket-draft-run-failed",
                        AnswerFailureKind::Answer => "ticket-draft-answer-invalid",
                    },
                    message: failure.message,
                });
            }
            AnswerState::Answer(text) => match parse_answer(&text) {
                Ok(set) => {
                    view.state = DraftState::Ready;
                    view.drafts = set.drafts;
                    view.dropped = set.dropped;
                }
                Err(error) => {
                    view.state = DraftState::Failed;
                    view.failure = Some(answer_invalid(error.to_string()));
                }
            },
        }
        Ok(view)
    }

    /// Asks a running draft run to stop; a finished one is `run-finished`.
    pub async fn cancel(&self, run: Id<Run>) -> Result<(), AppError> {
        self.find(run).await?;
        self.answers.cancel(run).await
    }

    /// Creates the confirmed drafts as tickets in one write; the views keep the order of `drafts`.
    pub async fn accept(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        run: Id<Run>,
        drafts: &[TicketDraft],
        actor: &Actor,
    ) -> Result<Vec<TicketView>, AppError> {
        self.accept_from(None, (project, board, run), drafts, actor)
            .await
    }

    /// As `accept` for drafts written from the document at `path`: the tickets get it as spec.
    pub async fn accept_document(
        &self,
        docs: &DocsService,
        path: &str,
        ids: (Id<Project>, Id<Board>, Id<Run>),
        drafts: &[TicketDraft],
        actor: &Actor,
    ) -> Result<Vec<TicketView>, AppError> {
        self.accept_from(Some((docs, path)), ids, drafts, actor)
            .await
    }

    async fn accept_from(
        &self,
        document: Option<(&DocsService, &str)>,
        (project, board, run): (Id<Project>, Id<Board>, Id<Run>),
        drafts: &[TicketDraft],
        actor: &Actor,
    ) -> Result<Vec<TicketView>, AppError> {
        let view = self.read(run).await?;
        if view.board != board || view.project != project {
            return Err(not_found(run));
        }
        if view.state != DraftState::Ready {
            return Err(not_ready(view.state));
        }
        let order = checked(drafts)?;
        let link = match document {
            Some((docs, path)) => Some(document_link(docs, project, board, path).await?),
            None => None,
        };
        let tickets = &self.parts.tickets;
        let mut write = tickets.repository().begin().await?;
        let found = write
            .board(board)
            .await?
            .filter(|(found, _)| found.project() == project);
        // a board deleted since the read takes its drafts with it
        let Some((found, project_key)) = found else {
            return Err(not_found(run));
        };
        let batch = Batch {
            board: &found,
            project_key: &project_key,
            actor,
            labels: &[],
            depends_on: &[],
            priority: None,
        };
        let written = write_drafts(
            tickets,
            write.as_mut(),
            &batch,
            drafts,
            &order,
            link.as_ref(),
        )
        .await?;
        write.commit().await?;
        if let Some(change) = &written.newest {
            self.parts.signal.notify(change);
        }
        Ok(written.tickets)
    }

    /// The draft run with this id; any other run, or none, is not found.
    async fn find(&self, id: Id<Run>) -> Result<Found, AppError> {
        let run = match self.parts.runs.get(id).await {
            Ok(run) => run,
            Err(error) if error.code() == "run-not-found" => return Err(not_found(id)),
            Err(error) => return Err(error),
        };
        let board = run
            .label()
            .as_str()
            .strip_prefix(LABEL_PREFIX)
            .and_then(|rest| Uuid::parse_str(rest).ok())
            .map(Id::from_uuid)
            .filter(|_| run.dispatch().is_none())
            .ok_or_else(|| not_found(id))?;
        Ok(Found { run, board })
    }

    /// The project of the board a draft belongs to; a board gone makes the draft gone too.
    async fn project_of(&self, run: Id<Run>, board: Id<Board>) -> Result<Id<Project>, AppError> {
        self.parts
            .boards
            .get(board)
            .await?
            .map(|found| found.board.project())
            .ok_or_else(|| not_found(run))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dependency_without_a_ticket_is_an_internal_error_not_a_skipped_entry() {
        let created: Vec<Option<(TicketKey, TicketView)>> = vec![None, None];
        assert_eq!(created_keys(&[], &created).unwrap(), Vec::<String>::new());
        for depends_on in [vec![1], vec![5]] {
            let error = created_keys(&depends_on, &created).unwrap_err();
            assert_eq!(
                (error.kind(), error.code()),
                (ErrorKind::Internal, "ticket-draft-order")
            );
        }
    }
}
