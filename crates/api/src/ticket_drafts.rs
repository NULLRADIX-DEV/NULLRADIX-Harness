//! Tickets from text: a draft run starts on a board, shows its drafts and can be cancelled.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use nullradix_app::auth::{Principal, decision_needs_person};
use nullradix_app::dispatch::drafts::{DraftFailure, DraftState, TicketDraftView, source_invalid};
use nullradix_domain::Id;
use nullradix_domain::doc_draft::DraftSource;
use nullradix_domain::ticket_draft::{DroppedDraft, TicketDraft};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent};
use crate::tickets::{TicketDto, TicketList, author_without_ticket};
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiState, Problem};

/// How far a draft run has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TicketDraftStateDto {
    Running,
    Ready,
    Failed,
    Cancelled,
}

impl From<DraftState> for TicketDraftStateDto {
    fn from(state: DraftState) -> Self {
        match state {
            DraftState::Running => Self::Running,
            DraftState::Ready => Self::Ready,
            DraftState::Failed => Self::Failed,
            DraftState::Cancelled => Self::Cancelled,
        }
    }
}

/// The place in a document a draft comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftSourceDto {
    /// The text of the heading, or null before the first one.
    pub heading: Option<String>,
    /// From 1.
    pub start_line: usize,
    /// Included.
    pub end_line: usize,
}

impl From<DraftSource> for DraftSourceDto {
    fn from(source: DraftSource) -> Self {
        Self {
            heading: source.heading,
            start_line: source.start_line,
            end_line: source.end_line,
        }
    }
}

impl From<DraftSourceDto> for DraftSource {
    fn from(source: DraftSourceDto) -> Self {
        Self {
            heading: source.heading,
            start_line: source.start_line,
            end_line: source.end_line,
        }
    }
}

/// One ticket the model suggested.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TicketDraftItemDto {
    pub title: String,
    pub description: Option<String>,
    pub acceptance: Option<String>,
    pub steps: Vec<String>,
    pub labels: Vec<String>,
    /// 0-based positions in the draft list of the drafts this one needs first.
    pub depends_on: Vec<usize>,
    /// Set for drafts written from a document.
    pub source: Option<DraftSourceDto>,
}

impl From<TicketDraft> for TicketDraftItemDto {
    fn from(draft: TicketDraft) -> Self {
        Self {
            title: draft.title,
            description: draft.description,
            acceptance: draft.acceptance,
            steps: draft.steps,
            labels: draft.labels,
            depends_on: draft.depends_on,
            source: draft.source.map(DraftSourceDto::from),
        }
    }
}

/// Something of the answer that was left out or changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DroppedDraftDto {
    /// 0-based position in the answer of the model.
    pub index: usize,
    pub reason: String,
}

impl From<DroppedDraft> for DroppedDraftDto {
    fn from(dropped: DroppedDraft) -> Self {
        Self {
            index: dropped.index,
            reason: dropped.reason,
        }
    }
}

/// Why a draft run gave no drafts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftFailureDto {
    /// `ticket-draft-run-failed` or `ticket-draft-answer-invalid`.
    pub code: String,
    pub message: String,
}

impl From<DraftFailure> for DraftFailureDto {
    fn from(failure: DraftFailure) -> Self {
        Self {
            code: failure.code.to_owned(),
            message: failure.message,
        }
    }
}

/// A draft run; `drafts` and `dropped` hold something only once it is `ready`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TicketDraftDto {
    pub run_id: Uuid,
    pub project_id: Uuid,
    pub board_id: Uuid,
    pub state: TicketDraftStateDto,
    /// Unix milliseconds.
    pub created_at: i64,
    pub drafts: Vec<TicketDraftItemDto>,
    pub dropped: Vec<DroppedDraftDto>,
    pub failure: Option<DraftFailureDto>,
}

