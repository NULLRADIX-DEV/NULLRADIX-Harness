//! Memory sources, their sync, and the Markdown export and import of memory.

use axum::Json;
use axum::body::Body;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use nullradix_app::AppError;
use nullradix_app::memory::{
    IMPORT_MAX, ImportOptions, ImportReport, ScopeInput, import_too_large,
};
use nullradix_app::memory_sources::{
    DiscoveryReport, SourceCounts, SourceInput, SourcePatch, SourceState, SyncReport,
};
use nullradix_domain::{DiscoveredSource, DiscoveryOrigin, MemorySourceKind, Timestamp};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::AgentContext;
use crate::body_guard::unreadable;
use crate::memory::{MemoryScopeDto, actor, scope_filter_of};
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
    /// Skill folders; each skill is a doc entry.
    Skills,
    /// Script files; each script is a doc entry.
    Scripts,
}

impl From<MemorySourceKind> for MemorySourceKindDto {
    fn from(kind: MemorySourceKind) -> Self {
        match kind {
            MemorySourceKind::ClaudeMd => Self::ClaudeMd,
            MemorySourceKind::DocRepo => Self::DocRepo,
            MemorySourceKind::ClaudeMemory => Self::ClaudeMemory,
            MemorySourceKind::Skills => Self::Skills,
            MemorySourceKind::Scripts => Self::Scripts,
        }
    }
}

/// Where a discovered source comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryDiscoveryOriginDto {
    /// The `CLAUDE.md` of the Claude Code folder, for General.
    UserClaudeMd,
    /// A `CLAUDE.md` inside a repository of the project.
    RepositoryClaudeMd,
    /// A file an `@path` import of another file names.
    Import,
    /// The `memory` folder Claude Code keeps for the project folder.
    ClaudeMemory,
    /// The `.remember` folder of a repository.
    Remember,
    /// The `skills` folder of the Claude Code folder or of a repository.
    Skills,
}

impl From<DiscoveryOrigin> for MemoryDiscoveryOriginDto {
    fn from(origin: DiscoveryOrigin) -> Self {
        match origin {
            DiscoveryOrigin::UserClaudeMd => Self::UserClaudeMd,
            DiscoveryOrigin::RepositoryClaudeMd => Self::RepositoryClaudeMd,
            DiscoveryOrigin::Import => Self::Import,
            DiscoveryOrigin::ClaudeMemory => Self::ClaudeMemory,
            DiscoveryOrigin::Remember => Self::Remember,
            DiscoveryOrigin::Skills => Self::Skills,
        }
    }
}

/// What discovery knows about a source it found on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDiscoveryDto {
    pub origin: MemoryDiscoveryOriginDto,
    /// The file whose `@path` import named this one.
    pub from: Option<String>,
    /// False once the person switched the source off; its entries are archived then.
    pub enabled: bool,
    /// False once the file or folder is gone.
    pub found: bool,
    /// False while no project and not General counts it, so it makes no entries.
    pub counted: bool,
    /// Projects that import it from outside their folders; switching it on approves them.
    pub pending_projects: Vec<String>,
}

impl From<DiscoveredSource> for MemoryDiscoveryDto {
    fn from(source: DiscoveredSource) -> Self {
        Self {
            origin: source.origin.into(),
            from: source.from,
            enabled: !source.off,
            found: source.found,
            counted: !source.areas.is_empty(),
            pending_projects: source.pending.into_iter().collect(),
        }
    }
}

/// Entries made from a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemorySourceEntriesDto {
    pub active: u64,
    pub archived: u64,
}

