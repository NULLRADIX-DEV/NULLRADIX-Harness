//! Open questions of a document: a run finds them, the person creates the ones they want.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use nullradix_app::auth::decision_needs_person;
use nullradix_app::docs::{QuestionDraftFailure, QuestionDraftState, QuestionDraftView};
use nullradix_domain::Id;
use nullradix_domain::doc_draft::DraftSource;
use nullradix_domain::question_draft::{DroppedQuestion, QuestionDraft};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent};
use crate::docs::DocsPath;
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiState, Problem};

/// Largest body of the question draft routes: a path and a little JSON fit with room.
pub(crate) const QUESTION_DRAFT_BODY_MAX: usize = 8 * 1024;

/// How far a question draft run has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum QuestionDraftStateDto {
    Running,
    Ready,
    Failed,
    Cancelled,
}

impl From<QuestionDraftState> for QuestionDraftStateDto {
    fn from(state: QuestionDraftState) -> Self {
        match state {
            QuestionDraftState::Running => Self::Running,
            QuestionDraftState::Ready => Self::Ready,
            QuestionDraftState::Failed => Self::Failed,
            QuestionDraftState::Cancelled => Self::Cancelled,
        }
    }
}

/// Where in the document a question stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuestionSourceDto {
    /// The heading above the question, if it has one.
    pub heading: Option<String>,
    /// From 1.
    pub start_line: u32,
    /// Included.
    pub end_line: u32,
}

fn line_number(line: usize) -> u32 {
    u32::try_from(line).unwrap_or(u32::MAX)
}

impl From<DraftSource> for QuestionSourceDto {
    fn from(source: DraftSource) -> Self {
        Self {
            heading: source.heading,
            start_line: line_number(source.start_line),
            end_line: line_number(source.end_line),
        }
    }
}

/// One open question Claude found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuestionDraftItemDto {
    /// 1 to 400 characters.
    pub title: String,
    /// Empty when Claude gave none; at most 19337 characters, so the source line fits a question.
    pub description: String,
    /// Null when Claude named no usable place.
    pub source: Option<QuestionSourceDto>,
}

impl From<QuestionDraft> for QuestionDraftItemDto {
    fn from(draft: QuestionDraft) -> Self {
        Self {
            title: draft.title,
            description: draft.description,
            source: draft.source.map(QuestionSourceDto::from),
        }
    }
}

/// Something of the answer that was left out or changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DroppedQuestionDto {
    /// 0-based position in the answer of the model.
    pub index: usize,
    pub reason: String,
}

impl From<DroppedQuestion> for DroppedQuestionDto {
    fn from(dropped: DroppedQuestion) -> Self {
        Self {
            index: dropped.index,
            reason: dropped.reason,
        }
    }
}

/// Why a question draft run gave no drafts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuestionDraftFailureDto {
    /// `question-draft-run-failed` or `question-draft-answer-invalid`.
    pub code: String,
    pub message: String,
}

impl From<QuestionDraftFailure> for QuestionDraftFailureDto {
    fn from(failure: QuestionDraftFailure) -> Self {
        Self {
            code: failure.code.to_owned(),
            message: failure.message,
        }
    }
}

/// A question draft run; `drafts` and `dropped` hold something only once it is `ready`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuestionDraftDto {
    pub run_id: Uuid,
    pub board_id: Uuid,
    /// The document the run reads.
    pub path: String,
    pub state: QuestionDraftStateDto,
    pub drafts: Vec<QuestionDraftItemDto>,
    pub dropped: Vec<DroppedQuestionDto>,
    pub failure: Option<QuestionDraftFailureDto>,
}

impl From<QuestionDraftView> for QuestionDraftDto {
    fn from(view: QuestionDraftView) -> Self {
        Self {
            run_id: view.run.as_uuid(),
            board_id: view.board.as_uuid(),
            path: view.path,
            state: view.state.into(),
            drafts: view
                .drafts
                .into_iter()
                .map(QuestionDraftItemDto::from)
                .collect(),
            dropped: view
                .dropped
                .into_iter()
                .map(DroppedQuestionDto::from)
                .collect(),
            failure: view.failure.map(QuestionDraftFailureDto::from),
        }
    }
}

/// The document to find the open questions of.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartQuestionDrafts {
    /// Relative to the checkout; any document of the board.
    pub path: String,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct QuestionDraftPath {
    /// Id of the question draft run.
    run_id: Uuid,
}