impl From<TicketDraftView> for TicketDraftDto {
    fn from(view: TicketDraftView) -> Self {
        Self {
            run_id: view.run.as_uuid(),
            project_id: view.project.as_uuid(),
            board_id: view.board.as_uuid(),
            state: view.state.into(),
            created_at: view.created_at.as_millis(),
            drafts: view
                .drafts
                .into_iter()
                .map(TicketDraftItemDto::from)
                .collect(),
            dropped: view
                .dropped
                .into_iter()
                .map(DroppedDraftDto::from)
                .collect(),
            failure: view.failure.map(DraftFailureDto::from),
        }
    }
}

/// A document of the board, by its path in the checkout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftDocument {
    /// For example `docs/superpowers/plans/2026-01-02-login.md`.
    pub path: String,
}

/// What to turn into tickets: a rough description or a document, exactly one of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartTicketDraft {
    /// 1 to 32768 characters after trimming.
    pub text: Option<String>,
    /// A document of the board, read from its checkout.
    pub document: Option<DraftDocument>,
}

/// One ticket to create, as the person left it after editing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TicketDraftInput {
    pub title: String,
    pub description: Option<String>,
    pub acceptance: Option<String>,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// 0-based positions in this list of the drafts that must be done first.
    #[serde(default)]
    pub depends_on: Vec<usize>,
    /// Where in the document the draft comes from; used with `document`.
    #[serde(default)]
    pub source: Option<DraftSourceDto>,
}

impl From<TicketDraftInput> for TicketDraft {
    fn from(input: TicketDraftInput) -> Self {
        Self {
            title: input.title,
            description: input.description,
            acceptance: input.acceptance,
            steps: input.steps,
            labels: input.labels,
            depends_on: input.depends_on,
            source: input.source.map(DraftSource::from),
        }
    }
}