impl From<SourceCounts> for MemorySourceEntriesDto {
    fn from(counts: SourceCounts) -> Self {
        Self {
            active: counts.active,
            archived: counts.archived,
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
    /// Set for a source found on its own; the person switches those and cannot edit them.
    pub discovery: Option<MemoryDiscoveryDto>,
    pub entries: MemorySourceEntriesDto,
    pub created_at: i64,
    pub updated_at: i64,
    pub version: i64,
}

impl From<SourceState> for MemorySourceDto {
    fn from(state: SourceState) -> Self {
        let SourceState {
            view,
            discovered,
            counts,
        } = state;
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
            discovery: discovered.map(MemoryDiscoveryDto::from),
            entries: counts.into(),
            created_at: record.created_at.as_millis(),
            updated_at: record.updated_at.as_millis(),
            version: record.version.value(),
        }
    }
}

/// Turns a switch on or off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SwitchMemorySource {
    /// False archives the entries of the source; true brings them back.
    pub enabled: bool,
    /// With `enabled`: the waiting projects to approve; left out, all that wait are approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve: Option<Vec<String>>,
}

/// What a search for sources found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDiscoveryReportDto {
    /// Sources found, new or known.
    pub found: u64,
    /// New sources made.
    pub added: u64,
    /// Known sources not found again.
    pub missing: u64,
    /// Places left out on purpose.
    pub skipped: Vec<MemoryDiscoverySkippedDto>,
}

/// A place a search left out, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDiscoverySkippedDto {
    pub path: String,
    /// `link`: the path is a link, which is never followed.
    pub reason: String,
}

