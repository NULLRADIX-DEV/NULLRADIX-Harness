use axum::Json;
use axum::extract::State;
use nullradix_app::AppError;
use nullradix_app::dispatch::accounts::PauseReason;
use nullradix_app::dispatch::control::{
    ActiveRun, DispatcherOverview, DispatcherStatus, PauseFor, PausedAccount, QueuedMerge,
};
use nullradix_app::dispatch::pass::PassReport;
use nullradix_domain::{DispatcherPhase, Id, Run, Timestamp};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::dispatch_runs::RunKindDto;
use crate::merge::MergePhaseDto;
use crate::{ApiError, ApiJson, ApiQuery, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DispatcherPhaseDto {
    Off,
    Idle,
    Running,
    Paused,
    /// A budget over all runs is reached.
    Budget,
    OutsideWindow,
}

impl DispatcherPhaseDto {
    /// The phase as the wire spells it.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Budget => "budget",
            Self::OutsideWindow => "outside-window",
        }
    }
}

impl From<DispatcherPhase> for DispatcherPhaseDto {
    fn from(phase: DispatcherPhase) -> Self {
        match phase {
            DispatcherPhase::Off => Self::Off,
            DispatcherPhase::Idle => Self::Idle,
            DispatcherPhase::Running => Self::Running,
            DispatcherPhase::Paused => Self::Paused,
            DispatcherPhase::Budget => Self::Budget,
            DispatcherPhase::OutsideWindow => Self::OutsideWindow,
        }
    }
}

/// What a pass did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PassReportDto {
    /// Unix milliseconds the pass began.
    pub at: i64,
    /// Why nothing new could start, in words.
    pub idle: Option<String>,
    pub started: Vec<String>,
    /// Questions whose research started.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub research: Vec<String>,
    /// Tickets whose branch went into its target.
    pub merged: Vec<String>,
    /// Tickets whose planning started.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planned: Vec<String>,
    /// Ready tickets waiting for a free place.
    pub queued: Vec<String>,
    pub released: Vec<String>,
    pub errors: Vec<String>,
}

impl From<PassReport> for PassReportDto {
    fn from(report: PassReport) -> Self {
        Self {
            at: report.at,
            idle: report.idle,
            started: report.started,
            research: report.research,
            merged: report.merged,
            planned: report.planned,
            queued: report.queued,
            released: report.released,
            errors: report.errors,
        }
    }
}

/// A run of the dispatcher not yet ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DispatcherRunDto {
    pub id: Uuid,
    pub kind: RunKindDto,
    /// Ticket or question key.
    pub subject: Option<String>,
    pub profile: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Unix milliseconds.
    pub started_at: Option<i64>,
}

/// A running worker as the overview shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkerDto {
    pub run: DispatcherRunDto,
    /// Id of the account the run uses.
    pub account: Option<String>,
    /// Title of its ticket or question; none once the subject is gone.
    pub title: Option<String>,
    /// Planned tickets waiting for its ticket, also through others.
    pub unlocks: u32,
}

/// A planned ticket and why the dispatcher does or does not take it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TicketReadinessDto {
    pub key: String,
    pub title: String,
    pub reason: String,
    /// Tickets it waits for, directly or for their merge.
    pub waits_on: Vec<String>,
    /// The dispatcher takes it now or once a place is free.
    pub ready: bool,
    /// Something to know that does not stop it, such as an old Codex CLI.
    pub note: Option<String>,
}

/// Planned tickets whose prerequisites all lie in earlier steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlanStepDto {
    /// One-based.
    pub number: u32,
    /// At least one ticket of the step is ready.
    pub next: bool,
    pub keys: Vec<String>,
}

/// A merge job still to be processed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMergeDto {
    pub id: Uuid,
    /// The ticket owning the worktree.
    pub ticket: Option<String>,
    pub phase: MergePhaseDto,
    pub branch: String,
    /// None: the branch the main checkout has checked out.
    pub target: Option<String>,
    /// Why it waits: a busy checkout or the files of a conflict.
    pub note: Option<String>,
    /// Unix milliseconds.
    pub queued_at: i64,
}

/// An account the dispatcher keeps runs off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountPauseDto {
    pub account_id: Uuid,
    /// The account id people type, such as `max`.
    pub account: String,
    /// Unix milliseconds.
    pub paused_until: i64,
    pub reason: PauseReasonDto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PauseReasonDto {
    UsageLimit,
    AuthMissing,
    Manual,
}

