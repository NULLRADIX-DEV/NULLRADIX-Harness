use std::fmt;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use nullradix_app::login::{LoginState, LoginStatus, login_not_found};
use nullradix_domain::{AccountKind, Id};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::accounts::{AccountDto, AccountKindDto, AccountPath};
use crate::{ApiError, ApiJson, ApiPath, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LoginStateDto {
    Running,
    Done,
    Failed,
    Cancelled,
}

impl From<LoginState> for LoginStateDto {
    fn from(state: LoginState) -> Self {
        match state {
            LoginState::Running => Self::Running,
            LoginState::Done => Self::Done,
            LoginState::Failed => Self::Failed,
            LoginState::Cancelled => Self::Cancelled,
        }
    }
}

/// How the login of an account stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginDto {
    pub state: LoginStateDto,
    pub started_at: i64,
    /// The login page, for when no browser opened.
    pub url: Option<String>,
    /// The one-time code of a Codex device login, to type on the login page.
    pub device_code: Option<String>,
    /// The end of what the login program printed; the reason when the login failed.
    pub output: String,
}

impl From<LoginStatus> for LoginDto {
    fn from(status: LoginStatus) -> Self {
        Self {
            state: status.state.into(),
            started_at: status.started_at.as_millis(),
            url: status.url,
            device_code: status.device_code,
            output: status.output,
        }
    }
}

/// A new account logged in right away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountLoginDto {
    pub account: AccountDto,
    pub login: LoginDto,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartLogin {
    /// Filled into the login page of the browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Codex only: log in with a code typed on the login page instead of a local callback.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub device: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateAccountLogin {
    /// Without a name the account is named after its email once it is logged in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// `claude` when missing; `codex` logs in to a `ChatGPT` account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<AccountKindDto>,
    /// Codex only: log in with a code typed on the login page instead of a local callback.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub device: bool,
}

/// The code the browser shows after logging in.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoginCode {
    #[schema(format = Password)]
    pub code: String,
}

impl fmt::Debug for LoginCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginCode").finish_non_exhaustive()
    }
}

