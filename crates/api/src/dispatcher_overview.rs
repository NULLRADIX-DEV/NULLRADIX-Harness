//! The dispatcher log and the suggestions for its configuration.

use axum::Json;
use axum::extract::{Extension, State};
use nullradix_app::auth::Principal;
use nullradix_app::dispatch::log::{LogLevel, LogLine, LogPage, LogRequest};
use nullradix_app::dispatch::suggestions::{SuggestionList, needs_person};
use nullradix_domain::{PatchOp, PatchValue, Suggestion, SuggestionKind};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, command_writer, require_person};
use crate::dispatcher_config::DispatcherConfigView;
use crate::{ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LogLevelDto {
    Debug,
    Info,
    Warn,
    Error,
}

impl From<LogLevel> for LogLevelDto {
    fn from(level: LogLevel) -> Self {
        match level {
            LogLevel::Debug => Self::Debug,
            LogLevel::Info => Self::Info,
            LogLevel::Warn => Self::Warn,
            LogLevel::Error => Self::Error,
        }
    }
}

/// One decision of the dispatcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LogLineDto {
    pub id: Uuid,
    /// Unix milliseconds.
    pub at: i64,
    pub level: LogLevelDto,
    /// At most 2000 characters.
    pub message: String,
    pub run_id: Option<Uuid>,
    /// Ticket or question key.
    pub subject: Option<String>,
}

