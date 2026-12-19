use axum::Json;
use axum::extract::State;
use nullradix_app::costs::CostsRequest;
use nullradix_domain::{CostGroup, CostGroupBy, CostReport, CostTotals, Id, Project, day_label};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{ApiError, ApiQuery, ApiState, Problem};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub(crate) struct CostsQuery {
    /// First day as `YYYY-MM-DD`; the first day of the month of `to` when left out.
    from: Option<String>,
    /// Last day as `YYYY-MM-DD` in local time; today when left out. A range has at most 366 days.
    to: Option<String>,
    /// `day` (the default), `project`, `account`, `model`, `ticket` or `team`.
    #[param(value_type = Option<CostGroupByDto>)]
    group_by: Option<String>,
    /// Count the runs of this project only.
    project_id: Option<Uuid>,
    /// Count the runs on this account only.
    account_id: Option<Uuid>,
    /// Runs of this ticket only (no question keys); without `from` and `to` its whole history.
    ticket_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CostGroupByDto {
    Day,
    Project,
    Account,
    Model,
    Ticket,
    Team,
}

impl From<CostGroupBy> for CostGroupByDto {
    fn from(group: CostGroupBy) -> Self {
        match group {
            CostGroupBy::Day => Self::Day,
            CostGroupBy::Project => Self::Project,
            CostGroupBy::Account => Self::Account,
            CostGroupBy::Model => Self::Model,
            CostGroupBy::Ticket => Self::Ticket,
            CostGroupBy::Team => Self::Team,
        }
    }
}

/// Dollars and tokens of a set of runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CostTotalsDto {
    pub runs: u32,
    /// Claude's own price for the runs; for a Pro or Max login that is no billed money.
    pub cost_usd: f64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    /// Runs, or in a model group model entries, that report no cost.
    pub runs_without_cost: u32,
}