#[utoipa::path(
    post,
    path = "/accounts/login",
    tag = "accounts",
    request_body = CreateAccountLogin,
    responses(
        (status = 202, description = "The account is added and its login runs", body = AccountLoginDto),
        (status = 401, body = Problem),
        (status = 409, description = "Another Codex login runs (`codex-login-busy`)", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn create_account_login(
    State(state): State<ApiState>,
    ApiJson(input): ApiJson<CreateAccountLogin>,
) -> Result<(StatusCode, Json<AccountLoginDto>), ApiError> {
    // the daemon only listens on loopback, so the local callback works and `device` stays optional
    let kind = input.kind.map_or(AccountKind::Claude, AccountKind::from);
    let (account, login) = state
        .logins
        .create_and_login(
            input.name.as_deref().unwrap_or_default(),
            input.email.as_deref(),
            (kind, input.device),
        )
        .await?;
    if kind == AccountKind::Claude {
        crate::claude_theme::resync(&state).await;
    }
    let body = AccountLoginDto {
        account: account.into(),
        login: login.into(),
    };
    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/accounts/{accountId}/login",
    tag = "accounts",
    params(AccountPath),
    request_body = StartLogin,
    responses(
        (status = 202, description = "The login runs; a running one is ended first", body = LoginDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Another Codex login runs (`codex-login-busy`)", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn start_login(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<AccountPath>,
    ApiJson(input): ApiJson<StartLogin>,
) -> Result<(StatusCode, Json<LoginDto>), ApiError> {
    let account = state.accounts.get(Id::from_uuid(path.account_id)).await?;
    let login = state
        .logins
        .login(&account, input.email.as_deref(), input.device)
        .await?;
    Ok((StatusCode::ACCEPTED, Json(login.into())))
}

#[utoipa::path(
    get,
    path = "/accounts/{accountId}/login",
    tag = "accounts",
    params(AccountPath),
    responses(
        (status = 200, body = LoginDto),
        (status = 401, body = Problem),
        (status = 404, description = "No such account, or it had no login yet", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn get_login(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<AccountPath>,
) -> Result<Json<LoginDto>, ApiError> {
    let account = state.accounts.get(Id::from_uuid(path.account_id)).await?;
    state
        .logins
        .status(account.id())
        .map(|status| Json(status.into()))
        .ok_or_else(|| login_not_found(account.slug()).into())
}

#[utoipa::path(
    delete,
    path = "/accounts/{accountId}/login",
    tag = "accounts",
    params(AccountPath),
    responses(
        (status = 204, description = "The login is ended, or there was none"),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn cancel_login(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<AccountPath>,
) -> Result<StatusCode, ApiError> {
    let account = state.accounts.get(Id::from_uuid(path.account_id)).await?;
    state.logins.cancel(account.id(), true);
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/accounts/{accountId}/login/code",
    tag = "accounts",
    params(AccountPath),
    request_body = LoginCode,
    responses(
        (status = 204, description = "The code went to the running login"),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "No login runs for the account", body = Problem),
        (status = 422, description = "A Codex login takes no code (`login-code-not-needed`)", body = Problem),
    )
)]
pub(crate) async fn send_login_code(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<AccountPath>,
    ApiJson(input): ApiJson<LoginCode>,
) -> Result<StatusCode, ApiError> {
    let account = state.accounts.get(Id::from_uuid(path.account_id)).await?;
    state.logins.code(&account, &input.code)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::json;

    use crate::tests::{TestApi, bearer, send, test_api};

    async fn call(
        api: &TestApi,
        request: axum::http::request::Builder,
        body: Option<serde_json::Value>,
    ) -> (axum::http::StatusCode, serde_json::Value) {
        let request = bearer(request, &api.token);
        let request = match body {
            Some(body) => request
                .header("content-type", "application/json")
                .body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        }
        .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status, json)
    }

    #[tokio::test]
    async fn a_login_is_started_followed_fed_a_code_and_ended() {
        let api = test_api().await;
        let (_, created) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Max" })),
        )
        .await;
        let id = created["id"].as_str().unwrap().to_owned();
        let login = format!("/api/v1/accounts/{id}/login");

        let (status, missing) = call(&api, Request::get(&login), None).await;
        assert_eq!(
            (status.as_u16(), missing["code"].as_str()),
            (404, Some("login-not-found"))
        );
        let (status, idle) = call(
            &api,
            Request::post(format!("{login}/code")),
            Some(json!({ "code": "abc" })),
        )
        .await;
        assert_eq!(
            (status.as_u16(), idle["code"].as_str()),
            (409, Some("account-login-not-running"))
        );

        let (status, started) = call(&api, Request::post(&login), Some(json!({}))).await;
        assert_eq!(status, 202);
        assert_eq!(started["state"], "running");
        let (status, shown) = call(&api, Request::get(&login), None).await;
        assert_eq!(status, 200);
        assert!(shown["startedAt"].as_i64().unwrap() > 0);

        let (status, _) = call(
            &api,
            Request::post(format!("{login}/code")),
            Some(json!({ "code": " the-code " })),
        )
        .await;
        assert_eq!(status, 204);
        let (status, blank) = call(
            &api,
            Request::post(format!("{login}/code")),
            Some(json!({ "code": " " })),
        )
        .await;
        assert_eq!(
            (status.as_u16(), blank["code"].as_str()),
            (422, Some("input-invalid"))
        );

        let (status, _) = call(&api, Request::delete(&login), None).await;
        assert_eq!(status, 204);
        let (_, ended) = call(&api, Request::get(&login), None).await;
        assert_eq!(ended["state"], "cancelled");
    }

    #[tokio::test]
    async fn an_account_can_be_added_and_logged_in_in_one_step() {
        let api = test_api().await;
        let (status, body) = call(
            &api,
            Request::post("/api/v1/accounts/login"),
            Some(json!({ "email": "me@example.com" })),
        )
        .await;
        assert_eq!(status, 202);
        assert_eq!(body["account"]["name"], "me@example.com");
        assert_eq!(body["login"]["state"], "running");

        let (status, bad) = call(
            &api,
            Request::post("/api/v1/accounts/login"),
            Some(json!({ "email": "me@example.com & calc" })),
        )
        .await;
        assert_eq!(
            (status.as_u16(), bad["code"].as_str()),
            (422, Some("account-invalid"))
        );
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_codex_login_runs_alone_and_takes_no_code() {
        let api = test_api().await;
        let (status, first) = call(
            &api,
            Request::post("/api/v1/accounts/login"),
            Some(json!({ "kind": "codex", "device": true })),
        )
        .await;
        assert_eq!(status, 202);
        assert_eq!(first["account"]["kind"], "codex");
        assert_eq!(first["login"]["state"], "running");
        let id = first["account"]["id"].as_str().unwrap().to_owned();

        let (status, busy) = call(
            &api,
            Request::post("/api/v1/accounts/login"),
            Some(json!({ "kind": "codex" })),
        )
        .await;
        assert_eq!(
            (status.as_u16(), busy["code"].as_str()),
            (409, Some("codex-login-busy"))
        );
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 2);

        let (status, code) = call(
            &api,
            Request::post(format!("/api/v1/accounts/{id}/login/code")),
            Some(json!({ "code": "abc" })),
        )
        .await;
        assert_eq!(
            (status.as_u16(), code["code"].as_str()),
            (422, Some("login-code-not-needed"))
        );

        // a Claude login is not held back by it
        let (status, _) = call(
            &api,
            Request::post("/api/v1/accounts/login"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, 202);
    }

    #[tokio::test]
    async fn an_openrouter_account_has_no_login() {
        let api = test_api().await;
        let (status, body) = call(
            &api,
            Request::post("/api/v1/accounts/login"),
            Some(json!({ "kind": "openrouter" })),
        )
        .await;
        assert_eq!(
            (status.as_u16(), body["code"].as_str()),
            (422, Some("login-kind-unsupported"))
        );
    }

    #[tokio::test]
    async fn unknown_accounts_have_no_login_routes() {
        let api = test_api().await;
        let ghost = "/api/v1/accounts/00000000-0000-0000-0000-000000000009/login";
        for request in [Request::get(ghost), Request::delete(ghost)] {
            let (status, body) = call(&api, request, None).await;
            assert_eq!(
                (status.as_u16(), body["code"].as_str()),
                (404, Some("account-not-found"))
            );
        }
        let (status, body) = call(&api, Request::post(ghost), Some(json!({}))).await;
        assert_eq!(
            (status.as_u16(), body["code"].as_str()),
            (404, Some("account-not-found"))
        );
    }

    #[test]
    fn the_code_never_shows_in_debug_output() {
        let code = super::LoginCode {
            code: String::from("one-time-code-123"),
        };
        assert!(!format!("{code:?}").contains("one-time-code"));
    }
}
