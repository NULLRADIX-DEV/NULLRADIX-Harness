use axum::Json;
use axum::extract::State;
use nullradix_app::known_values::{BoardValues, KeyValues, ProjectValues, Titled};
use nullradix_domain::{Id, PERMISSION_MODES};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{ApiError, ApiPath, ApiState, Problem};

/// Values the tickets and notes of a board hold, each list sorted and without repeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BoardKnownValues {
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub target_branches: Vec<String>,
    pub specs: Vec<String>,
    pub note_labels: Vec<String>,
}

impl From<BoardValues> for BoardKnownValues {
    fn from(values: BoardValues) -> Self {
        Self {
            labels: values.labels,
            assignees: values.assignees,
            target_branches: values.target_branches,
            specs: values.specs,
            note_labels: values.note_labels,
        }
    }
}

/// A ticket or question key with the title it is known by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TitledKeyDto {
    pub key: String,
    pub title: String,
}

impl From<Titled> for TitledKeyDto {
    fn from(titled: Titled) -> Self {
        Self {
            key: titled.key,
            title: titled.title,
        }
    }
}

/// Values the tickets and questions of a project hold; keys newest first, 1000 each at most.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectKnownValues {
    /// Sorted and without repeats.
    pub question_tags: Vec<String>,
    pub tickets: Vec<TitledKeyDto>,
    pub questions: Vec<TitledKeyDto>,
}

impl From<ProjectValues> for ProjectKnownValues {
    fn from(values: ProjectValues) -> Self {
        Self {
            question_tags: values.question_tags,
            tickets: values.tickets.into_iter().map(TitledKeyDto::from).collect(),
            questions: values
                .questions
                .into_iter()
                .map(TitledKeyDto::from)
                .collect(),
        }
    }
}

/// Labels of every board and the values the dispatcher settings take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnownValues {
    pub labels: Vec<String>,
    /// Labels the dispatcher reads, such as `profile:large` or `model:opus`.
    pub label_keywords: Vec<String>,
    /// Aliases the stored settings take, Fable only once it is allowed; full names work as well.
    pub models: Vec<String>,
    pub permission_modes: Vec<String>,
    /// Tool names for the allowed tools, such as `Read` or `Bash(git diff:*)`.
    pub tools: Vec<String>,
}

/// Ticket and question keys of every project, newest first, 1000 each at most.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnownKeys {
    pub tickets: Vec<TitledKeyDto>,
    pub questions: Vec<TitledKeyDto>,
}

impl From<KeyValues> for KnownKeys {
    fn from(values: KeyValues) -> Self {
        Self {
            tickets: values.tickets.into_iter().map(TitledKeyDto::from).collect(),
            questions: values
                .questions
                .into_iter()
                .map(TitledKeyDto::from)
                .collect(),
        }
    }
}

/// Branch names of the board's repository on the local runner, sorted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BranchList {
    pub items: Vec<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct BoardValuesPath {
    /// Project id.
    project_id: Uuid,
    /// Board id.
    board_id: Uuid,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct ProjectValuesPath {
    /// Project id.
    project_id: Uuid,
}

fn owned(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/boards/{boardId}/known-values",
    tag = "known-values",
    params(BoardValuesPath),
    responses(
        (status = 200, body = BoardKnownValues),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn board_known_values(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<BoardValuesPath>,
) -> Result<Json<BoardKnownValues>, ApiError> {
    let values = state
        .known_values
        .board(Id::from_uuid(path.project_id), Id::from_uuid(path.board_id))
        .await?;
    Ok(Json(values.into()))
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/boards/{boardId}/branches",
    tag = "known-values",
    params(BoardValuesPath),
    responses(
        (status = 200, description = "Empty without a repository or a checkout", body = BranchList),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, description = "`network-path-refused` for a checkout on an unlisted share, `git-failed` when git cannot read it", body = Problem),
    )
)]
pub(crate) async fn board_branches(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<BoardValuesPath>,
) -> Result<Json<BranchList>, ApiError> {
    let items = state
        .boards
        .branches(Id::from_uuid(path.project_id), Id::from_uuid(path.board_id))
        .await?;
    Ok(Json(BranchList { items }))
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/known-values",
    tag = "known-values",
    params(ProjectValuesPath),
    responses(
        (status = 200, body = ProjectKnownValues),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn project_known_values(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<ProjectValuesPath>,
) -> Result<Json<ProjectKnownValues>, ApiError> {
    let values = state
        .known_values
        .project(Id::from_uuid(path.project_id))
        .await?;
    Ok(Json(values.into()))
}

#[utoipa::path(
    get,
    path = "/known-keys",
    tag = "known-values",
    responses((status = 200, body = KnownKeys), (status = 401, body = Problem))
)]
pub(crate) async fn known_keys(State(state): State<ApiState>) -> Result<Json<KnownKeys>, ApiError> {
    Ok(Json(state.known_values.keys().await?.into()))
}

#[utoipa::path(
    get,
    path = "/known-values",
    tag = "known-values",
    responses((status = 200, body = KnownValues), (status = 401, body = Problem))
)]
pub(crate) async fn known_values(
    State(state): State<ApiState>,
) -> Result<Json<KnownValues>, ApiError> {
    let dispatcher = state.known_values.dispatcher().await?;
    Ok(Json(KnownValues {
        labels: state.known_values.ticket_labels().await?,
        label_keywords: dispatcher.label_keywords,
        models: dispatcher.models,
        permission_modes: owned(&PERMISSION_MODES),
        tools: dispatcher.tools,
    }))
}