impl From<PauseReason> for PauseReasonDto {
    fn from(reason: PauseReason) -> Self {
        match reason {
            PauseReason::UsageLimit => Self::UsageLimit,
            PauseReason::AuthMissing => Self::AuthMissing,
            PauseReason::Manual => Self::Manual,
        }
    }
}

/// The research runs and their automation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResearchStatusDto {
    pub active: u32,
    pub wip: i64,
    /// Open questions are researched without being asked.
    pub auto: bool,
    /// Automatic research runs a day at most.
    pub max_per_day: i64,
    /// Automatic research runs started today.
    pub today: u32,
    /// The automation pauses after an environment fault until this Unix millisecond.
    pub retry_until: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DispatcherStatusDto {
    pub enabled: bool,
    pub state: DispatcherPhaseDto,
    pub message: String,
    /// Unix milliseconds the pause ends.
    pub paused_until: Option<i64>,
    /// Tickets worked on at the same time at most.
    pub wip: i64,
    pub active: u32,
    pub planning: u32,
    pub runs: Vec<DispatcherRunDto>,
    pub tickets: Vec<TicketReadinessDto>,
    pub last_pass_at: Option<i64>,
    pub last_errors: Vec<String>,
    pub next_pass_at: Option<i64>,
    pub agent_prefix: String,
    pub board_id: Option<Uuid>,
    pub version: i64,
}

/// The status with what the overview dialog shows beside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DispatcherOverviewDto {
    pub status: DispatcherStatusDto,
    /// The runs of the status with their account, title and what they unlock.
    pub workers: Vec<WorkerDto>,
    /// The planned tickets in steps by their dependencies.
    pub steps: Vec<PlanStepDto>,
    /// Merge jobs still to be processed, oldest first.
    pub merges: Vec<QueuedMergeDto>,
    pub account_pauses: Vec<AccountPauseDto>,
    /// With `boardId`: whether the dispatcher takes tickets of this board.
    pub board_dispatches: Option<bool>,
    pub research: ResearchStatusDto,
    /// Tickets whose project checks run now, by key.
    pub checks: Vec<CheckingDto>,
}

/// A ticket whose project checks run now, after its work run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CheckingDto {
    pub ticket: String,
    /// The work run the checks belong to.
    pub run_id: Uuid,
    pub started_at: i64,
    pub steps: u32,
}

fn run_line(run: &Run) -> Option<DispatcherRunDto> {
    let dispatch = run.dispatch()?;
    Some(DispatcherRunDto {
        id: run.id().as_uuid(),
        kind: dispatch.kind.into(),
        subject: dispatch.subject_key.clone(),
        profile: dispatch.profile.name.clone(),
        model: dispatch.profile.model.clone(),
        effort: dispatch.profile.effort.clone(),
        started_at: run.started_at().map(Timestamp::as_millis),
    })
}

fn worker_line(active: ActiveRun) -> Option<WorkerDto> {
    Some(WorkerDto {
        run: run_line(&active.run)?,
        account: active.account,
        title: active.title,
        unlocks: count(active.unlocks),
    })
}

fn merge_line(merge: QueuedMerge) -> QueuedMergeDto {
    QueuedMergeDto {
        id: merge.id.as_uuid(),
        ticket: merge.ticket,
        phase: merge.phase.into(),
        branch: merge.branch,
        target: merge.target,
        note: merge.note,
        queued_at: merge.since.as_millis(),
    }
}

fn pause_line(pause: PausedAccount) -> AccountPauseDto {
    AccountPauseDto {
        account_id: pause.account.as_uuid(),
        account: pause.slug,
        paused_until: pause.until.as_millis(),
        reason: pause.reason.into(),
    }
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl DispatcherStatusDto {
    /// The state as the wire spells it.
    #[must_use]
    pub const fn state_word(&self) -> &'static str {
        self.state.word()
    }
}