impl From<DiscoveryReport> for MemoryDiscoveryReportDto {
    fn from(report: DiscoveryReport) -> Self {
        Self {
            found: report.found,
            added: report.added,
            missing: report.missing,
            skipped: report
                .skipped
                .into_iter()
                .map(|skipped| MemoryDiscoverySkippedDto {
                    path: skipped.path,
                    reason: skipped.reason.to_owned(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemorySourceList {
    pub items: Vec<MemorySourceDto>,
    /// The saved switches of discovered sources cannot be read; reset them to search again.
    pub discovery_damaged: bool,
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
    /// Files left out because their text seems to hold a secret; their entries stay as they are.
    pub skipped_secrets: u64,
    /// The walk hit a limit: the rest is ignored and nothing was archived.
    pub truncated: bool,
    pub source: MemorySourceDto,
}

impl MemorySyncDto {
    fn new(report: SyncReport, source: SourceState) -> Self {
        let SyncReport {
            added,
            updated,
            unchanged,
            archived,
            restored,
            skipped,
            skipped_secrets,
            truncated,
        } = report;
        Self {
            added,
            updated,
            unchanged,
            archived,
            restored,
            skipped,
            skipped_secrets,
            truncated,
            source: source.into(),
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
    /// Damaged or invalid blocks, blocks naming a rejected entry, and files left out.
    pub skipped: u64,
    /// Entries left out because their text seems to hold a secret.
    pub skipped_secrets: u64,
}

impl From<ImportReport> for MemoryImportDto {
    fn from(report: ImportReport) -> Self {
        Self {
            added: report.added,
            updated: report.updated,
            unchanged: report.unchanged,
            skipped: report.skipped,
            skipped_secrets: report.skipped_secrets,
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
    let overview = state.memory_sources.list_overview(&person).await?;
    Ok(Json(MemorySourceList {
        items: overview
            .states
            .into_iter()
            .map(MemorySourceDto::from)
            .collect(),
        discovery_damaged: overview.discovery_damaged,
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
    let created = state
        .memory_sources
        .create_described(
            &person,
            &SourceInput {
                kind: input.kind,
                path: input.path,
                scope,
            },
        )
        .await?;
    let dto = MemorySourceDto::from(created);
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
        (status = 409, description = "Stale version, `memory-source-exists`, or `memory-source-discovered`: a source found on its own is switched, not edited", body = Problem),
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
    Ok(Json(state.memory_sources.describe(view).await?.into()))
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
        (status = 409, description = "Stale version, or `memory-source-discovered`: a source found on its own is switched off, and removed only once it is gone", body = Problem),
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
    let source = state
        .memory_sources
        .describe(outcome.source.clone())
        .await?;
    Ok(Json(MemorySyncDto::new(outcome.report, source)))
}

#[utoipa::path(
    put,
    path = "/memory/sources/{id}/enabled",
    tag = "memory",
    params(SourcePath),
    request_body = SwitchMemorySource,
    responses(
        (status = 200, description = "The source after its entries followed the switch", body = MemorySourceDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 422, description = "`memory-source-not-discovered`: only a source found on its own is switched", body = Problem),
        (status = 500, description = "`memory-discovery-damaged`: the saved switches cannot be read", body = Problem),
    )
)]
pub(crate) async fn switch_memory_source(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<SourcePath>,
    ApiJson(input): ApiJson<SwitchMemorySource>,
) -> Result<Json<MemorySourceDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let source = state
        .memory_sources
        .set_enabled(&person, &path.id, input.enabled, input.approve.as_deref())
        .await?;
    Ok(Json(source.into()))
}

/// Searches for sources and syncs the new, returned and lost ones inline before it answers.
#[utoipa::path(
    post,
    path = "/memory/sources/discover",
    tag = "memory",
    responses(
        (status = 200, description = "The search ran and the sources it found are synced", body = MemoryDiscoveryReportDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 409, description = "`memory-discovery-running`: a search is running right now", body = Problem),
        (status = 500, description = "`memory-discovery-damaged`: the saved switches cannot be read", body = Problem),
    )
)]
pub(crate) async fn discover_memory_sources(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryDiscoveryReportDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let report = state.memory_sources.discover_now(&person).await?;
    Ok(Json(report.into()))
}

/// Deletes the saved switches of discovered sources; every switch is lost, damaged row or not.
#[utoipa::path(
    post,
    path = "/memory/sources/discovery/reset",
    tag = "memory",
    responses(
        (status = 204, description = "The saved switches are deleted; the sources stay"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 409, description = "`memory-discovery-running`: a search is running right now", body = Problem),
    )
)]
pub(crate) async fn reset_memory_discovery(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let person = actor(&state, context, &headers).await?;
    state.memory_sources.reset_discovery(&person).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct ExportQuery {
    /// `global`, `project` with `project` or `board` with `board`; everything when left out.
    #[param(value_type = Option<MemoryScopeDto>)]
    scope: Option<String>,
    /// Entries of this project id or key, its boards included; not together with `board`.
    project: Option<String>,
    /// Entries of this board id; not together with `project`.
    board: Option<String>,
}

#[utoipa::path(
    get,
    path = "/memory/export",
    tag = "memory",
    params(ExportQuery),
    responses(
        (status = 200, description = "The entries that are not rejected as one Markdown document of at most 64 MiB", content_type = "text/markdown", body = String),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 422, description = "Bad scope, or `memory-export-too-large`: narrow it with the filters", body = Problem),
    )
)]
pub(crate) async fn export_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiQuery(query): ApiQuery<ExportQuery>,
) -> Result<Response, ApiError> {
    let person = actor(&state, context, &headers).await?;
    person.require_person("exporting memory entries")?;
    let scope = scope_filter_of(
        &state,
        query.scope.as_deref(),
        query.project.as_deref(),
        query.board.as_deref(),
    )
    .await?;
    let text = state.memory.export(&person, scope).await?;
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

/// Why an import body was not taken: a refusal of the daemon, or a body broken off.
pub(crate) enum BodyFailure {
    Refused(ApiError),
    Broken,
}

impl IntoResponse for BodyFailure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused(error) => error.into_response(),
            Self::Broken => unreadable(),
        }
    }
}

/// The body up to `limit` bytes, or nothing kept when `keep` is false; more is the import cap.
async fn read_body(body: Body, limit: usize, keep: bool) -> Result<Vec<u8>, BodyFailure> {
    let mut stream = body.into_data_stream();
    let mut bytes = Vec::new();
    let mut seen = 0usize;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| BodyFailure::Broken)?;
        seen += chunk.len();
        if seen > limit {
            return Err(BodyFailure::Refused(import_too_large().into()));
        }
        if keep {
            bytes.extend_from_slice(&chunk);
        }
    }
    Ok(bytes)
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct ImportQuery {
    /// `global`, `project` or `board`; replaces the scope of every entry.
    #[param(value_type = Option<MemoryScopeDto>)]
    scope: Option<String>,
    /// Project id or key of the target scope.
    project: Option<String>,
    /// Board id of the target scope.
    board: Option<String>,
    /// File name or relative path the client read, at most 1024 characters, no control characters.
    name: Option<String>,
}

