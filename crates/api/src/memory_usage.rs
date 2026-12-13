//! How often entries are used and the searches that found nothing.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode};
use nullradix_app::memory::{GapRow, UsageRow};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::AgentContext;
use crate::memory::actor;
use crate::{ApiError, ApiJson, ApiState, Problem};

/// What an entry was used for since use is counted; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryUsageDto {
    pub entry_id: Uuid,
    /// Reads, hits and full inclusions in a prompt, approximate: a retried start counts again.
    pub count: u64,
    pub last_used_at: i64,
}

impl From<UsageRow> for MemoryUsageDto {
    fn from(row: UsageRow) -> Self {
        Self {
            entry_id: row.entry.as_uuid(),
            count: row.count,
            last_used_at: row.last_used_at.as_millis(),
        }
    }
}

/// The use of every entry that was used; an entry not listed was never used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryUsageList {
    pub items: Vec<MemoryUsageDto>,
}

/// A search of an agent that found nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGapDto {
    /// The words of the search, lowercase.
    pub query: String,
    /// Where it looked: `any`, `global`, `project:<id>`, `board:<id>` or `applies:...`.
    pub scope: String,
    /// How often this search found nothing; approximate, a retried start may count twice.
    pub count: u64,
    pub last_seen_at: i64,
}

impl From<GapRow> for MemoryGapDto {
    fn from(row: GapRow) -> Self {
        Self {
            query: row.query,
            scope: row.scope,
            count: row.count,
            last_seen_at: row.last_seen_at.as_millis(),
        }
    }
}

/// The searches without a hit, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGapList {
    pub items: Vec<MemoryGapDto>,
}

/// How many gaps a clear dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGapsCleared {
    pub cleared: u64,
}

/// The gap to dismiss, as listed; in a body, so agent words stay out of URLs and logs.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DismissMemoryGap {
    /// The words of the gap, as listed.
    pub query: String,
    /// The scope of the gap, as listed.
    pub scope: String,
}

#[utoipa::path(
    get,
    path = "/memory/usage",
    tag = "memory",
    responses(
        (status = 200, description = "The use of every entry that was used; only the person reads it", body = MemoryUsageList),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
    )
)]
pub(crate) async fn list_memory_usage(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryUsageList>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let rows = state.memory.usage(&person).await?;
    Ok(Json(MemoryUsageList {
        items: rows.into_iter().map(Into::into).collect(),
    }))
}

#[utoipa::path(
    get,
    path = "/memory/gaps",
    tag = "memory",
    responses(
        (status = 200, description = "The searches without a hit, newest first; only the person reads it", body = MemoryGapList),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
    )
)]
pub(crate) async fn list_memory_gaps(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryGapList>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let rows = state.memory.gaps(&person).await?;
    Ok(Json(MemoryGapList {
        items: rows.into_iter().map(Into::into).collect(),
    }))
}

#[utoipa::path(
    post,
    path = "/memory/gaps/dismiss",
    tag = "memory",
    request_body = DismissMemoryGap,
    responses(
        (status = 204, description = "Dismissed"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, description = "`memory-gap-not-found`", body = Problem),
    )
)]
pub(crate) async fn dismiss_memory_gap(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(gap): ApiJson<DismissMemoryGap>,
) -> Result<StatusCode, ApiError> {
    let person = actor(&state, context, &headers).await?;
    state
        .memory
        .dismiss_gap(&person, &gap.query, &gap.scope)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/memory/gaps/clear",
    tag = "memory",
    responses(
        (status = 200, description = "Every gap dropped", body = MemoryGapsCleared),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
    )
)]
pub(crate) async fn clear_memory_gaps(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryGapsCleared>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let cleared = state.memory.clear_gaps(&person).await?;
    Ok(Json(MemoryGapsCleared { cleared }))
}