impl From<DispatcherStatus> for DispatcherStatusDto {
    fn from(status: DispatcherStatus) -> Self {
        Self {
            enabled: status.enabled,
            state: status.phase.into(),
            message: status.message,
            paused_until: status.paused_until.map(Timestamp::as_millis),
            wip: status.wip,
            active: count(status.active),
            planning: count(status.planning),
            runs: status.runs.iter().filter_map(run_line).collect(),
            tickets: status
                .tickets
                .into_iter()
                .map(|row| TicketReadinessDto {
                    key: row.key,
                    title: row.title,
                    reason: row.reason,
                    waits_on: row.waits_on,
                    ready: row.ready,
                    note: row.note,
                })
                .collect(),
            last_pass_at: status.last_pass_at.map(Timestamp::as_millis),
            last_errors: status.last_errors,
            next_pass_at: status.next_pass_at.map(Timestamp::as_millis),
            agent_prefix: status.agent_prefix,
            board_id: status.board.as_ref().map(Id::as_uuid),
            version: status.version.value(),
        }
    }
}

impl From<DispatcherOverview> for DispatcherOverviewDto {
    fn from(overview: DispatcherOverview) -> Self {
        let research = overview.research;
        Self {
            status: overview.status.into(),
            workers: overview.runs.into_iter().filter_map(worker_line).collect(),
            steps: overview
                .steps
                .into_iter()
                .map(|step| PlanStepDto {
                    number: step.number,
                    next: step.next,
                    keys: step.keys,
                })
                .collect(),
            merges: overview.merges.into_iter().map(merge_line).collect(),
            account_pauses: overview
                .account_pauses
                .into_iter()
                .map(pause_line)
                .collect(),
            board_dispatches: overview.board_dispatches,
            research: ResearchStatusDto {
                active: count(research.active),
                wip: research.wip,
                auto: research.auto,
                max_per_day: research.max_per_day,
                today: research.automation.today,
                retry_until: research.automation.retry_at.map(Timestamp::as_millis),
            },
            checks: overview
                .checks
                .into_iter()
                .map(|found| CheckingDto {
                    ticket: found.key,
                    run_id: found.checking.run.as_uuid(),
                    started_at: found.checking.started_at.as_millis(),
                    steps: count(found.checking.steps),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatusQuery {
    /// Shows the readiness of the tickets of this board only.
    board_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDispatcher {
    /// Start new tickets, or not, whatever the configuration says.
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PauseDispatcher {
    /// Pause for this many minutes, 1 to 1440.
    pub minutes: Option<u32>,
    /// Pause until this moment in Unix milliseconds; it must lie in the future.
    pub until: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/dispatcher",
    tag = "dispatcher",
    params(StatusQuery),
    responses(
        (status = 200, body = DispatcherStatusDto),
        (status = 401, body = Problem),
        (status = 404, description = "Unknown board", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn get_dispatcher(
    State(state): State<ApiState>,
    ApiQuery(query): ApiQuery<StatusQuery>,
) -> Result<Json<DispatcherStatusDto>, ApiError> {
    let board = query.board_id.map(Id::from_uuid);
    Ok(Json(state.dispatcher.status(board).await?.into()))
}

/// The status with what the overview dialog shows beside it.
#[utoipa::path(
    get,
    path = "/dispatcher/overview",
    tag = "dispatcher",
    params(StatusQuery),
    responses(
        (status = 200, body = DispatcherOverviewDto),
        (status = 401, body = Problem),
        (status = 404, description = "Unknown board", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn get_dispatcher_overview(
    State(state): State<ApiState>,
    ApiQuery(query): ApiQuery<StatusQuery>,
) -> Result<Json<DispatcherOverviewDto>, ApiError> {
    let board = query.board_id.map(Id::from_uuid);
    Ok(Json(state.dispatcher.overview(board).await?.into()))
}

#[utoipa::path(
    patch,
    path = "/dispatcher",
    tag = "dispatcher",
    request_body = UpdateDispatcher,
    responses((status = 200, body = DispatcherStatusDto), (status = 401, body = Problem), (status = 422, body = Problem))
)]
pub(crate) async fn update_dispatcher(
    State(state): State<ApiState>,
    ApiJson(input): ApiJson<UpdateDispatcher>,
) -> Result<Json<DispatcherStatusDto>, ApiError> {
    Ok(Json(
        state.dispatcher.set_enabled(input.enabled).await?.into(),
    ))
}

#[utoipa::path(
    post,
    path = "/dispatcher/pause",
    tag = "dispatcher",
    request_body = PauseDispatcher,
    responses((status = 200, body = DispatcherStatusDto), (status = 401, body = Problem), (status = 422, body = Problem))
)]
pub(crate) async fn pause_dispatcher(
    State(state): State<ApiState>,
    ApiJson(input): ApiJson<PauseDispatcher>,
) -> Result<Json<DispatcherStatusDto>, ApiError> {
    let how = match (input.minutes, input.until) {
        (Some(minutes), None) => PauseFor::Minutes(minutes),
        (None, Some(until)) => PauseFor::Until(Timestamp::from_millis(until)),
        _ => {
            return Err(AppError::invalid(
                "dispatcher-pause-invalid",
                "give either minutes or until",
            )
            .into());
        }
    };
    Ok(Json(state.dispatcher.pause(how).await?.into()))
}

#[utoipa::path(
    post,
    path = "/dispatcher/resume",
    tag = "dispatcher",
    responses((status = 200, body = DispatcherStatusDto), (status = 401, body = Problem))
)]
pub(crate) async fn resume_dispatcher(
    State(state): State<ApiState>,
) -> Result<Json<DispatcherStatusDto>, ApiError> {
    Ok(Json(state.dispatcher.resume().await?.into()))
}

#[utoipa::path(
    post,
    path = "/dispatcher/passes",
    tag = "dispatcher",
    responses(
        (status = 200, description = "What the pass did", body = PassReportDto),
        (status = 401, body = Problem),
    )
)]
pub(crate) async fn run_pass(
    State(state): State<ApiState>,
) -> Result<Json<PassReportDto>, ApiError> {
    Ok(Json(state.dispatcher.run_pass().await.into()))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::json;

    use super::DispatcherPhaseDto;
    use crate::tests::{TestApi, bearer, local, send, test_api};

    #[test]
    fn every_phase_word_is_its_wire_name() {
        for phase in [
            DispatcherPhaseDto::Off,
            DispatcherPhaseDto::Idle,
            DispatcherPhaseDto::Running,
            DispatcherPhaseDto::Paused,
            DispatcherPhaseDto::Budget,
            DispatcherPhaseDto::OutsideWindow,
        ] {
            assert_eq!(serde_json::to_value(phase).unwrap(), json!(phase.word()));
        }
    }

    async fn call(
        api: &TestApi,
        request: axum::http::request::Builder,
        body: Option<serde_json::Value>,
    ) -> (u16, serde_json::Value) {
        let request = bearer(request, &api.token);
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

    #[tokio::test]
    async fn a_fresh_dispatcher_is_off_and_idle() {
        let api = test_api().await;
        let (status, body) = call(&api, local(Request::get("/api/v1/dispatcher")), None).await;
        assert_eq!(status, 200);
        assert_eq!(body["enabled"], false);
        assert_eq!(body["state"], "off");
        assert_eq!(body["wip"], 1);
        assert_eq!(body["tickets"], json!([]));
        assert_eq!(body["lastPassAt"], json!(null));
    }

    #[tokio::test]
    async fn the_switch_and_the_pause_change_the_state_and_are_validated() {
        let api = test_api().await;
        let patch = || local(Request::patch("/api/v1/dispatcher"));
        let (status, body) = call(&api, patch(), Some(json!({ "enabled": true }))).await;
        assert_eq!((status, &body["state"]), (200, &json!("idle")));
        let (_, body) = call(
            &api,
            local(Request::post("/api/v1/dispatcher/pause")),
            Some(json!({ "minutes": 15 })),
        )
        .await;
        assert_eq!(body["state"], "paused");
        assert!(body["pausedUntil"].as_i64().unwrap() > 0);
        let (_, body) = call(
            &api,
            local(Request::post("/api/v1/dispatcher/resume")),
            None,
        )
        .await;
        assert_eq!(body["state"], "idle");
        for bad in [
            json!({ "minutes": 0 }),
            json!({ "minutes": 1441 }),
            json!({ "minutes": 5, "until": 1 }),
            json!({}),
            json!({ "until": 1 }),
        ] {
            let (status, body) = call(
                &api,
                local(Request::post("/api/v1/dispatcher/pause")),
                Some(bad),
            )
            .await;
            assert_eq!(status, 422);
            assert_eq!(body["code"], "dispatcher-pause-invalid");
        }
    }

    #[tokio::test]
    async fn a_pass_runs_on_request() {
        let api = test_api().await;
        let (status, body) = call(
            &api,
            local(Request::post("/api/v1/dispatcher/passes")),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body["at"].as_i64().is_some());
        assert_eq!(body["started"], json!([]));
    }
}