#[utoipa::path(
    post,
    path = "/memory/import",
    tag = "memory",
    params(ImportQuery),
    request_body(content = String, content_type = "text/markdown", description = "An export document or one plain Markdown file of at most 64 MiB"),
    responses(
        (status = 200, body = MemoryImportDto),
        (status = 400, description = "`request-body-unreadable`: the body was broken off", body = Problem),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 422, description = "`memory-import-too-large`, `memory-import-invalid`, `memory-import-file-invalid` (a plain file that cannot be an entry), `memory-import-name-invalid`, `query-invalid` or a bad target scope", body = Problem),
    )
)]
pub(crate) async fn import_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    query: Result<ApiQuery<ImportQuery>, ApiError>,
    body: Body,
) -> Result<Json<MemoryImportDto>, BodyFailure> {
    let refused = |error| BodyFailure::Refused(ApiError::from(error));
    let person = actor(&state, context, &headers).await.map_err(refused)?;
    if let Err(error) = person.require_person("importing memory entries") {
        // the refused body is read and dropped, so a large one does not cut the answer off
        let _ = read_body(body, IMPORT_MAX, false).await;
        return Err(refused(error));
    }
    let ApiQuery(query) = match query {
        Ok(query) => query,
        Err(error) => {
            // the body is read and dropped here too
            let _ = read_body(body, IMPORT_MAX, false).await;
            return Err(BodyFailure::Refused(error));
        }
    };
    let bytes = read_body(body, IMPORT_MAX, true).await?;
    let options = ImportOptions {
        scope: scope_input(query.scope, query.project, query.board),
        name: query.name,
    };
    let report = state
        .memory
        .import_with(&person, bytes, &options)
        .await
        .map_err(refused)?;
    Ok(Json(report.into()))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Request, header};
    use nullradix_app::memory::{IMPORT_MAX, IMPORT_NAME_MAX};
    use nullradix_domain::MEMORY_BODY_MAX;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpStream;
    use tower::ServiceExt;

    use crate::Limits;
    use crate::server::wire::{read_response, start};
    use crate::tests::{bearer, send, test_api};

    fn import(token: &nullradix_app::auth::Secret, body: Body) -> Request<Body> {
        bearer(Request::post("/api/v1/memory/import"), token)
            .header(header::CONTENT_TYPE, "text/markdown")
            .body(body)
            .unwrap()
    }

    fn import_at(token: &nullradix_app::auth::Secret, query: &str, text: &str) -> Request<Body> {
        bearer(
            Request::post(format!("/api/v1/memory/import{query}")),
            token,
        )
        .header(header::CONTENT_TYPE, "text/markdown")
        .body(Body::from(text.to_owned()))
        .unwrap()
    }

    #[tokio::test]
    async fn an_import_reads_the_file_name_and_the_target_scope_from_the_query() {
        let api = test_api().await;
        let file = "# Hello\nbody\n";
        let (status, _, json) = send(
            &api.router,
            import_at(&api.token, "?name=notes%2Fa.md", file),
        )
        .await;
        assert_eq!(status, 200, "{json}");
        assert_eq!(
            (json["added"].as_u64(), json["skipped"].as_u64()),
            (Some(1), Some(0))
        );
        let (_, _, json) = send(
            &api.router,
            import_at(&api.token, "?name=notes%2Fa.md", file),
        )
        .await;
        assert_eq!(
            (json["added"].as_u64(), json["unchanged"].as_u64()),
            (Some(0), Some(1))
        );
        let (_, _, json) = send(
            &api.router,
            import_at(&api.token, "?scope=global&name=notes%2Fa.md", file),
        )
        .await;
        assert_eq!(json["unchanged"], 1);
        let (_, _, json) = send(&api.router, import_at(&api.token, "?name=MEMORY.md", file)).await;
        assert_eq!(
            (json["added"].as_u64(), json["skipped"].as_u64()),
            (Some(0), Some(1))
        );
    }

    #[tokio::test]
    async fn a_secret_is_a_field_problem_on_a_write_and_a_separate_count_on_an_import() {
        let api = test_api().await;
        let secret = ["ghp", "_", "R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx"].concat();
        let create = |body: String| {
            bearer(Request::post("/api/v1/memory"), &api.token)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body))
                .unwrap()
        };
        let body = serde_json::json!({
            "kind": "rule", "title": "Deploy", "body": format!("the token is {secret}")
        });
        let (status, _, json) = send(&api.router, create(body.to_string())).await;
        assert_eq!(status, 422, "{json}");
        assert_eq!(json["code"], "memory-secret");
        assert_eq!(json["errors"][0]["field"], "body");
        assert!(!json.to_string().contains("R7kP2mXq9"), "{json}");
        let file = format!("# Notes\nkey {secret}\n");
        let (status, _, json) = send(
            &api.router,
            import_at(&api.token, "?name=notes%2Fa.md", &file),
        )
        .await;
        assert_eq!(status, 200, "{json}");
        assert_eq!(
            (
                json["added"].as_u64(),
                json["skipped"].as_u64(),
                json["skippedSecrets"].as_u64()
            ),
            (Some(0), Some(0), Some(1))
        );
        assert!(!json.to_string().contains("R7kP2mXq9"), "{json}");
    }

    #[tokio::test]
    async fn a_bad_import_query_is_refused_after_its_body_was_read() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use futures_util::StreamExt;

        let api = test_api().await;
        let read = Arc::new(AtomicUsize::new(0));
        let counter = read.clone();
        let chunks = futures_util::stream::iter(vec![b"# a\n".to_vec(); 4]).map(move |chunk| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok::<_, std::io::Error>(axum::body::Bytes::from(chunk))
        });
        let request = bearer(
            Request::post("/api/v1/memory/import?name=a&name=b"),
            &api.token,
        )
        .header(header::CONTENT_TYPE, "text/markdown")
        .body(Body::from_stream(chunks))
        .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        assert_eq!(status, 422, "{json}");
        assert_eq!(json["code"], "query-invalid");
        assert_eq!(read.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn a_plain_file_that_cannot_be_an_entry_is_a_body_problem() {
        let api = test_api().await;
        let over = "x".repeat(MEMORY_BODY_MAX + 1);
        let (status, _, json) =
            send(&api.router, import_at(&api.token, "?name=a%2Fb.md", &over)).await;
        assert_eq!(status, 422, "{json}");
        assert_eq!(json["code"], "memory-import-file-invalid");
        assert_eq!(json["errors"][0]["field"], "body");
        let exact = "x".repeat(MEMORY_BODY_MAX);
        let (status, _, json) =
            send(&api.router, import_at(&api.token, "?name=a%2Fb.md", &exact)).await;
        assert_eq!(status, 200, "{json}");
        assert_eq!(json["added"], 1);
    }
    #[tokio::test]
    async fn an_import_refuses_a_bad_name_or_target_scope_as_a_field_problem() {
        let api = test_api().await;
        let file = "# Hello\nbody\n";
        let long = "a".repeat(IMPORT_NAME_MAX + 1);
        for (query, code, field) in [
            (
                "?name=a%00b.md".to_owned(),
                "memory-import-name-invalid",
                "name",
            ),
            (
                format!("?name={long}"),
                "memory-import-name-invalid",
                "name",
            ),
            (
                "?scope=project&project=NOPE".to_owned(),
                "memory-scope-invalid",
                "project",
            ),
            (
                "?project=NOPE".to_owned(),
                "memory-scope-invalid",
                "project",
            ),
            ("?board=NOPE".to_owned(), "memory-scope-invalid", "board"),
        ] {
            let (status, _, json) = send(&api.router, import_at(&api.token, &query, file)).await;
            assert_eq!(status, 422, "{query}: {json}");
            assert_eq!(json["code"], code, "{query}");
            assert_eq!(json["errors"][0]["field"], field, "{query}: {json}");
        }
    }

    #[tokio::test]
    async fn an_import_of_exactly_the_cap_is_read_and_one_byte_more_is_refused() {
        let api = test_api().await;
        let exact = Body::from(vec![b' '; IMPORT_MAX]);
        let (status, _, json) = send(&api.router, import(&api.token, exact)).await;
        assert_eq!(status, 200, "{json}");
        assert_eq!(json["added"], 0);
        let over = Body::from(vec![b' '; IMPORT_MAX + 1]);
        let (status, _, json) = send(&api.router, import(&api.token, over)).await;
        assert_eq!(status, 422);
        assert_eq!(json["code"], "memory-import-too-large");
    }

    #[tokio::test]
    async fn a_body_broken_off_is_unreadable_and_no_import_too_large() {
        let api = test_api().await;
        let broken = Body::from_stream(futures_util::stream::iter([
            Ok(axum::body::Bytes::from_static(b"text")),
            Err(std::io::Error::other("cut")),
        ]));
        let (status, _, json) = send(&api.router, import(&api.token, broken)).await;
        assert_eq!(status, 400);
        assert_eq!(json["code"], "request-body-unreadable");
    }

    #[tokio::test]
    async fn an_agent_refused_for_a_large_body_still_gets_its_answer() {
        let api = test_api().await;
        let address = start(api.router, Limits::default()).await;
        let mut stream = TcpStream::connect(address).await.unwrap();
        let body = vec![b'x'; 3 * 1024 * 1024];
        let head = format!(
            "POST /api/v1/memory/import HTTP/1.1\r\nHost: 127.0.0.1:4711\r\n\
             Authorization: Bearer {}\r\nX-Nullradix-Session: s-1\r\n\
             Content-Type: text/markdown\r\nContent-Length: {}\r\n\r\n",
            api.token.expose(),
            body.len()
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        // the body goes after the head; a server that answered without reading it may reset
        let _ = stream.write_all(&body).await;
        let answer = tokio::time::timeout(Duration::from_secs(10), read_response(&mut stream))
            .await
            .unwrap();
        assert_eq!(answer.as_deref(), Some("HTTP/1.1 403 Forbidden"));
    }

    #[tokio::test]
    async fn an_export_names_its_filters_and_refuses_a_bad_one() {
        let api = test_api().await;
        let request = |query: &str| {
            bearer(
                Request::get(format!("/api/v1/memory/export{query}")),
                &api.token,
            )
            .body(Body::empty())
            .unwrap()
        };
        let ok = api
            .router
            .clone()
            .oneshot(request("?scope=global"))
            .await
            .unwrap();
        assert_eq!(ok.status(), 200);
        let kind = ok
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(kind.starts_with("text/markdown"), "{kind}");
        let (status, _, json) = send(&api.router, request("?scope=nowhere")).await;
        assert_eq!(status, 422);
        assert_eq!(json["code"], "memory-scope-invalid");
        let (status, _, json) = send(&api.router, request("?project=NOPE")).await;
        assert_eq!(status, 422);
        assert_eq!(json["code"], "memory-scope-invalid");
    }
}
