//! Memory sources, their sync, and the Markdown export and import of memory.

use axum::Json;
use axum::body::Body;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use nullradix_app::AppError;
use nullradix_app::memory::{IMPORT_MAX, ImportReport, ScopeInput, import_too_large};
use nullradix_app::memory_sources::{
    SourceInput, SourcePatch, SourceView, SyncOutcome, SyncReport,
};
use nullradix_domain::{MemorySourceKind, Timestamp};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::AgentContext;
use crate::memory::{MemoryScopeDto, actor};
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemorySourceKindDto {
    /// One `CLAUDE.md` file; its entry is an always rule.
    ClaudeMd,
    /// Every Markdown file below a folder; entries are docs.
    DocRepo,
    /// The `memory` folders of Claude Code.
    ClaudeMemory,
}

impl From<MemorySourceKind> for MemorySourceKindDto {
    fn from(kind: MemorySourceKind) -> Self {
        match kind {
            MemorySourceKind::ClaudeMd => Self::ClaudeMd,
            MemorySourceKind::DocRepo => Self::DocRepo,
            MemorySourceKind::ClaudeMemory => Self::ClaudeMemory,
        }
    }
}

/// A file or folder whose Markdown files become entries; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemorySourceDto {
    pub id: Uuid,
    pub kind: MemorySourceKindDto,
    pub path: String,
    /// Where new entries of the source apply.
    pub scope: MemoryScopeDto,
    pub project_id: Option<Uuid>,
    pub project_key: Option<String>,
    pub board_id: Option<Uuid>,
    pub last_synced_at: Option<i64>,
    /// What the last sync could not do; none when it went through.
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub version: i64,
}

