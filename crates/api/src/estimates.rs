//! Estimates of tickets: what a cheap model made of the plan before the build.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use nullradix_domain::{EstimateMode, EstimateSource, EstimateState, Level, TicketEstimate};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent};
use crate::{ApiError, ApiPath, ApiState, Problem};

/// Where an estimate stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum EstimateStateDto {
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
pub(crate) enum EstimateLevelDto {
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

/// One agent or a team of agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum EstimateModeDto {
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
    refuse_agent(context, nullradix_app::dispatch::estimates::needs_person)?;
    let estimate = state.dispatcher.start_estimate(&path.ticket_key).await?;
    Ok((StatusCode::ACCEPTED, Json(estimate.into())))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};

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
}
