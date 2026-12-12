//! The context preview of a project: what a session and a run get from the memory.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::HeaderMap;
use nullradix_app::memory::{ContextBudget, ContextPreview, ContextText};
use nullradix_domain::{
    CONTEXT_BUDGET_DEFAULT, CONTEXT_BUDGET_MAX, CONTEXT_BUDGET_MIN, ContextPart, Id, PartForm,
    Project,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::AgentContext;
use crate::memory::{MemoryKindDto, actor};
use crate::{ApiError, ApiJson, ApiPath, ApiState, Problem};

/// How an entry reaches the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ContextFormDto {
    /// Title, body, why and how to apply.
    Full,
    /// One line of the compact index.
    Line,
}

/// One entry of a text with the room it takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContextPartDto {
    pub id: Uuid,
    pub kind: MemoryKindDto,
    pub title: String,
    pub form: ContextFormDto,
    /// Estimated tokens, one per four characters.
    pub tokens: u32,
}

impl From<ContextPart> for ContextPartDto {
    fn from(part: ContextPart) -> Self {
        Self {
            id: part.id.as_uuid(),
            kind: part.kind.into(),
            title: part.title,
            form: match part.form {
                PartForm::Full => ContextFormDto::Full,
                PartForm::Line => ContextFormDto::Line,
            },
            tokens: u32::try_from(part.tokens).unwrap_or(u32::MAX),
        }
    }
}

/// One text a start of work gets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContextTextDto {
    /// Exactly what is handed over; empty when nothing is.
    pub text: String,
    /// Estimated tokens of the text, one per four characters.
    pub tokens: u32,
    /// UTF-16 units for a session, bytes for a run.
    pub size: u32,
    /// The most `size` may be.
    pub limit: u32,
    /// Entries shown in full.
    pub full: u32,
    /// Entries shown as one index line.
    pub lines: u32,
    /// Entries that fit neither way.
    pub left_out: u32,
    /// The parts taking the most tokens, largest first.
    pub largest: Vec<ContextPartDto>,
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl From<ContextText> for ContextTextDto {
    fn from(text: ContextText) -> Self {
        Self {
            text: text.text,
            tokens: count(text.tokens),
            size: count(text.size),
            limit: count(text.limit),
            full: count(text.full),
            lines: count(text.lines),
            left_out: count(text.left_out),
            largest: text.largest.into_iter().map(Into::into).collect(),
        }
    }
}

/// The tokens the full entries of a project's context may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContextBudgetDto {
    /// The budget in force.
    pub tokens: u32,
    /// False while the default applies.
    pub custom: bool,
    pub default: u32,
    pub min: u32,
    pub max: u32,
}

impl From<ContextBudget> for ContextBudgetDto {
    fn from(budget: ContextBudget) -> Self {
        Self {
            tokens: count(budget.tokens),
            custom: budget.custom,
            default: count(CONTEXT_BUDGET_DEFAULT),
            min: count(CONTEXT_BUDGET_MIN),
            max: count(CONTEXT_BUDGET_MAX),
        }
    }
}

/// What a session and a run of a project get right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContextPreviewDto {
    pub project_id: Uuid,
    pub budget: ContextBudgetDto,
    /// The hint lines and the Memory section; a real start adds the code map hint on top.
    pub session: ContextTextDto,
    /// The Memory section a run prompt carries, without board entries.
    pub run: ContextTextDto,
}

impl From<ContextPreview> for ContextPreviewDto {
    fn from(preview: ContextPreview) -> Self {
        Self {
            project_id: preview.project.as_uuid(),
            budget: preview.budget.into(),
            session: preview.session.into(),
            run: preview.run.into(),
        }
    }
}

/// Sets or clears the budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetContextBudget {
    /// Tokens for the full entries; `null` goes back to the default, the key itself is required.
    #[serde(deserialize_with = "Option::deserialize")]
    #[schema(required = true, nullable = true)]
    pub budget: Option<u32>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct ContextPath {
    /// Id of the project.
    project: Uuid,
}

#[utoipa::path(
    get,
    path = "/memory/context/{project}",
    tag = "memory",
    params(ContextPath),
    responses(
        (status = 200, description = "What a session and a run of the project get; only the person reads it", body = ContextPreviewDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`", body = Problem),
    )
)]
pub(crate) async fn memory_context_preview(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<ContextPath>,
) -> Result<Json<ContextPreviewDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let preview = state
        .memory
        .context_preview(&person, Id::<Project>::from_uuid(path.project))
        .await?;
    Ok(Json(preview.into()))
}

#[utoipa::path(
    put,
    path = "/memory/context/{project}/budget",
    tag = "memory",
    params(ContextPath),
    request_body = SetContextBudget,
    responses(
        (status = 200, description = "The budget in force now", body = ContextBudgetDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`", body = Problem),
        (status = 422, description = "`memory-budget-invalid`: outside the range", body = Problem),
    )
)]
pub(crate) async fn set_memory_context_budget(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<ContextPath>,
    ApiJson(input): ApiJson<SetContextBudget>,
) -> Result<Json<ContextBudgetDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let budget = state
        .memory
        .set_context_budget(
            &person,
            Id::<Project>::from_uuid(path.project),
            input.budget.map(|tokens| tokens as usize),
        )
        .await?;
    Ok(Json(budget.into()))
}