impl From<SourceView> for MemorySourceDto {
    fn from(view: SourceView) -> Self {
        let record = view.source.record();
        Self {
            id: record.id.as_uuid(),
            kind: record.kind.into(),
            path: record.path.clone(),
            scope: record.scope.into(),
            project_id: record.scope.project().map(|id| id.as_uuid()),
            project_key: view.project_key,
            board_id: record.scope.board().map(|id| id.as_uuid()),
            last_synced_at: record.last_synced_at.map(Timestamp::as_millis),
            last_error: record.last_error.clone(),
            created_at: record.created_at.as_millis(),
            updated_at: record.updated_at.as_millis(),
            version: record.version.value(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MemorySourceList {
    pub items: Vec<MemorySourceDto>,
}

/// A new source; a `claude-md` source makes an always rule.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateMemorySource {
    #[schema(value_type = MemorySourceKindDto)]
    pub kind: String,
    /// Absolute path on this computer, at most 4096 characters; network paths are refused.
    pub path: String,
    /// Global when left out.
    #[schema(value_type = Option<MemoryScopeDto>)]
    pub scope: Option<String>,
    /// Project id or key, for project scopes.
    pub project: Option<String>,
    /// Board id, for board scopes.
    pub board: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateMemorySource {
    #[schema(value_type = Option<MemorySourceKindDto>)]
    pub kind: Option<String>,
    pub path: Option<String>,
    /// Replaces the scope together with `project` and `board`.
    #[schema(value_type = Option<MemoryScopeDto>)]
    pub scope: Option<String>,
    pub project: Option<String>,
    pub board: Option<String>,
    /// Version the change is based on.
    pub version: i64,
}

/// What a sync did, with the source as it is afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemorySyncDto {
    pub added: u64,
    pub updated: u64,
    pub unchanged: u64,
    /// Entries archived because their file left the source.
    pub archived: u64,
    /// Archived entries whose file came back.
    pub restored: u64,
    /// Files too large, not text or not valid entries.
    pub skipped: u64,
    /// The walk hit a limit: the rest is ignored and nothing was archived.
    pub truncated: bool,
    pub source: MemorySourceDto,
}

impl From<SyncOutcome> for MemorySyncDto {
    fn from(outcome: SyncOutcome) -> Self {
        let SyncReport {
            added,
            updated,
            unchanged,
            archived,
            restored,
            skipped,
            truncated,
        } = outcome.report;
        Self {
            added,
            updated,
            unchanged,
            archived,
            restored,
            skipped,
            truncated,
            source: outcome.source.into(),
        }
    }
}

/// What an import did with the entries of the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryImportDto {
    pub added: u64,
    pub updated: u64,
    pub unchanged: u64,
    /// Damaged or invalid blocks, and blocks naming a rejected entry.
    pub skipped: u64,
}

impl From<ImportReport> for MemoryImportDto {
    fn from(report: ImportReport) -> Self {
        Self {
            added: report.added,
            updated: report.updated,
            unchanged: report.unchanged,
            skipped: report.skipped,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct SourcePath {
    /// Id of the source.
    id: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DeleteSourceQuery {
    /// Version the deletion is based on.
    version: i64,
}

fn scope_input(
    scope: Option<String>,
    project: Option<String>,
    board: Option<String>,
) -> Option<ScopeInput> {
    if scope.is_none() && project.is_none() && board.is_none() {
        return None;
    }
    let scope = scope.unwrap_or_else(|| {
        String::from(match (&project, &board) {
            (_, Some(_)) => "board",
            (Some(_), None) => "project",
            (None, None) => "global",
        })
    });
    Some(ScopeInput {
        scope,
        project,
        board,
    })
}

#[utoipa::path(
    get,
    path = "/memory/sources",
    tag = "memory",
    responses(
        (status = 200, description = "Oldest first", body = MemorySourceList),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
    )
)]
pub(crate) async fn list_memory_sources(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemorySourceList>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let items = state.memory_sources.list(&person).await?;
    Ok(Json(MemorySourceList {
        items: items.into_iter().map(MemorySourceDto::from).collect(),
    }))
}

#[utoipa::path(
    post,
    path = "/memory/sources",
    tag = "memory",
    request_body = CreateMemorySource,
    responses(
        (status = 201, body = MemorySourceDto,
            headers(("Location" = String, description = "URL of the source"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 409, description = "`memory-source-exists`: another source has the path", body = Problem),
        (status = 422, description = "Bad kind, path or scope", body = Problem),
    )
)]
pub(crate) async fn create_memory_source(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<CreateMemorySource>,
) -> Result<(StatusCode, HeaderMap, Json<MemorySourceDto>), ApiError> {
    let person = actor(&state, context, &headers).await?;
    let scope = scope_input(input.scope, input.project, input.board).unwrap_or(ScopeInput {
        scope: String::from("global"),
        project: None,
        board: None,
    });
    let view = state
        .memory_sources
        .create(
            &person,
            &SourceInput {
                kind: input.kind,
                path: input.path,
                scope,
            },
        )
        .await?;
    let dto = MemorySourceDto::from(view);
    let mut response = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&format!("{API_PREFIX}/memory/sources/{}", dto.id)) {
        response.insert(header::LOCATION, value);
    }
    Ok((StatusCode::CREATED, response, Json(dto)))
}

#[utoipa::path(
    patch,
    path = "/memory/sources/{id}",
    tag = "memory",
    params(SourcePath),
    request_body = UpdateMemorySource,
    responses(
        (status = 200, body = MemorySourceDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, or `memory-source-exists`", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn update_memory_source(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<SourcePath>,
    ApiJson(input): ApiJson<UpdateMemorySource>,
) -> Result<Json<MemorySourceDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let changes = SourcePatch {
        kind: input.kind,
        path: input.path,
        scope: scope_input(input.scope, input.project, input.board),
    };
    let view = state
        .memory_sources
        .update(
            &person,
            &path.id,
            &changes,
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    delete,
    path = "/memory/sources/{id}",
    tag = "memory",
    params(SourcePath, DeleteSourceQuery),
    responses(
        (status = 204, description = "Deleted; the entries made from it stay"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn delete_memory_source(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<SourcePath>,
    ApiQuery(query): ApiQuery<DeleteSourceQuery>,
) -> Result<StatusCode, ApiError> {
    let person = actor(&state, context, &headers).await?;
    state
        .memory_sources
        .delete(&person, &path.id, AppError::client_version(query.version)?)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/memory/sources/{id}/sync",
    tag = "memory",
    params(SourcePath),
    responses(
        (status = 200, description = "The sync went through, or the source's last error says why not", body = MemorySyncDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "`memory-sync-running`: this source is being synced right now", body = Problem),
    )
)]
pub(crate) async fn sync_memory_source(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<SourcePath>,
) -> Result<Json<MemorySyncDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let outcome = state.memory_sources.sync(&person, &path.id).await?;
    Ok(Json(outcome.into()))
}

#[utoipa::path(
    get,
    path = "/memory/export",
    tag = "memory",
    responses(
        (status = 200, description = "Every entry that is not rejected as one Markdown document", content_type = "text/markdown", body = String),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
    )
)]
pub(crate) async fn export_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let text = state.memory.export(&person).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"nullradix-memory.md\"",
            ),
        ],
        text,
    )
        .into_response())
}

#[utoipa::path(
    post,
    path = "/memory/import",
    tag = "memory",
    request_body(content = String, content_type = "text/markdown", description = "An export document of at most 8 MiB"),
    responses(
        (status = 200, body = MemoryImportDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 422, description = "`memory-import-too-large` or `memory-import-invalid`", body = Problem),
    )
)]
pub(crate) async fn import_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<MemoryImportDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    // a refused agent gets its answer before the body is read
    person.require_person("importing memory entries")?;
    let bytes = axum::body::to_bytes(body, IMPORT_MAX + 1)
        .await
        .map_err(|_| import_too_large())?;
    let report = state.memory.import(&person, bytes.to_vec()).await?;
    Ok(Json(report.into()))
}
