//! Budgets: spending limits per local day or month and how far the spend has come.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use nullradix_app::AppError;
use nullradix_app::budgets::{BudgetChanges, BudgetView, NewBudget, budget_needs_person};
use nullradix_domain::{Budget, BudgetPeriod, BudgetScope, BudgetState, Id, LimitChange};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent};
use crate::tickets::present;
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

/// Which runs a budget counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BudgetScopeDto {
    /// Every run.
    All,
    /// Runs of the tickets and questions of one project.
    Project,
    /// Runs on one account.
    Account,
}

/// The local calendar unit a budget counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BudgetPeriodDto {
    Day,
    Month,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BudgetStateDto {
    /// Below 80 percent.
    Ok,
    /// From 80 percent.
    Warning,
    /// From 100 percent; new runs of the scope are held.
    Reached,
    /// Reached, and a person lets runs start until the end of the period.
    Released,
}

/// Where a budget stands in the current period.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BudgetStandingDto {
    /// First moment of the current period, Unix milliseconds.
    pub period_starts_at: i64,
    /// First moment after the current period, Unix milliseconds.
    pub period_ends_at: i64,
    /// Claude's price of the settled runs of the scope in the period.
    pub spent_usd: f64,
    /// Input, output and cache write tokens of those runs.
    pub spent_tokens: i64,
    /// The larger share of the set limits, rounded down; it may pass 100.
    pub percent: u32,
    pub state: BudgetStateDto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BudgetDto {
    pub id: Uuid,
    pub scope: BudgetScopeDto,
    pub project_id: Option<Uuid>,
    pub project_key: Option<String>,
    pub project_name: Option<String>,
    pub account_id: Option<Uuid>,
    pub account_name: Option<String>,
    pub period: BudgetPeriodDto,
    /// Dollar limit with at most two decimals.
    pub limit_usd: Option<f64>,
    pub limit_tokens: Option<i64>,
    /// A person lets runs start until this moment while the budget is reached.
    pub released_until: Option<i64>,
    pub version: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub standing: BudgetStandingDto,
}

impl From<&BudgetView> for BudgetDto {
    fn from(view: &BudgetView) -> Self {
        let record = view.budget.record();
        let (scope, project_id, account_id) = match record.scope {
            BudgetScope::All => (BudgetScopeDto::All, None, None),
            BudgetScope::Project(id) => (BudgetScopeDto::Project, Some(id.as_uuid()), None),
            BudgetScope::Account(id) => (BudgetScopeDto::Account, None, Some(id.as_uuid())),
        };
        Self {
            id: record.id.as_uuid(),
            scope,
            project_id,
            project_key: view.project.as_ref().map(|project| project.key.clone()),
            project_name: view.project.as_ref().map(|project| project.name.clone()),
            account_id,
            account_name: view.account_name.clone(),
            period: match record.period {
                BudgetPeriod::Day => BudgetPeriodDto::Day,
                BudgetPeriod::Month => BudgetPeriodDto::Month,
            },
            limit_usd: record.limits.usd(),
            limit_tokens: record.limits.tokens(),
            released_until: record
                .released_until
                .map(nullradix_domain::Timestamp::as_millis),
            version: record.version.value(),
            created_at: record.created_at.as_millis(),
            updated_at: record.updated_at.as_millis(),
            standing: BudgetStandingDto {
                period_starts_at: view.period.starts_at.as_millis(),
                period_ends_at: view.period.ends_at.as_millis(),
                spent_usd: view.spend.cost_usd_rounded(),
                spent_tokens: view.spend.tokens,
                percent: view.standing.percent.min(i32::MAX.cast_unsigned()),
                state: match view.standing.state {
                    BudgetState::Ok => BudgetStateDto::Ok,
                    BudgetState::Warning => BudgetStateDto::Warning,
                    BudgetState::Reached => BudgetStateDto::Reached,
                    BudgetState::Released => BudgetStateDto::Released,
                },
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct BudgetList {
    /// All runs first, then projects by key, then accounts by position; day before month.
    pub items: Vec<BudgetDto>,
}

/// A new budget; one per scope and period, at most 100 in all.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateBudget {
    /// `all`, `project` or `account`.
    #[schema(value_type = BudgetScopeDto)]
    pub scope: String,
    /// The project of the scope `project`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    /// The account of the scope `account`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<Uuid>,
    /// `day` or `month`, counted on the clock of the machine the daemon runs on.
    #[schema(value_type = BudgetPeriodDto)]
    pub period: String,
    /// From 0.01 to 100000 with at most two decimals; at least one limit is needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 0.01, maximum = 100_000)]
    pub limit_usd: Option<f64>,
    /// From 1 to 1000000000000: input, output and cache write tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, maximum = 1_000_000_000_000_i64)]
    pub limit_tokens: Option<i64>,
}

/// A change of limits; left out limits stay, `null` removes one, and one must remain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateBudget {
    /// Version the change is based on; a newer stored version fails with `version-conflict`.
    pub version: i64,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<f64>, nullable, minimum = 0.01, maximum = 100_000)]
    pub limit_usd: Option<Option<f64>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<i64>, nullable, minimum = 1, maximum = 1_000_000_000_000_i64)]
    pub limit_tokens: Option<Option<i64>>,
}

