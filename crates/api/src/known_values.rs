use axum::Json;
use axum::extract::State;
use nullradix_app::known_values::BoardValues;
use nullradix_domain::{EFFORT_LEVELS, Id, MODEL_ALIASES, PERMISSION_MODES};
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
    pub note_labels: Vec<String>,
}

impl From<BoardValues> for BoardKnownValues {
    fn from(values: BoardValues) -> Self {
        Self {
            labels: values.labels,
            assignees: values.assignees,
            target_branches: values.target_branches,
            note_labels: values.note_labels,
        }
    }
}

/// Values the questions of a project hold, sorted and without repeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectKnownValues {
    pub question_tags: Vec<String>,
}

/// Labels of every board and the values Claude Code knows for model, effort and permission mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnownValues {
    pub labels: Vec<String>,
    /// Labels the dispatcher reads, such as `profile:large` or `model:opus`.
    pub label_keywords: Vec<String>,
    /// Aliases; full names `claude-...` are taken as well.
    pub models: Vec<String>,
    pub efforts: Vec<String>,
    pub permission_modes: Vec<String>,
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
    let question_tags = state
        .known_values
        .question_tags(Id::from_uuid(path.project_id))
        .await?;
    Ok(Json(ProjectKnownValues { question_tags }))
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
    Ok(Json(KnownValues {
        labels: state.known_values.ticket_labels().await?,
        label_keywords: state.known_values.label_keywords().await?,
        models: owned(&MODEL_ALIASES),
        efforts: owned(&EFFORT_LEVELS),
        permission_modes: owned(&PERMISSION_MODES),
    }))
}
