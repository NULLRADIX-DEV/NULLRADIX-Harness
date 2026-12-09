//! Draft runs: tickets from a rough text, started on a board, read from the output, cancelled.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use nullradix_domain::ticket_draft::{self, DraftError, DroppedDraft, TicketDraft};
use nullradix_domain::{Actor, Board, Id, Project, Run, RunStatus, TicketKey, Timestamp};
use parking_lot::Mutex;
use serde_json::Value;
use uuid::Uuid;

use super::accounts::{AccountPick, AccountPicker, AccountRequest, PickMode};
use super::draft_answer::parse_answer;
use super::invocation::{self, DraftInvocationInput};
use super::runs::profile_unknown;
use super::stream::{Joined, LineJoiner};
use crate::accounts::AccountService;
use crate::boards::{self, BoardRepository};
use crate::dispatcher_config::DispatcherConfigService;
use crate::projects::ProjectRepository;
use crate::runs::{DRAFT_LABEL_PREFIX, OutputStream, RunService, RunSpec};
use crate::tickets::{
    Kind, NewTicket, Placement, Reach, TicketService, TicketView, WriteOptions, refuse_open_title,
};
use crate::{AppError, Change, ChangeSignal, ErrorKind, FieldProblem};

/// Prefix of the label of a draft run; the board id follows.
const LABEL_PREFIX: &str = DRAFT_LABEL_PREFIX;

/// Output lines read per page.
const PAGE_LINES: u32 = 1000;
/// Longest output line kept whole.
const LINE_MAX: usize = 1024 * 1024;
/// Output bytes read in all; a run saying more has no usable answer.
const OUTPUT_MAX: usize = 8 * 1024 * 1024;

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
    /// Boards whose draft is being started; a second start on one fails.
    starting: Mutex<HashSet<Id<Board>>>,
}

impl std::fmt::Debug for TicketDrafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TicketDrafts").finish_non_exhaustive()
    }
}

/// Gives the place of a start back, also when the start fails or stops early.
struct Starting<'a> {
    set: &'a Mutex<HashSet<Id<Board>>>,
    board: Id<Board>,
}