#[expect(
    clippy::option_option,
    reason = "missing keeps a limit, null clears it"
)]
fn change_of<T>(sent: Option<Option<T>>) -> LimitChange<T> {
    match sent {
        None => LimitChange::Keep,
        Some(None) => LimitChange::Clear,
        Some(Some(value)) => LimitChange::Set(value),
    }
}

/// The version a release is based on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseBudget {
    /// Version the release is based on; a newer stored version fails with `version-conflict`.
    pub version: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct BudgetPath {
    /// Budget id.
    budget_id: Uuid,
}

impl BudgetPath {
    fn id(&self) -> Id<Budget> {
        Id::from_uuid(self.budget_id)
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DeleteBudgetQuery {
    /// Version the deletion is based on.
    version: i64,
}

#[utoipa::path(
    get,
    path = "/budgets",
    tag = "budgets",
    responses((status = 200, body = BudgetList), (status = 401, body = Problem))
)]
pub(crate) async fn list_budgets(
    State(state): State<ApiState>,
) -> Result<Json<BudgetList>, ApiError> {
    let views = state.budgets.list().await?;
    Ok(Json(BudgetList {
        items: views.iter().map(BudgetDto::from).collect(),
    }))
}

#[utoipa::path(
    get,
    path = "/budgets/{budgetId}",
    tag = "budgets",
    params(BudgetPath),
    responses(
        (status = 200, body = BudgetDto),
        (status = 401, body = Problem),
        (status = 404, description = "`budget-not-found`", body = Problem),
    )
)]
pub(crate) async fn get_budget(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<BudgetPath>,
) -> Result<Json<BudgetDto>, ApiError> {
    let view = state.budgets.get(path.id()).await?;
    Ok(Json(BudgetDto::from(&view)))
}

#[utoipa::path(
    post,
    path = "/budgets",
    tag = "budgets",
    request_body = CreateBudget,
    responses(
        (status = 201, body = BudgetDto,
            headers(("Location" = String, description = "URL of the budget"))),
        (status = 401, body = Problem),
        (status = 403, description = "`budget-needs-person` for a run or session of an agent", body = Problem),
        (status = 409, description = "`budget-duplicate` or `budget-too-many`", body = Problem),
        (status = 422, description = "`budget-invalid` with the refused fields", body = Problem),
    )
)]
pub(crate) async fn create_budget(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiJson(input): ApiJson<CreateBudget>,
) -> Result<(StatusCode, HeaderMap, Json<BudgetDto>), ApiError> {
    refuse_agent(context, budget_needs_person)?;
    let view = state
        .budgets
        .create(&NewBudget {
            scope: &input.scope,
            project_id: input.project_id.map(Id::from_uuid),
            account_id: input.account_id.map(Id::from_uuid),
            period: &input.period,
            limit_usd: input.limit_usd,
            limit_tokens: input.limit_tokens,
        })
        .await?;
    let dto = BudgetDto::from(&view);
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&format!("{API_PREFIX}/budgets/{}", dto.id)) {
        headers.insert(header::LOCATION, value);
    }
    Ok((StatusCode::CREATED, headers, Json(dto)))
}

