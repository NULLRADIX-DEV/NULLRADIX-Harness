use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use nullradix_app::AppError;
use nullradix_app::auth::{Principal, decision_needs_person};
use nullradix_app::comments::Author;
use nullradix_app::tickets::{
    self, CardView, HistoryLine, NewTicket, PlanInput, StepGuard, StepPatch, TicketDetail,
    TicketFilter, TicketPatch, TicketScope, TicketView, WriteOptions,
};
use nullradix_app::worktrees;
use nullradix_domain::{Column, Id, Priority, TicketKey, TicketStatus, Version};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, is_person, refuse_agent};
use crate::comments::CommentDto;
use crate::estimates::CardEstimateDto;
use crate::questions::OpenQuestionDto;
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TicketStatusDto {
    Backlog,
    InPlanning,
    Planned,
    InProgress,
    Blocked,
    Done,
    NotNeeded,
}

impl From<TicketStatus> for TicketStatusDto {
    fn from(status: TicketStatus) -> Self {
        match status {
            TicketStatus::Backlog => Self::Backlog,
            TicketStatus::InPlanning => Self::InPlanning,
            TicketStatus::Planned => Self::Planned,
            TicketStatus::InProgress => Self::InProgress,
            TicketStatus::Blocked => Self::Blocked,
            TicketStatus::Done => Self::Done,
            TicketStatus::NotNeeded => Self::NotNeeded,
        }
    }
}

impl From<TicketStatusDto> for TicketStatus {
    fn from(status: TicketStatusDto) -> Self {
        match status {
            TicketStatusDto::Backlog => Self::Backlog,
            TicketStatusDto::InPlanning => Self::InPlanning,
            TicketStatusDto::Planned => Self::Planned,
            TicketStatusDto::InProgress => Self::InProgress,
            TicketStatusDto::Blocked => Self::Blocked,
            TicketStatusDto::Done => Self::Done,
            TicketStatusDto::NotNeeded => Self::NotNeeded,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PriorityDto {
    Low,
    Normal,
    High,
    Urgent,
}

impl From<Priority> for PriorityDto {
    fn from(priority: Priority) -> Self {
        match priority {
            Priority::Low => Self::Low,
            Priority::Normal => Self::Normal,
            Priority::High => Self::High,
            Priority::Urgent => Self::Urgent,
        }
    }
}

impl From<PriorityDto> for Priority {
    fn from(priority: PriorityDto) -> Self {
        match priority {
            PriorityDto::Low => Self::Low,
            PriorityDto::Normal => Self::Normal,
            PriorityDto::High => Self::High,
            PriorityDto::Urgent => Self::Urgent,
        }
    }
}

/// A board column: the statuses plus waiting, derived from open dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ColumnDto {
    Backlog,
    Waiting,
    InPlanning,
    Planned,
    InProgress,
    Blocked,
    Done,
    NotNeeded,
}

impl From<Column> for ColumnDto {
    fn from(column: Column) -> Self {
        match column {
            Column::Backlog => Self::Backlog,
            Column::Waiting => Self::Waiting,
            Column::InPlanning => Self::InPlanning,
            Column::Planned => Self::Planned,
            Column::InProgress => Self::InProgress,
            Column::Blocked => Self::Blocked,
            Column::Done => Self::Done,
            Column::NotNeeded => Self::NotNeeded,
        }
    }
}

fn keys(keys: &[TicketKey]) -> Vec<String> {
    keys.iter().map(ToString::to_string).collect()
}

/// A ticket as boards show it; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TicketDto {
    /// Human key such as `ARC-0007`.
    pub key: String,
    pub id: Uuid,
    pub project_id: Uuid,
    pub board_id: Uuid,
    pub number: u32,
    pub title: String,
    pub description: String,
    pub acceptance: String,
    pub plan: String,
    pub handbook: String,
    pub diagram: String,
    pub status: TicketStatusDto,
    pub priority: PriorityDto,
    pub labels: Vec<String>,
    pub depends_on: Vec<String>,
    pub assignee: Option<String>,
    pub needs_planning: bool,
    pub blocked_reason: Option<String>,
    /// Branch the ticket merges into; none means the default branch.
    pub target_branch: Option<String>,
    /// The spec the ticket belongs to, such as `001-login`.
    pub spec: Option<String>,
    /// The task inside the spec, such as `T012`.
    pub spec_task: Option<String>,
    /// Paths the ticket changes; a worktree is shared only while they do not overlap.
    pub touches: Vec<String>,
    /// Interfaces the ticket uses.
    pub consumes: Vec<String>,
    /// Interfaces the ticket delivers.
    pub produces: Vec<String>,
    /// Branch of the worktree the ticket works in right now.
    pub branch: Option<String>,
    /// Folder of that worktree on its runner.
    pub worktree: Option<String>,
    pub planned_by: Option<String>,
    pub planned_at: Option<i64>,
    /// Who plans the ticket now; a claim lives 15 minutes.
    pub planning_claim_by: Option<String>,
    pub planning_claim_at: Option<i64>,
    pub created_by_id: Uuid,
    pub created_by_name: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub version: i64,
    pub column: ColumnDto,
    /// Ahead of the work with an open dependency.
    pub waiting: bool,
    pub depends_open: Vec<String>,
    pub dependents: Vec<String>,
    /// Dependents becoming ready once this ticket is done.
    pub unlocks: Vec<String>,
    pub steps_done: u32,
    pub steps_total: u32,
    /// Open questions about the ticket; they hold it back from in progress and done.
    pub open_questions: Vec<OpenQuestionDto>,
}

impl From<TicketView> for TicketDto {
    fn from(view: TicketView) -> Self {
        let record = view.ticket.record();
        Self {
            key: record.key.to_string(),
            id: record.id.as_uuid(),
            project_id: record.project.as_uuid(),
            board_id: record.board.as_uuid(),
            number: record.key.number(),
            title: record.title.as_str().to_owned(),
            description: record.description.clone(),
            acceptance: record.acceptance.clone(),
            plan: record.plan.clone(),
            handbook: record.handbook.clone(),
            diagram: record.diagram.clone(),
            status: record.status.into(),
            priority: record.priority.into(),
            labels: record.labels.clone(),
            depends_on: keys(&record.depends_on),
            assignee: record.assignee.clone(),
            needs_planning: record.needs_planning,
            blocked_reason: record.blocked_reason.clone(),
            target_branch: record
                .target_branch
                .as_ref()
                .map(|branch| branch.as_str().to_owned()),
            spec: record.spec.clone(),
            spec_task: record.spec_task.clone(),
            touches: record.touches.clone(),
            consumes: record.consumes.clone(),
            produces: record.produces.clone(),
            branch: record.branch.clone(),
            worktree: record.worktree.clone(),
            planned_by: record.planned.as_ref().map(|(name, _)| name.clone()),
            planned_at: record.planned.as_ref().map(|(_, at)| at.as_millis()),
            planning_claim_by: record.planning_claim.as_ref().map(|(name, _)| name.clone()),
            planning_claim_at: record.planning_claim.as_ref().map(|(_, at)| at.as_millis()),
            created_by_id: record.created_by.as_uuid(),
            created_by_name: view.created_by_name,
            created_at: record.created_at.as_millis(),
            updated_at: record.updated_at.as_millis(),
            version: record.version.value(),
            column: view.column.into(),
            waiting: view.column == Column::Waiting,
            depends_open: keys(&view.depends_open),
            dependents: keys(&view.dependents),
            unlocks: keys(&view.unlocks),
            steps_done: view.steps.done,
            steps_total: view.steps.total,
            open_questions: view
                .open_questions
                .into_iter()
                .map(OpenQuestionDto::from)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TicketList {
    pub items: Vec<TicketDto>,
}

/// A long text of a ticket that a card only flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CardTextDto {
    Plan,
    Handbook,
    Diagram,
}

/// What a board card shows of a ticket; the ticket itself loads when it opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CardDto {
    /// Human key such as `ARC-0007`.
    pub key: String,
    /// The number in the key, which the search also accepts as `ARC-7`.
    pub number: u32,
    pub title: String,
    pub status: TicketStatusDto,
    pub priority: PriorityDto,
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    pub needs_planning: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    /// The long texts that hold more than whitespace.
    pub texts: Vec<CardTextDto>,
    /// Version of the ticket, for a change straight from the card.
    pub version: i64,
    pub column: ColumnDto,
    /// Ahead of the work with an open dependency.
    pub waiting: bool,
    pub depends_open: Vec<String>,
    pub steps_done: u32,
    pub steps_total: u32,
    /// Keys of the open questions about the ticket.
    pub open_questions: Vec<String>,
    /// When the ticket last entered done, in Unix milliseconds; null while it is not done.
    pub done_at: Option<i64>,
    /// The spec the ticket belongs to; null when none.
    pub spec: Option<String>,
    /// Done, and a work worktree of the ticket is still live.
    pub awaiting_merge: bool,
    /// The estimate of the ticket; none while it has none.
    pub estimate: Option<CardEstimateDto>,
}

impl From<CardView> for CardDto {
    fn from(view: CardView) -> Self {
        let card = view.card;
        Self {
            key: card.key.to_string(),
            number: card.key.number(),
            title: card.title.as_str().to_owned(),
            status: card.status.into(),
            priority: card.priority.into(),
            labels: card.labels,
            assignee: card.assignee,
            needs_planning: card.needs_planning,
            blocked_reason: card.blocked_reason,
            texts: [
                (card.texts.plan, CardTextDto::Plan),
                (card.texts.handbook, CardTextDto::Handbook),
                (card.texts.diagram, CardTextDto::Diagram),
            ]
            .into_iter()
            .filter_map(|(present, text)| present.then_some(text))
            .collect(),
            version: card.version.value(),
            column: view.column.into(),
            waiting: view.column == Column::Waiting,
            depends_open: keys(&view.depends_open),
            steps_done: card.steps.done,
            steps_total: card.steps.total,
            open_questions: card
                .open_questions
                .iter()
                .map(|question| question.key.to_string())
                .collect(),
            done_at: card.done_at.map(nullradix_domain::Timestamp::as_millis),
            spec: card.spec,
            awaiting_merge: card.awaiting_merge,
            estimate: card.estimate.map(CardEstimateDto::from),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CardList {
    pub items: Vec<CardDto>,
}

/// One change in a ticket's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDto {
    pub at: i64,
    pub actor_id: Uuid,
    pub actor_name: String,
    pub field: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub note: Option<String>,
}

impl From<HistoryLine> for HistoryDto {
    fn from(line: HistoryLine) -> Self {
        Self {
            at: line.at.as_millis(),
            actor_id: line.actor.as_uuid(),
            actor_name: line.actor_name,
            field: line.field,
            from: line.from,
            to: line.to,
            note: line.note,
        }
    }
}

/// A work step; numbers count from 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StepDto {
    pub id: Uuid,
    pub number: u32,
    pub text: String,
    pub done: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TicketDetailDto {
    pub ticket: TicketDto,
    /// Oldest first.
    pub history: Vec<HistoryDto>,
    pub steps: Vec<StepDto>,
    /// Oldest first.
    pub comments: Vec<CommentDto>,
}

impl From<TicketDetail> for TicketDetailDto {
    fn from(detail: TicketDetail) -> Self {
        Self {
            ticket: detail.view.into(),
            history: detail.history.into_iter().map(HistoryDto::from).collect(),
            steps: (1..)
                .zip(detail.steps)
                .map(|(number, step)| StepDto {
                    id: step.id.as_uuid(),
                    number,
                    text: step.text,
                    done: step.done,
                    detail: step.detail,
                })
                .collect(),
            comments: detail.comments.into_iter().map(CommentDto::from).collect(),
        }
    }
}

/// A new ticket; left out fields take the defaults: backlog, normal, needs planning.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateTicket {
    pub title: String,
    pub description: Option<String>,
    pub acceptance: Option<String>,
    /// Read as text; an unknown status is `status-invalid` as on the legacy board.
    #[schema(value_type = Option<TicketStatusDto>)]
    pub status: Option<String>,
    /// Read as text; an unknown priority is `priority-invalid`.
    #[schema(value_type = Option<PriorityDto>)]
    pub priority: Option<String>,
    /// Entries may hold several labels split by commas.
    #[serde(default)]
    pub labels: Vec<String>,
    /// Ticket keys, case and padding do not matter.
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub needs_planning: Option<bool>,
    pub target_branch: Option<String>,
    /// The spec of the ticket; blank means none.
    pub spec: Option<String>,
    /// The task inside the spec.
    pub spec_task: Option<String>,
    /// Paths the ticket changes; entries are trimmed and blank ones dropped.
    #[serde(default)]
    pub touches: Vec<String>,
    /// Interfaces the ticket uses.
    #[serde(default)]
    pub consumes: Vec<String>,
    /// Interfaces the ticket delivers.
    #[serde(default)]
    pub produces: Vec<String>,
    /// Lifts the dependency, question and not-needed locks.
    #[serde(default)]
    pub force: bool,
    /// Allows an open ticket with the same title on the board.
    #[serde(default)]
    pub allow_duplicate: bool,
    /// Texts of work steps, none done.
    #[serde(default)]
    pub steps: Vec<String>,
    /// Name to write under, such as `claude`; the acting person when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Agent session of the caller; a name then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct BoardTicketsPath {
    /// Project id.
    project_id: Uuid,
    /// Board id.
    board_id: Uuid,
}

/// Reads a field, missing, `null` or a value, into a double option.
#[expect(
    clippy::option_option,
    reason = "missing keeps a field, null clears it"
)]
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// A change of fields; left out fields stay, `null` clears those allowed empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateTicket {
    /// Version the change is based on.
    pub version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handbook: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagram: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<TicketStatusDto>)]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<PriorityDto>)]
    pub priority: Option<String>,
    /// Replaces the labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, nullable)]
    pub assignee: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_planning: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, nullable)]
    pub blocked_reason: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    /// Replaces the dependencies and then ignores the add list; the remove list applies last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on_add: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on_remove: Option<Vec<String>>,
    /// Moves the ticket to another board of its project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_id: Option<Uuid>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, nullable)]
    pub target_branch: Option<Option<String>>,
    /// The spec of the ticket; null or blank clears it.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, nullable)]
    pub spec: Option<Option<String>>,
    /// The task inside the spec; null or blank clears it.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, nullable)]
    pub spec_task: Option<Option<String>>,
    /// Replaces the paths the ticket changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touches: Option<Vec<String>>,
    /// Replaces the interfaces the ticket uses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumes: Option<Vec<String>>,
    /// Replaces the interfaces the ticket delivers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub produces: Option<Vec<String>>,
    /// Only null, clearing both branch and worktree; a value is refused.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, nullable)]
    pub branch: Option<Option<String>>,
    /// Only null, clearing both branch and worktree; a value is refused.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, nullable)]
    pub worktree: Option<Option<String>>,
    /// Lifts the dependency, question and not-needed locks.
    #[serde(default)]
    pub force: bool,
    /// Name to write under, such as `claude`; the acting person when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Agent session of the caller; a name then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// A move to another column; done needs acceptance criteria, here or on the ticket.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MoveTicket {
    /// Required; read as text so a missing one is `status-missing` as on the legacy board.
    #[schema(value_type = Option<TicketStatusDto>)]
    pub status: Option<String>,
    /// Version the move is based on; without one the move checks none.
    pub version: Option<i64>,
    /// Ignored when the move starts a run.
    pub acceptance: Option<String>,
    /// Lifts the dependency, question and not-needed locks; ignored when the move starts a run.
    #[serde(default)]
    pub force: bool,
    /// Name to write under, such as `claude`; the acting person when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Agent session of the caller; a name then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// A new work step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddStep {
    pub text: String,
    /// Guidance for the step; blank guidance is none.
    pub detail: Option<String>,
    /// Position from 1; without one the step goes last.
    pub at: Option<i64>,
    /// Version of the ticket the change is based on.
    pub version: Option<i64>,
    /// The text the step at `at` had when it was read.
    pub expect_text: Option<String>,
    /// Name to write under, such as `claude`; the acting person when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Agent session of the caller; a name then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// A change of one step; left out fields stay, a `null` detail removes the guidance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangeStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, nullable)]
    pub detail: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// The text the step had when it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_text: Option<String>,
    /// Name to write under, such as `claude`; the acting person when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Agent session of the caller; a name then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// A move of one step to another number.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MoveStep {
    pub to: i64,
    pub version: Option<i64>,
    pub expect_text: Option<String>,
    /// Name to write under, such as `claude`; the acting person when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Agent session of the caller; a name then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct StepPath {
    /// Ticket key such as `ARC-0007`.
    ticket_key: String,
    /// Step id; it stays while the step's number changes.
    step_id: Uuid,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct RemoveStepQuery {
    version: Option<i64>,
    /// The text the step had when it was read.
    expect_text: Option<String>,
    /// Name to write under, such as `claude`; the acting person when left out.
    author: Option<String>,
    /// Agent session of the caller; a name then writes as a session of that name.
    session: Option<String>,
}

