//! Estimates of tickets: what a cheap model made of the plan before the build.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use nullradix_app::AppError;
use nullradix_app::auth::Principal;
use nullradix_app::dispatch::estimates::{ConfirmInput, SplitInput, needs_person};
use nullradix_domain::ticket_draft::TicketDraft;
use nullradix_domain::{
    CardEstimate, EstimateMode, EstimateSource, EstimateState, Level, TicketEstimate,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent};
use crate::ticket_drafts::TicketDraftInput;
use crate::tickets::{TicketDto, TicketList, author_without_ticket};
use crate::{ApiError, ApiJson, ApiPath, ApiState, Problem};

/// Where an estimate stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EstimateStateDto {
    /// The run is under way.
    Running,
    /// The model answered; nobody confirmed the estimate yet.
    Proposed,
    Confirmed,
    /// The run or its answer failed; the build uses the profile of the ticket.
    Failed,
    /// The plan changed after the estimate.
    Stale,
}

impl From<EstimateState> for EstimateStateDto {
    fn from(state: EstimateState) -> Self {
        match state {
            EstimateState::Running => Self::Running,
            EstimateState::Proposed => Self::Proposed,
            EstimateState::Confirmed => Self::Confirmed,
            EstimateState::Failed => Self::Failed,
            EstimateState::Stale => Self::Stale,
        }
    }
}

/// How much work a ticket is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EstimateLevelDto {
    Light,
    Medium,
    Strong,
}

impl From<Level> for EstimateLevelDto {
    fn from(level: Level) -> Self {
        match level {
            Level::Light => Self::Light,
            Level::Medium => Self::Medium,
            Level::Strong => Self::Strong,
        }
    }
}

impl From<EstimateLevelDto> for Level {
    fn from(level: EstimateLevelDto) -> Self {
        match level {
            EstimateLevelDto::Light => Self::Light,
            EstimateLevelDto::Medium => Self::Medium,
            EstimateLevelDto::Strong => Self::Strong,
        }
    }
}

/// One agent or a team of agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EstimateModeDto {
    Single,
    Team,
}

impl From<EstimateMode> for EstimateModeDto {
    fn from(mode: EstimateMode) -> Self {
        match mode {
            EstimateMode::Single => Self::Single,
            EstimateMode::Team => Self::Team,
        }
    }
}

impl From<EstimateModeDto> for EstimateMode {
    fn from(mode: EstimateModeDto) -> Self {
        match mode {
            EstimateModeDto::Single => Self::Single,
            EstimateModeDto::Team => Self::Team,
        }
    }
}

/// Who or what fixed the level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum EstimateSourceDto {
    Model,
    Label,
    Person,
    Fallback,
}

impl From<EstimateSource> for EstimateSourceDto {
    fn from(source: EstimateSource) -> Self {
        match source {
            EstimateSource::Model => Self::Model,
            EstimateSource::Label => Self::Label,
            EstimateSource::Person => Self::Person,
            EstimateSource::Fallback => Self::Fallback,
        }
    }
}

/// One part of a suggested split.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EstimateSplitDto {
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) acceptance: String,
}

/// The suggested split of a stored row; a text that is no list of parts gives none.
fn split_of(text: Option<&str>) -> Vec<EstimateSplitDto> {
    let Some(Value::Array(items)) = text.and_then(|text| serde_json::from_str(text).ok()) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| {
            let field = |name: &str| {
                item.get(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            EstimateSplitDto {
                title: field("title"),
                description: field("description"),
                acceptance: field("acceptance"),
            }
        })
        .collect()
}

/// What a board card shows of the estimate of its ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CardEstimateDto {
    pub state: EstimateStateDto,
    /// Agent working minutes expected.
    pub minutes: Option<i64>,
    /// The confirmed level, else the one the model proposed.
    pub level: Option<EstimateLevelDto>,
    pub mode: Option<EstimateModeDto>,
    /// The minutes after which a build run is called over budget.
    pub budget_minutes: Option<i64>,
    /// Real minutes of the build runs since the confirmation.
    pub actual_minutes: Option<i64>,
    /// The build passed its budget.
    pub over_budget: bool,
}