#[utoipa::path(
    patch,
    path = "/budgets/{budgetId}",
    tag = "budgets",
    params(BudgetPath),
    request_body = UpdateBudget,
    responses(
        (status = 200, body = BudgetDto),
        (status = 401, body = Problem),
        (status = 403, description = "`budget-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`budget-not-found`", body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, description = "`budget-invalid` with the refused fields", body = Problem),
    )
)]
pub(crate) async fn update_budget(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<BudgetPath>,
    ApiJson(input): ApiJson<UpdateBudget>,
) -> Result<Json<BudgetDto>, ApiError> {
    refuse_agent(context, budget_needs_person)?;
    let view = state
        .budgets
        .update(
            path.id(),
            &BudgetChanges {
                limit_usd: change_of(input.limit_usd),
                limit_tokens: change_of(input.limit_tokens),
            },
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(BudgetDto::from(&view)))
}

#[utoipa::path(
    delete,
    path = "/budgets/{budgetId}",
    tag = "budgets",
    params(BudgetPath, DeleteBudgetQuery),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = Problem),
        (status = 403, description = "`budget-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`budget-not-found`", body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, description = "The version is missing", body = Problem),
    )
)]
pub(crate) async fn delete_budget(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<BudgetPath>,
    ApiQuery(query): ApiQuery<DeleteBudgetQuery>,
) -> Result<StatusCode, ApiError> {
    refuse_agent(context, budget_needs_person)?;
    state
        .budgets
        .delete(path.id(), AppError::client_version(query.version)?)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/budgets/{budgetId}/release",
    tag = "budgets",
    params(BudgetPath),
    request_body = ReleaseBudget,
    responses(
        (status = 200, body = BudgetDto),
        (status = 401, body = Problem),
        (status = 403, description = "`budget-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`budget-not-found`", body = Problem),
        (status = 409, description = "`budget-not-reached` or a stale version", body = Problem),
    )
)]
pub(crate) async fn release_budget(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<BudgetPath>,
    ApiJson(input): ApiJson<ReleaseBudget>,
) -> Result<Json<BudgetDto>, ApiError> {
    refuse_agent(context, budget_needs_person)?;
    let view = state
        .budgets
        .release(path.id(), AppError::client_version(input.version)?)
        .await?;
    Ok(Json(BudgetDto::from(&view)))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};

    use crate::tests::{TestApi, bearer, local, send, test_api};

    async fn call(api: &TestApi, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        call_with(api, method, path, body, None).await
    }

    async fn call_with(
        api: &TestApi,
        method: &str,
        path: &str,
        body: Option<Value>,
        run: Option<&str>,
    ) -> (u16, Value) {
        let mut request = bearer(Request::builder().method(method).uri(path), &api.token)
            .header(axum::http::header::CONTENT_TYPE, "application/json");
        if let Some(run) = run {
            request = request.header(crate::RUN_HEADER, run);
        }
        let request = request
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    fn field_names(problem: &Value) -> Vec<String> {
        problem["errors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|error| error["field"].as_str().unwrap().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn a_budget_is_created_listed_changed_and_deleted() {
        let api = test_api().await;
        let (status, empty) = call(&api, "GET", "/api/v1/budgets", None).await;
        assert_eq!((status, &empty), (200, &json!({ "items": [] })));

        let (status, created) = call(
            &api,
            "POST",
            "/api/v1/budgets",
            Some(json!({
                "scope": "all", "period": "day", "limitUsd": 12.5, "limitTokens": 2000
            })),
        )
        .await;
        assert_eq!(status, 201, "{created}");
        assert_eq!(created["scope"], "all");
        assert_eq!(created["limitUsd"], 12.5);
        assert_eq!(created["limitTokens"], 2000);
        assert_eq!(created["version"], 1);
        assert_eq!(created["releasedUntil"], Value::Null);
        assert_eq!(created["standing"]["state"], "ok");
        assert_eq!(created["standing"]["percent"], 0);
        assert_eq!(created["standing"]["spentUsd"], 0.0);
        assert_eq!(created["standing"]["spentTokens"], 0);
        let id = created["id"].as_str().unwrap().to_owned();

        let (status, found) = call(&api, "GET", &format!("/api/v1/budgets/{id}"), None).await;
        assert_eq!((status, &found), (200, &created));

        let (status, patched) = call(
            &api,
            "PATCH",
            &format!("/api/v1/budgets/{id}"),
            Some(json!({ "version": 1, "limitTokens": null })),
        )
        .await;
        assert_eq!(status, 200, "{patched}");
        assert_eq!(patched["limitTokens"], Value::Null);
        assert_eq!(patched["limitUsd"], 12.5);
        assert_eq!(patched["version"], 2);
        let (status, problem) = call(
            &api,
            "PATCH",
            &format!("/api/v1/budgets/{id}"),
            Some(json!({ "version": 2, "limitUsd": null })),
        )
        .await;
        assert_eq!(
            (status, &problem["code"], field_names(&problem)),
            (
                422,
                &json!("budget-invalid"),
                vec![String::from("limitUsd")]
            )
        );
        let (status, problem) = call(
            &api,
            "PATCH",
            &format!("/api/v1/budgets/{id}"),
            Some(json!({ "version": 1, "limitUsd": 20 })),
        )
        .await;
        assert_eq!(
            (status, &problem["code"]),
            (409, &json!("version-conflict"))
        );

        let (status, problem) = call(&api, "DELETE", &format!("/api/v1/budgets/{id}"), None).await;
        assert_eq!((status, &problem["code"]), (422, &json!("query-invalid")));
        let (status, problem) = call(
            &api,
            "DELETE",
            &format!("/api/v1/budgets/{id}?version=1"),
            None,
        )
        .await;
        assert_eq!(
            (status, &problem["code"]),
            (409, &json!("version-conflict"))
        );
        let (status, _) = call(
            &api,
            "DELETE",
            &format!("/api/v1/budgets/{id}?version=2"),
            None,
        )
        .await;
        assert_eq!(status, 204);
        let (status, problem) = call(&api, "GET", &format!("/api/v1/budgets/{id}"), None).await;
        assert_eq!(
            (status, &problem["code"]),
            (404, &json!("budget-not-found"))
        );
    }

    #[tokio::test]
    async fn a_project_budget_names_its_project_and_a_scope_is_taken_once() {
        let api = test_api().await;
        let (_, project) = call(
            &api,
            "POST",
            "/api/v1/projects",
            Some(json!({ "key": "ARC", "name": "Arches" })),
        )
        .await;
        let body = json!({
            "scope": "project", "projectId": project["id"], "period": "month", "limitTokens": 9
        });
        let (status, created) = call(&api, "POST", "/api/v1/budgets", Some(body.clone())).await;
        assert_eq!(status, 201, "{created}");
        assert_eq!(
            (
                &created["projectKey"],
                &created["projectName"],
                &created["projectId"]
            ),
            (&json!("ARC"), &json!("Arches"), &project["id"])
        );
        assert_eq!(created["limitUsd"], Value::Null);
        let (status, problem) = call(&api, "POST", "/api/v1/budgets", Some(body)).await;
        assert_eq!(
            (status, &problem["code"]),
            (409, &json!("budget-duplicate"))
        );
        let (_, list) = call(&api, "GET", "/api/v1/budgets", None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn bad_input_is_refused_with_the_fields_that_caused_it() {
        let api = test_api().await;
        let unknown = "0199ffff-ffff-7fff-8fff-ffffffffffff";
        let cases = [
            (
                json!({ "scope": "all", "period": "day", "limitUsd": 0.001 }),
                vec!["limitUsd"],
            ),
            (json!({ "scope": "all", "period": "day" }), vec!["limitUsd"]),
            (
                json!({ "scope": "all", "period": "day", "limitUsd": 1, "projectId": unknown }),
                vec!["projectId"],
            ),
            (
                json!({ "scope": "project", "projectId": unknown, "period": "day", "limitUsd": 1 }),
                vec!["projectId"],
            ),
            (
                json!({ "scope": "account", "accountId": unknown, "period": "day", "limitUsd": 1 }),
                vec!["accountId"],
            ),
            (
                json!({ "scope": "team", "period": "week", "limitTokens": 0 }),
                vec!["scope", "period", "limitTokens"],
            ),
        ];
        for (body, fields) in cases {
            let (status, problem) = call(&api, "POST", "/api/v1/budgets", Some(body.clone())).await;
            assert_eq!(
                (status, &problem["code"], field_names(&problem)),
                (
                    422,
                    &json!("budget-invalid"),
                    fields
                        .iter()
                        .map(|name| (*name).to_owned())
                        .collect::<Vec<_>>()
                ),
                "{body}"
            );
        }
        for body in [
            json!({ "scope": "all", "period": "day", "limitUsd": 1, "extra": 1 }),
            json!({ "period": "day", "limitUsd": 1 }),
            json!({ "scope": "all", "period": "day", "limitUsd": "ten" }),
        ] {
            let (status, problem) = call(&api, "POST", "/api/v1/budgets", Some(body.clone())).await;
            assert_eq!(
                (status, &problem["code"]),
                (422, &json!("input-invalid")),
                "{body}"
            );
        }
        let (_, list) = call(&api, "GET", "/api/v1/budgets", None).await;
        assert_eq!(list, json!({ "items": [] }));
        let (status, problem) =
            call(&api, "GET", &format!("/api/v1/budgets/{unknown}"), None).await;
        assert_eq!(
            (status, &problem["code"]),
            (404, &json!("budget-not-found"))
        );
    }

    #[tokio::test]
    async fn an_agent_may_read_budgets_but_not_write_them() {
        let api = test_api().await;
        let (_, created) = call(
            &api,
            "POST",
            "/api/v1/budgets",
            Some(json!({ "scope": "all", "period": "day", "limitUsd": 5 })),
        )
        .await;
        let id = created["id"].as_str().unwrap().to_owned();
        let (status, _) = call_with(&api, "GET", "/api/v1/budgets", None, Some("run-1")).await;
        assert_eq!(status, 200);
        let writes = [
            (
                "POST",
                String::from("/api/v1/budgets"),
                json!({ "scope": "all", "period": "month", "limitUsd": 5 }),
            ),
            (
                "PATCH",
                format!("/api/v1/budgets/{id}"),
                json!({ "version": 1, "limitUsd": 6 }),
            ),
            (
                "DELETE",
                format!("/api/v1/budgets/{id}?version=1"),
                Value::Null,
            ),
        ];
        for (method, path, body) in writes {
            let body = (!body.is_null()).then_some(body);
            let (status, problem) = call_with(&api, method, &path, body, Some("run-1")).await;
            assert_eq!(
                (status, &problem["code"]),
                (403, &json!("budget-needs-person")),
                "{method} {path}"
            );
        }
        let (_, list) = call(&api, "GET", "/api/v1/budgets", None).await;
        assert_eq!(list["items"][0]["version"], 1);
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn budgets_need_a_login() {
        let api = test_api().await;
        for request in [
            local(Request::get("/api/v1/budgets")),
            local(Request::get(
                "/api/v1/budgets/0199ffff-ffff-7fff-8fff-ffffffffffff",
            )),
            local(Request::post("/api/v1/budgets")),
            local(Request::patch(
                "/api/v1/budgets/0199ffff-ffff-7fff-8fff-ffffffffffff",
            )),
            local(Request::delete(
                "/api/v1/budgets/0199ffff-ffff-7fff-8fff-ffffffffffff?version=1",
            )),
        ] {
            let (status, _, _) = send(&api.router, request.body(Body::empty()).unwrap()).await;
            assert_eq!(status, 401);
        }
    }
}
