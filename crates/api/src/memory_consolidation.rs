//! The daily consolidation of memory: its switch, its last report and the review date.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::HeaderMap;
use nullradix_app::AppError;
use nullradix_app::memory::{
    ConsolidationReport, ConsolidationState, ConsolidationStatus, UpkeepEntry, UpkeepList,
};
use nullradix_domain::Timestamp;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::AgentContext;
use crate::memory::{MemoryDto, MemoryKindDto, MemoryPath, actor};
use crate::{ApiError, ApiJson, ApiPath, ApiState, Problem};

/// What one consolidation found and did; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConsolidationReport {
    pub ran_at: i64,
    /// The local day of the daemon, `YYYY-MM-DD`.
    pub day: String,
    /// A person started the run; otherwise the schedule did.
    pub manual: bool,
    /// Active entries whose review date had passed.
    pub stale: u64,
    /// Active entries older than 90 days that no agent ever used.
    pub unused: u64,
    /// Groups of near-duplicates; none when the scan failed.
    pub duplicate_groups: Option<u64>,
    /// A limit cut the duplicate scan, so there may be more groups.
    pub duplicates_truncated: bool,
    /// Entries that got a description derived from their text.
    pub descriptions_filled: u64,
}

impl From<ConsolidationReport> for MemoryConsolidationReport {
    fn from(report: ConsolidationReport) -> Self {
        Self {
            ran_at: report.ran_at.as_millis(),
            day: report.day,
            manual: report.manual,
            stale: report.stale,
            unused: report.unused,
            duplicate_groups: report.duplicate_groups,
            duplicates_truncated: report.duplicates_truncated,
            descriptions_filled: report.descriptions_filled,
        }
    }
}

/// An entry that waits for a look.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryUpkeepEntry {
    pub id: Uuid,
    pub title: String,
    pub kind: MemoryKindDto,
    /// Key of the project; none for General.
    pub project_key: Option<String>,
    /// The review date of a stale entry, the creation of an unused one.
    pub at: i64,
    /// Why a stale entry is due: code it links to changed since its review date.
    pub code_changed: bool,
    /// Why a stale entry is due: code it links to is gone from the code map.
    pub code_gone: bool,
}

impl From<UpkeepEntry> for MemoryUpkeepEntry {
    fn from(entry: UpkeepEntry) -> Self {
        Self {
            id: entry.id.as_uuid(),
            title: entry.title,
            kind: entry.kind.into(),
            project_key: entry.project_key,
            at: entry.at.as_millis(),
            code_changed: entry.code_changed,
            code_gone: entry.code_gone,
        }
    }
}

/// How many entries a finding has and the first of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryUpkeepList {
    pub total: u64,
    /// At most 50.
    pub items: Vec<MemoryUpkeepEntry>,
}

impl From<UpkeepList> for MemoryUpkeepList {
    fn from(list: UpkeepList) -> Self {
        Self {
            total: list.total,
            items: list.items.into_iter().map(Into::into).collect(),
        }
    }
}

/// The switch and the last report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConsolidationSettings {
    /// Whether the daily pass runs by itself; "Run now" works either way.
    pub enabled: bool,
    pub last_run: Option<MemoryConsolidationReport>,
    /// Unix milliseconds from which use is counted; unused entries are listed 90 days after it.
    pub tracking_since: Option<i64>,
}

impl From<ConsolidationState> for MemoryConsolidationSettings {
    fn from(state: ConsolidationState) -> Self {
        Self {
            enabled: state.enabled,
            last_run: state.last.map(Into::into),
            tracking_since: state.tracking_since.map(Timestamp::as_millis),
        }
    }
}

/// The settings with what waits for a person right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConsolidation {
    #[serde(flatten)]
    pub settings: MemoryConsolidationSettings,
    /// Entries whose review date has passed; they stay out of the compact index until reviewed.
    pub stale: MemoryUpkeepList,
    /// Entries older than 90 days that no agent ever used; nothing changes on its own.
    pub unused: MemoryUpkeepList,
}

impl From<ConsolidationStatus> for MemoryConsolidation {
    fn from(status: ConsolidationStatus) -> Self {
        Self {
            settings: status.state.into(),
            stale: status.stale.into(),
            unused: status.unused.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SwitchMemoryConsolidation {
    pub enabled: bool,
}

/// The new review date of an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewMemory {
    /// Unix milliseconds, in the future and at most 10 years ahead; none clears the date.
    pub review_at: Option<i64>,
    /// Version the change is based on.
    pub version: i64,
}

#[utoipa::path(
    get,
    path = "/memory/consolidation",
    tag = "memory",
    responses(
        (status = 200, description = "The switch, the last report and what waits for a look; only the person reads it", body = MemoryConsolidation),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
    )
)]
pub(crate) async fn get_memory_consolidation(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryConsolidation>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    Ok(Json(state.memory.consolidation(&person).await?.into()))
}

#[utoipa::path(
    put,
    path = "/memory/consolidation/settings",
    tag = "memory",
    request_body = SwitchMemoryConsolidation,
    responses(
        (status = 200, description = "The daily pass is switched", body = MemoryConsolidationSettings),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
    )
)]
pub(crate) async fn switch_memory_consolidation(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<SwitchMemoryConsolidation>,
) -> Result<Json<MemoryConsolidationSettings>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let settings = state
        .memory
        .set_consolidation_enabled(&person, input.enabled)
        .await?;
    Ok(Json(settings.into()))
}

#[utoipa::path(
    post,
    path = "/memory/consolidation/run",
    tag = "memory",
    responses(
        (status = 200, description = "The pass ran", body = MemoryConsolidationReport),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 409, description = "`memory-consolidation-running`: a pass is running right now", body = Problem),
    )
)]
pub(crate) async fn run_memory_consolidation(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryConsolidationReport>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    Ok(Json(state.memory.run_consolidation(&person).await?.into()))
}

#[utoipa::path(
    post,
    path = "/memory/{id}/review",
    tag = "memory",
    params(MemoryPath),
    request_body = ReviewMemory,
    responses(
        (status = 200, description = "The review date is set or cleared", body = MemoryDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, description = "`memory-review-invalid`: the date is not in the future", body = Problem),
    )
)]
pub(crate) async fn review_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryPath>,
    ApiJson(input): ApiJson<ReviewMemory>,
) -> Result<Json<MemoryDto>, ApiError> {
    let view = state
        .memory
        .review(
            &actor(&state, context, &headers).await?,
            &path.id,
            input.review_at,
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(view.into()))
}
