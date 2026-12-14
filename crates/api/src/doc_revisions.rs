//! Revising lines of a document with Claude: a run proposes new text, the person applies it.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use nullradix_app::auth::decision_needs_person;
use nullradix_app::docs::{
    NewRevision, RevisionFailure, RevisionStart, RevisionState, RevisionView,
};
use nullradix_domain::Id;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent};
use crate::docs::{DocsPath, line_of};
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiState, Problem};

/// Largest body of the revision routes: 4000 characters escaped, a path and a hash fit with room.
pub(crate) const REVISION_BODY_MAX: usize = 64 * 1024;

/// How far a revision run has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DocRevisionStateDto {
    Running,
    Ready,
    Failed,
    Cancelled,
}

impl From<RevisionState> for DocRevisionStateDto {
    fn from(state: RevisionState) -> Self {
        match state {
            RevisionState::Running => Self::Running,
            RevisionState::Ready => Self::Ready,
            RevisionState::Failed => Self::Failed,
            RevisionState::Cancelled => Self::Cancelled,
        }
    }
}

/// Why a revision run gave no proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocRevisionFailureDto {
    /// `doc-revision-run-failed` or `doc-revision-answer-invalid`.
    pub code: String,
    pub message: String,
}

impl From<RevisionFailure> for DocRevisionFailureDto {
    fn from(failure: RevisionFailure) -> Self {
        Self {
            code: failure.code.to_owned(),
            message: failure.message,
        }
    }
}

/// A revision run; a start fills `path`, the lines, `hash` and `original`, a read leaves them null.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocRevisionDto {
    pub run_id: Uuid,
    pub board_id: Uuid,
    pub state: DocRevisionStateDto,
    pub path: Option<String>,
    /// From 1.
    pub start_line: Option<u32>,
    /// Included.
    pub end_line: Option<u32>,
    /// The hash of the document the run was started on; the apply sends it as `expectedHash`.
    pub hash: Option<String>,
    /// The lines as they were at the start.
    pub original: Option<String>,
    /// The text Claude proposes for the lines, once the run is `ready`.
    pub proposal: Option<String>,
    pub failure: Option<DocRevisionFailureDto>,
}

fn line_number(line: usize) -> u32 {
    u32::try_from(line).unwrap_or(u32::MAX)
}

impl From<RevisionStart> for DocRevisionDto {
    fn from(start: RevisionStart) -> Self {
        Self {
            run_id: start.run.as_uuid(),
            board_id: start.board.as_uuid(),
            state: DocRevisionStateDto::Running,
            path: Some(start.path),
            start_line: Some(line_number(start.start_line)),
            end_line: Some(line_number(start.end_line)),
            hash: Some(start.hash),
            original: Some(start.original),
            proposal: None,
            failure: None,
        }
    }
}

impl From<RevisionView> for DocRevisionDto {
    fn from(view: RevisionView) -> Self {
        Self {
            run_id: view.run.as_uuid(),
            board_id: view.board.as_uuid(),
            state: view.state.into(),
            path: None,
            start_line: None,
            end_line: None,
            hash: None,
            original: None,
            proposal: view.proposal,
            failure: view.failure.map(DocRevisionFailureDto::from),
        }
    }
}

/// Lines of a document and what the person wants done with them.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartDocRevision {
    /// Relative to the checkout; only specs, plans and maps can be revised.
    pub path: String,
    /// From 1.
    pub start_line: i64,
    /// Included; not before `startLine`, not past the last line.
    pub end_line: i64,
    /// 1 to 4000 characters after trimming.
    pub instruction: String,
    /// The `hash` of the read the lines come from.
    pub expected_hash: String,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct RevisionPath {
    /// Id of the revision run.
    run_id: Uuid,
}