impl From<CardEstimate> for CardEstimateDto {
    fn from(card: CardEstimate) -> Self {
        Self {
            state: card.state.into(),
            minutes: card.minutes,
            level: card.level.map(Into::into),
            mode: card.mode.map(Into::into),
            budget_minutes: card.budget_minutes,
            actual_minutes: card.actual_minutes,
            over_budget: card.over_budget,
        }
    }
}

/// The estimate of a ticket for its current plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EstimateDto {
    pub(crate) state: EstimateStateDto,
    /// The estimate run; none once the run is deleted.
    pub(crate) run_id: Option<Uuid>,
    /// Which plan, acceptance and title the estimate belongs to.
    pub(crate) plan_hash: String,
    /// Agent working minutes the model expects, 1 to 480.
    pub(crate) minutes: Option<i64>,
    /// The level the model chose.
    pub(crate) proposed_level: Option<EstimateLevelDto>,
    /// The level the build uses; set once confirmed.
    pub(crate) level: Option<EstimateLevelDto>,
    pub(crate) proposed_mode: Option<EstimateModeDto>,
    pub(crate) mode: Option<EstimateModeDto>,
    pub(crate) reason: Option<String>,
    /// Two to eight parts when one agent run cannot finish the ticket; empty otherwise.
    pub(crate) split: Vec<EstimateSplitDto>,
    /// Finished tickets of the project at the same level that were considered.
    pub(crate) similar_count: Option<i64>,
    /// The median real minutes of those tickets.
    pub(crate) similar_minutes: Option<i64>,
    /// The minutes after which a build run is called over budget.
    pub(crate) budget_minutes: Option<i64>,
    pub(crate) source: Option<EstimateSourceDto>,
    /// Why the estimate failed, as `code: message`.
    pub(crate) failure: Option<String>,
    pub(crate) confirmed_by: Option<String>,
    /// Unix milliseconds.
    pub(crate) confirmed_at: Option<i64>,
    /// Unix milliseconds the build passed its budget.
    pub(crate) over_budget_at: Option<i64>,
    /// Real minutes of the build runs since the confirmation.
    pub(crate) actual_minutes: Option<i64>,
    /// Unix milliseconds.
    pub(crate) created_at: i64,
    /// Unix milliseconds.
    pub(crate) updated_at: i64,
    pub(crate) version: i64,
}