impl From<LogLine> for LogLineDto {
    fn from(line: LogLine) -> Self {
        Self {
            id: line.id,
            at: line.at.as_millis(),
            level: line.level.into(),
            message: line.message,
            run_id: line.run.map(|run| run.as_uuid()),
            subject: line.subject,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LogPageDto {
    /// Newest first.
    pub items: Vec<LogLineDto>,
    /// Pass as `before` for the older lines; none on the last page.
    pub next: Option<String>,
}

impl From<LogPage> for LogPageDto {
    fn from(page: LogPage) -> Self {
        Self {
            items: page.lines.into_iter().map(Into::into).collect(),
            next: page.next.map(|cursor| cursor.text()),
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub(crate) struct LogQuery {
    /// The `next` of the page before.
    before: Option<String>,
    /// Lowest level shown: `debug`, `info`, `warn` or `error`.
    level: Option<String>,
    /// Only lines about this ticket or question key.
    subject: Option<String>,
    /// Only lines of this run.
    run_id: Option<Uuid>,
    /// Lines per page, 1 to 200, 100 by default.
    limit: Option<u32>,
}

#[utoipa::path(
    get,
    path = "/dispatcher/log",
    tag = "dispatcher",
    params(LogQuery),
    responses(
        (status = 200, body = LogPageDto),
        (status = 401, body = Problem),
        (status = 422, description = "`dispatcher-log-query-invalid`, the field in `errors`", body = Problem),
    )
)]
pub(crate) async fn get_dispatcher_log(
    State(state): State<ApiState>,
    ApiQuery(query): ApiQuery<LogQuery>,
) -> Result<Json<LogPageDto>, ApiError> {
    let request = LogRequest {
        before: query.before,
        level: query.level,
        subject: query.subject,
        run: query.run_id,
        limit: query.limit,
    };
    Ok(Json(state.dispatcher_log.page(&request).await?.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SuggestionKindDto {
    TurnsTooLow,
    TimeoutTooLow,
    ProfileOvertaken,
    EscalationTargetDominates,
    RuleFails,
    ProfileOversized,
    ContextFull,
    ProfileUnused,
}

impl From<SuggestionKind> for SuggestionKindDto {
    fn from(kind: SuggestionKind) -> Self {
        match kind {
            SuggestionKind::TurnsTooLow => Self::TurnsTooLow,
            SuggestionKind::TimeoutTooLow => Self::TimeoutTooLow,
            SuggestionKind::ProfileOvertaken => Self::ProfileOvertaken,
            SuggestionKind::EscalationTargetDominates => Self::EscalationTargetDominates,
            SuggestionKind::RuleFails => Self::RuleFails,
            SuggestionKind::ProfileOversized => Self::ProfileOversized,
            SuggestionKind::ContextFull => Self::ContextFull,
            SuggestionKind::ProfileUnused => Self::ProfileUnused,
        }
    }
}

/// A number or a profile name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum PatchValueDto {
    Number(i64),
    Text(String),
}

impl From<PatchValue> for PatchValueDto {
    fn from(value: PatchValue) -> Self {
        match value {
            PatchValue::Number(number) => Self::Number(number),
            PatchValue::Text(text) => Self::Text(text),
        }
    }
}

/// One change of a suggestion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PatchOpDto {
    /// `profiles.<name>.maxTurns|timeoutMinutes`, `defaultProfile` or `rules.<index>.profile`.
    pub path: String,
    /// The value the suggestion was worked out on.
    pub from: PatchValueDto,
    pub to: PatchValueDto,
}

impl From<PatchOp> for PatchOpDto {
    fn from(op: PatchOp) -> Self {
        Self {
            path: op.target.path(),
            from: op.from.into(),
            to: op.to.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceDto {
    /// Runs looked at.
    pub runs: i64,
    pub hits: i64,
    /// Hits per run, 0 to 1.
    pub rate: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionDto {
    /// 16 hex characters.
    pub id: String,
    pub kind: SuggestionKindDto,
    pub title: String,
    pub reason: String,
    pub profile: Option<String>,
    /// One-based place of the rule.
    pub rule: Option<u32>,
    /// None for a hint.
    pub patch: Option<Vec<PatchOpDto>>,
    pub weight: f64,
    pub evidence: Option<EvidenceDto>,
}

impl From<Suggestion> for SuggestionDto {
    fn from(suggestion: Suggestion) -> Self {
        Self {
            id: suggestion.id,
            kind: suggestion.kind.into(),
            title: suggestion.title,
            reason: suggestion.reason,
            profile: suggestion.profile,
            rule: suggestion
                .rule
                .map(|rule| u32::try_from(rule).unwrap_or(u32::MAX)),
            patch: suggestion
                .patch
                .map(|ops| ops.into_iter().map(Into::into).collect()),
            weight: suggestion.weight,
            evidence: suggestion.evidence.map(|evidence| EvidenceDto {
                runs: evidence.runs,
                hits: evidence.hits,
                rate: evidence.rate,
            }),
        }
    }
}

/// A profile in use with too few runs for a judgement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InsufficientDto {
    pub profile: String,
    pub runs: i64,
    pub needed: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionListDto {
    /// Hash of the configuration the list rests on; applying sends it back.
    pub config_hash: String,
    /// Work runs looked at.
    pub runs: i64,
    pub projects: i64,
    /// Unix milliseconds the runs looked at start from.
    pub window_starts_at: i64,
    pub items: Vec<SuggestionDto>,
    pub dismissed: Vec<SuggestionDto>,
    pub insufficient: Vec<InsufficientDto>,
}

impl From<SuggestionList> for SuggestionListDto {
    fn from(list: SuggestionList) -> Self {
        Self {
            config_hash: list.config_hash,
            runs: list.basis.runs,
            projects: list.basis.projects,
            window_starts_at: list.basis.since.as_millis(),
            items: list.suggestions.into_iter().map(Into::into).collect(),
            dismissed: list.dismissed.into_iter().map(Into::into).collect(),
            insufficient: list
                .insufficient
                .into_iter()
                .map(|item| InsufficientDto {
                    profile: item.profile,
                    runs: item.runs,
                    needed: item.needed,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApplySuggestion {
    /// The `configHash` of the list the suggestion came from.
    pub config_hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppliedSuggestionDto {
    pub config: DispatcherConfigView,
    pub list: SuggestionListDto,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct SuggestionPath {
    /// 16 hex characters.
    id: String,
}

#[utoipa::path(
    get,
    path = "/dispatcher/suggestions",
    tag = "dispatcher",
    responses((status = 200, body = SuggestionListDto), (status = 401, body = Problem))
)]
pub(crate) async fn list_suggestions(
    State(state): State<ApiState>,
) -> Result<Json<SuggestionListDto>, ApiError> {
    Ok(Json(state.suggestions.list().await?.into()))
}

#[utoipa::path(
    post,
    path = "/dispatcher/suggestions/{id}/apply",
    tag = "dispatcher",
    params(SuggestionPath),
    request_body = ApplySuggestion,
    responses(
        (status = 200, body = AppliedSuggestionDto),
        (status = 401, body = Problem),
        (status = 403, description = "Refused like a configuration save: `command-change-needs-person` or `step-up-required`", body = Problem),
        (status = 404, description = "`suggestion-not-found`", body = Problem),
        (status = 409, description = "`suggestion-config-changed` or `version-conflict`: reload the list", body = Problem),
        (status = 422, description = "`suggestion-id-invalid`, `suggestion-is-hint` or `dispatcher-config-invalid`", body = Problem),
    )
)]
pub(crate) async fn apply_suggestion(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<SuggestionPath>,
    ApiJson(input): ApiJson<ApplySuggestion>,
) -> Result<Json<AppliedSuggestionDto>, ApiError> {
    let refusal = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?;
    let applied = state
        .suggestions
        .apply(&path.id, &input.config_hash, refusal)
        .await?;
    Ok(Json(AppliedSuggestionDto {
        config: applied.config.into(),
        list: applied.list.into(),
    }))
}

#[utoipa::path(
    post,
    path = "/dispatcher/suggestions/{id}/dismiss",
    tag = "dispatcher",
    params(SuggestionPath),
    responses(
        (status = 200, description = "The list with the suggestion hidden", body = SuggestionListDto),
        (status = 401, body = Problem),
        (status = 403, description = "`suggestion-needs-person`: tokens and agents may not hide", body = Problem),
        (status = 422, description = "`suggestion-id-invalid`", body = Problem),
    )
)]
pub(crate) async fn dismiss_suggestion(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<SuggestionPath>,
) -> Result<Json<SuggestionListDto>, ApiError> {
    require_person(&principal, context, needs_person)?;
    Ok(Json(
        state.suggestions.dismiss(&path.id, true).await?.into(),
    ))
}

#[utoipa::path(
    delete,
    path = "/dispatcher/suggestions/{id}/dismiss",
    tag = "dispatcher",
    params(SuggestionPath),
    responses(
        (status = 200, description = "The list with the suggestion shown again", body = SuggestionListDto),
        (status = 401, body = Problem),
        (status = 403, description = "`suggestion-needs-person`: tokens and agents may not show", body = Problem),
        (status = 422, description = "`suggestion-id-invalid`", body = Problem),
    )
)]
pub(crate) async fn restore_suggestion(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<SuggestionPath>,
) -> Result<Json<SuggestionListDto>, ApiError> {
    require_person(&principal, context, needs_person)?;
    Ok(Json(
        state.suggestions.dismiss(&path.id, false).await?.into(),
    ))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::json;

    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, local, open_session, send, test_api,
    };

    async fn call(
        api: &TestApi,
        request: axum::http::request::Builder,
        body: Option<serde_json::Value>,
    ) -> (u16, serde_json::Value) {
        let request = bearer(request, &api.token);
        let request = match body {
            Some(body) => request
                .header("content-type", "application/json")
                .body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        }
        .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    #[tokio::test]
    async fn the_log_pages_and_names_the_bad_part_of_a_query() {
        let api = test_api().await;
        let (status, body) = call(&api, local(Request::get("/api/v1/dispatcher/log")), None).await;
        assert_eq!(status, 200);
        assert!(body["items"].is_array());
        assert_eq!(body["next"], json!(null));
        for (query, field) in [
            ("limit=0", "limit"),
            ("limit=201", "limit"),
            ("level=loud", "level"),
            ("before=nope", "before"),
        ] {
            let path = format!("/api/v1/dispatcher/log?{query}");
            let (status, body) = call(&api, local(Request::get(path.as_str())), None).await;
            assert_eq!(status, 422, "{query}");
            assert_eq!(body["code"], "dispatcher-log-query-invalid");
            assert_eq!(body["errors"][0]["field"], field, "{body}");
        }
    }

    #[tokio::test]
    async fn suggestions_list_and_refuse_stale_unknown_and_bad_ids() {
        let api = test_api().await;
        let (status, list) = call(
            &api,
            local(Request::get("/api/v1/dispatcher/suggestions")),
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(list["items"], json!([]));
        let hash = list["configHash"].as_str().unwrap().to_owned();
        let apply = |id: &str| {
            local(Request::post(format!(
                "/api/v1/dispatcher/suggestions/{id}/apply"
            )))
        };
        let (status, body) = call(
            &api,
            apply("0123456789abcdef"),
            Some(json!({ "configHash": "x" })),
        )
        .await;
        assert_eq!(
            (status, &body["code"]),
            (409, &json!("suggestion-config-changed"))
        );
        let (status, body) = call(
            &api,
            apply("0123456789abcdef"),
            Some(json!({ "configHash": hash })),
        )
        .await;
        assert_eq!(
            (status, &body["code"]),
            (404, &json!("suggestion-not-found"))
        );
        let (status, body) = call(&api, apply("nope"), Some(json!({ "configHash": hash }))).await;
        assert_eq!(
            (status, &body["code"]),
            (422, &json!("suggestion-id-invalid"))
        );
        let bad = "/api/v1/dispatcher/suggestions/NOPE/dismiss";
        let (status, body) = call(&api, local(Request::post(bad)), None).await;
        assert_eq!(
            (status, &body["code"]),
            (403, &json!("suggestion-needs-person")),
            "a token is refused before the id is looked at"
        );
    }

    #[tokio::test]
    async fn only_the_person_in_the_app_hides_and_shows_suggestions() {
        let api = test_api().await;
        let dismiss = "/api/v1/dispatcher/suggestions/0123456789abcdef/dismiss";
        for request in [Request::post(dismiss), Request::delete(dismiss)] {
            let (status, body) = call(&api, local(request), None).await;
            assert_eq!(
                (status, &body["code"]),
                (403, &json!("suggestion-needs-person"))
            );
        }
        let cookie = open_session(&api).await;
        for mark in [in_run, in_session] {
            let request = mark(as_person(Request::post(dismiss), &cookie))
                .body(Body::empty())
                .unwrap();
            let (status, _, body) = send(&api.router, request).await;
            assert_eq!(status.as_u16(), 403);
            assert_eq!(body["code"], "suggestion-needs-person");
        }
        for request in [Request::post(dismiss), Request::delete(dismiss)] {
            let request = as_person(request, &cookie).body(Body::empty()).unwrap();
            let (status, _, body) = send(&api.router, request).await;
            assert_eq!(status.as_u16(), 200, "{body}");
        }
        let bad = "/api/v1/dispatcher/suggestions/NOPE/dismiss";
        let request = as_person(Request::post(bad), &cookie)
            .body(Body::empty())
            .unwrap();
        let (status, _, body) = send(&api.router, request).await;
        assert_eq!(
            (status.as_u16(), &body["code"]),
            (422, &json!("suggestion-id-invalid"))
        );
    }
}