/// The drafts to turn into tickets, 1 to 15.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcceptTicketDrafts {
    pub drafts: Vec<TicketDraftInput>,
    /// The document the drafts were written from: the tickets get it as spec and a source line.
    #[serde(default)]
    pub document: Option<DraftDocument>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct AcceptPath {
    /// Project id.
    #[serde(rename = "projectId")]
    project: Uuid,
    /// Board id.
    #[serde(rename = "boardId")]
    board: Uuid,
    /// Id of the draft run.
    #[serde(rename = "runId")]
    run: Uuid,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct DraftBoardPath {
    /// Project id.
    project_id: Uuid,
    /// Board id.
    board_id: Uuid,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct DraftPath {
    /// Id of the draft run.
    run_id: Uuid,
}

#[utoipa::path(
    post,
    path = "/projects/{projectId}/boards/{boardId}/ticket-drafts",
    tag = "tickets",
    params(DraftBoardPath),
    request_body = StartTicketDraft,
    responses(
        (status = 202, body = TicketDraftDto,
            headers(("Location" = String, description = "URL of the draft"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found` or `doc-not-found`: the path is no document of the board", body = Problem),
        (status = 409, description = "`ticket-draft-running`: the board has a running draft; `dispatch-no-account`: no Claude account is free; `codex-unavailable`: the profile runs Codex, which cannot run yet", body = Problem),
        (status = 422, description = "`ticket-draft-source-invalid`: not exactly one of `text` and `document`; `doc-too-large`: the document has over 200000 characters; `board-repository-missing` or `checkout-missing`: the board has no documents here; `ticket-draft-text-invalid` with field `text`: empty or over 32768 characters; `input-invalid`: an unknown field or a body that is not the expected JSON; `dispatch-profile-unknown`: the planning profile is gone; `run-program-invalid`, `run-cwd-invalid` or `run-timeout-invalid`: the daemon settings give no usable call", body = Problem),
        (status = 503, description = "The runner could not start it", body = Problem),
    )
)]
pub(crate) async fn start_ticket_draft(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<DraftBoardPath>,
    ApiJson(input): ApiJson<StartTicketDraft>,
) -> Result<(StatusCode, HeaderMap, Json<TicketDraftDto>), ApiError> {
    refuse_agent(context, || {
        decision_needs_person("writing tickets from text")
    })?;
    let (project, board) = (Id::from_uuid(path.project_id), Id::from_uuid(path.board_id));
    let view = match (input.text, input.document) {
        (Some(text), None) => state.drafts.start(project, board, &text).await?,
        (None, Some(document)) => {
            state
                .drafts
                .start_document(&state.docs, project, board, &document.path)
                .await?
        }
        _ => return Err(source_invalid().into()),
    };
    let draft = TicketDraftDto::from(view);
    let mut headers = HeaderMap::new();
    if let Ok(value) =
        HeaderValue::from_str(&format!("{API_PREFIX}/ticket-drafts/{}", draft.run_id))
    {
        headers.insert(header::LOCATION, value);
    }
    Ok((StatusCode::ACCEPTED, headers, Json(draft)))
}

#[utoipa::path(
    get,
    path = "/ticket-drafts/{runId}",
    tag = "tickets",
    params(DraftPath),
    responses(
        (status = 200, body = TicketDraftDto),
        (status = 401, body = Problem),
        (status = 404, description = "`ticket-draft-not-found`: no such run, or not a draft run", body = Problem),
    )
)]
pub(crate) async fn get_ticket_draft(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DraftPath>,
) -> Result<Json<TicketDraftDto>, ApiError> {
    let view = state.drafts.read(Id::from_uuid(path.run_id)).await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    delete,
    path = "/ticket-drafts/{runId}",
    tag = "tickets",
    params(DraftPath),
    responses(
        (status = 204, description = "The run was asked to stop"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`ticket-draft-not-found`", body = Problem),
        (status = 409, description = "`run-finished`: the run has ended", body = Problem),
    )
)]
pub(crate) async fn cancel_ticket_draft(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<DraftPath>,
) -> Result<StatusCode, ApiError> {
    refuse_agent(context, || {
        decision_needs_person("cancelling a ticket draft")
    })?;
    state.drafts.cancel(Id::from_uuid(path.run_id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/projects/{projectId}/boards/{boardId}/ticket-drafts/{runId}/accept",
    tag = "tickets",
    params(AcceptPath),
    request_body = AcceptTicketDrafts,
    responses(
        (status = 201, description = "The created tickets in the order of the request", body = TicketList,
            headers(("Location" = String, description = "URL of the tickets of the board"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`ticket-draft-not-found`: no such draft, one of another board, or one whose board is gone", body = Problem),
        (status = 409, description = "`ticket-draft-not-ready`: the draft is not `ready`; `ticket-duplicate`: an open ticket or another draft has a title, nothing is created", body = Problem),
        (status = 422, description = "`ticket-draft-invalid` with fields `drafts.<i>.<field>`: a draft breaks a ticket rule, or there are not 1 to 15, or with field `document.path`: the path is no document of the board; `ticket-draft-cycle`: the dependencies run in a circle; `input-invalid`: an unknown field or a body that is not the expected JSON", body = Problem),
    )
)]
pub(crate) async fn accept_ticket_drafts(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<AcceptPath>,
    ApiJson(input): ApiJson<AcceptTicketDrafts>,
) -> Result<(StatusCode, HeaderMap, Json<TicketList>), ApiError> {
    refuse_agent(context, || {
        decision_needs_person("creating tickets from a draft")
    })?;
    let actor = author_without_ticket(&state, &principal, context, None, None).await?;
    let drafts: Vec<TicketDraft> = input.drafts.into_iter().map(TicketDraft::from).collect();
    let ids = (
        Id::from_uuid(path.project),
        Id::from_uuid(path.board),
        Id::from_uuid(path.run),
    );
    let created = if let Some(document) = &input.document {
        state
            .drafts
            .accept_document(&state.docs, &document.path, ids, &drafts, &actor)
            .await?
    } else {
        let (project, board, run) = ids;
        state
            .drafts
            .accept(project, board, run, &drafts, &actor)
            .await?
    };
    let mut headers = HeaderMap::new();
    if let Ok(value) =
        HeaderValue::from_str(&format!("{API_PREFIX}/tickets?boardId={}", path.board))
    {
        headers.insert(header::LOCATION, value);
    }
    let items = created.into_iter().map(TicketDto::from).collect();
    Ok((StatusCode::CREATED, headers, Json(TicketList { items })))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};

    use crate::tests::{TestApi, bearer, in_run, in_session, send, test_api};

    async fn board_paths(api: &TestApi) -> (String, String) {
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        let board_id = board.id();
        (
            format!(
                "/api/v1/projects/{}/boards/{board_id}/ticket-drafts",
                project.id()
            ),
            board_id.to_string(),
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

    #[tokio::test]
    async fn agents_cannot_start_or_cancel_a_draft() {
        let api = test_api().await;
        let (path, _) = board_paths(&api).await;
        let body = json!({ "text": "Build a login." });
        for context in [in_run, in_session] {
            let (status, problem) = call(
                context(Request::post(path.as_str())),
                &api,
                Some(body.clone()),
            )
            .await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (403, Some("decision-needs-person"))
            );
            let id = uuid::Uuid::now_v7();
            let (status, problem) = call(
                context(Request::delete(format!("/api/v1/ticket-drafts/{id}"))),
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
    async fn agents_cannot_accept_a_draft_and_the_body_and_the_draft_are_checked() {
        let api = test_api().await;
        let (path, _) = board_paths(&api).await;
        let accept = format!("{path}/{}/accept", uuid::Uuid::now_v7());
        let body = json!({ "drafts": [{ "title": "One" }] });
        for context in [in_run, in_session] {
            let (status, problem) = call(
                context(Request::post(accept.as_str())),
                &api,
                Some(body.clone()),
            )
            .await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (403, Some("decision-needs-person"))
            );
        }
        let (status, problem) =
            call(Request::post(accept.as_str()), &api, Some(body.clone())).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("ticket-draft-not-found"))
        );
        for bad in [
            json!({ "drafts": [{ "title": "One", "extra": 1 }] }),
            json!({ "drafts": [], "extra": 1 }),
            json!({ "drafts": [{ "description": "no title" }] }),
        ] {
            let (status, problem) = call(Request::post(accept.as_str()), &api, Some(bad)).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (422, Some("input-invalid")),
                "{problem}"
            );
        }
        let (_, list) = call(Request::get("/api/v1/tickets"), &api, None).await;
        assert_eq!(list["items"], json!([]));
    }

    #[tokio::test]
    async fn the_text_is_checked_and_unknown_things_are_not_found() {
        let api = test_api().await;
        let (path, _) = board_paths(&api).await;
        for text in [String::new(), "x".repeat(32_769)] {
            let (status, problem) = call(
                Request::post(path.as_str()),
                &api,
                Some(json!({ "text": text })),
            )
            .await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (422, Some("ticket-draft-text-invalid"))
            );
            assert_eq!(problem["errors"][0]["field"], "text");
        }
        let (status, problem) = call(
            Request::post(path.as_str()),
            &api,
            Some(json!({ "text": "x", "extra": 1 })),
        )
        .await;
        assert_eq!(status, 422, "{problem}");
        let missing = format!(
            "/api/v1/projects/{0}/boards/{0}/ticket-drafts",
            uuid::Uuid::now_v7()
        );
        let (status, problem) =
            call(Request::post(missing), &api, Some(json!({ "text": "x" }))).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("project-not-found"))
        );
        let id = uuid::Uuid::now_v7();
        let (status, problem) = call(
            Request::get(format!("/api/v1/ticket-drafts/{id}")),
            &api,
            None,
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("ticket-draft-not-found"))
        );
    }

    #[tokio::test]
    async fn a_start_takes_exactly_one_of_a_text_and_a_document() {
        let api = test_api().await;
        let (path, _) = board_paths(&api).await;
        let document = json!({ "path": "docs/superpowers/plans/2026-01-02-login.md" });
        for body in [
            json!({ "text": "Build a login.", "document": document }),
            json!({}),
            json!({ "text": null, "document": null }),
        ] {
            let (status, problem) = call(Request::post(path.as_str()), &api, Some(body)).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (422, Some("ticket-draft-source-invalid")),
                "{problem}"
            );
        }
        let (status, problem) = call(
            Request::post(path.as_str()),
            &api,
            Some(json!({ "document": { "path": "a.md", "extra": 1 } })),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("input-invalid"))
        );
        // the board of the test has no repository, so it has no documents
        let (status, problem) = call(
            Request::post(path.as_str()),
            &api,
            Some(json!({ "document": document })),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("board-repository-missing"))
        );
        let (_, list) = call(Request::get("/api/v1/runs"), &api, None).await;
        assert_eq!(list["items"], json!([]));
    }

    #[tokio::test]
    async fn agents_cannot_start_or_accept_from_a_document() {
        let api = test_api().await;
        let (path, _) = board_paths(&api).await;
        let document = json!({ "path": "docs/superpowers/plans/2026-01-02-login.md" });
        let accept = format!("{path}/{}/accept", uuid::Uuid::now_v7());
        for context in [in_run, in_session] {
            for (url, body) in [
                (path.as_str(), json!({ "document": document })),
                (
                    accept.as_str(),
                    json!({ "drafts": [{ "title": "One" }], "document": document }),
                ),
            ] {
                let (status, problem) = call(context(Request::post(url)), &api, Some(body)).await;
                assert_eq!(
                    (status, problem["code"].as_str()),
                    (403, Some("decision-needs-person"))
                );
            }
        }
    }

    #[tokio::test]
    async fn the_document_and_the_source_of_an_accept_are_checked_for_their_shape() {
        let api = test_api().await;
        let (path, _) = board_paths(&api).await;
        let accept = format!("{path}/{}/accept", uuid::Uuid::now_v7());
        for bad in [
            json!({ "drafts": [{ "title": "One" }], "document": { "path": "a.md", "extra": 1 } }),
            json!({ "drafts": [{ "title": "One" }], "document": {} }),
            json!({ "drafts": [{ "title": "One", "source": { "startLine": 1 } }] }),
            json!({ "drafts": [{ "title": "One", "source": { "startLine": -1, "endLine": 2 } }] }),
            json!({ "drafts": [{ "title": "One", "source": { "startLine": 1, "endLine": 2, "extra": 1 } }] }),
        ] {
            let (status, problem) = call(Request::post(accept.as_str()), &api, Some(bad)).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (422, Some("input-invalid")),
                "{problem}"
            );
        }
    }

    #[tokio::test]
    async fn a_token_cannot_start_a_run_labelled_like_a_draft() {
        let api = test_api().await;
        let (_, board) = board_paths(&api).await;
        let body = json!({
            "label": format!("ticket-draft {board}"),
            "program": "echo",
            "cwd": std::env::temp_dir(),
        });
        let (status, problem) = call(Request::post("/api/v1/runs"), &api, Some(body)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("run-label-reserved"))
        );
        let (_, list) = call(Request::get("/api/v1/runs"), &api, None).await;
        assert_eq!(list["items"], json!([]));
    }

    #[tokio::test]
    async fn a_token_reads_a_draft_run_and_a_finished_one_cannot_be_cancelled() {
        let api = test_api().await;
        let (path, board) = board_paths(&api).await;
        let ids: Vec<&str> = path.split('/').collect();
        let project = nullradix_domain::Id::from_uuid(ids[4].parse().unwrap());
        let board_id = nullradix_domain::Id::from_uuid(board.parse().unwrap());
        // the test runner cannot start anything, so the run is recorded as failed
        std::fs::create_dir_all(api.runs_dir.path().join("drafts")).unwrap();
        api.drafts
            .start(project, board_id, "Build a login.")
            .await
            .unwrap_err();
        let (_, list) = call(Request::get("/api/v1/runs"), &api, None).await;
        let id = list["items"][0]["id"].as_str().unwrap();
        let path = format!("/api/v1/ticket-drafts/{id}");
        let (status, draft) = call(Request::get(path.as_str()), &api, None).await;
        assert_eq!(status, 200, "{draft}");
        assert_eq!(draft["state"], "failed");
        assert_eq!(draft["boardId"], board);
        assert_eq!(draft["failure"]["code"], "ticket-draft-run-failed");
        assert_eq!(draft["drafts"], json!([]));
        assert_eq!(draft["dropped"], json!([]));
        let (status, problem) = call(Request::delete(path.as_str()), &api, None).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (409, Some("run-finished"))
        );
    }
}