#[utoipa::path(
    post,
    path = "/projects/{projectId}/boards/{boardId}/docs/question-drafts",
    tag = "docs",
    params(DocsPath),
    request_body = StartQuestionDrafts,
    responses(
        (status = 202, description = "The run lists the open questions of the document", body = QuestionDraftDto,
            headers(("Location" = String, description = "URL of the question draft"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` for a path that is no document of the board or is gone", body = Problem),
        (status = 409, description = "`question-draft-running`: the board has a running question draft; `dispatch-no-account`: no Claude account is free; `codex-unavailable`: the profile runs Codex, which cannot run yet", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-too-large`: over 2 MiB or over 200000 characters, `doc-path-too-long` with the field `path`, `input-invalid`: an unknown field, a body over its limit or one that is not the expected JSON, `path-invalid` for an id that is no UUID, `dispatch-profile-unknown`: the planning profile is gone, `run-program-invalid`, `run-cwd-invalid` or `run-timeout-invalid`: the daemon settings give no usable call", body = Problem),
        (status = 503, description = "The runner could not start it", body = Problem),
    )
)]
pub(crate) async fn start_question_drafts(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<DocsPath>,
    ApiJson(input): ApiJson<StartQuestionDrafts>,
) -> Result<(StatusCode, HeaderMap, Json<QuestionDraftDto>), ApiError> {
    refuse_agent(context, || decision_needs_person("finding open questions"))?;
    let started = state
        .question_drafts
        .start(
            Id::from_uuid(path.project_id),
            Id::from_uuid(path.board_id),
            &input.path,
        )
        .await?;
    let draft = QuestionDraftDto::from(started);
    let mut headers = HeaderMap::new();
    if let Ok(value) =
        HeaderValue::from_str(&format!("{API_PREFIX}/question-drafts/{}", draft.run_id))
    {
        headers.insert(header::LOCATION, value);
    }
    Ok((StatusCode::ACCEPTED, headers, Json(draft)))
}

#[utoipa::path(
    get,
    path = "/question-drafts/{runId}",
    tag = "docs",
    params(QuestionDraftPath),
    responses(
        (status = 200, description = "The state and, once `ready`, the drafts and what was left out", body = QuestionDraftDto),
        (status = 401, body = Problem),
        (status = 404, description = "`question-draft-not-found`: no such run, or not a question draft run", body = Problem),
        (status = 422, description = "`path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn get_question_draft(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<QuestionDraftPath>,
) -> Result<Json<QuestionDraftDto>, ApiError> {
    let view = state
        .question_drafts
        .read(Id::from_uuid(path.run_id))
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    delete,
    path = "/question-drafts/{runId}",
    tag = "docs",
    params(QuestionDraftPath),
    responses(
        (status = 204, description = "The run was asked to stop"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`question-draft-not-found`", body = Problem),
        (status = 409, description = "`run-finished`: the run has ended", body = Problem),
        (status = 422, description = "`path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn cancel_question_draft(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<QuestionDraftPath>,
) -> Result<StatusCode, ApiError> {
    refuse_agent(context, || decision_needs_person("finding open questions"))?;
    state
        .question_drafts
        .cancel(Id::from_uuid(path.run_id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};

    use super::QUESTION_DRAFT_BODY_MAX;
    use crate::tests::{TestApi, bearer, in_run, in_session, send, test_api};

    const SPEC: &str = "docs/superpowers/specs/a.md";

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

    /// A board whose checkout holds `SPEC`; the answer is the base of its docs routes and its id.
    async fn board_with_spec(api: &TestApi, dir: &nullradix_testkit::TestDir) -> (String, String) {
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        git(dir.path(), &["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(dir.path().join("docs/superpowers/specs")).unwrap();
        std::fs::write(dir.path().join(SPEC), "# One\nWhich store?\n").unwrap();
        api.boards
            .set_repository(
                project.id(),
                board.id(),
                api.runners.local().id(),
                &dir.path().to_string_lossy(),
                board.version(),
            )
            .await
            .unwrap();
        (
            format!(
                "/api/v1/projects/{}/boards/{}/docs",
                project.id().as_uuid(),
                board.id().as_uuid()
            ),
            board.id().to_string(),
        )
    }

    async fn call(
        request: axum::http::request::Builder,
        api: &TestApi,
        body: Option<Value>,
    ) -> (u16, Value) {
        let request = bearer(request, &api.token)
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    /// POSTs `text` as it is, so a test controls the bytes of the body.
    async fn post_raw(api: &TestApi, url: &str, text: String) -> (u16, Value) {
        let request = bearer(Request::post(url), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(text))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    async fn runs(api: &TestApi) -> Value {
        let (_, list) = call(Request::get("/api/v1/runs"), api, None).await;
        list["items"].clone()
    }

    #[tokio::test]
    async fn agents_cannot_start_or_cancel_a_question_draft() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (base, _) = board_with_spec(&api, &dir).await;
        for context in [in_run, in_session] {
            let (status, problem) = call(
                context(Request::post(format!("{base}/question-drafts"))),
                &api,
                Some(json!({ "path": SPEC })),
            )
            .await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (403, Some("decision-needs-person"))
            );
            let id = uuid::Uuid::now_v7();
            let (status, problem) = call(
                context(Request::delete(format!("/api/v1/question-drafts/{id}"))),
                &api,
                None,
            )
            .await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (403, Some("decision-needs-person"))
            );
        }
        assert_eq!(runs(&api).await, json!([]));
    }

    #[tokio::test]
    async fn the_body_the_document_and_the_run_are_checked() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (base, _) = board_with_spec(&api, &dir).await;
        let url = format!("{base}/question-drafts");
        for body in [json!({ "path": SPEC, "extra": true }), json!({})] {
            let (status, problem) = call(Request::post(url.as_str()), &api, Some(body)).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (422, Some("input-invalid"))
            );
        }
        for path in [
            "docs/superpowers/specs/none.md",
            "../secret.md",
            "not a path",
        ] {
            let (status, problem) = call(
                Request::post(url.as_str()),
                &api,
                Some(json!({ "path": path })),
            )
            .await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (404, Some("doc-not-found")),
                "{path}"
            );
        }
        let long = format!("docs/superpowers/specs/{}.md", "a".repeat(140));
        std::fs::write(dir.path().join(&long), "# Long\n").unwrap();
        let (status, problem) = call(
            Request::post(url.as_str()),
            &api,
            Some(json!({ "path": long })),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("doc-path-too-long"))
        );
        assert_eq!(problem["errors"][0]["field"], "path");
        let id = uuid::Uuid::now_v7();
        for request in [
            Request::get(format!("/api/v1/question-drafts/{id}")),
            Request::delete(format!("/api/v1/question-drafts/{id}")),
        ] {
            let (status, problem) = call(request, &api, None).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (404, Some("question-draft-not-found"))
            );
        }
        assert_eq!(runs(&api).await, json!([]));
    }

    #[tokio::test]
    async fn a_token_cannot_start_a_run_labelled_like_a_question_draft() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (_, board) = board_with_spec(&api, &dir).await;
        let run = json!({
            "label": format!("question-draft {board} {SPEC}"),
            "program": "echo",
            "cwd": std::env::temp_dir(),
        });
        let (status, problem) = call(Request::post("/api/v1/runs"), &api, Some(run)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("run-label-reserved"))
        );
        assert_eq!(runs(&api).await, json!([]));
    }

    #[tokio::test]
    async fn a_token_reads_a_question_draft_and_a_finished_one_cannot_be_cancelled() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (base, board) = board_with_spec(&api, &dir).await;
        // the test runner cannot start anything, so the run is recorded as failed
        std::fs::create_dir_all(api.runs_dir.path().join("drafts")).unwrap();
        let (status, _) = call(
            Request::post(format!("{base}/question-drafts")),
            &api,
            Some(json!({ "path": SPEC })),
        )
        .await;
        assert_eq!(status, 503);
        let list = runs(&api).await;
        let id = list[0]["id"].as_str().unwrap();
        assert_eq!(list[0]["label"], format!("question-draft {board} {SPEC}"));
        let path = format!("/api/v1/question-drafts/{id}");
        let (status, draft) = call(Request::get(path.as_str()), &api, None).await;
        assert_eq!(status, 200, "{draft}");
        assert_eq!(draft["state"], "failed");
        assert_eq!(draft["boardId"], board);
        assert_eq!(draft["path"], SPEC);
        assert_eq!(draft["failure"]["code"], "question-draft-run-failed");
        assert_eq!(draft["drafts"], json!([]));
        let (status, problem) = call(Request::delete(path.as_str()), &api, None).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (409, Some("run-finished"))
        );
    }

    #[tokio::test]
    async fn a_body_over_the_limit_is_refused_and_one_at_the_limit_is_read() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (base, _) = board_with_spec(&api, &dir).await;
        let url = format!("{base}/question-drafts");
        let body = |size: usize| {
            let head = format!(r#"{{"path":"{SPEC}"}}"#);
            format!("{head}{}", " ".repeat(size - head.len()))
        };

        let over = body(QUESTION_DRAFT_BODY_MAX + 1);
        // like the other doc routes, ApiJson renders the limit as 422 input-invalid
        let (status, problem) = post_raw(&api, &url, over).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("input-invalid"))
        );
        assert_eq!(runs(&api).await, json!([]));

        std::fs::create_dir_all(api.runs_dir.path().join("drafts")).unwrap();
        let (status, problem) = post_raw(&api, &url, body(QUESTION_DRAFT_BODY_MAX)).await;
        // the test runner cannot start anything: the body passed the limit and the checks
        assert_eq!(status, 503, "{problem}");
        assert_eq!(runs(&api).await.as_array().unwrap().len(), 1);
    }
}
