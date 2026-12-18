use std::path::PathBuf;

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use nullradix_app::auth::{Principal, decision_needs_person};
use nullradix_app::dispatch::control::WorkStart;
use nullradix_app::dispatch::runs::{
    MAX_TRANSCRIPT_LINES, RunDetail, StartDispatchRun, TranscriptEntry,
};
use nullradix_app::runs::RunArtifact;
use nullradix_domain::{
    Abort, AbortCategory, CheckReport, CheckResult, CheckStatus, DeniedTool, DispatchOutcome,
    DispatchRun, Id, ModelUsage, RunKind, RunProfile, RunResult, RunTrigger, RunUsage,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, require_person, require_token};
use crate::dispatcher_config::AgentKindDto;
use crate::run_log::json_page;
use crate::runs::{RunDto, RunPath};
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

const DEFAULT_TRANSCRIPT: u32 = 500;

/// What a run does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RunKindDto {
    Work,
    Merge,
    Research,
    Plan,
    Orchestrate,
    Review,
    Manage,
}

impl RunKindDto {
    /// The kind as the wire spells it.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Merge => "merge",
            Self::Research => "research",
            Self::Plan => "plan",
            Self::Orchestrate => "orchestrate",
            Self::Review => "review",
            Self::Manage => "manage",
        }
    }
}

impl From<RunKind> for RunKindDto {
    fn from(kind: RunKind) -> Self {
        match kind {
            RunKind::Work => Self::Work,
            RunKind::Merge => Self::Merge,
            RunKind::Research => Self::Research,
            RunKind::Plan => Self::Plan,
            RunKind::Orchestrate => Self::Orchestrate,
            RunKind::Review => Self::Review,
            RunKind::Manage => Self::Manage,
        }
    }
}