impl From<CostTotals> for CostTotalsDto {
    fn from(totals: CostTotals) -> Self {
        Self {
            runs: totals.runs,
            cost_usd: totals.cost_usd,
            input_tokens: totals.input_tokens,
            output_tokens: totals.output_tokens,
            cache_read_tokens: totals.cache_read_tokens,
            cache_write_tokens: totals.cache_write_tokens,
            runs_without_cost: totals.runs_without_cost,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CostGroupDto {
    /// A day, project key, account id, model, ticket key or team id; `none` for runs without one.
    pub key: String,
    pub label: String,
    #[serde(flatten)]
    pub totals: CostTotalsDto,
}

impl From<CostGroup> for CostGroupDto {
    fn from(group: CostGroup) -> Self {
        Self {
            key: group.key,
            label: group.label,
            totals: group.totals.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CostReportDto {
    /// First day, `YYYY-MM-DD`.
    pub from: String,
    /// Last day, `YYYY-MM-DD`.
    pub to: String,
    pub group_by: CostGroupByDto,
    /// Over every run counted; a run split over models counts once here.
    pub total: CostTotalsDto,
    /// Days oldest first; every other grouping dearest first.
    pub items: Vec<CostGroupDto>,
    /// Ticket or team groups were cut at 200; the total still covers them.
    pub more: bool,
}

impl From<CostReport> for CostReportDto {
    fn from(report: CostReport) -> Self {
        Self {
            from: day_label(report.first_day),
            to: day_label(report.last_day),
            group_by: report.group_by.into(),
            total: report.total.into(),
            items: report.items.into_iter().map(Into::into).collect(),
            more: report.more,
        }
    }
}

#[utoipa::path(
    get,
    path = "/costs",
    tag = "costs",
    params(CostsQuery),
    responses(
        (status = 200, body = CostReportDto),
        (status = 401, body = Problem),
        (status = 404, description = "Unknown project, account or ticket", body = Problem),
        (status = 422, description = "Bad range, grouping or ticket key, or too many runs in the range", body = Problem),
    )
)]
pub(crate) async fn get_costs(
    State(state): State<ApiState>,
    ApiQuery(query): ApiQuery<CostsQuery>,
) -> Result<Json<CostReportDto>, ApiError> {
    let report = state
        .costs
        .get(CostsRequest {
            from: query.from.as_deref(),
            to: query.to.as_deref(),
            group_by: query.group_by.as_deref(),
            project: query.project_id.map(Id::<Project>::from_uuid),
            account: query.account_id.map(Id::from_uuid),
            ticket: query.ticket_key.as_deref(),
        })
        .await?;
    Ok(Json(report.into()))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::json;

    use crate::tests::{bearer, in_run, in_session, local, send, test_api};

    async fn get(path: &str, authorized: bool) -> (u16, serde_json::Value) {
        let api = test_api().await;
        let request = local(Request::get(format!("/api/v1/costs{path}")));
        let request = if authorized {
            bearer(request, &api.token)
        } else {
            request
        };
        let (status, _, body) = send(&api.router, request.body(Body::empty()).unwrap()).await;
        (status.as_u16(), body)
    }

    #[tokio::test]
    async fn an_empty_range_lists_its_days_with_zeros() {
        let (status, body) = get("?from=2026-11-20&to=2026-11-22", true).await;
        assert_eq!(status, 200);
        assert_eq!(body["from"], "2026-11-20");
        assert_eq!(body["to"], "2026-11-22");
        assert_eq!(body["groupBy"], "day");
        assert_eq!(body["more"], false);
        assert_eq!(body["total"]["runs"], 0);
        assert_eq!(body["total"]["costUsd"], 0.0);
        assert_eq!(body["items"].as_array().unwrap().len(), 3);
        assert_eq!(body["items"][1]["key"], "2026-11-21");
        assert_eq!(body["items"][1]["label"], "2026-11-21");
        assert_eq!(body["items"][1]["runsWithoutCost"], 0);
    }

    #[tokio::test]
    async fn the_range_defaults_to_this_month_and_other_groupings_start_empty() {
        let (status, body) = get("?groupBy=model", true).await;
        assert_eq!(status, 200);
        assert_eq!(body["groupBy"], "model");
        assert_eq!(body["items"], json!([]));
        let (from, to) = (body["from"].as_str().unwrap(), body["to"].as_str().unwrap());
        assert!(from.ends_with("-01"), "{from}");
        assert_eq!(&from[..7], &to[..7]);
    }

    #[tokio::test]
    async fn bad_input_is_a_problem_with_a_stable_code() {
        for (query, code) in [
            ("?from=2026-02-30", "costs-range-invalid"),
            ("?from=config", "costs-range-invalid"),
            ("?from=2026-11-27&to=2026-11-26", "costs-range-invalid"),
            ("?from=2025-01-01&to=2026-11-26", "costs-range-invalid"),
            ("?groupBy=crew", "costs-group-invalid"),
            ("?ticketKey=nope", "ticket-id-invalid"),
        ] {
            let (status, body) = get(query, true).await;
            assert_eq!((status, &body["code"]), (422, &json!(code)), "{query}");
        }
        for (query, code) in [
            (
                "?projectId=0190a0b0-0000-7000-8000-000000000001",
                "project-not-found",
            ),
            (
                "?accountId=0190a0b0-0000-7000-8000-000000000001",
                "account-not-found",
            ),
            ("?ticketKey=ARC-0001", "ticket-not-found"),
        ] {
            let (status, body) = get(query, true).await;
            assert_eq!((status, &body["code"]), (404, &json!(code)), "{query}");
        }
    }

    #[tokio::test]
    async fn the_route_needs_a_token() {
        let (status, _) = get("", false).await;
        assert_eq!(status, 401);
    }

    #[tokio::test]
    async fn a_run_and_a_session_may_read_the_costs() {
        let api = test_api().await;
        for mark in [in_run, in_session] {
            let request = mark(bearer(local(Request::get("/api/v1/costs")), &api.token));
            let (status, _, body) = send(&api.router, request.body(Body::empty()).unwrap()).await;
            assert_eq!(status.as_u16(), 200, "{body}");
            assert_eq!(body["groupBy"], "day");
        }
    }
}
