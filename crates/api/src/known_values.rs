use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use nullradix_app::boards::CreatedBranch;
use nullradix_app::known_values::{BoardValues, KeyValues, ProjectValues, Titled};
use nullradix_domain::{CodexModel, Id, PERMISSION_MODES};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiState, Problem};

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
    /// The Codex model list of the Codex accounts; empty without one.
    pub codex_models: Vec<CodexModelDto>,
    pub permission_modes: Vec<String>,
    /// Tool names for the allowed tools, such as `Read` or `Bash(git diff:*)`.
    pub tools: Vec<String>,
}

/// A model Codex offers, with the effort levels it takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodexModelDto {
    pub slug: String,
    pub name: String,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
}

impl From<CodexModel> for CodexModelDto {
    fn from(model: CodexModel) -> Self {
        Self {
            slug: model.slug,
            name: model.name,
            efforts: model.efforts,
            default_effort: model.default_effort,
        }
    }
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

/// The target branch to make locally in the board's repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewBranch {
    /// Trimmed before use; the rules of a ticket's target branch apply.
    pub name: String,
}

/// A branch made or found by a create call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatedBranchDto {
    /// The trimmed name.
    pub name: String,
    /// False when a local branch of that name was there already.
    pub created: bool,
    /// `origin/<name>`, the checked-out branch or a short hash; none when it existed.
    pub from: Option<String>,
}

impl From<CreatedBranch> for CreatedBranchDto {
    fn from(branch: CreatedBranch) -> Self {
        Self {
            name: branch.name,
            created: branch.created,
            from: branch.from,
        }
    }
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
    post,
    path = "/projects/{projectId}/boards/{boardId}/branches",
    tag = "known-values",
    params(BoardValuesPath),
    request_body = NewBranch,
    responses(
        (status = 201, description = "Made just now", body = CreatedBranchDto,
            headers(("Location" = String, description = "URL of the branch list"))),
        (status = 200, description = "A local branch of that name was there already", body = CreatedBranchDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`", body = Problem),
        (status = 422, description = "`branch-name-empty`, `target-branch-invalid`, `value-too-long`, `board-repository-missing`, `checkout-missing`, `no-commit`, `branch-case-clash`, `network-path-refused`, `git-failed`", body = Problem),
        (status = 503, description = "`runner-unreachable`", body = Problem),
    )
)]
pub(crate) async fn create_board_branch(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<BoardValuesPath>,
    ApiJson(input): ApiJson<NewBranch>,
) -> Result<(StatusCode, HeaderMap, Json<CreatedBranchDto>), ApiError> {
    let branch = CreatedBranchDto::from(
        state
            .boards
            .create_branch(
                Id::from_uuid(path.project_id),
                Id::from_uuid(path.board_id),
                &input.name,
            )
            .await?,
    );
    Ok(branch_reply(path.project_id, path.board_id, branch))
}

/// 201 with the branch list as `Location` for a new branch, 200 for one that existed.
fn branch_reply(
    project: Uuid,
    board: Uuid,
    branch: CreatedBranchDto,
) -> (StatusCode, HeaderMap, Json<CreatedBranchDto>) {
    let mut headers = HeaderMap::new();
    if !branch.created {
        return (StatusCode::OK, headers, Json(branch));
    }
    let location = format!("{API_PREFIX}/projects/{project}/boards/{board}/branches");
    if let Ok(value) = HeaderValue::from_str(&location) {
        headers.insert(header::LOCATION, value);
    }
    (StatusCode::CREATED, headers, Json(branch))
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
        codex_models: dispatcher
            .codex_models
            .into_iter()
            .map(CodexModelDto::from)
            .collect(),
        permission_modes: owned(&PERMISSION_MODES),
        tools: dispatcher.tools,
    }))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::json;

    use super::*;
    use crate::tests::{bearer, send, test_api};

    fn git(dir: &std::path::Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn branch(created: bool) -> CreatedBranchDto {
        CreatedBranchDto {
            name: String::from("release/1"),
            created,
            from: created.then(|| String::from("main")),
        }
    }

    #[test]
    fn only_a_new_branch_names_the_list_as_its_location() {
        let (project, board) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        let (status, headers, _) = branch_reply(project, board, branch(true));
        assert_eq!(status, StatusCode::CREATED);
        let list = format!("/api/v1/projects/{project}/boards/{board}/branches");
        assert_eq!(headers[header::LOCATION], list.as_str());
        let (status, headers, _) = branch_reply(project, board, branch(false));
        assert_eq!(status, StatusCode::OK);
        assert!(headers.is_empty());
    }

    #[tokio::test]
    async fn a_new_branch_answers_201_with_the_list_and_an_existing_one_200() {
        let api = test_api().await;
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        let dir = nullradix_testkit::tempdir();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        git(dir.path(), &["commit", "-q", "--allow-empty", "-m", "base"]);
        let runner = api.runners.local().id();
        api.boards
            .set_repository(
                project.id(),
                board.id(),
                runner,
                &dir.path().to_string_lossy(),
                board.version(),
            )
            .await
            .unwrap();
        let list = format!(
            "/api/v1/projects/{}/boards/{}/branches",
            project.id().as_uuid(),
            board.id().as_uuid()
        );
        let post = |body: serde_json::Value| {
            bearer(Request::post(list.as_str()), &api.token)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };

        let (status, _, made) = send(&api.router, post(json!({ "name": " release/1 " }))).await;
        assert_eq!(status, 201);
        assert_eq!(
            made,
            json!({ "name": "release/1", "created": true, "from": "main" })
        );

        let (status, _, again) = send(&api.router, post(json!({ "name": "release/1" }))).await;
        assert_eq!(status, 200);
        assert_eq!(
            again,
            json!({ "name": "release/1", "created": false, "from": null })
        );

        let request = bearer(Request::get(list.as_str()), &api.token)
            .body(Body::empty())
            .unwrap();
        let (_, _, listed) = send(&api.router, request).await;
        assert_eq!(listed["items"], json!(["main", "release/1"]));

        for body in [json!({}), json!({ "name": "x", "extra": 1 })] {
            let (status, _, problem) = send(&api.router, post(body)).await;
            assert_eq!(
                (status.as_u16(), problem["code"].as_str()),
                (422, Some("input-invalid"))
            );
        }
        let (status, _, problem) = send(&api.router, post(json!({ "name": "a b" }))).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("target-branch-invalid"))
        );
    }
}
