//! Near-duplicate memory entries, and merging, lifting or dismissing them.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode};
use nullradix_app::AppError;
use nullradix_app::memory::{
    DuplicateCandidate, DuplicateCluster, DuplicateOutcome, DuplicateRef, DuplicateReport, parse_id,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::AgentContext;
use crate::memory::{MemoryKindDto, MemoryScopeDto, actor};
use crate::{ApiError, ApiJson, ApiQuery, ApiState, Problem};

/// An active entry that has near-duplicates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDuplicateEntry {
    pub id: Uuid,
    pub scope: MemoryScopeDto,
    pub project_id: Option<Uuid>,
    /// Key of the project; none for General.
    pub project_key: Option<String>,
    pub board_id: Option<Uuid>,
    pub kind: MemoryKindDto,
    pub title: String,
    /// The first 4000 characters of the body, the part that was compared.
    pub text: String,
    /// The entry follows a file of a source: archiving it leaves the file alone.
    pub from_file: bool,
    /// Version to send back with an action.
    pub version: i64,
}

impl From<DuplicateCandidate> for MemoryDuplicateEntry {
    fn from(entry: DuplicateCandidate) -> Self {
        Self {
            id: entry.id.as_uuid(),
            project_id: entry.scope.project().map(|id| id.as_uuid()),
            board_id: entry.scope.board().map(|id| id.as_uuid()),
            scope: entry.scope.into(),
            project_key: entry.project_key,
            kind: entry.kind.into(),
            title: entry.title,
            text: entry.text,
            from_file: entry.from_file,
            version: entry.version.value(),
        }
    }
}

/// Entries that are alike.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDuplicateCluster {
    /// The lowest similarity among the pairs that tie the cluster together, in percent.
    pub similarity: u32,
    /// General first, then by project key; at most 20.
    pub entries: Vec<MemoryDuplicateEntry>,
    /// Entries left out because the cluster is larger than it shows.
    pub more: u64,
}

impl From<DuplicateCluster> for MemoryDuplicateCluster {
    fn from(cluster: DuplicateCluster) -> Self {
        Self {
            similarity: u32::try_from(cluster.similarity / 10).unwrap_or(100),
            entries: cluster.members.into_iter().map(Into::into).collect(),
            more: cluster.more,
        }
    }
}

/// The clusters of near-duplicates among the active entries, most alike first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDuplicateList {
    pub clusters: Vec<MemoryDuplicateCluster>,
    /// A cap cut the scan: older entries, comparisons or clusters were left out.
    pub truncated: bool,
    /// Entries long enough to compare.
    pub scanned: u64,
    /// The similarity from which entries count, in percent.
    pub threshold: u32,
}

impl From<DuplicateReport> for MemoryDuplicateList {
    fn from(report: DuplicateReport) -> Self {
        Self {
            clusters: report.clusters.into_iter().map(Into::into).collect(),
            truncated: report.truncated,
            scanned: report.scanned,
            threshold: u32::try_from(report.threshold / 10).unwrap_or(100),
        }
    }
}

/// An entry an action names, with the version the person saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemoryDuplicateRef {
    pub id: String,
    pub version: i64,
}

impl MemoryDuplicateRef {
    fn parse(&self) -> Result<DuplicateRef, AppError> {
        Ok(DuplicateRef {
            id: parse_id(&self.id)?,
            version: AppError::client_version(self.version)?,
        })
    }
}

/// Archives `others` and links them to the keeper, which stays as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MergeMemoryDuplicates {
    pub keeper: MemoryDuplicateRef,
    /// 1 to 19 other entries.
    pub others: Vec<MemoryDuplicateRef>,
}

/// Lifts `source` to General and archives it and `others`, each linked to the General entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LiftMemoryDuplicates {
    /// The entry whose text becomes the General entry; a General entry is reused as it is.
    pub source: MemoryDuplicateRef,
    /// The other copies, up to 19.
    #[serde(default)]
    pub others: Vec<MemoryDuplicateRef>,
}

/// Entries that are not duplicates of each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DismissMemoryDuplicates {
    /// 2 to 20 entry ids.
    pub ids: Vec<String>,
}

/// What a merge or lift did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDuplicateOutcome {
    /// The entry that stays: the keeper, or the General entry.
    pub entry_id: Uuid,
    /// Entries archived and linked to it.
    pub archived: u64,
}

impl From<DuplicateOutcome> for MemoryDuplicateOutcome {
    fn from(outcome: DuplicateOutcome) -> Self {
        Self {
            entry_id: outcome.entry.as_uuid(),
            archived: outcome.archived,
        }
    }
}

fn refs(list: &[MemoryDuplicateRef]) -> Result<Vec<DuplicateRef>, AppError> {
    list.iter().map(MemoryDuplicateRef::parse).collect()
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct MemoryDuplicatesQuery {
    /// Scans again though no entry changed; the last scan is reused when left out.
    force: Option<bool>,
}

#[utoipa::path(
    get,
    path = "/memory/duplicates",
    tag = "memory",
    params(MemoryDuplicatesQuery),
    responses(
        (status = 200, description = "Clusters of near-duplicate active entries, found by trigram similarity of title and text; only the person reads them", body = MemoryDuplicateList),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
    )
)]
pub(crate) async fn list_memory_duplicates(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiQuery(query): ApiQuery<MemoryDuplicatesQuery>,
) -> Result<Json<MemoryDuplicateList>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let force = query.force.unwrap_or(false);
    Ok(Json(state.memory.duplicates(&person, force).await?.into()))
}

#[utoipa::path(
    post,
    path = "/memory/duplicates/merge",
    tag = "memory",
    request_body = MergeMemoryDuplicates,
    responses(
        (status = 200, description = "The others are archived and linked to the keeper", body = MemoryDuplicateOutcome),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, `memory-state-conflict` when an entry is not active, or `memory-link-loop` when an entry already replaces the keeper", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn merge_memory_duplicates(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<MergeMemoryDuplicates>,
) -> Result<Json<MemoryDuplicateOutcome>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let outcome = state
        .memory
        .merge_duplicates(&person, input.keeper.parse()?, &refs(&input.others)?)
        .await?;
    Ok(Json(outcome.into()))
}

#[utoipa::path(
    post,
    path = "/memory/duplicates/lift",
    tag = "memory",
    request_body = LiftMemoryDuplicates,
    responses(
        (status = 200, description = "A General entry holds the text, the copies are archived and linked to it", body = MemoryDuplicateOutcome),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, `memory-state-conflict` when an entry is not active, or `memory-link-loop`", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn lift_memory_duplicates(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<LiftMemoryDuplicates>,
) -> Result<Json<MemoryDuplicateOutcome>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let outcome = state
        .memory
        .lift_duplicates(&person, input.source.parse()?, &refs(&input.others)?)
        .await?;
    Ok(Json(outcome.into()))
}

#[utoipa::path(
    post,
    path = "/memory/duplicates/dismiss",
    tag = "memory",
    request_body = DismissMemoryDuplicates,
    responses(
        (status = 204, description = "These entries are not listed as duplicates of each other again"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn dismiss_memory_duplicates(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<DismissMemoryDuplicates>,
) -> Result<StatusCode, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let ids = input
        .ids
        .iter()
        .map(|id| parse_id(id))
        .collect::<Result<Vec<_>, _>>()?;
    state.memory.dismiss_duplicates(&person, &ids).await?;
    Ok(StatusCode::NO_CONTENT)
}