impl From<TicketEstimate> for EstimateDto {
    fn from(estimate: TicketEstimate) -> Self {
        let values = estimate.values;
        Self {
            state: estimate.state.into(),
            run_id: estimate.run.map(|run| run.as_uuid()),
            plan_hash: estimate.plan_hash,
            minutes: values.minutes,
            proposed_level: values.proposed_level.map(Into::into),
            level: values.level.map(Into::into),
            proposed_mode: values.proposed_mode.map(Into::into),
            mode: values.mode.map(Into::into),
            reason: values.reason,
            split: split_of(values.split.as_deref()),
            similar_count: values.similar_count,
            similar_minutes: values.similar_minutes,
            budget_minutes: values.budget_minutes,
            source: values.source.map(Into::into),
            failure: values.failure,
            confirmed_by: values.confirmed_by,
            confirmed_at: estimate
                .confirmed_at
                .map(nullradix_domain::Timestamp::as_millis),
            over_budget_at: estimate
                .over_budget_at
                .map(nullradix_domain::Timestamp::as_millis),
            actual_minutes: estimate.actual_minutes,
            created_at: estimate.created_at.as_millis(),
            updated_at: estimate.updated_at.as_millis(),
            version: estimate.version.value(),
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct EstimatePath {
    /// Ticket key such as `ARC-0007`; case and padding do not matter.
    ticket_key: String,
}

#[utoipa::path(
    get,
    path = "/tickets/{ticketKey}/estimate",
    tag = "tickets",
    params(EstimatePath),
    responses(
        (status = 200, description = "The estimate of the ticket", body = EstimateDto),
        (status = 401, body = Problem),
        (status = 404, description = "`ticket-not-found` or `estimate-not-found`: the ticket has none yet", body = Problem),
    )
)]
pub(crate) async fn get_estimate(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<EstimatePath>,
) -> Result<Json<EstimateDto>, ApiError> {
    Ok(Json(
        state.dispatcher.estimate(&path.ticket_key).await?.into(),
    ))
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/estimate-runs",
    tag = "tickets",
    params(EstimatePath),
    responses(
        (status = 202, description = "The estimate run started; the estimate is running until it settles", body = EstimateDto),
        (status = 401, body = Problem),
        (status = 403, description = "`estimate-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "`estimate-running`, `estimate-not-possible` (the estimator is off, the ticket is not planned or has no plan), `budget-reached` (a budget of all runs or of the project is reached), `dispatch-no-account` (no Claude account is free) or `codex-unavailable` (the estimator agent is Codex, which cannot run yet)", body = Problem),
        (status = 422, description = "`estimate-prompt-invalid`: the ticket texts make no prompt; `dispatch-profile-unknown`: the planning profile the run follows is gone", body = Problem),
        (status = 503, description = "The runner could not start it", body = Problem),
    )
)]
pub(crate) async fn start_estimate_run(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<EstimatePath>,
) -> Result<(StatusCode, Json<EstimateDto>), ApiError> {
    refuse_agent(context, needs_person)?;
    let estimate = state.dispatcher.start_estimate(&path.ticket_key).await?;
    Ok((StatusCode::ACCEPTED, Json(estimate.into())))
}

/// What a person confirms of an estimate; left out, the proposal stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfirmEstimate {
    /// The version of the estimate that was read.
    pub version: i64,
    pub level: Option<EstimateLevelDto>,
    /// Agent working minutes, 1 to 480; a new value recomputes the budget.
    pub minutes: Option<i64>,
    pub mode: Option<EstimateModeDto>,
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/estimate/confirm",
    tag = "tickets",
    params(EstimatePath),
    request_body = ConfirmEstimate,
    responses(
        (status = 200, description = "The confirmed estimate", body = EstimateDto),
        (status = 401, body = Problem),
        (status = 403, description = "`estimate-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`ticket-not-found` or `estimate-not-found`", body = Problem),
        (status = 409, description = "`version-conflict`: the estimate changed; `estimate-not-ready`: it is running or belongs to an older plan", body = Problem),
        (status = 422, description = "`estimate-invalid`: minutes outside 1 to 480, or no level, mode or minutes to confirm", body = Problem),
    )
)]
pub(crate) async fn confirm_estimate(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<EstimatePath>,
    ApiJson(input): ApiJson<ConfirmEstimate>,
) -> Result<Json<EstimateDto>, ApiError> {
    refuse_agent(context, needs_person)?;
    let actor = author_without_ticket(&state, &principal, context, None, None).await?;
    let confirm = ConfirmInput {
        version: AppError::client_version(input.version)?,
        level: input.level.map(Level::from),
        minutes: input.minutes,
        mode: input.mode.map(EstimateMode::from),
    };
    let estimate = state
        .dispatcher
        .confirm_estimate(&path.ticket_key, confirm, actor.name().as_str())
        .await?;
    Ok(Json(estimate.into()))
}

/// The parts a person makes of a ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SplitEstimate {
    /// The version of the estimate that was read.
    pub version: i64,
    /// Two to eight tickets; the original is not needed after the split.
    pub drafts: Vec<TicketDraftInput>,
}

