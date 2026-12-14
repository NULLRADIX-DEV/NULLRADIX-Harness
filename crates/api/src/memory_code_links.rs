//! Code links of memory entries: list, add and remove.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use nullradix_app::AppError;
use nullradix_app::memory::CodeLinkInput;
use nullradix_domain::{CodeLink, MemoryLinkKind, Timestamp};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::AgentContext;
use crate::memory::{MemoryDto, actor};
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryCodeLinkKindDto {
    /// A whole file of the code map.
    File,
    /// A definition in a file of the code map.
    Symbol,
}

impl MemoryCodeLinkKindDto {
    const fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Symbol => "symbol",
        }
    }
}

/// One link of an entry to the code; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCodeLinkDto {
    /// Id of the link, for removing it.
    pub id: i64,
    pub repository_id: Uuid,
    pub kind: MemoryCodeLinkKindDto,
    /// Path of the file in the repository.
    pub path: String,
    /// Qualified name of the symbol; none for a file.
    pub symbol: Option<String>,
    /// The file hash, or the body hash of the symbol, as the link last saw it.
    pub fingerprint: String,
    /// Since when the target has been gone from the code map.
    pub missing_at: Option<i64>,
    /// When an index run last found the target changed.
    pub changed_at: Option<i64>,
    pub created_at: i64,
}

impl From<CodeLink> for MemoryCodeLinkDto {
    fn from(link: CodeLink) -> Self {
        Self {
            id: link.id.value(),
            repository_id: link.repository.as_uuid(),
            kind: match link.target.kind() {
                MemoryLinkKind::Symbol => MemoryCodeLinkKindDto::Symbol,
                MemoryLinkKind::File | MemoryLinkKind::Supersedes => MemoryCodeLinkKindDto::File,
            },
            path: link.target.path().to_owned(),
            symbol: link.target.symbol().map(str::to_owned),
            fingerprint: link.fingerprint,
            missing_at: link.missing_at.map(Timestamp::as_millis),
            changed_at: link.changed_at.map(Timestamp::as_millis),
            created_at: link.created_at.as_millis(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MemoryCodeLinkList {
    /// Oldest first.
    pub items: Vec<MemoryCodeLinkDto>,
}

/// A new link, to a file or to a symbol that is in the code map now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddMemoryCodeLink {
    /// The version the entry has now, as for every edit.
    pub version: i64,
    /// A repository of the project of the entry.
    pub repository_id: Uuid,
    pub kind: MemoryCodeLinkKindDto,
    /// Path of the file in the repository, with forward slashes; at most 1000 characters.
    pub path: String,
    /// Qualified name of the symbol, as the code map shows it; only for kind `symbol`.
    pub symbol: Option<String>,
}

/// The link that was made and the entry it went to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MemoryCodeLinkAdded {
    pub link: MemoryCodeLinkDto,
    pub entry: MemoryDto,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct MemoryCodeLinksPath {
    /// Id of the entry.
    id: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct MemoryCodeLinkPath {
    /// Id of the entry.
    id: String,
    /// Id of the link.
    link: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct RemoveMemoryCodeLinkQuery {
    /// Version of the entry the removal is based on.
    version: i64,
}

#[utoipa::path(
    get,
    path = "/memory/{id}/code-links",
    tag = "memory",
    params(MemoryCodeLinksPath),
    responses(
        (status = 200, body = MemoryCodeLinkList),
        (status = 401, body = Problem),
        (status = 404, description = "No such entry, or one that is not in force and read by an agent", body = Problem),
    )
)]
pub(crate) async fn list_memory_code_links(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryCodeLinksPath>,
) -> Result<Json<MemoryCodeLinkList>, ApiError> {
    let links = state
        .memory
        .code_links(&actor(&state, context, &headers).await?, &path.id)
        .await?;
    Ok(Json(MemoryCodeLinkList {
        items: links.into_iter().map(Into::into).collect(),
    }))
}

#[utoipa::path(
    post,
    path = "/memory/{id}/code-links",
    tag = "memory",
    params(MemoryCodeLinksPath),
    request_body = AddMemoryCodeLink,
    responses(
        (status = 201, body = MemoryCodeLinkAdded,
            headers(("Location" = String, description = "URL of the links of the entry"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, `memory-state-conflict` for a rejected entry, `memory-code-link-exists`, or `memory-code-link-not-ready` for a symbol the code map has no body hash of yet", body = Problem),
        (status = 422, description = "Bad field; `memory-code-link-scope` for an entry of General; `memory-code-links-full` past 50 links; `memory-code-link-repository` for a repository of another project; `memory-code-link-target-missing` for a path or symbol that is not in the code map", body = Problem),
    )
)]
pub(crate) async fn add_memory_code_link(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryCodeLinksPath>,
    ApiJson(input): ApiJson<AddMemoryCodeLink>,
) -> Result<(StatusCode, HeaderMap, Json<MemoryCodeLinkAdded>), ApiError> {
    let request = CodeLinkInput {
        repository: input.repository_id.to_string(),
        kind: input.kind.name().to_owned(),
        path: input.path,
        symbol: input.symbol,
    };
    let added = state
        .memory
        .add_code_link(
            &actor(&state, context, &headers).await?,
            &path.id,
            &request,
            AppError::client_version(input.version)?,
        )
        .await?;
    let entry = MemoryDto::from(added.view);
    let mut response = HeaderMap::new();
    let location = format!("{API_PREFIX}/memory/{}/code-links", entry.id);
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.insert(header::LOCATION, value);
    }
    let body = MemoryCodeLinkAdded {
        link: added.link.into(),
        entry,
    };
    Ok((StatusCode::CREATED, response, Json(body)))
}

#[utoipa::path(
    delete,
    path = "/memory/{id}/code-links/{link}",
    tag = "memory",
    params(MemoryCodeLinkPath, RemoveMemoryCodeLinkQuery),
    responses(
        (status = 200, description = "The entry without the link", body = MemoryDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, description = "No such entry, or `memory-code-link-not-found`", body = Problem),
        (status = 409, description = "Stale version, or `memory-state-conflict` for a rejected entry", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn remove_memory_code_link(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryCodeLinkPath>,
    ApiQuery(query): ApiQuery<RemoveMemoryCodeLinkQuery>,
) -> Result<Json<MemoryDto>, ApiError> {
    let view = state
        .memory
        .remove_code_link(
            &actor(&state, context, &headers).await?,
            &path.id,
            path.link,
            AppError::client_version(query.version)?,
        )
        .await?;
    Ok(Json(view.into()))
}