impl From<RunKindDto> for RunKind {
    fn from(kind: RunKindDto) -> Self {
        match kind {
            RunKindDto::Work => Self::Work,
            RunKindDto::Merge => Self::Merge,
            RunKindDto::Research => Self::Research,
            RunKindDto::Plan => Self::Plan,
            RunKindDto::Orchestrate => Self::Orchestrate,
            RunKindDto::Review => Self::Review,
            RunKindDto::Manage => Self::Manage,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RunTriggerDto {
    Dispatcher,
    Manual,
}

impl From<RunTrigger> for RunTriggerDto {
    fn from(trigger: RunTrigger) -> Self {
        match trigger {
            RunTrigger::Dispatcher => Self::Dispatcher,
            RunTrigger::Manual => Self::Manual,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AbortCategoryDto {
    Timeout,
    MaxTurns,
    Context,
    ExitCode,
    ClaudeError,
    UsageLimit,
    StartFailed,
    Vanished,
}

impl From<AbortCategory> for AbortCategoryDto {
    fn from(category: AbortCategory) -> Self {
        match category {
            AbortCategory::Timeout => Self::Timeout,
            AbortCategory::MaxTurns => Self::MaxTurns,
            AbortCategory::Context => Self::Context,
            AbortCategory::ExitCode => Self::ExitCode,
            AbortCategory::ClaudeError => Self::ClaudeError,
            AbortCategory::UsageLimit => Self::UsageLimit,
            AbortCategory::StartFailed => Self::StartFailed,
            AbortCategory::Vanished => Self::Vanished,
        }
    }
}

/// How the dispatcher settled a finished run; none while it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DispatchOutcomeDto {
    Done,
    Review,
    Human,
    Abort,
    AbortFinal,
    Blocked,
    Question,
    PauseLimit,
    PauseClaudeMissing,
    SetupFailed,
    Taken,
    Gone,
    Other,
    MergeSession,
    Research,
    Planned,
    StartFailed,
}

impl From<DispatchOutcome> for DispatchOutcomeDto {
    fn from(outcome: DispatchOutcome) -> Self {
        match outcome {
            DispatchOutcome::Done => Self::Done,
            DispatchOutcome::Review => Self::Review,
            DispatchOutcome::Human => Self::Human,
            DispatchOutcome::Abort => Self::Abort,
            DispatchOutcome::AbortFinal => Self::AbortFinal,
            DispatchOutcome::Blocked => Self::Blocked,
            DispatchOutcome::Question => Self::Question,
            DispatchOutcome::PauseLimit => Self::PauseLimit,
            DispatchOutcome::PauseClaudeMissing => Self::PauseClaudeMissing,
            DispatchOutcome::SetupFailed => Self::SetupFailed,
            DispatchOutcome::Taken => Self::Taken,
            DispatchOutcome::Gone => Self::Gone,
            DispatchOutcome::Other => Self::Other,
            DispatchOutcome::MergeSession => Self::MergeSession,
            DispatchOutcome::Research => Self::Research,
            DispatchOutcome::Planned => Self::Planned,
            DispatchOutcome::StartFailed => Self::StartFailed,
        }
    }
}

/// The profile a run started with, as it was then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunProfileDto {
    /// Gone when the profile was deleted since.
    pub id: Option<Uuid>,
    pub name: String,
    /// The agent kind the run was started with, not the worker name in `agent` of the run.
    pub agent: AgentKindDto,
    /// Name of the profile this run replaced because every account of its agent was out.
    pub fallback_from: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub max_turns: u32,
    pub timeout_minutes: u32,
}

impl From<RunProfile> for RunProfileDto {
    fn from(profile: RunProfile) -> Self {
        Self {
            id: profile.id,
            name: profile.name,
            agent: profile.agent.into(),
            fallback_from: profile.fallback_from,
            model: profile.model,
            effort: profile.effort,
            max_turns: profile.max_turns,
            timeout_minutes: profile.timeout_minutes,
        }
    }
}

/// Purpose and settings of a Claude run of the dispatcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DispatchDto {
    pub kind: RunKindDto,
    pub trigger: RunTriggerDto,
    /// Key of the ticket, or of the question for research; kept when it is deleted.
    pub subject_key: Option<String>,
    pub profile: RunProfileDto,
    pub account_id: Option<Uuid>,
    /// Hash of the dispatcher configuration the run started with.
    pub config_hash: String,
}

impl From<&DispatchRun> for DispatchDto {
    fn from(dispatch: &DispatchRun) -> Self {
        Self {
            kind: dispatch.kind.into(),
            trigger: dispatch.trigger.into(),
            subject_key: dispatch.subject_key.clone(),
            profile: dispatch.profile.clone().into(),
            account_id: dispatch.account,
            config_hash: dispatch.config_hash.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsageDto {
    pub model: String,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub cost_usd: Option<f64>,
}

impl From<&ModelUsage> for ModelUsageDto {
    fn from(model: &ModelUsage) -> Self {
        Self {
            model: model.model.clone(),
            input_tokens: model.input_tokens,
            output_tokens: model.output_tokens,
            cache_read_tokens: model.cache_read_tokens,
            cache_write_tokens: model.cache_write_tokens,
            cost_usd: model.cost_usd,
        }
    }
}

/// Cost and tokens Claude reported for a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunUsageDto {
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub num_turns: Option<i64>,
    /// The costliest model.
    pub model: Option<String>,
    pub models: Vec<ModelUsageDto>,
}

impl From<&RunUsage> for RunUsageDto {
    fn from(usage: &RunUsage) -> Self {
        Self {
            cost_usd: usage.cost_usd,
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_write_tokens,
            num_turns: usage.num_turns,
            model: usage.model.clone(),
            models: usage.models.iter().map(ModelUsageDto::from).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AbortDto {
    pub category: AbortCategoryDto,
    pub reason: String,
}

impl From<&Abort> for AbortDto {
    fn from(abort: &Abort) -> Self {
        Self {
            category: abort.category.into(),
            reason: abort.reason.clone(),
        }
    }
}

/// What the dispatcher read from the output of a finished run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunResultDto {
    pub claude_session_id: Option<String>,
    /// Tool calls Claude Code refused; empty without a result to count them in.
    pub denied_count: Option<u32>,
    pub abort: Option<AbortDto>,
    pub usage: Option<RunUsageDto>,
    pub outcome: Option<DispatchOutcomeDto>,
}

impl From<&RunResult> for RunResultDto {
    fn from(result: &RunResult) -> Self {
        Self {
            claude_session_id: result.session_id.clone(),
            denied_count: result.denied_count,
            abort: result.abort.as_ref().map(AbortDto::from),
            usage: result.usage.as_ref().map(RunUsageDto::from),
            outcome: result.outcome.map(DispatchOutcomeDto::from),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DeniedToolDto {
    pub tool: String,
    pub count: u32,
}

impl From<DeniedTool> for DeniedToolDto {
    fn from(tool: DeniedTool) -> Self {
        Self {
            tool: tool.tool,
            count: tool.count,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotDto {
    pub id: Uuid,
    pub media_type: String,
    pub bytes: u64,
    /// The tool call taking it.
    pub tool_use_id: Option<String>,
    pub created_at: i64,
}

impl From<RunArtifact> for ScreenshotDto {
    fn from(artifact: RunArtifact) -> Self {
        Self {
            id: artifact.id,
            media_type: artifact.screenshot.media_type,
            bytes: artifact.screenshot.bytes,
            tool_use_id: artifact.screenshot.tool_use_id,
            created_at: artifact.created_at.as_millis(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ScreenshotList {
    pub items: Vec<ScreenshotDto>,
}

/// A run with its prompt, call and rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunDetailDto {
    #[serde(flatten)]
    pub run: RunDto,
    /// Working folder of a Claude run.
    pub cwd: Option<String>,
    /// Arguments after the program, as the run was started.
    pub args: Vec<String>,
    pub prompt: Option<String>,
    pub denied_tools: Vec<DeniedToolDto>,
    pub screenshots: Vec<ScreenshotDto>,
    /// The project checks run after a work run; none while none finished or none were set.
    pub checks: Option<CheckReportDto>,
}

/// How one project check ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CheckStatusDto {
    Passed,
    /// Ended with another exit code, or could not start.
    Failed,
    TimedOut,
    /// Not run because a required check before it failed.
    Skipped,
}

impl From<CheckStatus> for CheckStatusDto {
    fn from(status: CheckStatus) -> Self {
        match status {
            CheckStatus::Passed => Self::Passed,
            CheckStatus::Failed => Self::Failed,
            CheckStatus::TimedOut => Self::TimedOut,
            CheckStatus::Skipped => Self::Skipped,
        }
    }
}

/// One project check as it ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CheckResultDto {
    pub cwd: String,
    pub run: String,
    pub required: bool,
    pub status: CheckStatusDto,
    /// Exit code; none when it timed out, was skipped or never started.
    pub code: Option<i32>,
    /// The end of what it printed.
    pub output: String,
    pub duration_ms: i64,
}

impl From<CheckResult> for CheckResultDto {
    fn from(result: CheckResult) -> Self {
        Self {
            cwd: result.cwd,
            run: result.run,
            required: result.required,
            status: result.status.into(),
            code: result.code,
            output: result.output,
            duration_ms: result.duration_ms,
        }
    }
}

/// The project checks of one work run, in the configured order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CheckReportDto {
    pub results: Vec<CheckResultDto>,
    /// A required check failed; the ticket goes back to the agent.
    pub required_failed: bool,
}

impl From<CheckReport> for CheckReportDto {
    fn from(report: CheckReport) -> Self {
        Self {
            required_failed: report.required_failure().is_some(),
            results: report.results.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<RunDetail> for RunDetailDto {
    fn from(detail: RunDetail) -> Self {
        let dispatch = detail.run.dispatch().cloned();
        Self {
            cwd: dispatch.as_ref().map(|dispatch| dispatch.cwd.clone()),
            args: dispatch
                .as_ref()
                .map_or_else(Vec::new, |dispatch| dispatch.args.clone()),
            prompt: dispatch.map(|dispatch| dispatch.prompt),
            denied_tools: detail.denied.into_iter().map(DeniedToolDto::from).collect(),
            screenshots: detail
                .artifacts
                .into_iter()
                .map(ScreenshotDto::from)
                .collect(),
            checks: detail.checks.map(CheckReportDto::from),
            run: RunDto::from(detail.run),
        }
    }
}

/// What a log line is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LineKindDto {
    Start,
    Say,
    Read,
    Edit,
    Search,
    Test,
    Run,
    Todo,
    Tool,
    Ok,
    Fail,
    Done,
    Abort,
    Raw,
}

impl From<nullradix_app::dispatch::transcript::LineKind> for LineKindDto {
    fn from(kind: nullradix_app::dispatch::transcript::LineKind) -> Self {
        use nullradix_app::dispatch::transcript::LineKind;
        match kind {
            LineKind::Start => Self::Start,
            LineKind::Say => Self::Say,
            LineKind::Read => Self::Read,
            LineKind::Edit => Self::Edit,
            LineKind::Search => Self::Search,
            LineKind::Test => Self::Test,
            LineKind::Run => Self::Run,
            LineKind::Todo => Self::Todo,
            LineKind::Tool => Self::Tool,
            LineKind::Ok => Self::Ok,
            LineKind::Fail => Self::Fail,
            LineKind::Done => Self::Done,
            LineKind::Abort => Self::Abort,
            LineKind::Raw => Self::Raw,
        }
    }
}

/// One readable line of the run log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptLineDto {
    /// The output line it came from.
    pub seq: i64,
    pub kind: LineKindDto,
    pub text: String,
    /// Id of the tool call, on a call and on its result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// The exact call or the whole message when the text is cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl From<TranscriptEntry> for TranscriptLineDto {
    fn from(entry: TranscriptEntry) -> Self {
        Self {
            seq: entry.seq,
            kind: entry.line.kind.into(),
            text: entry.line.text,
            reference: entry.line.reference,
            detail: entry.line.detail,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptDto {
    pub lines: Vec<TranscriptLineDto>,
    /// The last output line read; ask for lines after it.
    pub last_seq: i64,
    /// The run ended and no output is left.
    pub finished: bool,
    /// The read stopped at its limit; ask again at once.
    pub more: bool,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct TranscriptQuery {
    /// Read output lines after this sequence number.
    #[serde(default)]
    after: i64,
    /// At most this many output lines, up to 50000; a read also ends after a few megabytes.
    limit: Option<u32>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct ScreenshotPath {
    /// Run id.
    id: Uuid,
    /// Screenshot id.
    screenshot: Uuid,
}

#[utoipa::path(
    get,
    path = "/runs/{id}/transcript",
    tag = "runs",
    params(RunPath, TranscriptQuery),
    responses(
        (status = 200, body = TranscriptDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
        (status = 503, body = Problem),
    )
)]
pub(crate) async fn run_transcript(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<RunPath>,
    ApiQuery(query): ApiQuery<TranscriptQuery>,
) -> Result<Response, ApiError> {
    let limit = query
        .limit
        .unwrap_or(DEFAULT_TRANSCRIPT)
        .clamp(1, MAX_TRANSCRIPT_LINES);
    let page = state
        .dispatch_runs
        .transcript(Id::from_uuid(path.id), query.after.max(0), limit)
        .await?;
    json_page(move || TranscriptDto {
        lines: page
            .entries
            .into_iter()
            .map(TranscriptLineDto::from)
            .collect(),
        last_seq: page.last_seq,
        finished: page.finished,
        more: page.more,
    })
    .await
}

#[utoipa::path(
    get,
    path = "/runs/{id}/screenshots",
    tag = "runs",
    params(RunPath),
    responses(
        (status = 200, body = ScreenshotList),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn list_screenshots(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<RunPath>,
) -> Result<Json<ScreenshotList>, ApiError> {
    let detail = state.dispatch_runs.detail(Id::from_uuid(path.id)).await?;
    Ok(Json(ScreenshotList {
        items: detail
            .artifacts
            .into_iter()
            .map(ScreenshotDto::from)
            .collect(),
    }))
}

#[utoipa::path(
    get,
    path = "/runs/{id}/screenshots/{screenshot}",
    tag = "runs",
    params(ScreenshotPath),
    responses(
        (status = 200, description = "The image", content_type = "application/octet-stream", body = Vec<u8>),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
        (status = 503, body = Problem),
    )
)]
pub(crate) async fn screenshot(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<ScreenshotPath>,
) -> Result<Response, ApiError> {
    let (artifact, bytes) = state
        .dispatch_runs
        .screenshot(Id::from_uuid(path.id), path.screenshot)
        .await?;
    Ok(screenshot_response(&artifact.screenshot.media_type, bytes))
}

/// The stored type is the model's word; only image types a browser shows safely pass.
fn served_type(media_type: &str) -> &'static str {
    match media_type {
        "image/png" => "image/png",
        "image/jpeg" => "image/jpeg",
        "image/gif" => "image/gif",
        "image/webp" => "image/webp",
        _ => "application/octet-stream",
    }
}

fn screenshot_response(media_type: &str, bytes: Vec<u8>) -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static(served_type(media_type)),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            // an image must not run script on the app origin
            (
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("sandbox; default-src 'none'"),
            ),
        ],
        bytes,
    )
        .into_response()
}

/// A run to start from the dispatcher configuration; the scheduler uses the same use case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartDispatchRunBody {
    pub kind: RunKindDto,
    /// Ticket key, or question key for research runs.
    pub subject_key: String,
    pub prompt: String,
    /// Absolute working directory on the daemon's machine.
    pub cwd: String,
    /// A profile by name; none takes the one of the kind, else the default.
    pub profile: Option<String>,
}

#[utoipa::path(
    post,
    path = "/dispatcher/runs",
    tag = "dispatcher",
    security(("bearer" = [])),
    request_body = StartDispatchRunBody,
    responses(
        (status = 201, body = RunDto,
            headers(("Location" = String, description = "URL of the new run"))),
        (status = 401, body = Problem),
        (status = 403, description = "Browser sessions cannot start runs", body = Problem),
        (status = 404, description = "The ticket or question does not exist", body = Problem),
        (status = 409, description = "`dispatch-no-account`: no account of the run's agent is free", body = Problem),
        (status = 422, description = "`run-account-invalid`: the account is of another agent than the profile's", body = Problem),
        (status = 503, description = "The runner could not start it, or `codex-rules-unwritable`: the rules file of a Codex work or merge run cannot be written", body = Problem),
    )
)]
pub(crate) async fn start_dispatch_run(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    ApiJson(input): ApiJson<StartDispatchRunBody>,
) -> Result<(StatusCode, HeaderMap, Json<RunDto>), ApiError> {
    require_token(&principal, "start runs")?;
    let kind = input.kind.into();
    let chosen = state
        .dispatcher
        .pick_run_account(input.profile.as_deref(), kind)
        .await?;
    let run = state
        .dispatch_runs
        .start(StartDispatchRun {
            kind,
            trigger: RunTrigger::Manual,
            subject: input.subject_key,
            prompt: input.prompt,
            cwd: PathBuf::from(input.cwd),
            profile: input.profile,
            account: chosen.as_ref().map(|chosen| chosen.account),
            extra_tools: Vec::new(),
            agent: None,
            overrides: nullradix_domain::LabelOverrides::default(),
            resolved: None,
            fallback_from: None,
        })
        .await?;
    if let Some(chosen) = &chosen {
        state.dispatcher.record_run_start(run.id(), chosen).await;
    }
    let run = RunDto::from(run);
    let mut headers = HeaderMap::new();
    if let Ok(location) = HeaderValue::from_str(&format!("{API_PREFIX}/runs/{}", run.id)) {
        headers.insert(header::LOCATION, location);
    }
    Ok((StatusCode::CREATED, headers, Json(run)))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct ResearchRunPath {
    /// Question key such as `ARC-Q0007`; case and padding do not matter.
    question_key: String,
}

#[utoipa::path(
    post,
    path = "/questions/{questionKey}/research-runs",
    tag = "questions",
    params(ResearchRunPath),
    responses(
        (status = 202, description = "The research runs; progress arrives as events", body = RunDto,
            headers(("Location" = String, description = "URL of the run"))),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "`research-running`, `dispatch-paused` (the dispatcher is paused), `budget-reached` (a budget over all runs or of the project is reached), `dispatch-no-account` (no account of the run's agent is free)", body = Problem),
        (status = 422, description = "The question is not open or has no board with a repository", body = Problem),
        (status = 503, description = "The runner could not start it", body = Problem),
    )
)]
pub(crate) async fn start_research_run(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<ResearchRunPath>,
) -> Result<(StatusCode, HeaderMap, Json<RunDto>), ApiError> {
    let run = RunDto::from(state.dispatcher.start_research(&path.question_key).await?);
    let mut headers = HeaderMap::new();
    if let Ok(location) = HeaderValue::from_str(&format!("{API_PREFIX}/runs/{}", run.id)) {
        headers.insert(header::LOCATION, location);
    }
    Ok((StatusCode::ACCEPTED, headers, Json(run)))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct PlanRunPath {
    /// Ticket key such as `ARC-0007`; case and padding do not matter.
    ticket_key: String,
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/plan-runs",
    tag = "tickets",
    params(PlanRunPath),
    responses(
        (status = 202, description = "The plan run; progress arrives as events", body = RunDto,
            headers(("Location" = String, description = "URL of the run"))),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "`plan-running`, `plan-claimed`, `dispatch-paused` (the dispatcher is paused), `budget-reached` (a budget over all runs or of the project is reached), `dispatch-no-account` (no account of the run's agent is free)", body = Problem),
        (status = 422, description = "The ticket cannot be planned now: its status, an open question, another run or no board with a repository", body = Problem),
        (status = 503, description = "The runner could not start it", body = Problem),
    )
)]
pub(crate) async fn start_plan_run(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<PlanRunPath>,
) -> Result<(StatusCode, HeaderMap, Json<RunDto>), ApiError> {
    let run = RunDto::from(state.dispatcher.start_planning(&path.ticket_key).await?);
    let mut headers = HeaderMap::new();
    if let Ok(location) = HeaderValue::from_str(&format!("{API_PREFIX}/runs/{}", run.id)) {
        headers.insert(header::LOCATION, location);
    }
    Ok((StatusCode::ACCEPTED, headers, Json(run)))
}

/// How the work of a ticket began; a setup that runs first leaves no run yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkStartDto {
    /// The work run; none while the setup of the worktree runs.
    pub(crate) run: Option<RunDto>,
    /// The setup commands run first, and the run starts when they succeed.
    pub(crate) setting_up: bool,
}

impl From<WorkStart> for WorkStartDto {
    fn from(start: WorkStart) -> Self {
        match start {
            WorkStart::Started(run) => Self {
                run: Some(RunDto::from(*run)),
                setting_up: false,
            },
            WorkStart::SettingUp => Self {
                run: None,
                setting_up: true,
            },
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct WorkRunPath {
    /// Ticket key such as `ARC-0007`; case and padding do not matter.
    ticket_key: String,
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/work-runs",
    tag = "tickets",
    params(WorkRunPath),
    responses(
        (status = 202, description = "The work run, or none while the worktree setup runs; progress arrives as events", body = WorkStartDto,
            headers(("Location" = String, description = "URL of the run; sent only when the run exists"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: tokens and agents may not start work by hand", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "`dispatch-paused` (the dispatcher is paused), `budget-reached` (a budget over all runs or of the project is reached), `dispatch-no-account` (no account of the run's agent is free), `work-folder-busy` or `work-start-conflict`", body = Problem),
        (status = 422, description = "`work-not-ready`: the ticket is not planned or lacks a plan, handbook or acceptance, or its board has no repository", body = Problem),
        (status = 503, description = "`work-start-failed`: the runner could not start it or the daemon shuts down", body = Problem),
    )
)]
pub(crate) async fn start_work_run(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<WorkRunPath>,
) -> Result<(StatusCode, HeaderMap, Json<WorkStartDto>), ApiError> {
    require_person(&principal, context, || {
        decision_needs_person("starting the work of a ticket")
    })?;
    let start = WorkStartDto::from(state.dispatcher.start_work(&path.ticket_key).await?);
    let mut headers = HeaderMap::new();
    if let Some(run) = &start.run
        && let Ok(location) = HeaderValue::from_str(&format!("{API_PREFIX}/runs/{}", run.id))
    {
        headers.insert(header::LOCATION, location);
    }
    Ok((StatusCode::ACCEPTED, headers, Json(start)))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};

    use super::{RunKindDto, screenshot_response};
    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, local, open_session, send, test_api,
    };

    #[test]
    fn every_kind_word_is_its_wire_name() {
        for kind in [
            RunKindDto::Work,
            RunKindDto::Merge,
            RunKindDto::Research,
            RunKindDto::Plan,
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(kind.word()));
        }
    }

    async fn get(api: &TestApi, path: &str) -> (u16, Value) {
        let request = bearer(Request::get(path), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, body) = send(&api.router, request).await;
        (status.as_u16(), body)
    }

    async fn start(api: &TestApi, body: &Value) -> (u16, Value) {
        let request = bearer(Request::post("/api/v1/dispatcher/runs"), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, body) = send(&api.router, request).await;
        (status.as_u16(), body)
    }

    async fn add_ticket(api: &TestApi) {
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
        let request = bearer(Request::post(path), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "title": "Fix it" }).to_string()))
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 201);
    }

    #[tokio::test]
    async fn run_lists_are_narrowed_by_key_and_refuse_bad_filters() {
        let api = test_api().await;
        let (status, list) = get(&api, "/api/v1/runs?ticketKey=arc-1&kind=work").await;
        assert_eq!((status, list["items"].clone()), (200, json!([])));
        let (status, list) = get(&api, "/api/v1/runs?questionKey=ARC-Q0001").await;
        assert_eq!((status, list["items"].clone()), (200, json!([])));
        for (query, code) in [
            ("ticketKey=..%2Fx", "ticket-id-invalid"),
            ("ticketKey=", "ticket-id-invalid"),
            ("ticketKey=ARC-Q0001", "ticket-id-invalid"),
            ("questionKey=ARC-0001", "question-id-invalid"),
            (
                "ticketKey=ARC-0001&questionKey=ARC-Q0001",
                "run-filter-invalid",
            ),
        ] {
            let (status, problem) = get(&api, &format!("/api/v1/runs?{query}")).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (422, Some(code)),
                "{query}"
            );
        }
        let (status, _) = get(&api, "/api/v1/runs?kind=nonsense").await;
        assert_eq!(status, 422);
    }

    #[test]
    fn screenshots_are_served_with_an_allowed_type_and_no_sniffing() {
        for (stored, served) in [
            ("image/png", "image/png"),
            ("image/webp", "image/webp"),
            ("text/html", "application/octet-stream"),
            ("image/svg+xml", "application/octet-stream"),
            ("image/png\r\nX-Evil: 1", "application/octet-stream"),
        ] {
            let response = screenshot_response(stored, vec![1]);
            let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok());
            assert_eq!(header("content-type"), Some(served), "{stored:?}");
            assert_eq!(header("x-content-type-options"), Some("nosniff"));
            assert_eq!(
                header("content-security-policy"),
                Some("sandbox; default-src 'none'")
            );
        }
    }

    #[tokio::test]
    async fn unknown_runs_have_no_transcript_or_screenshots() {
        let api = test_api().await;
        let id = uuid::Uuid::now_v7();
        for path in [
            format!("/api/v1/runs/{id}/transcript"),
            format!("/api/v1/runs/{id}/screenshots"),
            format!("/api/v1/runs/{id}/screenshots/{}", uuid::Uuid::now_v7()),
        ] {
            let (status, problem) = get(&api, &path).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (404, Some("run-not-found")),
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn only_token_holders_start_dispatch_runs_and_the_subject_must_exist() {
        let api = test_api().await;
        let cwd = std::env::temp_dir();
        let body = json!({
            "kind": "work", "subjectKey": "ARC-0001", "prompt": "Go.", "cwd": cwd
        });
        let cookie = open_session(&api).await;
        let request = local(Request::post("/api/v1/dispatcher/runs"))
            .header("cookie", &cookie)
            .header("origin", "http://127.0.0.1:4711")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, problem) = send(&api.router, request).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (403, Some("token-required"))
        );

        let (status, problem) = start(&api, &body).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("ticket-not-found"))
        );
        let (status, problem) = start(
            &api,
            &json!({ "kind": "work", "subjectKey": "x", "prompt": "Go.", "cwd": cwd }),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("ticket-id-invalid"))
        );
        let (status, problem) = start(
            &api,
            &json!({ "kind": "work", "subjectKey": "ARC-0001", "prompt": " ", "cwd": cwd }),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("run-prompt-invalid"))
        );
    }

    #[tokio::test]
    async fn a_run_the_runner_cannot_start_is_recorded_with_its_settings_and_abort() {
        let api = test_api().await;
        add_ticket(&api).await;
        let cwd = std::env::temp_dir();
        let body = json!({
            "kind": "work", "subjectKey": "arc-1", "prompt": "Go.", "cwd": cwd, "profile": "small"
        });
        // the test runner has no supervisor to start
        let (status, problem) = start(&api, &body).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (503, Some("runner-failed"))
        );
        let (status, list) = get(&api, "/api/v1/runs?ticketKey=ARC-0001").await;
        assert_eq!(status, 200);
        let run = &list["items"][0];
        assert_eq!(run["status"], "failed");
        assert_eq!(run["label"], "work ARC-0001");
        assert_eq!(run["dispatch"]["kind"], "work");
        assert_eq!(run["dispatch"]["trigger"], "manual");
        assert_eq!(run["dispatch"]["subjectKey"], "ARC-0001");
        assert_eq!(run["dispatch"]["profile"]["name"], "small");
        assert_eq!(run["dispatch"]["profile"]["maxTurns"], 40);
        assert_eq!(run["result"]["abort"]["category"], "start-failed");

        let id = run["id"].as_str().unwrap();
        let (status, detail) = get(&api, &format!("/api/v1/runs/{id}")).await;
        assert_eq!(status, 200);
        assert_eq!(detail["status"], "failed");
        assert_eq!(detail["prompt"], "Go.");
        assert_eq!(detail["args"][0], "-p");
        assert_eq!(detail["deniedTools"], json!([]));
        assert_eq!(detail["screenshots"], json!([]));
        let (status, page) = get(&api, &format!("/api/v1/runs/{id}/transcript")).await;
        assert_eq!(status, 200);
        assert_eq!(
            (
                page["lines"].clone(),
                page["finished"].clone(),
                page["more"].clone()
            ),
            (json!([]), json!(true), json!(false))
        );
    }

    #[tokio::test]
    async fn a_codex_profile_records_a_codex_run_with_its_own_call() {
        let api = test_api().await;
        add_ticket(&api).await;
        let (_, view) = get(&api, "/api/v1/dispatcher/config").await;
        let mut config = view["config"].clone();
        config["profiles"][0]["agent"] = json!("codex");
        config["profiles"][0]["model"] = Value::Null;
        config["profiles"][0]["effort"] = Value::Null;
        let request = bearer(Request::put("/api/v1/dispatcher/config"), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "version": view["version"], "config": config }).to_string(),
            ))
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 200);
        let cwd = std::env::temp_dir();
        let body = json!({
            "kind": "work", "subjectKey": "arc-1", "prompt": "Go.", "cwd": cwd, "profile": "small"
        });
        // a Codex run needs the home of a Codex account; none is free yet
        let (status, problem) = start(&api, &body).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (409, Some("dispatch-no-account"))
        );
        let (_, empty) = get(&api, "/api/v1/runs?ticketKey=ARC-0001").await;
        assert_eq!(empty["items"], json!([]));
        api.accounts
            .create_of_kind("Codex", None, nullradix_domain::AccountKind::Codex, None)
            .await
            .unwrap();
        // the test runner has no supervisor to start
        let (status, problem) = start(&api, &body).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (503, Some("runner-failed"))
        );
        let (_, list) = get(&api, "/api/v1/runs?ticketKey=ARC-0001").await;
        assert_eq!(list["items"][0]["dispatch"]["profile"]["agent"], "codex");
        let id = list["items"][0]["id"].as_str().unwrap();
        let (_, detail) = get(&api, &format!("/api/v1/runs/{id}")).await;
        assert_eq!(detail["args"][1], "exec");
        // the prompt kept is the input the Codex run got, its forbidden commands included
        let prompt = detail["prompt"].as_str().unwrap();
        assert!(prompt.contains("Go."), "{prompt}");
        assert!(prompt.contains("Never run these commands"), "{prompt}");
    }

    #[tokio::test]
    async fn a_token_cannot_start_a_work_run() {
        let api = test_api().await;
        add_ticket(&api).await;
        let request = bearer(Request::post("/api/v1/tickets/ARC-1/work-runs"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, problem) = send(&api.router, request).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (403, Some("decision-needs-person"))
        );
        let (status, list) = get(&api, "/api/v1/runs?ticketKey=ARC-1").await;
        assert_eq!((status, list["items"].clone()), (200, json!([])));
    }

    #[tokio::test]
    async fn a_run_or_session_of_an_agent_cannot_start_a_work_run() {
        let api = test_api().await;
        add_ticket(&api).await;
        let cookie = open_session(&api).await;
        for mark in [in_run, in_session] {
            let request = mark(as_person(
                Request::post("/api/v1/tickets/ARC-1/work-runs"),
                &cookie,
            ))
            .body(Body::empty())
            .unwrap();
            let (status, _, problem) = send(&api.router, request).await;
            assert_eq!(
                (status.as_u16(), problem["code"].as_str()),
                (403, Some("decision-needs-person"))
            );
        }
    }

    #[tokio::test]
    async fn a_session_reaches_the_dispatcher_and_gets_its_refusals() {
        let api = test_api().await;
        add_ticket(&api).await;
        let cookie = open_session(&api).await;
        // the first ticket is no planned one, and no ticket is ARC-99
        for (key, status, code) in [
            ("ARC-1", 422, "work-not-ready"),
            ("ARC-99", 404, "ticket-not-found"),
        ] {
            let request = as_person(
                Request::post(format!("/api/v1/tickets/{key}/work-runs")),
                &cookie,
            )
            .body(Body::empty())
            .unwrap();
            let (got, _, problem) = send(&api.router, request).await;
            assert_eq!(
                (got.as_u16(), problem["code"].as_str()),
                (status, Some(code)),
                "{key}"
            );
        }
    }
}