impl Drop for Starting<'_> {
    fn drop(&mut self) {
        self.set.lock().remove(&self.board);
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

/// A draft run found by id: the run and the board its label names.
struct Found {
    run: Run,
    board: Id<Board>,
}

impl TicketDrafts {
    #[must_use]
    pub fn new(parts: DraftParts) -> Arc<Self> {
        Arc::new(Self {
            parts,
            starting: Mutex::default(),
        })
    }

    /// Starts a draft run for `text` on a board; the run answers in its output.
    pub async fn start(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        text: &str,
    ) -> Result<TicketDraftView, AppError> {
        let found = self
            .parts
            .boards
            .get(board)
            .await?
            .filter(|found| found.board.project() == project);
        let Some(found) = found else {
            return Err(boards::missing(self.parts.projects.as_ref(), project, board).await);
        };
        let text = ticket_draft::draft_text(text).map_err(|error| text_invalid(&error))?;
        if !self.starting.lock().insert(board) {
            return Err(running(board));
        }
        let _place = Starting {
            set: &self.starting,
            board,
        };
        let label = label_of(board);
        if self
            .parts
            .runs
            .active()
            .await?
            .iter()
            .any(|run| run.label().as_str() == label)
        {
            return Err(running(board));
        }
        let config = self.parts.config.get().await?.config;
        let chosen = match self
            .parts
            .picker
            .pick(&AccountRequest::default(), &config, PickMode::Start)
            .await?
        {
            AccountPick::Picked(chosen) => chosen,
            AccountPick::Waiting { reason, .. } => {
                return Err(super::control::no_account_free(reason));
            }
        };
        let name = config
            .planning
            .profile
            .as_deref()
            .unwrap_or(&config.default_profile);
        let profile = config.profile(name).ok_or_else(|| profile_unknown(name))?;
        let account = self.parts.accounts.get(chosen.account).await?;
        let id = self.parts.runs.next_id();
        let run_id = id.to_string();
        let invocation = invocation::draft(&DraftInvocationInput {
            claude: &config.claude,
            profile,
            memory_plugin: &self.parts.memory_plugin,
            run_id: &run_id,
            config_dir: account
                .config_dir()
                .map(nullradix_domain::ConfigDir::as_str),
            git_bash: config.claude.git_bash_path.as_deref(),
        });
        let spec = RunSpec {
            program: invocation.program,
            args: invocation.args,
            cwd: self.parts.folder.clone(),
            timeout: Some(invocation.timeout),
            env: invocation.env,
            stdin: Some(ticket_draft::prompt(
                found.board.name().as_str(),
                &found.project_key,
                &text,
            )),
            claude: true,
        };
        let run = self
            .parts
            .runs
            .start_planned(id, &label, &spec, None)
            .await?;
        self.parts.picker.record_start(run.id(), &chosen).await;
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
        match run.status() {
            RunStatus::Starting | RunStatus::Running => {}
            RunStatus::Cancelled => view.state = DraftState::Cancelled,
            RunStatus::Failed | RunStatus::TimedOut | RunStatus::Lost => {
                view.state = DraftState::Failed;
                view.failure = Some(DraftFailure {
                    code: "ticket-draft-run-failed",
                    message: run.error().map_or_else(
                        || format!("the run ended {}", run.status().as_str()),
                        str::to_owned,
                    ),
                });
            }
            RunStatus::Succeeded => match self.answer(run.id()).await? {
                Ok(text) => match parse_answer(&text) {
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
                Err(failure) => {
                    view.state = DraftState::Failed;
                    view.failure = Some(failure);
                }
            },
        }
        Ok(view)
    }

    /// Asks a running draft run to stop; a finished one is `run-finished`.
    pub async fn cancel(&self, run: Id<Run>) -> Result<(), AppError> {
        self.find(run).await?;
        self.parts.runs.cancel(run).await?;
        Ok(())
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
        let view = self.read(run).await?;
        if view.board != board || view.project != project {
            return Err(not_found(run));
        }
        if view.state != DraftState::Ready {
            return Err(not_ready(view.state));
        }
        let problems = ticket_draft::check_drafts(drafts);
        if !problems.is_empty() {
            return Err(drafts_invalid(problems));
        }
        let order = ticket_draft::creation_order(drafts).map_err(|error| drafts_cycle(&error))?;
        if let Some((first, again)) = ticket_draft::repeated_title(drafts) {
            return Err(repeated(again, first));
        }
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
        for (index, draft) in drafts.iter().enumerate() {
            refuse_open_title(write.as_mut(), board, &draft.title)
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
        for index in order {
            let draft = &drafts[index];
            let input = NewTicket {
                title: draft.title.clone(),
                description: draft.description.clone(),
                acceptance: draft.acceptance.clone(),
                labels: draft.labels.clone(),
                depends_on: created_keys(&draft.depends_on, &created)?,
                needs_planning: Some(true),
                steps: draft.steps.clone(),
                ..NewTicket::default()
            };
            let placement = Placement {
                board: &found,
                project_key: project_key.clone(),
                kind: Kind::of(&input)?,
            };
            let (ticket, change) = tickets
                .insert_new(
                    write.as_mut(),
                    placement,
                    &input,
                    actor,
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
        write.commit().await?;
        if let Some(change) = &newest {
            self.parts.signal.notify(change);
        }
        Ok(created
            .into_iter()
            .flatten()
            .map(|(_, ticket)| ticket.reindexed(&index))
            .collect())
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

    /// The answer text of the final result event, or why there is none.
    async fn answer(&self, run: Id<Run>) -> Result<Result<String, DraftFailure>, AppError> {
        let mut joiner = LineJoiner::with_cap(LINE_MAX);
        let mut result: Option<Result<String, &'static str>> = None;
        let mut total = 0_usize;
        let mut after = 0_i64;
        loop {
            let (_, progress) = self.parts.runs.output(run, after, PAGE_LINES).await?;
            let read = progress.lines.len();
            for line in progress.lines {
                after = line.seq;
                if line.stream != OutputStream::Stdout {
                    continue;
                }
                total = total.saturating_add(line.text.len());
                if total > OUTPUT_MAX {
                    return Ok(Err(answer_invalid("the output of the run is too large")));
                }
                match joiner.push(&line.text, line.continues) {
                    Some(Joined::Line(text)) => result = result_event(&text).or(result),
                    Some(Joined::Dropped) => {
                        result = Some(Err("a line of the output is too large"));
                    }
                    None => {}
                }
            }
            let full = progress.more || u32::try_from(read).is_ok_and(|read| read >= PAGE_LINES);
            if !full {
                break;
            }
        }
        match joiner.finish() {
            Some(Joined::Line(text)) => result = result_event(&text).or(result),
            Some(Joined::Dropped) => result = Some(Err("a line of the output is too large")),
            None => {}
        }
        Ok(match result {
            Some(Ok(text)) => Ok(text),
            Some(Err(reason)) => Err(answer_invalid(reason)),
            None => Err(answer_invalid("the run ended without a result")),
        })
    }
}

/// What a result event says: the answer text, or why it is no answer; other lines are `None`.
fn result_event(line: &str) -> Option<Result<String, &'static str>> {
    if !line.contains("\"result\"") {
        return None;
    }
    let event: Value = serde_json::from_str(line).ok()?;
    if event.get("type").and_then(Value::as_str) != Some("result") {
        return None;
    }
    let success = event.get("subtype").and_then(Value::as_str) == Some("success")
        && event.get("is_error").and_then(Value::as_bool) != Some(true);
    if !success {
        return Some(Err("the run ended with an error result"));
    }
    Some(
        event
            .get("result")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or("the result holds no text"),
    )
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
