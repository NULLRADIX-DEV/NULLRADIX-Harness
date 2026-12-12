//! The version history of memory entries: list, read and restore.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::HeaderMap;
use nullradix_app::AppError;
use nullradix_app::memory::{MemoryActor, VersionDetail, VersionPage, VersionSummary};
use nullradix_domain::{ChangeKind, MemorySnapshot, Timestamp, VersionActor};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::AgentContext;
use crate::memory::{MemoryDto, MemoryKindDto, MemoryScopeDto, MemoryStateDto, actor};
use crate::{ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

/// What a change did to the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryChangeKindDto {
    /// The person or a restore of the page edited fields.
    Edit,
    /// A proposal left from before agents wrote at once was confirmed.
    Confirm,
    Reject,
    Archive,
    /// An archived entry became active again.
    Restore,
    /// An older version was brought back.
    Rollback,
    /// A sync took a changed file.
    Sync,
    /// A Markdown import overwrote the entry.
    Import,
}

impl From<ChangeKind> for MemoryChangeKindDto {
    fn from(kind: ChangeKind) -> Self {
        match kind {
            ChangeKind::Edit => Self::Edit,
            ChangeKind::Confirm => Self::Confirm,
            ChangeKind::Reject => Self::Reject,
            ChangeKind::Archive => Self::Archive,
            ChangeKind::Restore => Self::Restore,
            ChangeKind::Rollback => Self::Rollback,
            ChangeKind::Sync => Self::Sync,
            ChangeKind::Import => Self::Import,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryActorKindDto {
    Person,
    /// A run of an agent, or the sync of a source (`sync:<source id>`).
    Agent,
    /// An interactive Claude Code session.
    Session,
}

/// Who made a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryActorDto {
    pub kind: MemoryActorKindDto,
    /// `run:<id>`, `session:<id>`, `claude-code:<key or none>` or `sync:<id>`; none for a person.
    pub id: Option<String>,
}

impl From<VersionActor> for MemoryActorDto {
    fn from(actor: VersionActor) -> Self {
        match actor {
            VersionActor::Person => Self {
                kind: MemoryActorKindDto::Person,
                id: None,
            },
            VersionActor::Agent(id) => Self {
                kind: MemoryActorKindDto::Agent,
                id: Some(id),
            },
            VersionActor::Session(id) => Self {
                kind: MemoryActorKindDto::Session,
                id: Some(id),
            },
        }
    }
}

/// One row of the history; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryVersionSummaryDto {
    /// The version the entry had before the change.
    pub version: i64,
    pub change: MemoryChangeKindDto,
    pub by: MemoryActorDto,
    /// When the change was made.
    pub at: i64,
    /// The title the entry had before the change.
    pub title: String,
}

impl From<VersionSummary> for MemoryVersionSummaryDto {
    fn from(summary: VersionSummary) -> Self {
        Self {
            version: summary.version.value(),
            change: summary.change.into(),
            by: summary.by.into(),
            at: summary.at.as_millis(),
            title: summary.title,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MemoryVersionList {
    /// Newest change first.
    pub items: Vec<MemoryVersionSummaryDto>,
    /// Whether another page follows.
    pub more: bool,
    /// Pass as `before` for the next page; none on the last page.
    pub next: Option<String>,
}

impl From<VersionPage> for MemoryVersionList {
    fn from(page: VersionPage) -> Self {
        Self {
            items: page
                .items
                .into_iter()
                .map(MemoryVersionSummaryDto::from)
                .collect(),
            more: page.next.is_some(),
            next: page.next.map(|version| version.value().to_string()),
        }
    }
}

/// The fields of an entry at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemorySnapshotDto {
    pub scope: MemoryScopeDto,
    pub project_id: Option<Uuid>,
    pub board_id: Option<Uuid>,
    pub kind: MemoryKindDto,
    pub state: MemoryStateDto,
    pub title: String,
    /// Markdown.
    pub body: String,
    pub tags: Vec<String>,
    pub always: bool,
    pub valid_from: Option<i64>,
    pub valid_until: Option<i64>,
    pub why: Option<String>,
    pub how_to_apply: Option<String>,
    pub description: Option<String>,
    pub review_at: Option<i64>,
    pub decided_at: Option<i64>,
    pub decision_note: Option<String>,
}

impl From<MemorySnapshot> for MemorySnapshotDto {
    fn from(snapshot: MemorySnapshot) -> Self {
        Self {
            scope: snapshot.scope.into(),
            project_id: snapshot.scope.project().map(|id| id.as_uuid()),
            board_id: snapshot.scope.board().map(|id| id.as_uuid()),
            kind: snapshot.kind.into(),
            state: snapshot.state.into(),
            title: snapshot.title,
            body: snapshot.body,
            tags: snapshot.tags,
            always: snapshot.always,
            valid_from: snapshot.validity.from.map(Timestamp::as_millis),
            valid_until: snapshot.validity.until.map(Timestamp::as_millis),
            why: snapshot.details.why,
            how_to_apply: snapshot.details.how_to_apply,
            description: snapshot.details.description,
            review_at: snapshot.details.review_at.map(Timestamp::as_millis),
            decided_at: snapshot.decided_at.map(Timestamp::as_millis),
            decision_note: snapshot.decision_note,
        }
    }
}

/// A version with the entry before and after its change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryVersionDto {
    #[serde(flatten)]
    pub summary: MemoryVersionSummaryDto,
    /// The entry as it was before the change.
    pub before: MemorySnapshotDto,
    /// The entry the change produced; absent when the next version is gone.
    pub after: Option<MemorySnapshotDto>,
}

impl From<VersionDetail> for MemoryVersionDto {
    fn from(detail: VersionDetail) -> Self {
        Self {
            summary: detail.stored.summary.into(),
            before: detail.stored.before.into(),
            after: detail.after.map(Into::into),
        }
    }
}

/// Brings the content of a version back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestoreMemoryVersion {
    /// The version the entry has now, as for every edit.
    pub version: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct MemoryHistoryPath {
    /// Id of the entry.
    id: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct MemoryVersionPath {
    /// Id of the entry.
    id: String,
    /// The version the entry had before the change; the `version` of a row of the history.
    version: i64,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct MemoryHistoryQuery {
    /// 1 to 100, 50 when left out.
    limit: Option<u32>,
    /// The `next` of the page before.
    before: Option<String>,
}

#[utoipa::path(
    get,
    path = "/memory/{id}/versions",
    tag = "memory",
    params(MemoryHistoryPath, MemoryHistoryQuery),
    responses(
        (status = 200, description = "The old states of the entry, newest change first; only the person reads them", body = MemoryVersionList),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 422, description = "Bad cursor", body = Problem),
    )
)]
pub(crate) async fn list_memory_versions(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryHistoryPath>,
    ApiQuery(query): ApiQuery<MemoryHistoryQuery>,
) -> Result<Json<MemoryVersionList>, ApiError> {
    let actor: MemoryActor = actor(&state, context, &headers).await?;
    let page = state
        .memory
        .versions(&actor, &path.id, query.before.as_deref(), query.limit)
        .await?;
    Ok(Json(page.into()))
}

#[utoipa::path(
    get,
    path = "/memory/{id}/versions/{version}",
    tag = "memory",
    params(MemoryVersionPath),
    responses(
        (status = 200, body = MemoryVersionDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, description = "No such entry, or `memory-version-not-found` for one that never existed or was pruned", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn get_memory_version(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryVersionPath>,
) -> Result<Json<MemoryVersionDto>, ApiError> {
    let detail = state
        .memory
        .version(
            &actor(&state, context, &headers).await?,
            &path.id,
            AppError::client_version(path.version)?,
        )
        .await?;
    Ok(Json(detail.into()))
}

#[utoipa::path(
    post,
    path = "/memory/{id}/versions/{version}/restore",
    tag = "memory",
    params(MemoryVersionPath),
    request_body = RestoreMemoryVersion,
    responses(
        (status = 200, description = "The entry with the content of that version, as a new change", body = MemoryDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, description = "No such entry, or `memory-version-not-found`", body = Problem),
        (status = 409, description = "Stale version, `memory-state-conflict` for a rejected entry, or `memory-version-scope-gone` when the project or board of that version is deleted", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn restore_memory_version(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryVersionPath>,
    ApiJson(input): ApiJson<RestoreMemoryVersion>,
) -> Result<Json<MemoryDto>, ApiError> {
    let view = state
        .memory
        .restore_version(
            &actor(&state, context, &headers).await?,
            &path.id,
            AppError::client_version(path.version)?,
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(view.into()))
}