#[utoipa::path(
    post,
    path = "/tickets/{ticketKey}/estimate/split",
    tag = "tickets",
    params(EstimatePath),
    request_body = SplitEstimate,
    responses(
        (status = 201, description = "The created tickets in the order of the request; the original is `not-needed` with a comment naming them", body = TicketList),
        (status = 401, body = Problem),
        (status = 403, description = "`estimate-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`ticket-not-found` or `estimate-not-found`", body = Problem),
        (status = 409, description = "`version-conflict`: the estimate or the ticket changed; `estimate-not-ready`: the estimate is running or belongs to an older plan; `estimate-not-possible`: the ticket is not planned; `ticket-duplicate`: an open ticket or another part has a title, nothing is created", body = Problem),
        (status = 422, description = "`estimate-invalid`: not 2 to 8 parts; `ticket-draft-invalid` with fields `drafts.<i>.<field>`: a part breaks a ticket rule; `ticket-draft-cycle`: the dependencies run in a circle", body = Problem),
    )
)]
pub(crate) async fn split_estimate(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<EstimatePath>,
    ApiJson(input): ApiJson<SplitEstimate>,
) -> Result<(StatusCode, Json<TicketList>), ApiError> {
    refuse_agent(context, needs_person)?;
    let actor = author_without_ticket(&state, &principal, context, None, None).await?;
    let split = SplitInput {
        version: AppError::client_version(input.version)?,
        drafts: input.drafts.into_iter().map(TicketDraft::from).collect(),
    };
    let created = state
        .dispatcher
        .split_estimate(&path.ticket_key, split, &actor)
        .await?;
    let items = created.into_iter().map(TicketDto::from).collect();
    Ok((StatusCode::CREATED, Json(TicketList { items })))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use nullradix_app::dispatch::estimate_store::{EstimateRepository, EstimateStart};
    use nullradix_app::runs::RunRepository;
    use nullradix_domain::{
        EstimateMode, EstimateSource, EstimateState, EstimateValues, Id, Level, Run, RunLabel,
        Timestamp,
    };
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::split_of;
    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, open_session, send, test_api,
    };

    async fn add_ticket(api: &TestApi) {
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        let path = format!(
            "/api/v1/projects/{}/boards/{}/tickets",
            project.id().as_uuid(),
            board.id().as_uuid()
        );
        let request = bearer(Request::post(path), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "title": "Fix it" }).to_string()))
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 201);
    }

    async fn call(api: &TestApi, request: Request<Body>) -> (u16, Value) {
        let (status, _, body) = send(&api.router, request).await;
        (status.as_u16(), body)
    }

    /// A planned ticket ARC-1 with a proposed estimate: the board id and the estimate version.
    async fn proposed(api: &TestApi) -> (Uuid, i64) {
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        let path = format!(
            "/api/v1/projects/{}/boards/{}/tickets",
            project.id().as_uuid(),
            board.id().as_uuid()
        );
        let request = bearer(Request::post(path), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "title": "Big", "status": "planned" }).to_string(),
            ))
            .unwrap();
        let (status, body) = call(api, request).await;
        assert_eq!(status, 201, "{body}");
        let ticket = Id::from_uuid(Uuid::parse_str(body["id"].as_str().unwrap()).unwrap());
        let run = Run::new(
            Id::from_uuid(Uuid::from_u128(1)),
            RunLabel::parse("estimate ARC-0001").unwrap(),
            Timestamp::from_millis(10),
        );
        RunRepository::insert(api.store.as_ref(), &run)
            .await
            .unwrap();
        let at = Timestamp::from_millis(20);
        let start = EstimateStart {
            ticket,
            run: run.id(),
            plan_hash: nullradix_domain::estimate::plan_hash("", "", "Big"),
            at,
        };
        api.store.start(&start).await.unwrap().unwrap();
        let values = EstimateValues {
            minutes: Some(25),
            proposed_level: Some(Level::Medium),
            proposed_mode: Some(EstimateMode::Single),
            similar_count: Some(0),
            budget_minutes: Some(40),
            source: Some(EstimateSource::Model),
            ..EstimateValues::default()
        };
        api.store
            .settle(ticket, run.id(), EstimateState::Proposed, &values, at)
            .await
            .unwrap()
            .unwrap();
        let estimate = EstimateRepository::get(api.store.as_ref(), ticket)
            .await
            .unwrap()
            .unwrap();
        (board.id().as_uuid(), estimate.version.value())
    }

    fn post(path: &str, api: &TestApi, body: &Value) -> Request<Body> {
        bearer(Request::post(path), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[test]
    fn a_split_of_the_row_is_read_part_by_part_and_bad_text_gives_none() {
        let text = r#"[{"title":"One","description":"d","acceptance":"a"},{"title":"Two"}]"#;
        let parts = split_of(Some(text));
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].title, "One");
        assert_eq!(parts[1].acceptance, "");
        assert_eq!(split_of(Some("not json")), Vec::new());
        assert_eq!(split_of(Some(r#"{"title":"x"}"#)), Vec::new());
        assert_eq!(split_of(None), Vec::new());
    }

    #[tokio::test]
    async fn a_ticket_without_an_estimate_has_none_to_read() {
        let api = test_api().await;
        add_ticket(&api).await;
        let request = bearer(Request::get("/api/v1/tickets/ARC-1/estimate"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, problem) = call(&api, request).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("estimate-not-found"))
        );
        let request = bearer(Request::get("/api/v1/tickets/ARC-99/estimate"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, problem) = call(&api, request).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("ticket-not-found"))
        );
    }

    #[tokio::test]
    async fn only_a_planned_ticket_can_be_estimated_by_hand() {
        let api = test_api().await;
        add_ticket(&api).await;
        let request = bearer(
            Request::post("/api/v1/tickets/ARC-1/estimate-runs"),
            &api.token,
        )
        .body(Body::empty())
        .unwrap();
        let (status, problem) = call(&api, request).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (409, Some("estimate-not-possible"))
        );
        assert!(
            problem["detail"]
                .as_str()
                .is_some_and(|message| message.contains("only planned tickets")),
            "{problem}"
        );
    }

    #[tokio::test]
    async fn a_run_or_session_of_an_agent_cannot_start_an_estimate() {
        let api = test_api().await;
        add_ticket(&api).await;
        let cookie = open_session(&api).await;
        for mark in [in_run, in_session] {
            let request = mark(as_person(
                Request::post("/api/v1/tickets/ARC-1/estimate-runs"),
                &cookie,
            ))
            .body(Body::empty())
            .unwrap();
            let (status, problem) = call(&api, request).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (403, Some("estimate-needs-person"))
            );
        }
    }

    #[tokio::test]
    async fn a_run_or_session_of_an_agent_cannot_confirm_or_split() {
        let api = test_api().await;
        let (_, version) = proposed(&api).await;
        let cookie = open_session(&api).await;
        let confirm = json!({ "version": version });
        let split =
            json!({ "version": version, "drafts": [{ "title": "One" }, { "title": "Two" }] });
        for mark in [in_run, in_session] {
            for (path, body) in [
                ("/api/v1/tickets/ARC-1/estimate/confirm", &confirm),
                ("/api/v1/tickets/ARC-1/estimate/split", &split),
            ] {
                let request = mark(as_person(Request::post(path), &cookie))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap();
                let (status, problem) = call(&api, request).await;
                assert_eq!(
                    (status, problem["code"].as_str()),
                    (403, Some("estimate-needs-person")),
                    "{path}"
                );
            }
        }
    }

    #[tokio::test]
    async fn a_run_or_session_of_an_agent_cannot_set_the_confirm_switch_of_a_project() {
        let api = test_api().await;
        proposed(&api).await;
        let cookie = open_session(&api).await;
        let project = api.projects.list().await.unwrap().remove(0);
        let path = format!("/api/v1/projects/{}", project.id().as_uuid());
        let body = json!({ "estimateConfirm": false, "version": 1 });
        for mark in [in_run, in_session] {
            let request = mark(as_person(Request::patch(&path), &cookie))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let (status, problem) = call(&api, request).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (403, Some("estimate-needs-person"))
            );
        }
    }

    #[tokio::test]
    async fn a_person_confirms_with_changes_and_the_card_shows_the_estimate() {
        let api = test_api().await;
        let (board, version) = proposed(&api).await;
        let path = "/api/v1/tickets/ARC-1/estimate/confirm";
        let body = json!({ "version": version, "level": "strong", "minutes": 45 });
        let (status, estimate) = call(&api, post(path, &api, &body)).await;
        assert_eq!(status, 200, "{estimate}");
        assert_eq!(estimate["state"], "confirmed");
        assert_eq!(estimate["level"], "strong");
        assert_eq!(estimate["proposedLevel"], "medium");
        assert_eq!(estimate["minutes"], 45);
        assert_eq!(estimate["source"], "person");
        assert!(estimate["confirmedBy"].is_string());
        // the version it was read at guards the write
        let (status, problem) = call(&api, post(path, &api, &body)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (409, Some("version-conflict"))
        );
        let latest = estimate["version"].as_i64().unwrap();
        let (status, problem) = call(
            &api,
            post(path, &api, &json!({ "version": latest, "minutes": 0 })),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("estimate-invalid"))
        );
        let (status, problem) = call(
            &api,
            post(path, &api, &json!({ "version": latest, "speed": 1 })),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("input-invalid"))
        );
        let request = bearer(
            Request::get(format!("/api/v1/cards?boardId={board}")),
            &api.token,
        )
        .body(Body::empty())
        .unwrap();
        let (status, cards) = call(&api, request).await;
        assert_eq!(status, 200, "{cards}");
        let card = &cards["items"][0]["estimate"];
        assert_eq!(card["state"], "confirmed");
        assert_eq!(card["level"], "strong");
        assert_eq!(card["minutes"], 45);
        assert_eq!(card["overBudget"], false);
    }

    #[tokio::test]
    async fn a_ticket_without_an_estimate_has_none_to_confirm_or_split() {
        let api = test_api().await;
        add_ticket(&api).await;
        let confirm = json!({ "version": 1 });
        let (status, problem) = call(
            &api,
            post("/api/v1/tickets/ARC-1/estimate/confirm", &api, &confirm),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("estimate-not-found"))
        );
        let split = json!({ "version": 1, "drafts": [{ "title": "One" }, { "title": "Two" }] });
        let (status, problem) = call(
            &api,
            post("/api/v1/tickets/ARC-1/estimate/split", &api, &split),
        )
        .await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("estimate-not-found"))
        );
    }

    #[tokio::test]
    async fn a_split_creates_the_parts_and_sets_the_original_aside() {
        let api = test_api().await;
        let (_, version) = proposed(&api).await;
        let path = "/api/v1/tickets/ARC-1/estimate/split";
        // one part is no split
        let one = json!({ "version": version, "drafts": [{ "title": "One" }] });
        let (status, problem) = call(&api, post(path, &api, &one)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("estimate-invalid"))
        );
        let body = json!({
            "version": version,
            "drafts": [
                { "title": "Backend", "dependsOn": [1] },
                { "title": "Frontend" },
            ],
        });
        let (status, created) = call(&api, post(path, &api, &body)).await;
        assert_eq!(status, 201, "{created}");
        let items = created["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["title"], "Backend");
        assert_eq!(items[0]["key"], "ARC-0003");
        assert_eq!(items[0]["dependsOn"], json!(["ARC-0002"]));
        assert_eq!(items[1]["key"], "ARC-0002");
        let request = bearer(Request::get("/api/v1/tickets/ARC-1"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, detail) = call(&api, request).await;
        assert_eq!(status, 200, "{detail}");
        assert_eq!(detail["ticket"]["status"], "not-needed");
        // a second split of the same estimate finds the ticket no longer planned
        let (status, problem) = call(&api, post(path, &api, &body)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (409, Some("estimate-not-possible"))
        );
    }
}