#[utoipa::path(
    post,
    path = "/projects/{projectId}/boards/{boardId}/docs/revisions",
    tag = "docs",
    params(DocsPath),
    request_body = StartDocRevision,
    responses(
        (status = 202, description = "The run proposes new text for the lines; the document is not changed", body = DocRevisionDto,
            headers(("Location" = String, description = "URL of the revision"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` for a path that is no document of the board or is gone", body = Problem),
        (status = 409, description = "`doc-changed`: the document no longer has `expectedHash`; `doc-revision-running`: the board has a running revision; `dispatch-no-account`: no Claude account is free; `codex-unavailable`: the profile runs Codex, which cannot run yet", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-not-editable`, `doc-too-large`, `doc-range-invalid` with the field `startLine` or `endLine`, `doc-revision-invalid` with the field `instruction`, `input-invalid`, `path-invalid` for an id that is no UUID, `dispatch-profile-unknown`: the planning profile is gone, `run-program-invalid`, `run-cwd-invalid` or `run-timeout-invalid`: the daemon settings give no usable call", body = Problem),
        (status = 503, description = "The runner could not start it", body = Problem),
    )
)]
pub(crate) async fn start_doc_revision(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<DocsPath>,
    ApiJson(input): ApiJson<StartDocRevision>,
) -> Result<(StatusCode, HeaderMap, Json<DocRevisionDto>), ApiError> {
    refuse_agent(context, || decision_needs_person("revising documents"))?;
    let started = state
        .doc_revisions
        .start(
            Id::from_uuid(path.project_id),
            Id::from_uuid(path.board_id),
            &NewRevision {
                path: &input.path,
                start_line: line_of(input.start_line),
                end_line: line_of(input.end_line),
                instruction: &input.instruction,
                expected_hash: &input.expected_hash,
            },
        )
        .await?;
    let revision = DocRevisionDto::from(started);
    let mut headers = HeaderMap::new();
    if let Ok(value) =
        HeaderValue::from_str(&format!("{API_PREFIX}/doc-revisions/{}", revision.run_id))
    {
        headers.insert(header::LOCATION, value);
    }
    Ok((StatusCode::ACCEPTED, headers, Json(revision)))
}

#[utoipa::path(
    get,
    path = "/doc-revisions/{runId}",
    tag = "docs",
    params(RevisionPath),
    responses(
        (status = 200, description = "The state and, once `ready`, the proposal; `path`, the lines, `hash` and `original` are null", body = DocRevisionDto),
        (status = 401, body = Problem),
        (status = 404, description = "`doc-revision-not-found`: no such run, or not a revision run", body = Problem),
        (status = 422, description = "`path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn get_doc_revision(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<RevisionPath>,
) -> Result<Json<DocRevisionDto>, ApiError> {
    let view = state.doc_revisions.read(Id::from_uuid(path.run_id)).await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    delete,
    path = "/doc-revisions/{runId}",
    tag = "docs",
    params(RevisionPath),
    responses(
        (status = 204, description = "The run was asked to stop"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`doc-revision-not-found`", body = Problem),
        (status = 409, description = "`run-finished`: the run has ended", body = Problem),
        (status = 422, description = "`path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn cancel_doc_revision(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<RevisionPath>,
) -> Result<StatusCode, ApiError> {
    refuse_agent(context, || decision_needs_person("revising documents"))?;
    state
        .doc_revisions
        .cancel(Id::from_uuid(path.run_id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};

    use super::REVISION_BODY_MAX;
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
        std::fs::write(dir.path().join(SPEC), "# One\ntext\n## Two\nmore\n").unwrap();
        std::fs::write(dir.path().join("GLOSSARY.md"), "# Words\n").unwrap();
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

    fn body(hash: &str) -> Value {
        json!({
            "path": SPEC,
            "startLine": 3,
            "endLine": 4,
            "instruction": "Shorter.",
            "expectedHash": hash,
        })
    }

    #[tokio::test]
    async fn agents_cannot_start_or_cancel_a_revision() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (base, _) = board_with_spec(&api, &dir).await;
        for context in [in_run, in_session] {
            let (status, problem) = call(
                context(Request::post(format!("{base}/revisions"))),
                &api,
                Some(body("x")),
            )
            .await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (403, Some("decision-needs-person"))
            );
            let id = uuid::Uuid::now_v7();
            let (status, problem) = call(
                context(Request::delete(format!("/api/v1/doc-revisions/{id}"))),
                &api,
                None,
            )
            .await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (403, Some("decision-needs-person"))
            );
        }
        let (_, list) = call(Request::get("/api/v1/runs"), &api, None).await;
        assert_eq!(list["items"], json!([]));
    }

    #[tokio::test]
    async fn the_body_the_document_and_the_run_are_checked() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (base, board) = board_with_spec(&api, &dir).await;
        let url = format!("{base}/revisions");
        let (status, problem) = call(
            Request::post(url.as_str()),
            &api,
            Some(
                json!({ "path": SPEC, "startLine": 1, "endLine": 1, "instruction": "x",
                "expectedHash": "x", "extra": true }),
            ),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("input-invalid"))
        );
        let (status, problem) = call(
            Request::post(url.as_str()),
            &api,
            Some(json!({ "path": SPEC, "startLine": 1 })),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("input-invalid"))
        );
        let (status, problem) = call(Request::post(url.as_str()), &api, Some(body("stale"))).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (409, Some("doc-changed"))
        );
        let (_, file) = call(Request::get(format!("{base}/file?path={SPEC}")), &api, None).await;
        let hash = file["hash"].as_str().unwrap().to_owned();
        let mut bad = body(&hash);
        bad["instruction"] = json!("  ");
        let (status, problem) = call(Request::post(url.as_str()), &api, Some(bad)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("doc-revision-invalid"))
        );
        assert_eq!(problem["errors"][0]["field"], "instruction");
        let mut bad = body(&hash);
        bad["endLine"] = json!(99);
        let (status, problem) = call(Request::post(url.as_str()), &api, Some(bad)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("doc-range-invalid"))
        );
        assert_eq!(problem["errors"][0]["field"], "endLine");
        let mut glossary = body(&hash);
        glossary["path"] = json!("GLOSSARY.md");
        let (status, problem) = call(Request::post(url.as_str()), &api, Some(glossary)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("doc-not-editable"))
        );
        let id = uuid::Uuid::now_v7();
        for request in [
            Request::get(format!("/api/v1/doc-revisions/{id}")),
            Request::delete(format!("/api/v1/doc-revisions/{id}")),
        ] {
            let (status, problem) = call(request, &api, None).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (404, Some("doc-revision-not-found"))
            );
        }
        let (_, list) = call(Request::get("/api/v1/runs"), &api, None).await;
        assert_eq!(list["items"], json!([]), "{board}");
    }

    #[tokio::test]
    async fn a_token_cannot_start_a_run_labelled_like_a_revision() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (_, board) = board_with_spec(&api, &dir).await;
        let run = json!({
            "label": format!("doc-revision {board}"),
            "program": "echo",
            "cwd": std::env::temp_dir(),
        });
        let (status, problem) = call(Request::post("/api/v1/runs"), &api, Some(run)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("run-label-reserved"))
        );
        let (_, list) = call(Request::get("/api/v1/runs"), &api, None).await;
        assert_eq!(list["items"], json!([]));
    }

    #[tokio::test]
    async fn a_token_reads_a_revision_run_and_a_finished_one_cannot_be_cancelled() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (base, board) = board_with_spec(&api, &dir).await;
        let (_, file) = call(Request::get(format!("{base}/file?path={SPEC}")), &api, None).await;
        let hash = file["hash"].as_str().unwrap().to_owned();
        // the test runner cannot start anything, so the run is recorded as failed
        std::fs::create_dir_all(api.runs_dir.path().join("drafts")).unwrap();
        let (status, _) = call(
            Request::post(format!("{base}/revisions")),
            &api,
            Some(body(&hash)),
        )
        .await;
        assert_eq!(status, 503);
        let (_, list) = call(Request::get("/api/v1/runs"), &api, None).await;
        let id = list["items"][0]["id"].as_str().unwrap();
        assert_eq!(list["items"][0]["label"], format!("doc-revision {board}"));
        let path = format!("/api/v1/doc-revisions/{id}");
        let (status, revision) = call(Request::get(path.as_str()), &api, None).await;
        assert_eq!(status, 200, "{revision}");
        assert_eq!(revision["state"], "failed");
        assert_eq!(revision["boardId"], board);
        assert_eq!(revision["failure"]["code"], "doc-revision-run-failed");
        assert_eq!(revision["proposal"], Value::Null);
        assert_eq!(revision["original"], Value::Null);
        let (status, problem) = call(Request::delete(path.as_str()), &api, None).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (409, Some("run-finished"))
        );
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

    fn raw_body(hash: &str, instruction: &str) -> String {
        format!(
            r#"{{"path":"{SPEC}","startLine":3,"endLine":4,"instruction":"{instruction}","expectedHash":"{hash}"}}"#
        )
    }

    #[tokio::test]
    async fn a_body_over_the_limit_is_refused_and_one_at_the_top_end_is_read() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let (base, _) = board_with_spec(&api, &dir).await;
        let url = format!("{base}/revisions");
        let (_, file) = call(Request::get(format!("{base}/file?path={SPEC}")), &api, None).await;
        let hash = file["hash"].as_str().unwrap().to_owned();

        let over = raw_body(&hash, &"x".repeat(REVISION_BODY_MAX));
        assert!(over.len() > REVISION_BODY_MAX);
        // like the other doc routes, ApiJson renders the limit as 422 input-invalid
        let (status, problem) = post_raw(&api, &url, over).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("input-invalid"))
        );
        let (_, list) = call(Request::get("/api/v1/runs"), &api, None).await;
        assert_eq!(list["items"], json!([]));

        // 2000 four-byte characters are 4000 units; escaped as surrogate pairs they take 24 KB
        let escaped = "\\ud83d\\ude00".repeat(2000);
        let top = raw_body(&hash, &escaped);
        assert!(
            top.len() > 24_000 && top.len() < REVISION_BODY_MAX,
            "{}",
            top.len()
        );
        std::fs::create_dir_all(api.runs_dir.path().join("drafts")).unwrap();
        let (status, problem) = post_raw(&api, &url, top).await;
        // the test runner cannot start anything: the body passed the limit and the checks
        assert_eq!(status, 503, "{problem}");
        let (_, list) = call(Request::get("/api/v1/runs"), &api, None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
    }
}
