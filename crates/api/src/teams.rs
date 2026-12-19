use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode};
use nullradix_app::AppError;
use nullradix_app::teams::snapshot::template_of;
use nullradix_app::teams::{
    FindingInput, PartInput, Post, Poster, ResumeRequest, RunSeat, TeamCardRecord, TeamDetail,
    TeamMemberRecord, TeamMessageRecord, TeamPartRecord, TeamRoundRecord, focus_of, not_member,
    shown_hold_reason, team_needs_person,
};
use nullradix_domain::{
    Actor, Board, Id, MemberStep, MessageAuthor, MessageKind, ReviewFocus, ReviewReport,
    RoundVerdict, Run, TeamOrigin, TeamPartState, TeamRole, TeamState, Timestamp, spend_cents,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, RUN_HEADER, refuse_agent};
use crate::runs::RunPath;
use crate::team_templates::ReviewFocusDto;
use crate::tickets::TicketPath;
use crate::{ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TeamStateDto {
    Splitting,
    Building,
    Integrating,
    Checking,
    Reviewing,
    Waiting,
    Held,
    Blocked,
    Passed,
    Stopped,
}

impl From<TeamState> for TeamStateDto {
    fn from(state: TeamState) -> Self {
        match state {
            TeamState::Splitting => Self::Splitting,
            TeamState::Building => Self::Building,
            TeamState::Integrating => Self::Integrating,
            TeamState::Checking => Self::Checking,
            TeamState::Reviewing => Self::Reviewing,
            TeamState::Waiting => Self::Waiting,
            TeamState::Held => Self::Held,
            TeamState::Blocked => Self::Blocked,
            TeamState::Passed => Self::Passed,
            TeamState::Stopped => Self::Stopped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TeamOriginDto {
    Dispatcher,
    Person,
    Goal,
}

impl From<TeamOrigin> for TeamOriginDto {
    fn from(origin: TeamOrigin) -> Self {
        match origin {
            TeamOrigin::Dispatcher => Self::Dispatcher,
            TeamOrigin::Person => Self::Person,
            TeamOrigin::Goal => Self::Goal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TeamRoleDto {
    Orchestrator,
    Builder,
    Reviewer,
}

impl From<TeamRole> for TeamRoleDto {
    fn from(role: TeamRole) -> Self {
        match role {
            TeamRole::Orchestrator => Self::Orchestrator,
            TeamRole::Builder => Self::Builder,
            TeamRole::Reviewer => Self::Reviewer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TeamPartStateDto {
    Waiting,
    Building,
    Built,
    Merged,
    Failed,
}

impl From<TeamPartState> for TeamPartStateDto {
    fn from(state: TeamPartState) -> Self {
        match state {
            TeamPartState::Waiting => Self::Waiting,
            TeamPartState::Building => Self::Building,
            TeamPartState::Built => Self::Built,
            TeamPartState::Merged => Self::Merged,
            TeamPartState::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemberStepDto {
    Split,
    Build,
    Fix,
    Merge,
    Review,
}

impl From<MemberStep> for MemberStepDto {
    fn from(step: MemberStep) -> Self {
        match step {
            MemberStep::Split => Self::Split,
            MemberStep::Build => Self::Build,
            MemberStep::Fix => Self::Fix,
            MemberStep::Merge => Self::Merge,
            MemberStep::Review => Self::Review,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RoundVerdictDto {
    Pass,
    Changes,
    FailedChecks,
}

impl From<RoundVerdict> for RoundVerdictDto {
    fn from(verdict: RoundVerdict) -> Self {
        match verdict {
            RoundVerdict::Pass => Self::Pass,
            RoundVerdict::Changes => Self::Changes,
            RoundVerdict::FailedChecks => Self::FailedChecks,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MessageAuthorDto {
    Member,
    Person,
    System,
}

impl From<MessageAuthor> for MessageAuthorDto {
    fn from(author: MessageAuthor) -> Self {
        match author {
            MessageAuthor::Member => Self::Member,
            MessageAuthor::Person => Self::Person,
            MessageAuthor::System => Self::System,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MessageKindDto {
    Chat,
    Finding,
    Report,
    Status,
}

impl From<MessageKind> for MessageKindDto {
    fn from(kind: MessageKind) -> Self {
        match kind {
            MessageKind::Chat => Self::Chat,
            MessageKind::Finding => Self::Finding,
            MessageKind::Report => Self::Report,
            MessageKind::Status => Self::Status,
        }
    }
}

impl From<MessageKindDto> for MessageKind {
    fn from(kind: MessageKindDto) -> Self {
        match kind {
            MessageKindDto::Chat => Self::Chat,
            MessageKindDto::Finding => Self::Finding,
            MessageKindDto::Report => Self::Report,
            MessageKindDto::Status => Self::Status,
        }
    }
}

/// One part of the work of a team in a round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamPartDto {
    pub round: u32,
    pub position: u32,
    pub title: String,
    pub brief: String,
    pub touches: Vec<String>,
    pub state: TeamPartStateDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
    pub attempts: u32,
}

impl From<TeamPartRecord> for TeamPartDto {
    fn from(part: TeamPartRecord) -> Self {
        Self {
            round: part.round,
            position: part.position,
            title: part.title,
            brief: part.brief,
            touches: part.touches,
            state: part.state.into(),
            branch: part.branch,
            tip: part.tip,
            attempts: part.attempts,
        }
    }
}

/// A member run of the team.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamMemberDto {
    pub run_id: Uuid,
    pub role: TeamRoleDto,
    pub slot: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<u32>,
    pub round: u32,
    pub step: MemberStepDto,
    /// What a reviewer looks at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<ReviewFocusDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_at: Option<i64>,
    /// Set once the run is over and counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<i64>,
}

impl TeamMemberDto {
    fn new(member: &TeamMemberRecord, focus: Option<ReviewFocus>) -> Self {
        Self {
            run_id: member.run.as_uuid(),
            role: member.role.into(),
            slot: member.slot,
            part: member.part,
            round: member.round,
            step: member.step.into(),
            focus: focus.map(Into::into),
            reported_at: member.reported_at.map(Timestamp::as_millis),
            settled_at: member.settled_at.map(Timestamp::as_millis),
        }
    }
}

/// The seat of a run that belongs to a team.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunTeamDto {
    pub role: TeamRoleDto,
    pub slot: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<u32>,
    pub round: u32,
    pub step: MemberStepDto,
    /// What a reviewer looks at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<ReviewFocusDto>,
}

impl From<RunSeat> for RunTeamDto {
    fn from(seat: RunSeat) -> Self {
        let member = seat.member;
        Self {
            role: member.role.into(),
            slot: member.slot,
            part: member.part,
            round: member.round,
            step: member.step.into(),
            focus: seat.focus.map(Into::into),
        }
    }
}

/// What one round came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoundDto {
    pub round: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_run_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<RoundVerdictDto>,
}

impl From<TeamRoundRecord> for TeamRoundDto {
    fn from(round: TeamRoundRecord) -> Self {
        Self {
            round: round.round,
            tip: round.tip,
            anchor_run_id: round.anchor_run.map(|run| run.as_uuid()),
            verdict: round.verdict.map(RoundVerdictDto::from),
        }
    }
}

/// The team of a ticket with its parts, members and rounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamDto {
    pub id: Uuid,
    pub ticket_key: String,
    pub origin: TeamOriginDto,
    pub state: TeamStateDto,
    pub round: u32,
    pub max_rounds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    /// Why a held or blocked team waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_cents: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<i64>,
    /// What the member runs cost so far, in whole cents.
    pub spent_cents: i64,
    /// Tokens the member runs used so far.
    pub spent_tokens: i64,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    pub version: i64,
    /// The parts of the current round.
    pub parts: Vec<TeamPartDto>,
    /// Member runs in the order they started.
    pub members: Vec<TeamMemberDto>,
    pub rounds: Vec<TeamRoundDto>,
}

impl From<TeamDetail> for TeamDto {
    fn from(detail: TeamDetail) -> Self {
        let team = detail.team;
        // a template that does not read leaves the focus out of the members
        let template = template_of(&team.template).ok();
        Self {
            id: team.id.as_uuid(),
            ticket_key: detail.key.to_string(),
            origin: team.origin.into(),
            state: team.state.into(),
            round: team.round,
            max_rounds: team.max_rounds,
            base_commit: team.base_commit,
            hold_reason: team
                .hold_reason
                .map(|text| shown_hold_reason(&text).to_owned()),
            budget_cents: team.budget_cents,
            budget_tokens: team.budget_tokens,
            spent_cents: spend_cents(detail.spend),
            spent_tokens: detail.spend.tokens,
            created_at: team.created_at.as_millis(),
            updated_at: team.updated_at.as_millis(),
            finished_at: team.finished_at.map(Timestamp::as_millis),
            version: team.version.value(),
            parts: detail.parts.into_iter().map(Into::into).collect(),
            members: detail
                .members
                .into_iter()
                .map(|member| {
                    let focus = template.as_ref().and_then(|each| focus_of(each, &member));
                    TeamMemberDto::new(&member, focus)
                })
                .collect(),
            rounds: detail.rounds.into_iter().map(Into::into).collect(),
        }
    }
}

/// A message of the channel of a ticket's team.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamMessageDto {
    pub id: Uuid,
    /// Counts from 1 per ticket; `after` of the list takes it.
    pub seq: i64,
    pub author_kind: MessageAuthorDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<TeamRoleDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_role: Option<TeamRoleDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_slot: Option<u32>,
    pub kind: MessageKindDto,
    pub body: String,
    pub created_at: i64,
}

impl From<TeamMessageRecord> for TeamMessageDto {
    fn from(message: TeamMessageRecord) -> Self {
        Self {
            id: message.id.as_uuid(),
            seq: message.seq,
            author_kind: message.author.into(),
            run_id: message.run.map(|run| run.as_uuid()),
            actor_id: message.actor.map(|actor| actor.as_uuid()),
            role: message.role.map(TeamRoleDto::from),
            to_role: message.to_role.map(TeamRoleDto::from),
            to_slot: message.to_slot,
            kind: message.kind.into(),
            body: message.body,
            created_at: message.created_at.as_millis(),
        }
    }
}

/// Messages after a number, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TeamMessageList {
    pub items: Vec<TeamMessageDto>,
    /// More messages follow the last one: ask again with its `seq`.
    pub more: bool,
}

/// A message for the channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PostTeamMessage {
    /// At most 8000 characters; surrounding whitespace is dropped.
    pub body: String,
    /// `chat` when left out; a person may post nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MessageKindDto>,
    /// A role such as `builder`, or one seat of it such as `builder:1`; everyone when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// One part of a split as the orchestrator sends it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SplitPartDto {
    /// 1 to 200 characters.
    #[serde(default)]
    pub title: Option<String>,
    /// At most 8000 characters: what to build and how to tell it is done.
    #[serde(default)]
    pub brief: Option<String>,
    /// 1 to 50 paths or folders the part changes, relative to the repository root.
    #[serde(default)]
    pub touches: Vec<String>,
}

/// The answer of an orchestrator: the ticket as 1 to 8 parts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SplitTeam {
    #[serde(default)]
    pub parts: Vec<SplitPartDto>,
}

/// A split that was taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SplitTaken {
    /// The parts the team will build.
    pub parts: u32,
}

/// The answer of a builder: its part is done or blocked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReportTeam {
    /// `done` when the part is built and committed, `blocked` when it cannot be built.
    #[serde(default)]
    pub status: Option<String>,
    /// What the builder built or tried, at most 4000 characters.
    #[serde(default)]
    pub summary: Option<String>,
    /// Why the part is blocked, at most 1000 characters; needed when blocked.
    #[serde(default)]
    pub reason: Option<String>,
}

/// A report that was taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReportTaken {
    /// `done` or `blocked`, as the daemon took it.
    pub status: String,
}

/// One finding of a review.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewFindingDto {
    /// `must` (wrong or unsafe), `should` (worth fixing now) or `nit` (only recorded).
    #[serde(default)]
    pub severity: Option<String>,
    /// The file the finding is about, relative to the repository root.
    #[serde(default)]
    pub path: Option<String>,
    /// The line in that file, counted from 1.
    #[serde(default)]
    pub line: Option<i64>,
    /// What is wrong and what to do, at most 2000 characters.
    #[serde(default)]
    pub text: Option<String>,
}

/// The answer of a reviewer: a verdict with its findings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewTeam {
    /// `pass` when nothing must or should change, else `changes`.
    #[serde(default)]
    pub verdict: Option<String>,
    /// At most 50 findings; `changes` needs a must or should, `pass` has none.
    #[serde(default)]
    pub findings: Vec<ReviewFindingDto>,
}

/// A review that was taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReviewTaken {
    /// `pass` or `changes`, as the daemon took it.
    pub verdict: String,
    /// The findings the daemon took.
    pub findings: u32,
}

impl ReviewTeam {
    #[must_use]
    pub fn into_findings(self) -> Vec<FindingInput> {
        self.findings
            .into_iter()
            .map(|finding| FindingInput {
                severity: finding.severity,
                path: finding.path,
                line: finding.line,
                text: finding.text,
            })
            .collect()
    }
}

impl From<ReviewReport> for ReviewTaken {
    fn from(report: ReviewReport) -> Self {
        Self {
            verdict: report.verdict.as_str().to_owned(),
            findings: u32::try_from(report.findings.len()).unwrap_or(u32::MAX),
        }
    }
}

impl From<SplitPartDto> for PartInput {
    fn from(part: SplitPartDto) -> Self {
        Self {
            title: part.title,
            brief: part.brief,
            touches: part.touches,
        }
    }
}

impl SplitTeam {
    #[must_use]
    pub fn into_parts(self) -> Vec<PartInput> {
        self.parts.into_iter().map(Into::into).collect()
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct TeamMessagesQuery {
    /// Messages after this number; 0 reads from the start.
    after: Option<i64>,
    /// At most this many; 50 when left out, 200 at most.
    limit: Option<u32>,
}

/// Marks the request of a team member run, so the ticket writes of the app refuse its status.
pub(crate) async fn member_scope(
    State(state): State<ApiState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let run = request
        .headers()
        .get(RUN_HEADER)
        .and_then(|value| value.to_str().ok());
    match state.team_channel.is_member(run).await {
        Ok(true) => nullradix_app::teams::as_member(next.run(request)).await,
        Ok(false) => next.run(request).await,
        Err(error) => axum::response::IntoResponse::into_response(ApiError::from(error)),
    }
}

/// Who posts: the run the request names, or the person when no agent sends it.
fn poster_of<'a>(
    headers: &HeaderMap,
    context: AgentContext,
    person: &'a Actor,
) -> Result<Poster<'a>, AppError> {
    match headers.get(RUN_HEADER) {
        // a header that names no run is refused, never taken as the person
        Some(value) => value
            .to_str()
            .ok()
            .and_then(|text| text.trim().parse::<Id<Run>>().ok())
            .map(Poster::Run)
            .ok_or_else(not_member),
        None if context.is_agent() => Err(not_member()),
        None => Ok(Poster::Person(person)),
    }
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/team/split",
    tag = "teams",
    params(TicketPath),
    request_body = SplitTeam,
    responses(
        (status = 200, body = SplitTaken),
        (status = 401, body = Problem),
        (status = 403, description = "`team-not-member`: only the running orchestrator of the split may answer", body = Problem),
        (status = 404, description = "`ticket-not-found`", body = Problem),
        (status = 409, description = "`team-run-settled`, `team-not-active` or `team-not-splitting`", body = Problem),
        (status = 422, description = "`team-split-invalid`: 1 to 8 parts, each with a title, a brief and 1 to 50 touches", body = Problem),
    )
)]
/// The run header is self-reported, not proved; the seat of the run decides (design, section 6).
pub(crate) async fn split_team(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<SplitTeam>,
) -> Result<Json<SplitTaken>, ApiError> {
    // a person has no seat; only the run named in the header answers a split
    let run = headers
        .get(RUN_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse::<Id<Run>>().ok())
        .ok_or_else(not_member)?;
    let parts = state
        .team_channel
        .report_split(run, Some(&path.ticket_key), &input.into_parts())
        .await?;
    Ok(Json(SplitTaken {
        parts: u32::try_from(parts.len()).unwrap_or(u32::MAX),
    }))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/team/report",
    tag = "teams",
    params(TicketPath),
    request_body = ReportTeam,
    responses(
        (status = 200, body = ReportTaken),
        (status = 401, body = Problem),
        (status = 403, description = "`team-not-member`: only the running builder of this ticket may answer", body = Problem),
        (status = 404, description = "`ticket-not-found`", body = Problem),
        (status = 409, description = "`team-run-settled`, `team-not-active` or `team-not-building`", body = Problem),
        (status = 422, description = "`team-report-invalid`: a status of done or blocked, a summary, and a reason when blocked", body = Problem),
    )
)]
/// The run header is self-reported, not proved; the seat of the run decides (design, section 6).
pub(crate) async fn report_team(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<ReportTeam>,
) -> Result<Json<ReportTaken>, ApiError> {
    // a person has no seat; only the run named in the header answers for its part
    let run = headers
        .get(RUN_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse::<Id<Run>>().ok())
        .ok_or_else(not_member)?;
    let report = state
        .team_channel
        .report_builder(
            run,
            Some(&path.ticket_key),
            input.status.as_deref(),
            input.summary.as_deref(),
            input.reason.as_deref(),
        )
        .await?;
    Ok(Json(ReportTaken {
        status: match report.status {
            nullradix_app::teams::BuildStatus::Done => String::from("done"),
            nullradix_app::teams::BuildStatus::Blocked => String::from("blocked"),
        },
    }))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/team/review",
    tag = "teams",
    params(TicketPath),
    request_body = ReviewTeam,
    responses(
        (status = 200, body = ReviewTaken),
        (status = 401, body = Problem),
        (status = 403, description = "`team-not-member`: only the running reviewer of this \
            ticket may answer", body = Problem),
        (status = 404, description = "`ticket-not-found`", body = Problem),
        (status = 409, description = "`team-run-settled`, `team-not-active` or \
            `team-not-reviewing`", body = Problem),
        (status = 422, description = "`team-review-invalid`: a verdict of pass or changes, at \
            most 50 findings of at most 2000 characters, and a verdict that fits them",
            body = Problem),
    )
)]
/// The run header is self-reported, not proved; the seat of the run decides (design, section 6).
pub(crate) async fn review_team(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<ReviewTeam>,
) -> Result<Json<ReviewTaken>, ApiError> {
    // a person has no seat; only the run named in the header answers for its review
    let run = headers
        .get(RUN_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse::<Id<Run>>().ok())
        .ok_or_else(not_member)?;
    let verdict = input.verdict.clone();
    let report = state
        .team_channel
        .report_review(
            run,
            Some(&path.ticket_key),
            verdict.as_deref(),
            &input.into_findings(),
        )
        .await?;
    Ok(Json(ReviewTaken::from(report)))
}

#[utoipa::path(
    get,
    path = "/tickets/{ticketKey}/team",
    tag = "teams",
    params(TicketPath),
    responses(
        (status = 200, description = "The newest team of the ticket", body = TeamDto),
        (status = 401, body = Problem),
        (status = 404, description = "`ticket-not-found` or `team-not-found`", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn get_team(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<TicketPath>,
) -> Result<Json<TeamDto>, ApiError> {
    let detail = state.team_channel.team(&path.ticket_key).await?;
    Ok(Json(detail.into()))
}

/// What a board card shows of the newest team of its ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamCardDto {
    pub ticket_key: String,
    pub state: TeamStateDto,
    pub round: u32,
    pub max_rounds: u32,
    /// Parts of the current round.
    pub parts_total: u32,
    /// Parts of the current round that are built or merged.
    pub parts_built: u32,
    /// Why a held or blocked team waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_reason: Option<String>,
}

impl From<TeamCardRecord> for TeamCardDto {
    fn from(card: TeamCardRecord) -> Self {
        Self {
            ticket_key: card.key.to_string(),
            state: card.state.into(),
            round: card.round,
            max_rounds: card.max_rounds,
            parts_total: card.parts_total,
            parts_built: card.parts_built,
            hold_reason: card
                .hold_reason
                .map(|text| shown_hold_reason(&text).to_owned()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TeamCardList {
    pub items: Vec<TeamCardDto>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct TeamCardQuery {
    /// The board whose tickets to read.
    board_id: Uuid,
}

#[utoipa::path(
    get,
    path = "/teams",
    tag = "teams",
    params(TeamCardQuery),
    responses(
        (status = 200, description = "The newest team of each ticket of the board, over or not", body = TeamCardList),
        (status = 401, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn list_team_cards(
    State(state): State<ApiState>,
    ApiQuery(query): ApiQuery<TeamCardQuery>,
) -> Result<Json<TeamCardList>, ApiError> {
    let items = state
        .team_channel
        .board_teams(Id::<Board>::from_uuid(query.board_id))
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(TeamCardList { items }))
}

#[utoipa::path(
    get,
    path = "/tickets/{ticketKey}/team-messages",
    tag = "teams",
    params(TicketPath, TeamMessagesQuery),
    responses(
        (status = 200, description = "Messages after `after`, oldest first", body = TeamMessageList),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn list_team_messages(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiQuery(query): ApiQuery<TeamMessagesQuery>,
) -> Result<Json<TeamMessageList>, ApiError> {
    let page = state
        .team_channel
        .messages(&path.ticket_key, query.after.unwrap_or(0), query.limit)
        .await?;
    Ok(Json(TeamMessageList {
        items: page.items.into_iter().map(Into::into).collect(),
        more: page.more,
    }))
}

#[utoipa::path(
    get,
    path = "/runs/{id}/team-messages",
    tag = "teams",
    params(RunPath, TeamMessagesQuery),
    responses(
        (status = 200, description = "What the run wrote or was sent in its lifetime", body = TeamMessageList),
        (status = 401, body = Problem),
        (status = 404, description = "`run-not-found`", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn list_run_team_messages(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<RunPath>,
    ApiQuery(query): ApiQuery<TeamMessagesQuery>,
) -> Result<Json<TeamMessageList>, ApiError> {
    let page = state
        .team_channel
        .run_messages(
            Id::from_uuid(path.id),
            query.after.unwrap_or(0),
            query.limit,
        )
        .await?;
    Ok(Json(TeamMessageList {
        items: page.items.into_iter().map(Into::into).collect(),
        more: page.more,
    }))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/team-messages",
    tag = "teams",
    params(TicketPath),
    request_body = PostTeamMessage,
    responses(
        (status = 201, body = TeamMessageDto),
        (status = 401, body = Problem),
        (status = 403, description = "`team-not-member` or `team-kind-refused`", body = Problem),
        (status = 404, description = "`ticket-not-found` or `team-not-found`", body = Problem),
        (status = 409, description = "`team-run-settled` or `team-not-active`", body = Problem),
        (status = 422, description = "A message of 0 or over 8000 characters, 200 posts of a run, a bad recipient or `team-channel-full`", body = Problem),
    )
)]
pub(crate) async fn post_team_message(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<PostTeamMessage>,
) -> Result<(StatusCode, Json<TeamMessageDto>), ApiError> {
    let post = Post {
        kind: input.kind.map_or(MessageKind::Chat, MessageKind::from),
        body: &input.body,
        to: input.to.as_deref(),
    };
    let poster = poster_of(&headers, context, &state.person)?;
    let message = state
        .team_channel
        .post(&path.ticket_key, poster, &post)
        .await?;
    Ok((StatusCode::CREATED, Json(message.into())))
}

/// The version of the team a person read before stopping it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopTeam {
    pub version: i64,
}

/// What a person asks when resuming a blocked or held team.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResumeTeam {
    pub version: i64,
    /// Raises the limit of rounds by one, to at most 10, and starts the next round.
    #[serde(default)]
    pub extra_round: Option<bool>,
    #[serde(default)]
    pub budget_cents: Option<i64>,
    #[serde(default)]
    pub budget_tokens: Option<i64>,
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/team/stop",
    tag = "teams",
    params(TicketPath),
    request_body = StopTeam,
    responses(
        (status = 200, description = "The stopped team; its ticket is planned again", body = TeamDto),
        (status = 401, body = Problem),
        (status = 403, description = "`team-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`ticket-not-found` or `team-not-found`", body = Problem),
        (status = 409, description = "`version-conflict` or `team-not-active`", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn stop_team(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<StopTeam>,
) -> Result<Json<TeamDto>, ApiError> {
    refuse_agent(context, team_needs_person)?;
    let version = AppError::client_version(input.version)?;
    state
        .dispatcher
        .teams()
        .stop_by_person(&path.ticket_key, version)
        .await?;
    let detail = state.team_channel.team(&path.ticket_key).await?;
    Ok(Json(detail.into()))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/team/resume",
    tag = "teams",
    params(TicketPath),
    request_body = ResumeTeam,
    responses(
        (status = 200, description = "The resumed team", body = TeamDto),
        (status = 401, body = Problem),
        (status = 403, description = "`team-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`ticket-not-found` or `team-not-found`", body = Problem),
        (status = 409, description = "`version-conflict`, `team-not-active`, `team-not-resumable`, `team-rounds-used-up`, `team-no-round-to-start`, `team-resume-refused` or `team-budget-reached` (the budget is spent already: raise it)", body = Problem),
        (status = 422, description = "`team-rounds-max` (a team has at most 10 rounds) or `team-budget-invalid` (a budget is more than zero)", body = Problem),
    )
)]
pub(crate) async fn resume_team(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TicketPath>,
    ApiJson(input): ApiJson<ResumeTeam>,
) -> Result<Json<TeamDto>, ApiError> {
    refuse_agent(context, team_needs_person)?;
    let version = AppError::client_version(input.version)?;
    state
        .dispatcher
        .teams()
        .resume_by_person(
            &path.ticket_key,
            version,
            &ResumeRequest {
                extra_round: input.extra_round.unwrap_or(false),
                budget_cents: input.budget_cents,
                budget_tokens: input.budget_tokens,
            },
        )
        .await?;
    let detail = state.team_channel.team(&path.ticket_key).await?;
    Ok(Json(detail.into()))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{HeaderValue, Request};
    use nullradix_app::dispatcher_config::DispatcherConfigRepository as _;
    use nullradix_app::runs::RunRepository as _;
    use nullradix_app::teams::{NewTeamMessage, TeamChannelRepository as _};
    use nullradix_domain::{
        DispatchRun, DispatcherConfig, Id, MemberStep, MessageAuthor, MessageKind, Run, RunKind,
        RunLabel, RunProfile, RunTrigger, Team, TeamOrigin, TeamRole, TicketKey, Timestamp,
        Version,
    };
    use nullradix_store::teams::{NewMember, NewTeam};
    use serde_json::{Value, json};
    use uuid::Uuid;

    use crate::tests::{TestApi, bearer, send, test_api};

    #[test]
    fn the_dto_hides_the_mark_of_a_hold_that_is_not_made_yet() {
        use nullradix_app::teams::{TeamDetail, TeamRecord};
        let team = |reason: &str| TeamRecord {
            id: Id::from_uuid(Uuid::from_u128(1)),
            ticket: Id::from_uuid(Uuid::from_u128(2)),
            template_id: None,
            template: String::from("{}"),
            origin: TeamOrigin::Dispatcher,
            state: nullradix_domain::TeamState::Blocked,
            round: 1,
            max_rounds: 3,
            base_commit: None,
            hold_reason: Some(reason.to_owned()),
            budget_cents: None,
            budget_tokens: None,
            budget_warned_at: None,
            created_at: Timestamp::from_millis(1),
            updated_at: Timestamp::from_millis(1),
            finished_at: None,
            version: Version::INITIAL,
        };
        let shown = |reason: &str| {
            super::TeamDto::from(TeamDetail {
                key: TicketKey::parse("ARC-1").unwrap(),
                team: team(reason),
                parts: Vec::new(),
                members: Vec::new(),
                rounds: Vec::new(),
                spend: nullradix_domain::Spend {
                    cost_usd: 0.0,
                    tokens: 0,
                },
            })
            .hold_reason
        };
        let pending = shown("part 1 failed: no access [the ticket is not held yet @5]");
        assert_eq!(pending.as_deref(), Some("part 1 failed: no access"));
        let made = shown("part 1 failed: no access");
        assert_eq!(made.as_deref(), Some("part 1 failed: no access"));
    }

    async fn with_ticket() -> TestApi {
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
        let request = bearer(Request::post(path.as_str()), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "title": "Talk" }).to_string()))
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 201);
        api.store
            .record_hash(
                &DispatcherConfig::default().fingerprint(),
                Version::INITIAL,
                Timestamp::from_millis(5),
            )
            .await
            .unwrap();
        api
    }

    async fn start_team(api: &TestApi) -> Id<Team> {
        start_team_from(api, String::from("{}")).await
    }

    async fn start_team_from(api: &TestApi, template: String) -> Id<Team> {
        let ticket = api
            .store
            .ticket(&TicketKey::parse("ARC-1").unwrap())
            .await
            .unwrap()
            .unwrap();
        api.store
            .insert_team(&NewTeam {
                id: Id::from_uuid(Uuid::now_v7()),
                ticket,
                template_id: None,
                template,
                origin: TeamOrigin::Person,
                max_rounds: 3,
                base_commit: None,
                budget_cents: None,
                budget_tokens: None,
                at: Timestamp::from_millis(10),
            })
            .await
            .unwrap()
            .value
            .id
    }

    fn dispatch_run(kind: RunKind) -> Run {
        let now = Timestamp::from_millis(1_764_000_000_000);
        Run::new(
            Id::from_uuid(Uuid::now_v7()),
            RunLabel::parse("team member").unwrap(),
            now,
        )
        .with_dispatch(DispatchRun {
            kind,
            trigger: RunTrigger::Dispatcher,
            subject_key: Some(String::from("ARC-0001")),
            profile: RunProfile {
                id: None,
                name: String::from("medium"),
                agent: nullradix_domain::AgentKind::Claude,
                fallback_from: None,
                model: None,
                effort: None,
                max_turns: 80,
                timeout_minutes: 90,
            },
            account: None,
            config_hash: DispatcherConfig::default().fingerprint().hash,
            agent: None,
            cwd: String::from("/work"),
            args: Vec::new(),
            prompt: String::from("Work."),
        })
        .started(4242, now)
        .unwrap()
    }

    /// A running member run in a given seat.
    async fn seated(
        api: &TestApi,
        team: Id<Team>,
        role: TeamRole,
        slot: u32,
        part: Option<u32>,
        step: MemberStep,
    ) -> Run {
        let kind = if role == TeamRole::Reviewer {
            RunKind::Review
        } else {
            RunKind::Work
        };
        let run = dispatch_run(kind);
        let seat = NewMember {
            team,
            role,
            slot,
            part,
            round: 2,
            step,
        };
        api.store.insert_member_run(&run, &seat).await.unwrap();
        run
    }

    /// A running member run of the team; its id.
    async fn member(api: &TestApi, team: Id<Team>, role: TeamRole) -> String {
        let start = Timestamp::from_millis(1_764_000_000_000);
        seated_at(api, team, role, 0, start).await.id().to_string()
    }

    /// A running member run in seat `slot` of the team, started at `now`.
    async fn seated_at(
        api: &TestApi,
        team: Id<Team>,
        role: TeamRole,
        slot: u32,
        now: Timestamp,
    ) -> Run {
        let run = Run::new(
            Id::from_uuid(Uuid::now_v7()),
            RunLabel::parse("team member").unwrap(),
            now,
        )
        .with_dispatch(DispatchRun {
            kind: RunKind::Review,
            trigger: RunTrigger::Dispatcher,
            subject_key: Some(String::from("ARC-0001")),
            profile: RunProfile {
                id: None,
                name: String::from("medium"),
                agent: nullradix_domain::AgentKind::Claude,
                fallback_from: None,
                model: None,
                effort: None,
                max_turns: 80,
                timeout_minutes: 90,
            },
            account: None,
            config_hash: DispatcherConfig::default().fingerprint().hash,
            agent: None,
            cwd: String::from("/work"),
            args: Vec::new(),
            prompt: String::from("Review."),
        })
        .started(4242, now)
        .unwrap();
        let seat = NewMember {
            team,
            role,
            slot,
            part: None,
            round: 1,
            step: MemberStep::Review,
        };
        api.store.insert_member_run(&run, &seat).await.unwrap();
        run
    }

    async fn call(
        api: &TestApi,
        method: &str,
        path: &str,
        body: Option<Value>,
        run: Option<&str>,
    ) -> (u16, Value) {
        let mut request = bearer(Request::builder().method(method).uri(path), &api.token);
        if let Some(run) = run {
            request = request.header(crate::RUN_HEADER, run);
        }
        let request = match body {
            Some(body) => request
                .header("content-type", "application/json")
                .body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        }
        .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    fn code(problem: &Value) -> Option<&str> {
        problem["code"].as_str()
    }

    #[tokio::test]
    async fn the_team_of_a_ticket_is_read_with_its_members() {
        let api = with_ticket().await;
        let (status, problem) = call(&api, "GET", "/api/v1/tickets/ARC-1/team", None, None).await;
        assert_eq!((status, code(&problem)), (404, Some("team-not-found")));
        let (status, problem) = call(&api, "GET", "/api/v1/tickets/ARC-9/team", None, None).await;
        assert_eq!((status, code(&problem)), (404, Some("ticket-not-found")));

        let team = start_team(&api).await;
        let run = member(&api, team, TeamRole::Reviewer).await;
        let (status, body) = call(&api, "GET", "/api/v1/tickets/arc-1/team", None, None).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ticketKey"], "ARC-0001");
        assert_eq!(body["state"], "splitting");
        assert_eq!(body["origin"], "person");
        assert_eq!(
            (body["round"].as_u64(), body["maxRounds"].as_u64()),
            (Some(1), Some(3))
        );
        assert_eq!(body["members"][0]["runId"], run);
        assert_eq!(body["members"][0]["role"], "reviewer");
        assert_eq!(body["members"][0]["step"], "review");
        assert!(body["members"][0].get("settledAt").is_none());
        assert_eq!(body["parts"], json!([]));
    }

    #[tokio::test]
    async fn the_team_shows_what_its_runs_cost_so_far() {
        let api = with_ticket().await;
        let team = start_team(&api).await;
        let url = "/api/v1/tickets/ARC-1/team";
        let (_, body) = call(&api, "GET", url, None, None).await;
        assert_eq!(
            (&body["spentCents"], &body["spentTokens"]),
            (&json!(0), &json!(0))
        );

        let run = seated(&api, team, TeamRole::Builder, 0, Some(0), MemberStep::Build).await;
        let usage = nullradix_domain::RunUsage {
            cost_usd: Some(1.239),
            input_tokens: Some(100),
            output_tokens: Some(50),
            ..nullradix_domain::RunUsage::default()
        };
        let result = nullradix_domain::RunResult {
            usage: Some(usage),
            ..nullradix_domain::RunResult::default()
        };
        let end = nullradix_domain::RunEnd {
            exit_code: Some(0),
            error: None,
        };
        let done = run
            .finished_with(
                nullradix_domain::RunOutcome::Succeeded,
                end,
                Some(result),
                Timestamp::from_millis(1_764_000_001_000),
            )
            .unwrap();
        api.store.update(&done, run.version()).await.unwrap();
        let (_, body) = call(&api, "GET", url, None, None).await;
        assert_eq!(
            (&body["spentCents"], &body["spentTokens"]),
            (&json!(123), &json!(150))
        );
    }

    #[tokio::test]
    async fn the_members_of_a_team_name_what_a_reviewer_looks_at() {
        let template = nullradix_domain::team::default_template();
        let api = with_ticket().await;
        let stored = nullradix_app::teams::snapshot::template_json(&template);
        let team = start_team_from(&api, stored).await;
        seated(&api, team, TeamRole::Reviewer, 1, None, MemberStep::Review).await;
        seated(&api, team, TeamRole::Builder, 0, Some(0), MemberStep::Build).await;
        let (_, body) = call(&api, "GET", "/api/v1/tickets/ARC-1/team", None, None).await;
        assert_eq!(body["members"][0]["focus"], "security");
        assert!(body["members"][1].get("focus").is_none());
    }

    #[tokio::test]
    async fn runs_of_a_team_carry_their_seat_in_the_list_and_the_detail() {
        let template = nullradix_domain::team::default_template();
        let api = with_ticket().await;
        let stored = nullradix_app::teams::snapshot::template_json(&template);
        let team = start_team_from(&api, stored).await;
        let fix = seated(&api, team, TeamRole::Builder, 1, Some(2), MemberStep::Fix).await;
        let review = seated(&api, team, TeamRole::Reviewer, 1, None, MemberStep::Review).await;
        let plain = dispatch_run(RunKind::Work);
        api.store.insert(&plain).await.unwrap();

        let (status, list) = call(&api, "GET", "/api/v1/runs?limit=50", None, None).await;
        assert_eq!(status, 200, "{list}");
        let items = list["items"].as_array().unwrap();
        let find = |id: Id<Run>| {
            let id = id.to_string();
            items.iter().find(|item| item["id"] == id).unwrap()
        };
        assert_eq!(
            find(fix.id())["team"],
            json!({ "role": "builder", "slot": 1, "part": 2, "round": 2, "step": "fix" })
        );
        assert_eq!(
            find(review.id())["team"],
            json!({
                "role": "reviewer", "slot": 1, "round": 2, "step": "review", "focus": "security"
            })
        );
        assert!(find(plain.id()).get("team").is_none());

        let url = format!("/api/v1/runs/{}", review.id());
        let (status, detail) = call(&api, "GET", &url, None, None).await;
        assert_eq!(status, 200, "{detail}");
        assert_eq!(detail["team"]["focus"], "security");
        let url = format!("/api/v1/runs/{}", plain.id());
        let (_, detail) = call(&api, "GET", &url, None, None).await;
        assert!(detail.get("team").is_none());
    }

    #[tokio::test]
    async fn the_board_lists_the_newest_team_of_each_ticket() {
        let api = with_ticket().await;
        let (_, ticket) = call(&api, "GET", "/api/v1/tickets/ARC-1", None, None).await;
        let board = ticket["ticket"]["boardId"].as_str().unwrap().to_owned();
        let url = format!("/api/v1/teams?boardId={board}");
        let (status, body) = call(&api, "GET", &url, None, None).await;
        assert_eq!((status, &body["items"]), (200, &json!([])));

        start_team(&api).await;
        let (_, body) = call(&api, "GET", &url, None, None).await;
        assert_eq!(
            body["items"],
            json!([{
                "ticketKey": "ARC-0001", "state": "splitting", "round": 1, "maxRounds": 3,
                "partsTotal": 0, "partsBuilt": 0
            }])
        );
    }

    #[tokio::test]
    async fn a_person_and_a_member_post_and_everyone_reads() {
        let api = with_ticket().await;
        let url = "/api/v1/tickets/ARC-1/team-messages";
        let (status, problem) = call(&api, "GET", url, None, None).await;
        assert_eq!(status, 200, "{problem}");
        assert_eq!(problem["items"], json!([]));
        let (status, problem) = call(&api, "POST", url, Some(json!({ "body": "hi" })), None).await;
        assert_eq!((status, code(&problem)), (404, Some("team-not-found")));

        let team = start_team(&api).await;
        let run = member(&api, team, TeamRole::Reviewer).await;
        let (status, first) = call(
            &api,
            "POST",
            url,
            Some(json!({ "body": " Start with the store ", "to": "builder:1" })),
            None,
        )
        .await;
        assert_eq!(status, 201, "{first}");
        assert_eq!(first["seq"], 1);
        assert_eq!(first["authorKind"], "person");
        assert_eq!(first["kind"], "chat");
        assert_eq!(first["body"], "Start with the store");
        assert_eq!(
            (first["toRole"].as_str(), first["toSlot"].as_u64()),
            (Some("builder"), Some(1))
        );
        let (status, second) = call(
            &api,
            "POST",
            url,
            Some(json!({ "body": "Looking at it" })),
            Some(&run),
        )
        .await;
        assert_eq!(status, 201, "{second}");
        assert_eq!(second["seq"], 2);
        assert_eq!(
            (second["authorKind"].as_str(), second["role"].as_str()),
            (Some("member"), Some("reviewer"))
        );
        assert_eq!(second["runId"], run);

        let (_, page) = call(&api, "GET", &format!("{url}?after=0&limit=1"), None, None).await;
        assert_eq!(
            (
                page["items"].as_array().map(Vec::len),
                page["more"].as_bool()
            ),
            (Some(1), Some(true))
        );
        let (_, page) = call(&api, "GET", &format!("{url}?after=1"), None, None).await;
        assert_eq!(page["items"][0]["body"], "Looking at it");
        assert_eq!(page["more"], false);
        // a member reads, too
        let (status, _) = call(&api, "GET", url, None, Some(&run)).await;
        assert_eq!(status, 200);
    }

    #[tokio::test]
    async fn refused_posts_say_why() {
        let api = with_ticket().await;
        let url = "/api/v1/tickets/ARC-1/team-messages";
        let team = start_team(&api).await;
        let run = member(&api, team, TeamRole::Builder).await;
        let post =
            |body: Value, run: Option<&'static str>| call(&api, "POST", url, Some(body), run);
        let (status, problem) = post(json!({ "body": "x", "kind": "finding" }), None).await;
        assert_eq!((status, code(&problem)), (403, Some("team-kind-refused")));
        let (status, problem) = post(json!({ "body": "x".repeat(8001) }), None).await;
        assert_eq!((status, code(&problem)), (422, Some("value-too-long")));
        let (status, problem) = post(json!({ "body": "  " }), None).await;
        assert_eq!((status, code(&problem)), (422, Some("team-message-empty")));
        let (status, problem) = post(json!({ "body": "x", "to": "boss" }), None).await;
        assert_eq!(
            (status, code(&problem)),
            (422, Some("team-recipient-invalid"))
        );
        let (status, problem) = post(json!({ "body": "x", "to": "builder:9" }), None).await;
        assert_eq!(
            (status, code(&problem)),
            (422, Some("team-recipient-invalid"))
        );
        let (status, _) = post(json!({ "body": "x", "color": "red" }), None).await;
        assert_eq!(status, 422);

        // a run that is no member, a made up run and an empty header
        let stranger = Uuid::now_v7().to_string();
        for run in [stranger.as_str(), "run-1", ""] {
            let (status, problem) =
                call(&api, "POST", url, Some(json!({ "body": "x" })), Some(run)).await;
            assert_eq!(
                (status, code(&problem)),
                (403, Some("team-not-member")),
                "{run:?}"
            );
        }
        let (status, _) = post(json!({ "body": "fine" }), None).await;
        assert_eq!(status, 201);
        let (status, _) = call(
            &api,
            "POST",
            url,
            Some(json!({ "body": "fine" })),
            Some(&run),
        )
        .await;
        assert_eq!(status, 201);
        assert!(
            api.store
                .settle_member(run.parse().unwrap(), Timestamp::from_millis(50))
                .await
                .unwrap()
                .value
        );
        let (status, problem) = call(
            &api,
            "POST",
            url,
            Some(json!({ "body": "late" })),
            Some(&run),
        )
        .await;
        assert_eq!((status, code(&problem)), (409, Some("team-run-settled")));
    }

    /// Posts `body` with the extra headers and the person's bearer token.
    async fn post_with(
        api: &TestApi,
        body: Value,
        headers: Vec<(&str, HeaderValue)>,
    ) -> (u16, Value) {
        let mut request = bearer(
            Request::post("/api/v1/tickets/ARC-1/team-messages"),
            &api.token,
        )
        .header("content-type", "application/json");
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let request = request.body(Body::from(body.to_string())).unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    #[tokio::test]
    async fn an_agent_without_a_usable_run_never_posts_as_the_person() {
        let api = with_ticket().await;
        start_team(&api).await;
        let body = || json!({ "body": "as the person" });
        let named =
            |name: &'static str, value: &'static str| vec![(name, HeaderValue::from_static(value))];
        let refused = [
            named(crate::SESSION_HEADER, "session-1"),
            named(crate::CLIENT_HEADER, crate::CLAUDE_CODE_CLIENT),
            // a header that is no readable text
            vec![(
                crate::RUN_HEADER,
                HeaderValue::from_bytes(&[0xe4, 0xf6]).unwrap(),
            )],
            // a session naming no run, next to a garbage run
            vec![
                (crate::SESSION_HEADER, HeaderValue::from_static("session-1")),
                (crate::RUN_HEADER, HeaderValue::from_static("run-1")),
            ],
        ];
        for headers in refused {
            let (status, problem) = post_with(&api, body(), headers.clone()).await;
            assert_eq!(
                (status, code(&problem)),
                (403, Some("team-not-member")),
                "{headers:?}"
            );
        }
        let (status, page) = call(
            &api,
            "GET",
            "/api/v1/tickets/ARC-1/team-messages",
            None,
            None,
        )
        .await;
        assert_eq!(
            (status, page["items"].as_array().map(Vec::len)),
            (200, Some(0))
        );
        let (status, _) = post_with(&api, body(), Vec::new()).await;
        assert_eq!(status, 201);
    }

    #[tokio::test]
    async fn a_poster_is_checked_before_the_recipient_is_read() {
        let api = with_ticket().await;
        let team = start_team(&api).await;
        let run = member(&api, team, TeamRole::Builder).await;
        let stranger = Uuid::now_v7().to_string();
        let body = json!({ "body": "x", "to": "boss" });
        let url = "/api/v1/tickets/ARC-1/team-messages";
        let (status, problem) = call(&api, "POST", url, Some(body.clone()), Some(&stranger)).await;
        assert_eq!((status, code(&problem)), (403, Some("team-not-member")));
        let (status, problem) = call(&api, "POST", url, Some(body), Some(&run)).await;
        assert_eq!(
            (status, code(&problem)),
            (422, Some("team-recipient-invalid"))
        );
    }
    #[tokio::test]
    async fn an_agent_or_a_member_cannot_stop_or_resume_a_team_and_a_person_can_stop_it() {
        let api = with_ticket().await;
        start_team(&api).await;
        // the header alone makes the caller an agent; no seat is checked
        let run = Uuid::now_v7().to_string();
        let version = call(&api, "GET", "/api/v1/tickets/ARC-1/team", None, None)
            .await
            .1["version"]
            .as_i64()
            .unwrap();
        for (path, body) in [
            (
                "/api/v1/tickets/ARC-1/team/stop",
                json!({ "version": version }),
            ),
            (
                "/api/v1/tickets/ARC-1/team/resume",
                json!({ "version": version, "extraRound": true }),
            ),
        ] {
            let (status, problem) = call(&api, "POST", path, Some(body.clone()), Some(&run)).await;
            assert_eq!(
                (status, code(&problem)),
                (403, Some("team-needs-person")),
                "{path}"
            );
        }
        let url = "/api/v1/tickets/ARC-1/team/stop";
        let (status, problem) = call(
            &api,
            "POST",
            url,
            Some(json!({ "version": version + 7 })),
            None,
        )
        .await;
        assert_eq!((status, code(&problem)), (409, Some("version-conflict")));
        let url = "/api/v1/tickets/ARC-1/team/resume";
        let (status, problem) =
            call(&api, "POST", url, Some(json!({ "version": version })), None).await;
        assert_eq!((status, code(&problem)), (409, Some("team-not-resumable")));
        let url = "/api/v1/tickets/ARC-1/team/stop";
        let (status, body) =
            call(&api, "POST", url, Some(json!({ "version": version })), None).await;
        assert_eq!(
            (status, body["state"].as_str()),
            (200, Some("stopped")),
            "{body}"
        );
        let (status, problem) =
            call(&api, "POST", url, Some(json!({ "version": version })), None).await;
        assert_eq!((status, code(&problem)), (409, Some("team-not-active")));
    }

    struct Said {
        author: MessageAuthor,
        run: Option<Id<Run>>,
        role: Option<TeamRole>,
        to: Option<(TeamRole, Option<u32>)>,
        at: i64,
    }

    /// Appends a message to the channel of the team under `body`.
    async fn said(api: &TestApi, team: Id<Team>, body: &str, said: Said) {
        let ticket = api
            .store
            .ticket(&TicketKey::parse("ARC-1").unwrap())
            .await
            .unwrap()
            .unwrap();
        api.store
            .append_team_message(&NewTeamMessage {
                id: Id::from_uuid(Uuid::now_v7()),
                ticket,
                team: Some(team),
                author: said.author,
                run: said.run,
                actor: None,
                role: said.role,
                to_role: said.to.map(|(role, _)| role),
                to_slot: said.to.and_then(|(_, slot)| slot),
                kind: MessageKind::Chat,
                body: body.to_owned(),
                data: None,
                at: Timestamp::from_millis(said.at),
            })
            .await
            .unwrap();
    }

    fn person(to: Option<(TeamRole, Option<u32>)>, at: i64) -> Said {
        Said {
            author: MessageAuthor::Person,
            run: None,
            role: None,
            to,
            at,
        }
    }

    fn bodies(page: &Value) -> Vec<&str> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["body"].as_str().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn a_run_reads_what_it_wrote_and_what_was_sent_to_it_in_its_lifetime() {
        let api = with_ticket().await;
        let team = start_team(&api).await;
        let run = seated_at(
            &api,
            team,
            TeamRole::Builder,
            1,
            Timestamp::from_millis(1_000),
        )
        .await;
        let other = seated_at(
            &api,
            team,
            TeamRole::Builder,
            0,
            Timestamp::from_millis(1_000),
        )
        .await;
        let own = |at| Said {
            author: MessageAuthor::Member,
            run: Some(run.id()),
            role: Some(TeamRole::Builder),
            to: Some((TeamRole::Reviewer, None)),
            at,
        };
        let builder = |slot| Some((TeamRole::Builder, slot));
        say_all(
            &api,
            team,
            vec![
                ("before", person(None, 900)),
                ("everyone", person(None, 1_100)),
                ("builders", person(builder(None), 1_200)),
                ("slot one", person(builder(Some(1)), 1_300)),
                ("slot zero", person(builder(Some(0)), 1_400)),
                ("reviewers", person(Some((TeamRole::Reviewer, None)), 1_500)),
                ("own", own(1_600)),
                (
                    "other builder",
                    Said {
                        author: MessageAuthor::Member,
                        run: Some(other.id()),
                        role: Some(TeamRole::Builder),
                        to: Some((TeamRole::Reviewer, None)),
                        at: 1_700,
                    },
                ),
                ("late", person(None, 2_100)),
            ],
        )
        .await;
        let url = format!("/api/v1/runs/{}/team-messages", run.id());
        // running: everything up to now, which is long after the last message
        let (status, page) = call(&api, "GET", &url, None, None).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(
            bodies(&page),
            ["everyone", "builders", "slot one", "own", "late"]
        );
        assert_eq!(page["more"], false);
        assert_eq!(page["items"][3]["runId"], run.id().to_string());
        assert_eq!(page["items"][3]["role"], "builder");

        // finished at 2000: the late message is outside its lifetime
        let done = run
            .finished(
                nullradix_domain::RunOutcome::Succeeded,
                nullradix_domain::RunEnd {
                    exit_code: Some(0),
                    error: None,
                },
                Timestamp::from_millis(2_000),
            )
            .unwrap();
        nullradix_app::runs::RunRepository::update(&*api.store, &done, run.version())
            .await
            .unwrap();
        let (status, page) = call(&api, "GET", &url, None, None).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(bodies(&page), ["everyone", "builders", "slot one", "own"]);
    }

    async fn say_all(api: &TestApi, team: Id<Team>, all: Vec<(&str, Said)>) {
        for (body, said_by) in all {
            said(api, team, body, said_by).await;
        }
    }

    #[tokio::test]
    async fn a_run_reads_nothing_of_another_team_of_the_same_ticket() {
        let api = with_ticket().await;
        let old = start_team(&api).await;
        let run = seated_at(
            &api,
            old,
            TeamRole::Builder,
            0,
            Timestamp::from_millis(1_000),
        )
        .await;
        say_all(&api, old, vec![("old team", person(None, 1_100))]).await;
        let mut record = api.store.team(old).await.unwrap().unwrap();
        record.state = nullradix_domain::TeamState::Stopped;
        let at = Timestamp::from_millis(1_150);
        api.store.update_team(&record, at).await.unwrap().unwrap();
        let newer = start_team(&api).await;
        say_all(&api, newer, vec![("new team", person(None, 1_200))]).await;
        let url = format!("/api/v1/runs/{}/team-messages", run.id());
        let (status, page) = call(&api, "GET", &url, None, None).await;
        assert_eq!((status, bodies(&page)), (200, vec!["old team"]));
    }

    #[tokio::test]
    async fn the_messages_of_a_run_come_in_pages_by_number() {
        let api = with_ticket().await;
        let team = start_team(&api).await;
        let run = seated_at(
            &api,
            team,
            TeamRole::Builder,
            0,
            Timestamp::from_millis(1_000),
        )
        .await;
        let messages = ["one", "two", "three"]
            .into_iter()
            .zip(1_100..)
            .map(|(body, at)| (body, person(None, at)))
            .collect();
        say_all(&api, team, messages).await;
        let url = format!("/api/v1/runs/{}/team-messages", run.id());
        let (_, first) = call(&api, "GET", &format!("{url}?limit=2"), None, None).await;
        assert_eq!(
            (bodies(&first), first["more"].as_bool()),
            (vec!["one", "two"], Some(true))
        );
        let after = first["items"][1]["seq"].as_i64().unwrap();
        let (_, rest) = call(
            &api,
            "GET",
            &format!("{url}?after={after}&limit=2"),
            None,
            None,
        )
        .await;
        assert_eq!(
            (bodies(&rest), rest["more"].as_bool()),
            (vec!["three"], Some(false))
        );
        // an agent of the run reads like anyone
        let (status, _) = call(&api, "GET", &url, None, Some(&run.id().to_string())).await;
        assert_eq!(status, 200);
    }

    #[tokio::test]
    async fn a_run_outside_a_team_has_no_messages_and_an_unknown_run_is_not_found() {
        let api = with_ticket().await;
        let team = start_team(&api).await;
        say_all(&api, team, vec![("hello", person(None, 1_100))]).await;
        let plain = Run::new(
            Id::from_uuid(Uuid::now_v7()),
            RunLabel::parse("plain").unwrap(),
            Timestamp::from_millis(1_000),
        );
        nullradix_app::runs::RunRepository::insert(&*api.store, &plain)
            .await
            .unwrap();
        let url = format!("/api/v1/runs/{}/team-messages", plain.id());
        let (status, page) = call(&api, "GET", &url, None, None).await;
        assert_eq!(
            (status, page["items"].clone(), page["more"].clone()),
            (200, json!([]), json!(false))
        );
        let unknown = format!("/api/v1/runs/{}/team-messages", Uuid::now_v7());
        let (status, problem) = call(&api, "GET", &unknown, None, None).await;
        assert_eq!((status, code(&problem)), (404, Some("run-not-found")));
        let (status, _) = call(&api, "GET", "/api/v1/runs/nope/team-messages", None, None).await;
        assert_eq!(status, 422);
    }
}