fn guard(version: Option<i64>, expect_text: Option<String>) -> Result<StepGuard, AppError> {
    Ok(StepGuard {
        version: version.map(AppError::client_version).transpose()?,
        expect_text,
    })
}

/// Tickets of other boards of the same project to bring onto this board.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportTickets {
    /// 1 to 200 ticket keys; all move or none.
    pub ticket_keys: Vec<String>,
    /// Name to write under, such as `claude`; the acting person when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Agent session of the caller; a name then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportedTickets {
    pub moved: Vec<TicketDto>,
}

/// A claim of a ticket for an agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimTicket {
    pub agent: String,
    /// In progress when left out.
    #[schema(value_type = Option<TicketStatusDto>)]
    pub status: Option<String>,
    pub version: Option<i64>,
    /// Takes the ticket from another assignee and lifts the locks.
    #[serde(default)]
    pub force: bool,
    /// Agent session of the caller; the agent then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseTicket {
    /// A new status runs the locks of any status change.
    #[schema(value_type = Option<TicketStatusDto>)]
    pub status: Option<String>,
    /// Name to write under, such as `claude`; the acting person when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Agent session of the caller; a name then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcceptTicket {
    pub version: Option<i64>,
}

/// A plan; at least one of plan, handbook and diagram.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WritePlan {
    pub plan: Option<String>,
    pub handbook: Option<String>,
    /// Mermaid; a Markdown fence around it is dropped.
    pub diagram: Option<String>,
    pub acceptance: Option<String>,
    /// Planned when left out.
    #[schema(value_type = Option<TicketStatusDto>)]
    pub status: Option<String>,
    /// Name to write under, such as `planner-ARC-0007`; the acting person when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Agent session of the caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimPlanning {
    pub agent: String,
    /// Agent session of the caller; the agent then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// The next ticket needing planning, claimed for an agent when one is named.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NextPlanningClaim {
    pub agent: String,
    pub project_id: Option<Uuid>,
    pub board_id: Option<Uuid>,
    /// Agent session of the caller; the agent then writes as a session of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NextPlanning {
    /// None when no ticket needs planning.
    pub ticket: Option<TicketDto>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct PlanningScope {
    project_id: Option<Uuid>,
    board_id: Option<Uuid>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct AgentQuery {
    /// Name of the agent holding the claim.
    agent: String,
    /// Agent session of the caller; the agent then writes as a session of that name.
    session: Option<String>,
}

fn scope(project: Option<Uuid>, board: Option<Uuid>) -> TicketScope {
    TicketScope {
        project: project.map(Id::from_uuid),
        board: board.map(Id::from_uuid),
    }
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DeleteTicketQuery {
    /// Version the deletion is based on; without one it checks none.
    version: Option<i64>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct TicketPath {
    /// Ticket key such as `ARC-0007`; case and padding do not matter.
    pub(crate) ticket_key: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct CardQuery {
    /// The board whose cards to read.
    board_id: Uuid,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct TicketQuery {
    project_id: Option<Uuid>,
    board_id: Option<Uuid>,
    /// Comma-separated columns, such as `waiting,planned`.
    columns: Option<String>,
    needs_planning: Option<bool>,
    /// Exact assignee name.
    assignee: Option<String>,
    /// Exact label.
    label: Option<String>,
    /// Case-insensitive text in the key, title or description.
    query: Option<String>,
}

impl TicketQuery {
    fn into_filter(self) -> Result<TicketFilter, AppError> {
        Ok(TicketFilter {
            scope: TicketScope {
                project: self.project_id.map(Id::from_uuid),
                board: self.board_id.map(Id::from_uuid),
            },
            columns: match self.columns.as_deref() {
                Some(text) => tickets::columns(text)?,
                None => None,
            },
            needs_planning: self.needs_planning,
            assignee: self.assignee,
            label: self.label,
            query: self.query,
        })
    }
}

#[utoipa::path(
    get,
    path = "/tickets",
    tag = "tickets",
    params(TicketQuery),
    responses(
        (status = 200, description = "Tickets in display order", body = TicketList),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn list_tickets(
    State(state): State<ApiState>,
    ApiQuery(query): ApiQuery<TicketQuery>,
) -> Result<Json<TicketList>, ApiError> {
    let filter = query.into_filter()?;
    let items = state
        .tickets
        .list(&filter)
        .await?
        .into_iter()
        .map(TicketDto::from)
        .collect();
    Ok(Json(TicketList { items }))
}

#[utoipa::path(
    get,
    path = "/cards",
    tag = "tickets",
    params(CardQuery),
    responses(
        (status = 200, description = "Cards of the board in display order", body = CardList),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn list_cards(
    State(state): State<ApiState>,
    ApiQuery(query): ApiQuery<CardQuery>,
) -> Result<Json<CardList>, ApiError> {
    let items = state
        .tickets
        .cards(scope(None, Some(query.board_id)))
        .await?
        .into_iter()
        .map(CardDto::from)
        .collect();
    Ok(Json(CardList { items }))
}

#[utoipa::path(
    post,
    path = "/projects/{projectId}/boards/{boardId}/tickets",
    tag = "tickets",
    params(BoardTicketsPath),
    request_body = CreateTicket,
    responses(
        (status = 201, body = TicketDto,
            headers(("Location" = String, description = "URL of the new ticket"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent and gives a label `effort:` or `profile:`, which fixes the level of the build", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "An open ticket has the same title", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn create_ticket(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<BoardTicketsPath>,
    ApiJson(input): ApiJson<CreateTicket>,
) -> Result<(StatusCode, HeaderMap, Json<TicketDto>), ApiError> {
    let options = WriteOptions {
        by_person: is_person(&principal, context),
        force: input.force,
        allow_duplicate: input.allow_duplicate,
        from_agent: context.is_agent(),
    };
    let actor = author_without_ticket(
        &state,
        &principal,
        context,
        input.author.as_deref(),
        input.session.as_deref(),
    )
    .await?;
    let ticket = NewTicket {
        title: input.title,
        description: input.description,
        acceptance: input.acceptance,
        status: input.status,
        priority: input.priority,
        labels: input.labels,
        depends_on: input.depends_on,
        needs_planning: input.needs_planning,
        target_branch: input.target_branch,
        spec: input.spec,
        spec_task: input.spec_task,
        touches: input.touches,
        consumes: input.consumes,
        produces: input.produces,
        steps: input.steps,
    };
    let created = TicketDto::from(
        state
            .tickets
            .create(
                Id::from_uuid(path.project_id),
                Id::from_uuid(path.board_id),
                &ticket,
                &actor,
                options,
            )
            .await?,
    );
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&format!("{API_PREFIX}/tickets/{}", created.key)) {
        headers.insert(header::LOCATION, value);
    }
    Ok((StatusCode::CREATED, headers, Json(created)))
}

#[utoipa::path(
    get,
    path = "/tickets/{ticketKey}",
    tag = "tickets",
    params(TicketPath),
    responses(
        (status = 200, body = TicketDetailDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn get_ticket(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<TicketPath>,
) -> Result<Json<TicketDetailDto>, ApiError> {
    Ok(Json(state.tickets.get(&path.ticket_key).await?.into()))
}

pub(crate) fn writer(principal: &Principal, context: AgentContext, force: bool) -> WriteOptions {
    WriteOptions {
        by_person: is_person(principal, context),
        force,
        allow_duplicate: false,
        from_agent: context.is_agent(),
    }
}

/// Longest session text a caller may send; it only marks the write as coming from a run.
const SESSION_MAX: usize = 200;

fn check_session(session: Option<&str>) -> Result<(), AppError> {
    if session.is_some_and(|text| text.chars().count() > SESSION_MAX) {
        return Err(AppError::text(
            nullradix_domain::TextError::TooLong(SESSION_MAX),
            "session-empty",
            String::from("the session is too long"),
        ));
    }
    Ok(())
}

/// The actor of a write; a named author is made only for a valid request on a ticket.
pub(crate) async fn author_of(
    state: &ApiState,
    principal: &Principal,
    context: AgentContext,
    name: Option<&str>,
    session: Option<&str>,
    ticket_key: &str,
) -> Result<nullradix_domain::Actor, AppError> {
    check_session(session)?;
    if !is_person(principal, context) {
        state.tickets.get(ticket_key).await?;
    }
    author_without_ticket(state, principal, context, name, session).await
}

/// The actor of a write without a ticket yet; made before the request is checked.
pub(crate) async fn author_without_ticket(
    state: &ApiState,
    principal: &Principal,
    context: AgentContext,
    name: Option<&str>,
    session: Option<&str>,
) -> Result<nullradix_domain::Actor, AppError> {
    check_session(session)?;
    let author = Author {
        by_person: is_person(principal, context),
        name,
        session,
    };
    state.comments.author(author, &state.person).await
}

/// An agent named after a ticket writes only to that ticket; a person writes anywhere.
pub(crate) async fn check_agent_target(
    state: &ApiState,
    principal: &Principal,
    name: Option<&str>,
    ticket_key: &str,
) -> Result<(), AppError> {
    let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
        return Ok(());
    };
    if matches!(principal, Principal::Session { .. }) {
        return Ok(());
    }
    let work = state.dispatcher_config.get().await?.config.agent_prefix;
    let target = nullradix_domain::TicketKey::parse(ticket_key)
        .map_or_else(|_| ticket_key.to_owned(), |key| key.to_string());
    let named = [
        nullradix_domain::PLAN_AGENT_PREFIX,
        nullradix_domain::RESEARCH_AGENT_PREFIX,
        work.as_str(),
    ]
    .into_iter()
    .filter(|prefix| !prefix.is_empty())
    .find_map(|prefix| name.strip_prefix(prefix));
    match named {
        Some(own) if own != target => Err(AppError::invalid(
            "author-other-ticket",
            format!("the agent {name} may write only to its own ticket, not to {target}"),
        )),
        _ => Ok(()),
    }
}

fn version(value: Option<i64>) -> Result<Option<Version>, AppError> {
    value.map(AppError::client_version).transpose()
}

#[utoipa::path(
    patch,
    path = "/tickets/{ticketKey}",
    tag = "tickets",
    params(TicketPath),
    request_body = UpdateTicket,
    responses(
        (status = 200, body = TicketDetailDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent and would move a ticket that waits for a person, take off the autopilot except label, add or change a label `effort:` or `profile:` (which fixes the level of the build), or remove a dependency that is still open", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, description = "A field is refused; a board move also fails with `ticket-already-on-board`, `board-other-project` or `ticket-worktree-other-repository` (a started ticket stays in its repository)", body = Problem),
    )
)]
pub(crate) async fn update_ticket(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<UpdateTicket>,
) -> Result<Json<TicketDetailDto>, ApiError> {
    if input.status.is_some() || input.blocked_reason.is_some() || input.assignee.is_some() {
        crate::teams::refuse_member(&state, &headers).await?;
    }
    let link = [&input.branch, &input.worktree];
    if link.iter().any(|given| matches!(given, Some(Some(_)))) {
        return Err(worktrees::link_only_clears().into());
    }
    let clear_link = link.iter().any(|given| given.is_some());
    let expected = AppError::client_version(input.version)?;
    let options = writer(&principal, context, input.force);
    let actor = author_of(
        &state,
        &principal,
        context,
        input.author.as_deref(),
        input.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let changes = TicketPatch {
        title: input.title,
        description: input.description,
        plan: input.plan,
        handbook: input.handbook,
        diagram: input.diagram,
        status: input.status,
        priority: input.priority,
        labels: input.labels,
        assignee: input.assignee,
        needs_planning: input.needs_planning,
        blocked_reason: input.blocked_reason,
        acceptance: input.acceptance,
        depends_on: input.depends_on,
        depends_on_add: input.depends_on_add,
        depends_on_remove: input.depends_on_remove,
        board: input.board_id.map(Id::from_uuid),
        target_branch: input.target_branch,
        spec: input.spec,
        spec_task: input.spec_task,
        touches: input.touches,
        consumes: input.consumes,
        produces: input.produces,
        clear_link,
    };
    let detail = state
        .tickets
        .update(&path.ticket_key, &changes, &actor, expected, options)
        .await?;
    Ok(Json(detail.into()))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/move",
    tag = "tickets",
    params(TicketPath),
    request_body = MoveTicket,
    responses(
        (status = 200, body = TicketDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent and would move a ticket that waits for a person", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version (`version-conflict`), or from a person moving into In Planning or In Progress: `ticket-run-under-way`, `dispatch-paused` (the dispatcher is paused), `budget-reached` (a budget over all runs or of the project is reached), `dispatch-no-account` (no account of the run's agent is free), `plan-running`, `plan-claimed`, `plan-worktree-busy`, `work-folder-busy` or `work-start-conflict`", body = Problem),
        (status = 422, description = "The move is invalid, or from a person moving into In Planning: `plan-not-possible`, `plan-waiting-person`, `plan-waiting-question` or `plan-no-repo`; into In Progress: `work-not-ready`", body = Problem),
        (status = 503, description = "From a person moving into In Planning or In Progress: the runner could not start the run (`runner-failed`, or `work-start-failed` for the work)", body = Problem),
    )
)]
/// A person's move into In Planning or In Progress starts that column's run; others only move.
pub(crate) async fn move_ticket(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<MoveTicket>,
) -> Result<Json<TicketDto>, ApiError> {
    crate::teams::refuse_member(&state, &headers).await?;
    let actor = author_of(
        &state,
        &principal,
        context,
        input.author.as_deref(),
        input.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let starts_a_run = input
        .status
        .as_deref()
        .and_then(|status| TicketStatus::parse(status).ok())
        .filter(|status| matches!(status, TicketStatus::InPlanning | TicketStatus::InProgress))
        .filter(|_| is_person(&principal, context));
    if let Some(to) = starts_a_run {
        let view = state
            .dispatcher
            .move_by_person(&path.ticket_key, to, version(input.version)?, &actor)
            .await?;
        return Ok(Json(view.into()));
    }
    let view = state
        .tickets
        .move_to(
            &path.ticket_key,
            input.status.as_deref(),
            input.acceptance.as_deref(),
            &actor,
            version(input.version)?,
            writer(&principal, context, input.force),
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    delete,
    path = "/tickets/{ticketKey}",
    tag = "tickets",
    params(TicketPath, DeleteTicketQuery),
    responses(
        (status = 204, description = "The ticket is gone, a tombstone keeps key and title"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn delete_ticket(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiQuery(query): ApiQuery<DeleteTicketQuery>,
) -> Result<StatusCode, ApiError> {
    state
        .tickets
        .delete(
            &path.ticket_key,
            &state.person,
            version(query.version)?,
            context.is_agent(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/steps",
    tag = "tickets",
    params(TicketPath),
    request_body = AddStep,
    responses(
        (status = 201, body = TicketDetailDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version or a changed step", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn add_step(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<AddStep>,
) -> Result<(StatusCode, Json<TicketDetailDto>), ApiError> {
    let actor = author_of(
        &state,
        &principal,
        context,
        input.author.as_deref(),
        input.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let detail = state
        .tickets
        .add_step(
            &path.ticket_key,
            &input.text,
            input.detail.as_deref(),
            input.at,
            &guard(input.version, input.expect_text)?,
            &actor,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(detail.into())))
}

#[utoipa::path(
    patch,
    path = "/tickets/{ticketKey}/steps/{stepId}",
    tag = "tickets",
    params(StepPath),
    request_body = ChangeStep,
    responses(
        (status = 200, body = TicketDetailDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version or a changed step", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn change_step(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<StepPath>,
    ApiJson(input): ApiJson<ChangeStep>,
) -> Result<Json<TicketDetailDto>, ApiError> {
    let actor = author_of(
        &state,
        &principal,
        context,
        input.author.as_deref(),
        input.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let step = StepPatch {
        text: input.text,
        detail: input.detail,
        done: input.done,
    };
    let detail = state
        .tickets
        .change_step(
            &path.ticket_key,
            Id::from_uuid(path.step_id),
            &step,
            &guard(input.version, input.expect_text)?,
            &actor,
        )
        .await?;
    Ok(Json(detail.into()))
}

#[utoipa::path(
    delete,
    path = "/tickets/{ticketKey}/steps/{stepId}",
    tag = "tickets",
    params(StepPath, RemoveStepQuery),
    responses(
        (status = 200, description = "The ticket without the step", body = TicketDetailDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version or a changed step", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn remove_step(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<StepPath>,
    ApiQuery(query): ApiQuery<RemoveStepQuery>,
) -> Result<Json<TicketDetailDto>, ApiError> {
    let actor = author_of(
        &state,
        &principal,
        context,
        query.author.as_deref(),
        query.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let detail = state
        .tickets
        .remove_step(
            &path.ticket_key,
            Id::from_uuid(path.step_id),
            &guard(query.version, query.expect_text)?,
            &actor,
        )
        .await?;
    Ok(Json(detail.into()))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/steps/{stepId}/move",
    tag = "tickets",
    params(StepPath),
    request_body = MoveStep,
    responses(
        (status = 200, body = TicketDetailDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version or a changed step", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn move_step(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<StepPath>,
    ApiJson(input): ApiJson<MoveStep>,
) -> Result<Json<TicketDetailDto>, ApiError> {
    let actor = author_of(
        &state,
        &principal,
        context,
        input.author.as_deref(),
        input.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let detail = state
        .tickets
        .move_step(
            &path.ticket_key,
            Id::from_uuid(path.step_id),
            input.to,
            &guard(input.version, input.expect_text)?,
            &actor,
        )
        .await?;
    Ok(Json(detail.into()))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/claim",
    tag = "tickets",
    params(TicketPath),
    request_body = ClaimTicket,
    responses(
        (status = 200, body = TicketDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent and would move a ticket that waits for a person", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Assigned already, or a stale version", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn claim_ticket(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<ClaimTicket>,
) -> Result<Json<TicketDto>, ApiError> {
    crate::teams::refuse_member(&state, &headers).await?;
    let actor = author_of(
        &state,
        &principal,
        context,
        Some(&input.agent),
        input.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let view = state
        .tickets
        .claim(
            &path.ticket_key,
            &input.agent,
            input.status.as_deref(),
            &actor,
            version(input.version)?,
            input.force,
            context.is_agent(),
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/release",
    tag = "tickets",
    params(TicketPath),
    request_body = ReleaseTicket,
    responses(
        (status = 200, body = TicketDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent and would move a ticket that waits for a person", body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn release_ticket(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<ReleaseTicket>,
) -> Result<Json<TicketDto>, ApiError> {
    crate::teams::refuse_member(&state, &headers).await?;
    let actor = author_of(
        &state,
        &principal,
        context,
        input.author.as_deref(),
        input.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let view = state
        .tickets
        .release(
            &path.ticket_key,
            input.status.as_deref(),
            &actor,
            None,
            writer(&principal, context, false),
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/accept",
    tag = "tickets",
    params(TicketPath),
    request_body = AcceptTicket,
    responses(
        (status = 200, body = TicketDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn accept_ticket(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<AcceptTicket>,
) -> Result<Json<TicketDto>, ApiError> {
    crate::teams::refuse_member(&state, &headers).await?;
    refuse_agent(context, || decision_needs_person("accepting a ticket"))?;
    let view = state
        .decisions
        .accept(
            &path.ticket_key,
            &state.person,
            version(input.version)?,
            matches!(principal, Principal::Session { .. }),
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    put,
    path = "/tickets/{ticketKey}/plan",
    tag = "tickets",
    params(TicketPath),
    request_body = WritePlan,
    responses(
        (status = 200, body = TicketDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent and would move a ticket that waits for a person", body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn write_plan(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<WritePlan>,
) -> Result<Json<TicketDto>, ApiError> {
    let plan = PlanInput {
        plan: input.plan,
        handbook: input.handbook,
        diagram: input.diagram,
        acceptance: input.acceptance,
        status: input.status,
    };
    check_agent_target(
        &state,
        &principal,
        input.author.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let actor = author_of(
        &state,
        &principal,
        context,
        input.author.as_deref(),
        input.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let view = state
        .tickets
        .plan(
            &path.ticket_key,
            &plan,
            &actor,
            writer(&principal, context, false),
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/planning-claim",
    tag = "tickets",
    params(TicketPath),
    request_body = ClaimPlanning,
    responses(
        (status = 200, body = TicketDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Another agent plans it", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn claim_planning(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<ClaimPlanning>,
) -> Result<Json<TicketDto>, ApiError> {
    let actor = author_of(
        &state,
        &principal,
        context,
        Some(&input.agent),
        input.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    let view = state
        .tickets
        .claim_planning(&path.ticket_key, &input.agent, &actor, context.is_agent())
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    delete,
    path = "/tickets/{ticketKey}/planning-claim",
    tag = "tickets",
    params(TicketPath, AgentQuery),
    responses(
        (status = 204, description = "The agent no longer holds a claim"),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn release_planning(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiQuery(query): ApiQuery<AgentQuery>,
) -> Result<StatusCode, ApiError> {
    let actor = author_of(
        &state,
        &principal,
        context,
        Some(&query.agent),
        query.session.as_deref(),
        &path.ticket_key,
    )
    .await?;
    state
        .tickets
        .release_planning(&path.ticket_key, &query.agent, &actor, context.is_agent())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/planning-queue",
    tag = "tickets",
    params(PlanningScope),
    responses(
        (status = 200, description = "The next ticket that needs planning", body = NextPlanning),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn next_planning(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiQuery(query): ApiQuery<PlanningScope>,
) -> Result<Json<NextPlanning>, ApiError> {
    let ticket = state
        .tickets
        .next_planning(
            scope(query.project_id, query.board_id),
            None,
            &state.person,
            context.is_agent(),
        )
        .await?;
    Ok(Json(NextPlanning {
        ticket: ticket.map(TicketDto::from),
    }))
}

#[utoipa::path(
    post,
    path = "/planning-queue/claim",
    tag = "tickets",
    request_body = NextPlanningClaim,
    responses(
        (status = 200, description = "The claimed ticket, if any needs planning", body = NextPlanning),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn claim_next_planning(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiJson(input): ApiJson<NextPlanningClaim>,
) -> Result<Json<NextPlanning>, ApiError> {
    let actor = author_without_ticket(
        &state,
        &principal,
        context,
        Some(&input.agent),
        input.session.as_deref(),
    )
    .await?;
    let ticket = state
        .tickets
        .next_planning(
            scope(input.project_id, input.board_id),
            Some(&input.agent),
            &actor,
            context.is_agent(),
        )
        .await?;
    Ok(Json(NextPlanning {
        ticket: ticket.map(TicketDto::from),
    }))
}

#[utoipa::path(
    post,
    path = "/projects/{projectId}/boards/{boardId}/ticket-imports",
    tag = "tickets",
    params(BoardTicketsPath),
    request_body = ImportTickets,
    responses(
        (status = 200, description = "The tickets on their new board", body = ImportedTickets),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, description = "`input-invalid`, `ticket-already-on-board`, `board-other-project` or `ticket-worktree-other-repository` (a started ticket stays in its repository); no ticket moves", body = Problem),
    )
)]
pub(crate) async fn import_tickets(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<BoardTicketsPath>,
    ApiJson(input): ApiJson<ImportTickets>,
) -> Result<Json<ImportedTickets>, ApiError> {
    let actor = author_without_ticket(
        &state,
        &principal,
        context,
        input.author.as_deref(),
        input.session.as_deref(),
    )
    .await?;
    let moved = state
        .tickets
        .move_to_board(
            Id::from_uuid(path.project_id),
            Id::from_uuid(path.board_id),
            &input.ticket_keys,
            &actor,
        )
        .await?;
    Ok(Json(ImportedTickets {
        moved: moved.into_iter().map(TicketDto::from).collect(),
    }))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::json;

    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, local, open_session, send, test_api,
    };

    async fn board_path(api: &TestApi) -> String {
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        format!(
            "/api/v1/projects/{}/boards/{}/tickets",
            project.id().as_uuid(),
            board.id().as_uuid()
        )
    }

    #[tokio::test]
    async fn tickets_are_created_on_a_board_and_read_by_key() {
        let api = test_api().await;
        let path = board_path(&api).await;
        let body = json!({ "title": "Fix it", "labels": ["ui, api"], "priority": "high" });
        let request = bearer(Request::post(path.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, ticket) = send(&api.router, request).await;
        assert_eq!(status, 201);
        assert_eq!(
            (ticket["key"].as_str(), ticket["column"].as_str()),
            (Some("ARC-0001"), Some("backlog"))
        );
        assert_eq!(ticket["labels"], json!(["ui", "api"]));

        let request = bearer(Request::post(path.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "title": "fix IT" }).to_string()))
            .unwrap();
        let (status, _, problem) = send(&api.router, request).await;
        assert_eq!(
            (
                status.as_u16(),
                problem["code"].as_str(),
                problem["existing"].as_str()
            ),
            (409, Some("ticket-duplicate"), Some("ARC-0001"))
        );

        let request = bearer(Request::post(path.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "title": "x", "status": "not-needed" }).to_string(),
            ))
            .unwrap();
        let (status, _, problem) = send(&api.router, request).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("not-needed-human-only"))
        );

        let request = bearer(Request::get("/api/v1/tickets/arc-1"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, detail) = send(&api.router, request).await;
        assert_eq!(status, 200);
        assert_eq!(detail["ticket"]["title"], "Fix it");
        assert_eq!(detail["history"][0]["note"], "created");

        let request = bearer(Request::get("/api/v1/tickets?columns=backlog"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (_, _, list) = send(&api.router, request).await;
        assert_eq!(list["items"].as_array().map(Vec::len), Some(1));
    }

    #[tokio::test]
    async fn spec_and_areas_travel_through_create_read_and_patch() {
        let api = test_api().await;
        let path = board_path(&api).await;
        let call = |request: axum::http::request::Builder, body: serde_json::Value| {
            bearer(request, &api.token)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let body = json!({
            "title": "Login", "spec": " 001-login ", "specTask": "T012",
            "touches": [" src/login ", " "], "consumes": ["GET /me"], "produces": ["a", "b"]
        });
        let (status, _, ticket) = send(&api.router, call(Request::post(path.as_str()), body)).await;
        assert_eq!(status, 201);
        assert_eq!(ticket["spec"], "001-login");
        assert_eq!(ticket["specTask"], "T012");
        assert_eq!(ticket["touches"], json!(["src/login"]));
        assert_eq!(ticket["produces"], json!(["a", "b"]));

        let plain = json!({ "title": "Plain" });
        let (_, _, plain) = send(&api.router, call(Request::post(path.as_str()), plain)).await;
        assert_eq!(plain["spec"], json!(null));
        assert_eq!(plain["touches"], json!([]));

        let changes = json!({
            "version": 1, "spec": null, "specTask": "T013", "touches": ["docs", "src"],
            "consumes": []
        });
        let (status, _, detail) = send(
            &api.router,
            call(Request::patch("/api/v1/tickets/arc-1"), changes),
        )
        .await;
        assert_eq!(status, 200);
        let ticket = &detail["ticket"];
        assert_eq!(
            (&ticket["spec"], &ticket["specTask"]),
            (&json!(null), &json!("T013"))
        );
        assert_eq!(ticket["touches"], json!(["docs", "src"]));
        assert_eq!(ticket["consumes"], json!([]));
        assert_eq!(ticket["produces"], json!(["a", "b"]), "left out stays");
        let fields: Vec<&str> = detail["history"]
            .as_array()
            .unwrap()
            .iter()
            .skip(1)
            .filter_map(|line| line["field"].as_str())
            .collect();
        assert_eq!(fields, ["spec", "specTask", "touches", "consumes"]);

        let too_long = json!({ "version": 2, "spec": "x".repeat(201) });
        let (status, _, problem) = send(
            &api.router,
            call(Request::patch("/api/v1/tickets/arc-1"), too_long),
        )
        .await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("value-too-long"))
        );
        let crowded = json!({ "version": 2, "touches": vec!["x"; 101] });
        let (status, _, problem) = send(
            &api.router,
            call(Request::patch("/api/v1/tickets/arc-1"), crowded),
        )
        .await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("value-too-long"))
        );
    }

    #[tokio::test]
    async fn a_card_carries_its_done_time_its_spec_and_no_merge_wait_without_a_worktree() {
        let api = test_api().await;
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        let path = format!(
            "/api/v1/projects/{}/boards/{}/tickets",
            project.id().as_uuid(),
            board.id().as_uuid()
        );
        let call = |request: axum::http::request::Builder, body: serde_json::Value| {
            bearer(request, &api.token)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let body = json!({ "title": "Specced", "spec": "search" });
        let (status, _, _) = send(&api.router, call(Request::post(path.as_str()), body)).await;
        assert_eq!(status, 201);
        let (_, _, _) = send(
            &api.router,
            call(Request::post(path.as_str()), json!({ "title": "Plain" })),
        )
        .await;
        let cards = || async {
            let request = bearer(
                Request::get(format!("/api/v1/cards?boardId={}", board.id().as_uuid())),
                &api.token,
            )
            .body(Body::empty())
            .unwrap();
            let (status, _, json) = send(&api.router, request).await;
            assert_eq!(status, 200, "{json}");
            json["items"].as_array().unwrap().clone()
        };
        let by_key = |items: &[serde_json::Value], key: &str| {
            items
                .iter()
                .find(|card| card["key"] == key)
                .unwrap()
                .clone()
        };
        let open = by_key(&cards().await, "ARC-0001");
        assert_eq!(
            (&open["doneAt"], &open["spec"], &open["awaitingMerge"]),
            (&json!(null), &json!("search"), &json!(false))
        );
        let plain = by_key(&cards().await, "ARC-0002");
        assert_eq!(plain["spec"], json!(null));

        let moved = json!({ "status": "done", "acceptance": "Works", "version": 1 });
        let (status, _, _) = send(
            &api.router,
            call(Request::patch("/api/v1/tickets/arc-1"), moved),
        )
        .await;
        assert_eq!(status, 200);
        let done = by_key(&cards().await, "ARC-0001");
        assert!(done["doneAt"].as_i64().unwrap() > 1_700_000_000_000);
        assert_eq!(done["awaitingMerge"], false);
        assert_eq!(by_key(&cards().await, "ARC-0002")["doneAt"], json!(null));
    }

    #[tokio::test]
    async fn set_and_move_inside_a_session_write_under_the_named_agent() {
        let api = test_api().await;
        let path = board_path(&api).await;
        let request = bearer(Request::post(path.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "title": "Fix it" }).to_string()))
            .unwrap();
        send(&api.router, request).await;
        let call = |request: axum::http::request::Builder, body: serde_json::Value| {
            bearer(request, &api.token)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let set = json!({
            "version": 1, "status": "blocked", "blockedReason": "no access",
            "author": "worker-ARC-0001", "session": "s-1"
        });
        let (status, _, detail) = send(
            &api.router,
            call(Request::patch("/api/v1/tickets/arc-1"), set),
        )
        .await;
        assert_eq!(status.as_u16(), 200, "{detail}");
        let moved = json!({ "status": "planned", "author": "worker-ARC-0001", "session": "s-1" });
        let (status, _, _) = send(
            &api.router,
            call(Request::post("/api/v1/tickets/arc-1/move"), moved),
        )
        .await;
        assert_eq!(status.as_u16(), 200);
        let anonymous = json!({ "status": "blocked", "blockedReason": "x" });
        send(
            &api.router,
            call(Request::post("/api/v1/tickets/arc-1/move"), anonymous),
        )
        .await;
        let request = bearer(Request::get("/api/v1/tickets/arc-1"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (_, _, detail) = send(&api.router, request).await;
        let actors: Vec<&str> = detail["history"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|line| line["field"] == "status")
            .filter_map(|line| line["actorName"].as_str())
            .collect();
        assert_eq!(actors.len(), 3, "{detail}");
        // newest first
        assert_eq!(&actors[1..], ["worker-ARC-0001", "worker-ARC-0001"]);
        assert_ne!(
            actors[0], "worker-ARC-0001",
            "without an author the person writes"
        );
    }

    async fn column_of(api: &TestApi, key: &str) -> String {
        let request = bearer(Request::get(format!("/api/v1/tickets/{key}")), &api.token)
            .body(Body::empty())
            .unwrap();
        let (_, _, detail) = send(&api.router, request).await;
        detail["ticket"]["column"].as_str().unwrap().to_owned()
    }

    async fn runs_of(api: &TestApi, key: &str) -> usize {
        let request = bearer(
            Request::get(format!("/api/v1/runs?ticketKey={key}")),
            &api.token,
        )
        .body(Body::empty())
        .unwrap();
        let (_, _, list) = send(&api.router, request).await;
        list["items"].as_array().unwrap().len()
    }

    #[tokio::test]
    async fn a_token_move_into_in_progress_starts_nothing() {
        let api = test_api().await;
        let path = board_path(&api).await;
        let request = bearer(Request::post(path.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "title": "Fix it" }).to_string()))
            .unwrap();
        send(&api.router, request).await;
        for status in ["in-progress", "in-planning"] {
            let request = bearer(Request::post("/api/v1/tickets/arc-1/move"), &api.token)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "status": status }).to_string()))
                .unwrap();
            let (code, _, ticket) = send(&api.router, request).await;
            assert_eq!(code.as_u16(), 200, "{status}");
            assert_eq!(ticket["column"], status);
        }
        assert_eq!(runs_of(&api, "ARC-1").await, 0);
    }

    #[tokio::test]
    async fn a_session_of_an_agent_moving_into_in_progress_starts_nothing() {
        let api = test_api().await;
        let path = board_path(&api).await;
        let request = bearer(Request::post(path.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "title": "Fix it" }).to_string()))
            .unwrap();
        send(&api.router, request).await;
        let cookie = open_session(&api).await;
        for mark in [in_run, in_session] {
            let request = mark(as_person(
                Request::post("/api/v1/tickets/arc-1/move"),
                &cookie,
            ))
            .header("content-type", "application/json")
            .body(Body::from(json!({ "status": "in-progress" }).to_string()))
            .unwrap();
            let (code, _, ticket) = send(&api.router, request).await;
            assert_eq!(code.as_u16(), 200);
            assert_eq!(ticket["column"], "in-progress");
        }
        assert_eq!(runs_of(&api, "ARC-1").await, 0);
    }

    #[tokio::test]
    async fn a_person_moving_into_a_column_that_starts_a_run_is_refused_without_moving() {
        let api = test_api().await;
        let path = board_path(&api).await;
        let request = bearer(Request::post(path.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "title": "Fix it" }).to_string()))
            .unwrap();
        send(&api.router, request).await;
        let cookie = open_session(&api).await;
        // a ticket in backlog is not planned; the board of the test has no repository
        for (status, code, reason) in [
            ("in-progress", 422, "work-not-ready"),
            ("in-planning", 422, "plan-no-repo"),
        ] {
            let request = as_person(Request::post("/api/v1/tickets/arc-1/move"), &cookie)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "status": status }).to_string()))
                .unwrap();
            let (got, _, problem) = send(&api.router, request).await;
            assert_eq!(
                (got.as_u16(), problem["code"].as_str()),
                (code, Some(reason)),
                "{status}"
            );
            assert_eq!(column_of(&api, "ARC-1").await, "backlog", "{status}");
        }
        // a move that starts nothing is as before, also for the person
        let request = as_person(Request::post("/api/v1/tickets/arc-1/move"), &cookie)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "status": "planned" }).to_string()))
            .unwrap();
        let (got, _, ticket) = send(&api.router, request).await;
        assert_eq!(got.as_u16(), 200);
        assert_eq!(ticket["column"], "planned");
        // a stale version is the usual conflict
        let request = as_person(Request::post("/api/v1/tickets/arc-1/move"), &cookie)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "status": "in-progress", "version": 1 }).to_string(),
            ))
            .unwrap();
        let (got, _, problem) = send(&api.router, request).await;
        assert_eq!(
            (got.as_u16(), problem["code"].as_str()),
            (409, Some("version-conflict"))
        );
        assert_eq!(runs_of(&api, "ARC-1").await, 0);
    }

    #[tokio::test]
    async fn a_refused_write_creates_no_agent_and_a_long_session_is_refused() {
        use nullradix_app::boards::ActorRepository;
        let api = test_api().await;
        let path = board_path(&api).await;
        let request = bearer(Request::post(path.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "title": "Fix it" }).to_string()))
            .unwrap();
        send(&api.router, request).await;
        let call = |request: axum::http::request::Builder, body: serde_json::Value| {
            bearer(request, &api.token)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let missing = json!({ "version": 1, "status": "planned", "author": "ghost-agent" });
        let (status, _, _) = send(
            &api.router,
            call(Request::patch("/api/v1/tickets/arc-99"), missing),
        )
        .await;
        assert_eq!(status.as_u16(), 404);
        let long = json!({
            "version": 1, "status": "planned", "author": "long-agent",
            "session": "s".repeat(201)
        });
        let (status, _, problem) = send(
            &api.router,
            call(Request::patch("/api/v1/tickets/arc-1"), long),
        )
        .await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("value-too-long"))
        );
        for (index, name) in ["ghost-agent", "long-agent"].into_iter().enumerate() {
            let candidate = nullradix_domain::Actor::new(
                nullradix_domain::Id::from_uuid(uuid::Uuid::from_u128(77 + index as u128)),
                nullradix_domain::ActorKind::Human,
                nullradix_domain::ActorName::parse(name).unwrap(),
                nullradix_domain::Timestamp::from_millis(1),
            );
            let known = api.store.ensure(&candidate).await.unwrap();
            assert_eq!(known.id(), candidate.id(), "{name} was created");
        }
    }

    #[tokio::test]
    async fn a_browser_session_writes_as_the_person() {
        let api = test_api().await;
        let path = board_path(&api).await;
        let cookie = open_session(&api).await;
        let request = local(Request::post(path.as_str()))
            .header(axum::http::header::COOKIE, &cookie)
            .header(axum::http::header::ORIGIN, "http://127.0.0.1:4711")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "title": "Old idea", "status": "not-needed" }).to_string(),
            ))
            .unwrap();
        let (status, _, ticket) = send(&api.router, request).await;
        assert_eq!(
            (status.as_u16(), ticket["status"].as_str()),
            (201, Some("not-needed"))
        );
    }

    #[tokio::test]
    async fn bad_filters_and_fields_name_the_legacy_codes() {
        let api = test_api().await;
        let path = board_path(&api).await;
        let cases = [
            ("/api/v1/tickets?columns=bogus", None, 422, "status-invalid"),
            (
                "/api/v1/tickets?projectId=0190a0b0-0000-7000-8000-00000000dead",
                None,
                404,
                "project-not-found",
            ),
            (
                path.as_str(),
                Some(json!({ "title": "x", "status": "waiting" })),
                422,
                "status-invalid",
            ),
            (
                path.as_str(),
                Some(json!({ "title": "x", "priority": "critical" })),
                422,
                "priority-invalid",
            ),
        ];
        for (uri, body, expected, code) in cases {
            let request = match body {
                Some(body) => bearer(Request::post(uri), &api.token)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string())),
                None => bearer(Request::get(uri), &api.token).body(Body::empty()),
            }
            .unwrap();
            let (status, _, problem) = send(&api.router, request).await;
            assert_eq!(
                (status.as_u16(), problem["code"].as_str()),
                (expected, Some(code)),
                "{uri}"
            );
        }
        let request = bearer(Request::get("/api/v1/tickets?columns="), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, _) = send(&api.router, request).await;
        assert_eq!(status, 200);
    }

    /// A ticket waiting for a person, as a run leaves it for a review; returns its path.
    async fn waiting_ticket(api: &TestApi) -> String {
        let board = board_path(api).await;
        let create = bearer(Request::post(board.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "title": "Fix it", "acceptance": "works" }).to_string(),
            ))
            .unwrap();
        assert_eq!(send(&api.router, create).await.0, 201);
        let path = String::from("/api/v1/tickets/ARC-1");
        let hold = json!({ "status": "blocked", "blockedReason": "Human Interaction: look", "version": 1 });
        // a run may put a ticket in this state itself
        let request = in_run(bearer(Request::patch(path.as_str()), &api.token))
            .header("content-type", "application/json")
            .body(Body::from(hold.to_string()))
            .unwrap();
        let (status, _, ticket) = send(&api.router, request).await;
        assert_eq!(status, 200, "{ticket}");
        path
    }

    #[tokio::test]
    async fn a_run_cannot_move_a_ticket_that_waits_for_a_person() {
        let api = test_api().await;
        let path = waiting_ticket(&api).await;
        let cookie = open_session(&api).await;
        let attempts = [
            (
                "PATCH",
                path.clone(),
                json!({ "status": "done", "version": 2 }),
            ),
            (
                "PATCH",
                path.clone(),
                json!({ "status": "planned", "version": 2 }),
            ),
            (
                "PATCH",
                path.clone(),
                json!({ "blockedReason": "waiting for a key", "version": 2 }),
            ),
            (
                "PATCH",
                path.clone(),
                json!({ "blockedReason": null, "version": 2 }),
            ),
            ("POST", format!("{path}/move"), json!({ "status": "done" })),
            (
                "POST",
                format!("{path}/claim"),
                json!({ "agent": "claude" }),
            ),
            (
                "POST",
                format!("{path}/claim"),
                json!({ "agent": "claude", "status": "done" }),
            ),
            (
                "POST",
                format!("{path}/release"),
                json!({ "status": "done" }),
            ),
            ("PUT", format!("{path}/plan"), json!({ "plan": "Do it" })),
            (
                "PUT",
                format!("{path}/plan"),
                json!({ "plan": "Do it", "status": "planned" }),
            ),
            (
                "POST",
                format!("{path}/move"),
                json!({ "status": "done", "force": true }),
            ),
            (
                "PATCH",
                path.clone(),
                json!({ "status": "done", "force": true, "version": 2 }),
            ),
        ];
        for (method, uri, body) in &attempts {
            for mark in [in_run, in_session] {
                for as_session in [false, true] {
                    let builder = Request::builder().method(*method).uri(uri.as_str());
                    let builder = if as_session {
                        as_person(builder, &cookie)
                    } else {
                        bearer(builder, &api.token)
                    };
                    let request = mark(builder)
                        .header("content-type", "application/json")
                        .body(Body::from(body.to_string()))
                        .unwrap();
                    let (status, _, problem) = send(&api.router, request).await;
                    assert_eq!(status, 403, "{method} {uri} {body} {problem}");
                    assert_eq!(problem["code"], "decision-needs-person", "{method} {uri}");
                }
            }
        }
        let request = bearer(Request::get(path.as_str()), &api.token)
            .body(Body::empty())
            .unwrap();
        let (_, _, ticket) = send(&api.router, request).await;
        assert_eq!(ticket["ticket"]["status"], "blocked");
        assert_eq!(ticket["ticket"]["version"], 2);

        // a comment-like change keeping the wait is fine for a run
        let same = json!({ "priority": "high", "version": 2 });
        let request = in_run(bearer(Request::patch(path.as_str()), &api.token))
            .header("content-type", "application/json")
            .body(Body::from(same.to_string()))
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 200);
        // the person in the app and at a terminal without run or session may move it
        let request = bearer(Request::post(format!("{path}/move")), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "status": "planned" }).to_string()))
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 200);
    }

    #[tokio::test]
    async fn a_run_still_changes_the_status_of_a_ticket_that_waits_for_nobody() {
        let api = test_api().await;
        let board = board_path(&api).await;
        let create = bearer(Request::post(board.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "title": "Fix it", "acceptance": "works" }).to_string(),
            ))
            .unwrap();
        assert_eq!(send(&api.router, create).await.0, 201);
        for (body, uri) in [
            (
                json!({ "status": "in-progress" }),
                "/api/v1/tickets/ARC-1/move",
            ),
            (json!({ "status": "blocked" }), "/api/v1/tickets/ARC-1/move"),
            (json!({ "status": "planned" }), "/api/v1/tickets/ARC-1/move"),
            (json!({ "status": "done" }), "/api/v1/tickets/ARC-1/move"),
        ] {
            let request = in_run(bearer(Request::post(uri), &api.token))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let (status, _, problem) = send(&api.router, request).await;
            assert_eq!(status, 200, "{body} {problem}");
        }
    }

    type Mark = fn(axum::http::request::Builder) -> axum::http::request::Builder;

    /// A token request, naming a run or session when `mark` is given.
    async fn token_call(
        api: &TestApi,
        mark: Option<Mark>,
        method: &str,
        uri: &str,
        body: serde_json::Value,
    ) -> (u16, serde_json::Value) {
        let builder = bearer(Request::builder().method(method).uri(uri), &api.token);
        let builder = match mark {
            Some(mark) => mark(builder),
            None => builder,
        };
        let request = builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    #[tokio::test]
    async fn an_agents_force_never_lifts_the_locks() {
        let api = test_api().await;
        let board = board_path(&api).await;
        for body in [
            json!({ "title": "First", "acceptance": "works" }),
            json!({ "title": "Second", "acceptance": "works", "dependsOn": ["ARC-1"] }),
        ] {
            assert_eq!(token_call(&api, None, "POST", &board, body).await.0, 201);
        }
        let to_progress = json!({ "status": "in-progress", "force": true });
        let move_path = "/api/v1/tickets/ARC-2/move";
        let (status, problem) =
            token_call(&api, Some(in_run), "POST", move_path, to_progress.clone()).await;
        assert_eq!(status, 422, "{problem}");
        let claim = json!({ "agent": "claude", "force": true });
        let (status, problem) = token_call(
            &api,
            Some(in_session),
            "POST",
            "/api/v1/tickets/ARC-2/claim",
            claim,
        )
        .await;
        assert_eq!(status, 422, "{problem}");
        let not_needed = json!({ "status": "not-needed", "force": true });
        let (status, problem) = token_call(&api, Some(in_run), "POST", move_path, not_needed).await;
        assert_eq!(status, 422, "{problem}");
        // the person at a terminal may force it
        let (status, problem) = token_call(&api, None, "POST", move_path, to_progress).await;
        assert_eq!(status, 200, "{problem}");
    }

    #[tokio::test]
    async fn a_browser_session_that_names_an_agent_is_not_the_person() {
        let api = test_api().await;
        let board = board_path(&api).await;
        for title in ["First", "Second"] {
            let body = json!({ "title": title, "acceptance": "works" });
            assert_eq!(token_call(&api, None, "POST", &board, body).await.0, 201);
        }
        let cookie = open_session(&api).await;
        let move_to = |key: &str, mark: Option<Mark>| {
            let builder = as_person(
                Request::post(format!("/api/v1/tickets/{key}/move")),
                &cookie,
            );
            let builder = match mark {
                Some(mark) => mark(builder),
                None => builder,
            };
            builder
                .header("content-type", "application/json")
                .body(Body::from(json!({ "status": "not-needed" }).to_string()))
                .unwrap()
        };
        // the person may call it not needed, an agent may not, even through the person's session
        assert_eq!(send(&api.router, move_to("ARC-1", None)).await.0, 200);
        for mark in [in_run, in_session] {
            let (status, _, problem) = send(&api.router, move_to("ARC-2", Some(mark))).await;
            assert_eq!(status, 422, "{problem}");
            assert_eq!(problem["code"], "not-needed-human-only");
        }
    }

    /// The dispatcher configuration with this label as the one autopilot leaves alone.
    async fn keep_label(api: &TestApi, label: &str) {
        use nullradix_app::dispatcher_config::DispatcherConfigService;
        use nullradix_app::{ChangeSignal, SystemClock, UuidV7Generator};
        let service = DispatcherConfigService::new(
            api.store.clone(),
            api.store.clone(),
            std::sync::Arc::new(SystemClock),
            std::sync::Arc::new(UuidV7Generator),
            ChangeSignal::new(),
        );
        let current = service.get().await.unwrap();
        let mut config = current.config.clone();
        config.autopilot.except_label = Some(label.to_owned());
        service.update(config, current.version, None).await.unwrap();
    }

    #[tokio::test]
    async fn an_agent_cannot_take_off_the_label_that_keeps_a_person_in() {
        let api = test_api().await;
        // a label of its own; the default one is no part of what the test relies on
        keep_label(&api, "keep-me").await;
        let board = board_path(&api).await;
        let created = json!({
            "title": "Mine", "acceptance": "works",
            "labels": ["Keep-Me", "interactive", "ui"]
        });
        assert_eq!(token_call(&api, None, "POST", &board, created).await.0, 201);
        let uri = "/api/v1/tickets/ARC-1";
        for (labels, expected, version) in [
            (json!(["interactive", "ui"]), 403, 1),
            (json!([]), 403, 1),
            (json!(["keep-me", "docs"]), 200, 1),
            // the default label is no longer the kept one
            (json!(["keep-me"]), 200, 2),
        ] {
            let body = json!({ "labels": labels, "version": version });
            let (status, problem) = token_call(&api, Some(in_run), "PATCH", uri, body).await;
            assert_eq!(status, expected, "{labels} {problem}");
            if expected == 403 {
                assert_eq!(problem["code"], "decision-needs-person");
                assert!(problem["detail"].as_str().unwrap().contains("keep-me"));
            }
        }
        // a token without a run takes it off, and a ticket without it may change labels
        let body = json!({ "labels": ["ui"], "version": 3 });
        let (status, problem) = token_call(&api, None, "PATCH", uri, body).await;
        assert_eq!(status, 200, "{problem}");
        let body = json!({ "labels": ["docs"], "version": 4 });
        let (status, problem) = token_call(&api, Some(in_session), "PATCH", uri, body).await;
        assert_eq!(status, 200, "{problem}");
    }

    #[tokio::test]
    async fn an_agent_cannot_add_or_change_a_label_that_fixes_the_level() {
        let api = test_api().await;
        let board = board_path(&api).await;
        let created = json!({ "title": "Mine", "acceptance": "works", "labels": ["ui"] });
        assert_eq!(token_call(&api, None, "POST", &board, created).await.0, 201);
        // an agent creates no ticket with such a label either
        for label in ["effort:light", "profile:big"] {
            for mark in [in_run, in_session] {
                let body = json!({ "title": label, "acceptance": "works", "labels": [label] });
                let (status, problem) = token_call(&api, Some(mark), "POST", &board, body).await;
                assert_eq!(status, 403, "{label} {problem}");
                assert_eq!(problem["code"], "decision-needs-person");
                assert!(problem["detail"].as_str().unwrap().contains(label));
            }
        }
        let uri = "/api/v1/tickets/ARC-1";
        for labels in [json!(["ui", "effort:strong"]), json!(["profile:big"])] {
            for mark in [in_run, in_session] {
                let body = json!({ "labels": labels, "version": 1 });
                let (status, problem) = token_call(&api, Some(mark), "PATCH", uri, body).await;
                assert_eq!(status, 403, "{labels} {problem}");
                assert_eq!(problem["code"], "decision-needs-person");
            }
        }
        // a person adds one, and an agent may keep it, take it off or touch the others
        let add = json!({ "labels": ["ui", "effort:light"], "version": 1 });
        let (status, problem) = token_call(&api, None, "PATCH", uri, add).await;
        assert_eq!(status, 200, "{problem}");
        let change = json!({ "labels": ["effort:strong"], "version": 2 });
        let (status, _) = token_call(&api, Some(in_run), "PATCH", uri, change).await;
        assert_eq!(status, 403);
        let keep = json!({ "labels": ["ui", "effort:light", "docs"], "version": 2 });
        let (status, problem) = token_call(&api, Some(in_run), "PATCH", uri, keep).await;
        assert_eq!(status, 200, "{problem}");
        let remove = json!({ "labels": ["docs"], "version": 3 });
        let (status, problem) = token_call(&api, Some(in_session), "PATCH", uri, remove).await;
        assert_eq!(status, 200, "{problem}");
    }

    #[tokio::test]
    async fn an_agent_cannot_drop_an_open_dependency_to_lift_its_lock() {
        let api = test_api().await;
        let board = board_path(&api).await;
        for body in [
            json!({ "title": "First", "acceptance": "works" }),
            json!({ "title": "Second", "acceptance": "works", "dependsOn": ["ARC-1"] }),
        ] {
            assert_eq!(token_call(&api, None, "POST", &board, body).await.0, 201);
        }
        let uri = "/api/v1/tickets/ARC-2";
        for mark in [in_run, in_session] {
            for body in [
                json!({ "dependsOnRemove": ["ARC-1"], "status": "in-progress", "version": 1 }),
                json!({ "dependsOnRemove": ["ARC-1"], "version": 1 }),
                json!({ "dependsOn": [], "version": 1 }),
                json!({ "dependsOn": [], "status": "in-progress", "force": true, "version": 1 }),
            ] {
                let (status, problem) =
                    token_call(&api, Some(mark), "PATCH", uri, body.clone()).await;
                assert_eq!(status, 403, "{body} {problem}");
                assert_eq!(problem["code"], "decision-needs-person");
                assert!(problem["detail"].as_str().unwrap().contains("ARC-0001"));
            }
        }
        let request = bearer(Request::get(uri), &api.token)
            .body(Body::empty())
            .unwrap();
        let (_, _, ticket) = send(&api.router, request).await;
        assert_eq!(ticket["ticket"]["dependsOn"], json!(["ARC-0001"]));
        assert_eq!(ticket["ticket"]["version"], 1);
        // adding one, or the status lock itself, is not the refusal; here it changes nothing
        let add = json!({ "dependsOnAdd": ["ARC-1"], "version": 1 });
        assert_eq!(
            token_call(&api, Some(in_run), "PATCH", uri, add).await.0,
            200
        );
        // a person at a terminal may drop it, and an agent may drop one already done
        let drop = json!({ "dependsOnRemove": ["ARC-1"], "version": 1 });
        assert_eq!(token_call(&api, None, "PATCH", uri, drop).await.0, 200);
        let add = json!({ "dependsOnAdd": ["ARC-1"], "version": 2 });
        assert_eq!(token_call(&api, None, "PATCH", uri, add).await.0, 200);
        let done = json!({ "status": "done" });
        let first = "/api/v1/tickets/ARC-1/move";
        assert_eq!(token_call(&api, None, "POST", first, done).await.0, 200);
        let drop = json!({ "dependsOnRemove": ["ARC-1"], "version": 3 });
        let (status, problem) = token_call(&api, Some(in_run), "PATCH", uri, drop).await;
        assert_eq!(status, 200, "{problem}");
    }

    /// Who wrote the newest history line of the ticket, and what it changed.
    async fn newest(api: &TestApi, key: &str) -> (String, String, Option<String>) {
        let request = bearer(Request::get(format!("/api/v1/tickets/{key}")), &api.token)
            .body(Body::empty())
            .unwrap();
        let (_, _, detail) = send(&api.router, request).await;
        let line = detail["history"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        (
            line["actorName"].as_str().unwrap().to_owned(),
            line["field"].as_str().unwrap().to_owned(),
            line["to"].as_str().map(str::to_owned),
        )
    }

    #[tokio::test]
    async fn every_ticket_write_names_its_author_in_the_history() {
        let api = test_api().await;
        let board = board_path(&api).await;
        let (status, ticket) = token_call(
            &api,
            Some(in_session),
            "POST",
            &board,
            json!({
                "title": "Fix it", "acceptance": "works", "steps": ["a", "b"],
                "author": "creator", "session": "s-1"
            }),
        )
        .await;
        assert_eq!(status, 201, "{ticket}");
        assert_eq!(ticket["createdByName"], "creator");
        assert_eq!(newest(&api, "ARC-1").await.0, "creator");

        let steps = "/api/v1/tickets/ARC-1/steps";
        let (status, detail) = token_call(
            &api,
            Some(in_session),
            "POST",
            steps,
            json!({ "text": "c", "author": "step-adder", "session": "s-1" }),
        )
        .await;
        assert_eq!(status, 201, "{detail}");
        assert_eq!(newest(&api, "ARC-1").await.0, "step-adder");
        let first = detail["steps"][0]["id"].as_str().unwrap().to_owned();
        let step = format!("{steps}/{first}");
        let change = json!({ "done": true, "author": "step-changer", "session": "s-1" });
        let (status, _) = token_call(&api, Some(in_session), "PATCH", &step, change).await;
        assert_eq!(status, 200);
        assert_eq!(newest(&api, "ARC-1").await.0, "step-changer");
        let move_to = json!({ "to": 2, "author": "step-mover", "session": "s-1" });
        let (status, _) = token_call(
            &api,
            Some(in_session),
            "POST",
            &format!("{step}/move"),
            move_to,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(newest(&api, "ARC-1").await.0, "step-mover");
        let remove = format!("{step}?author=step-remover&session=s-1");
        let (status, _) = token_call(&api, Some(in_session), "DELETE", &remove, json!({})).await;
        assert_eq!(status, 200);
        assert_eq!(newest(&api, "ARC-1").await.0, "step-remover");
    }

    #[tokio::test]
    async fn claims_planning_claims_and_imports_name_their_author_in_the_history() {
        let api = test_api().await;
        let board = board_path(&api).await;
        let created = json!({ "title": "Fix it", "acceptance": "works" });
        assert_eq!(token_call(&api, None, "POST", &board, created).await.0, 201);

        let claim = json!({ "agent": "claimer", "status": "planned", "session": "s-1" });
        let uri = "/api/v1/tickets/ARC-1/claim";
        let (status, _) = token_call(&api, Some(in_session), "POST", uri, claim).await;
        assert_eq!(status, 200);
        assert_eq!(newest(&api, "ARC-1").await.0, "claimer");
        let release = json!({ "status": "backlog", "author": "releaser", "session": "s-1" });
        let uri = "/api/v1/tickets/ARC-1/release";
        let (status, _) = token_call(&api, Some(in_session), "POST", uri, release).await;
        assert_eq!(status, 200);
        assert_eq!(newest(&api, "ARC-1").await.0, "releaser");

        let planning = "/api/v1/tickets/ARC-1/planning-claim";
        let claim = json!({ "agent": "planner-one", "session": "s-1" });
        let (status, _) = token_call(&api, Some(in_session), "POST", planning, claim).await;
        assert_eq!(status, 200);
        assert_eq!(
            newest(&api, "ARC-1").await,
            (
                String::from("planner-one"),
                String::from("planningClaimBy"),
                Some(String::from("planner-one"))
            )
        );
        let give_up = format!("{planning}?agent=planner-one&session=s-1");
        let (status, _) = token_call(&api, Some(in_session), "DELETE", &give_up, json!({})).await;
        assert_eq!(status, 204);
        assert_eq!(
            newest(&api, "ARC-1").await,
            (
                String::from("planner-one"),
                String::from("planningClaimBy"),
                None
            )
        );
        let queue = json!({ "agent": "queue-agent", "session": "s-1" });
        let uri = "/api/v1/planning-queue/claim";
        let (status, claimed) = token_call(&api, Some(in_session), "POST", uri, queue).await;
        assert_eq!(status, 200, "{claimed}");
        assert_eq!(newest(&api, "ARC-1").await.0, "queue-agent");

        let project = board.split('/').nth(4).unwrap().to_owned();
        let second = api
            .boards
            .create(
                nullradix_domain::Id::from_uuid(project.parse().unwrap()),
                "Other",
                &api.person,
            )
            .await
            .unwrap()
            .board;
        let import = format!(
            "/api/v1/projects/{project}/boards/{}/ticket-imports",
            second.id().as_uuid()
        );
        let body = json!({ "ticketKeys": ["ARC-1"], "author": "importer", "session": "s-1" });
        let (status, moved) = token_call(&api, Some(in_session), "POST", &import, body).await;
        assert_eq!(status, 200, "{moved}");
        assert_eq!(newest(&api, "ARC-1").await.0, "importer");
    }

    #[tokio::test]
    async fn a_named_author_outside_a_session_does_not_bypass_the_plan_gate() {
        let api = test_api().await;
        let board = board_path(&api).await;
        let created = json!({ "title": "Fix it", "acceptance": "works" });
        assert_eq!(token_call(&api, None, "POST", &board, created).await.0, 201);
        let uri = "/api/v1/tickets/ARC-1/plan";
        let body = json!({ "plan": "Do it", "status": "done", "author": "planner-ARC-0001" });
        for mark in [in_run, in_session] {
            let (status, problem) = token_call(&api, Some(mark), "PUT", uri, body.clone()).await;
            assert_eq!(status, 422, "{problem}");
            assert_eq!(problem["code"], "plan-status-denied");
        }
        let (status, problem) = token_call(&api, None, "PUT", uri, body).await;
        assert_eq!(status, 200, "{problem}");
        assert_eq!(problem["status"], "done");
        let planned = json!({ "plan": "Again", "author": "planner-ARC-0001" });
        let (status, problem) = token_call(&api, Some(in_run), "PUT", uri, planned).await;
        assert_eq!(status, 200, "{problem}");
    }

    #[tokio::test]
    async fn release_and_plan_keep_the_locks_of_a_move_and_the_person_may_still_drop_a_ticket() {
        let api = test_api().await;
        let board = board_path(&api).await;
        for title in ["One", "Two"] {
            let (status, _) =
                token_call(&api, None, "POST", &board, json!({ "title": title })).await;
            assert_eq!(status, 201);
        }
        let claim = json!({ "agent": "claude", "status": "planned" });
        let (status, _) =
            token_call(&api, None, "POST", "/api/v1/tickets/ARC-1/claim", claim).await;
        assert_eq!(status, 200);
        let release = "/api/v1/tickets/ARC-1/release";
        for (status, code) in [
            ("done", "acceptance-missing"),
            ("not-needed", "not-needed-human-only"),
        ] {
            let (answer, problem) =
                token_call(&api, None, "POST", release, json!({ "status": status })).await;
            assert_eq!((answer, problem["code"].as_str()), (422, Some(code)));
        }
        let plan = "/api/v1/tickets/ARC-2/plan";
        let done = json!({ "plan": "Do it", "status": "done" });
        let (answer, problem) = token_call(&api, None, "PUT", plan, done).await;
        assert_eq!(
            (answer, problem["code"].as_str()),
            (422, Some("acceptance-missing"))
        );

        let cookie = open_session(&api).await;
        let as_the_person = |method: &'static str, uri: &str, body: serde_json::Value| {
            as_person(Request::builder().method(method).uri(uri), &cookie)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let unneeded = json!({ "status": "not-needed" });
        let (answer, _, released) =
            send(&api.router, as_the_person("POST", release, unneeded)).await;
        assert_eq!(answer.as_u16(), 200, "{released}");
        assert_eq!(released["status"], "not-needed");
        assert_eq!(released["assignee"], serde_json::Value::Null);
        let unneeded = json!({ "plan": "Not now", "status": "not-needed" });
        let (answer, _, planned) = send(&api.router, as_the_person("PUT", plan, unneeded)).await;
        assert_eq!(answer.as_u16(), 200, "{planned}");
        assert_eq!(planned["status"], "not-needed");
    }

    #[tokio::test]
    async fn an_agent_cannot_delete_tickets_or_boards() {
        let api = test_api().await;
        let board = board_path(&api).await;
        let created = json!({ "title": "Mine", "acceptance": "works" });
        assert_eq!(token_call(&api, None, "POST", &board, created).await.0, 201);
        let board_uri = format!(
            "{}?version=1&deleteOpenTickets=true",
            board.trim_end_matches("/tickets")
        );
        for mark in [in_run, in_session] {
            for as_session in [false, true] {
                let cookie = open_session(&api).await;
                for uri in ["/api/v1/tickets/ARC-1", board_uri.as_str()] {
                    let builder = Request::delete(uri);
                    let builder = if as_session {
                        as_person(builder, &cookie)
                    } else {
                        bearer(builder, &api.token)
                    };
                    let request = mark(builder).body(Body::empty()).unwrap();
                    let (status, _, problem) = send(&api.router, request).await;
                    assert_eq!(status, 403, "{uri} {problem}");
                    assert_eq!(problem["code"], "decision-needs-person", "{uri}");
                }
            }
        }
        let request = bearer(Request::get("/api/v1/tickets/ARC-1"), &api.token)
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 200);
        // the person deletes the ticket and then the board, from a terminal or in the app
        let request = bearer(Request::delete("/api/v1/tickets/ARC-1"), &api.token)
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 204);
        let request = bearer(Request::delete(board_uri.as_str()), &api.token)
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 200);
    }

    #[tokio::test]
    async fn an_agents_force_does_not_lift_the_locks_of_a_new_ticket_either() {
        let api = test_api().await;
        let board = board_path(&api).await;
        let first = json!({ "title": "First", "acceptance": "works" });
        assert_eq!(token_call(&api, None, "POST", &board, first).await.0, 201);
        let second = json!({
            "title": "Second", "acceptance": "works", "status": "in-progress",
            "dependsOn": ["ARC-1"], "force": true
        });
        for mark in [in_run, in_session] {
            let (status, problem) =
                token_call(&api, Some(mark), "POST", &board, second.clone()).await;
            assert_eq!(status, 422, "{problem}");
            assert_eq!(problem["code"], "dependency-open");
        }
        // the person at a terminal may force it
        let (status, problem) = token_call(&api, None, "POST", &board, second).await;
        assert_eq!(status, 201, "{problem}");
    }
}
