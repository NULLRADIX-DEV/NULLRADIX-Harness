use std::fmt;

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use nullradix_app::AppError;
use nullradix_app::accounts::AccountPatch;
use nullradix_app::auth::Principal;
use nullradix_app::dispatch::accounts::AccountPause;
use nullradix_domain::{Account, AccountKind, Id};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, command_writer};
use crate::tickets::present;
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem, SecretJson};

/// Provider an account belongs to; fixed when the account is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AccountKindDto {
    Claude,
    Codex,
    Openrouter,
}

impl From<AccountKind> for AccountKindDto {
    fn from(kind: AccountKind) -> Self {
        match kind {
            AccountKind::Claude => Self::Claude,
            AccountKind::Codex => Self::Codex,
            AccountKind::Openrouter => Self::Openrouter,
        }
    }
}

impl From<AccountKindDto> for AccountKind {
    fn from(kind: AccountKindDto) -> Self {
        match kind {
            AccountKindDto::Claude => Self::Claude,
            AccountKindDto::Codex => Self::Codex,
            AccountKindDto::Openrouter => Self::Openrouter,
        }
    }
}

/// An account as the API shows it; its secrets never leave the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountDto {
    pub id: Uuid,
    /// Short id used in labels such as `account:max` and on the command line.
    pub slug: String,
    pub name: String,
    pub kind: AccountKindDto,
    /// Claude folder as typed; none for the default account, using the server login.
    pub config_dir: Option<String>,
    pub enabled: bool,
    /// Only used when no other allowed account is free.
    pub fallback: bool,
    /// Usage ceiling in percent for the five hour window; none uses the dispatcher's default.
    pub limit_five_hour: Option<i64>,
    /// Usage ceiling in percent for the week; none uses the dispatcher's default.
    pub limit_week: Option<i64>,
    /// Whether runs of this account start with a stored long-lived token.
    pub has_run_token: bool,
    /// End of the dispatcher's pause for the account in Unix milliseconds, if one is set.
    pub paused_until: Option<i64>,
    /// `usage-limit`, `auth-missing` or `manual` while the account is paused.
    pub pause_reason: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub version: i64,
}

impl From<Account> for AccountDto {
    fn from(account: Account) -> Self {
        Self {
            id: account.id().as_uuid(),
            slug: account.slug().to_string(),
            name: account.name().as_str().to_owned(),
            kind: account.kind().into(),
            config_dir: account.config_dir().map(|dir| dir.as_str().to_owned()),
            enabled: account.enabled(),
            fallback: account.fallback(),
            limit_five_hour: account
                .limit_five_hour()
                .map(|limit| i64::from(limit.percent())),
            limit_week: account.limit_week().map(|limit| i64::from(limit.percent())),
            has_run_token: account.has_run_token(),
            paused_until: None,
            pause_reason: None,
            created_at: account.created_at().as_millis(),
            updated_at: account.updated_at().as_millis(),
            version: account.version().value(),
        }
    }
}

impl AccountDto {
    fn paused(mut self, pause: Option<&AccountPause>) -> Self {
        self.paused_until = pause.map(|pause| pause.until.as_millis());
        self.pause_reason = pause.map(|pause| pause.reason.as_str().to_owned());
        self
    }
}

/// The account with the pause it has now.
async fn present_account(state: &ApiState, account: Account) -> Result<AccountDto, ApiError> {
    let id = account.id();
    let pauses = state.account_pauses.active().await?;
    let pause = pauses.iter().find(|pause| pause.account == id);
    Ok(AccountDto::from(account).paused(pause))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountList {
    pub items: Vec<AccountDto>,
    /// Folder where new accounts get their own subfolders.
    pub accounts_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateAccount {
    pub name: String,
    /// An existing Claude folder to take over, such as `~/.mcacc/work`; else a new one is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<String>,
    /// Provider of the account, `claude` when left out; it cannot be changed later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<AccountKindDto>,
}

/// A change of fields; left out fields stay, `null` removes a limit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateAccount {
    /// Version the change is based on; a newer stored version fails with `version-conflict`.
    pub version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<i64>, nullable, minimum = 1, maximum = 100)]
    pub limit_five_hour: Option<Option<i64>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<i64>, nullable, minimum = 1, maximum = 100)]
    pub limit_week: Option<Option<i64>>,
}

/// The long-lived token of `claude setup-token`; it is only ever sent, never returned.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetRunToken {
    #[schema(format = Password, example = "sk-ant-oat01-...")]
    pub token: String,
    /// Version the change is based on.
    pub version: i64,
}

impl fmt::Debug for SetRunToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetRunToken")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct VersionQuery {
    /// Version the change is based on.
    version: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct DeleteAccountQuery {
    /// Version the deletion is based on.
    version: i64,
    /// Also delete the account's own Claude folder, only allowed below the accounts folder.
    #[serde(default)]
    delete_dir: bool,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct AccountPath {
    /// Account id.
    pub(crate) account_id: Uuid,
}

#[utoipa::path(
    get,
    path = "/accounts",
    tag = "accounts",
    responses((status = 200, body = AccountList), (status = 401, body = Problem))
)]
pub(crate) async fn list_accounts(
    State(state): State<ApiState>,
) -> Result<Json<AccountList>, ApiError> {
    let pauses = state.account_pauses.active().await?;
    let items = state
        .accounts
        .list()
        .await?
        .into_iter()
        .map(|account| {
            let pause = pauses.iter().find(|pause| pause.account == account.id());
            AccountDto::from(account).paused(pause)
        })
        .collect();
    Ok(Json(AccountList {
        items,
        accounts_dir: state.accounts.accounts_dir(),
    }))
}

#[utoipa::path(
    post,
    path = "/accounts",
    tag = "accounts",
    request_body = CreateAccount,
    responses(
        (status = 201, body = AccountDto,
            headers(("Location" = String, description = "URL of the new account"))),
        (status = 401, body = Problem),
        (status = 403, description = "A folder outside the accounts folder runs commands: `command-change-needs-person` for tokens and agents, `step-up-required` for a session without a confirmation", body = Problem),
        (status = 409, description = "The folder belongs to another account", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn create_account(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiJson(input): ApiJson<CreateAccount>,
) -> Result<(StatusCode, HeaderMap, Json<AccountDto>), ApiError> {
    let refusal = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?;
    let account = state
        .accounts
        .create_of_kind(
            &input.name,
            input.config_dir.as_deref(),
            input.kind.map_or(AccountKind::Claude, AccountKind::from),
            refusal,
        )
        .await?;
    crate::claude_theme::resync(&state).await;
    let account = AccountDto::from(account);
    let mut headers = HeaderMap::new();
    let location = format!("{API_PREFIX}/accounts/{}", account.id);
    if let Ok(value) = HeaderValue::from_str(&location) {
        headers.insert(header::LOCATION, value);
    }
    Ok((StatusCode::CREATED, headers, Json(account)))
}

#[utoipa::path(
    patch,
    path = "/accounts/{accountId}",
    tag = "accounts",
    params(AccountPath),
    request_body = UpdateAccount,
    responses(
        (status = 200, body = AccountDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn update_account(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<AccountPath>,
    ApiJson(input): ApiJson<UpdateAccount>,
) -> Result<Json<AccountDto>, ApiError> {
    let expected = AppError::client_version(input.version)?;
    let changes = AccountPatch {
        name: input.name,
        enabled: input.enabled,
        fallback: input.fallback,
        limit_five_hour: input.limit_five_hour,
        limit_week: input.limit_week,
    };
    let account = state
        .accounts
        .update(Id::from_uuid(path.account_id), changes, expected)
        .await?;
    Ok(Json(present_account(&state, account).await?))
}

#[utoipa::path(
    delete,
    path = "/accounts/{accountId}",
    tag = "accounts",
    params(AccountPath, DeleteAccountQuery),
    responses(
        (status = 204, description = "The account is gone"),
        (status = 401, body = Problem),
        (status = 403, description = "Removing an account deletes its token and maybe its folder: `command-change-needs-person` for tokens and agents, `step-up-required` for a session without a confirmation", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, description = "The default account stays, or the folder is not the account's own",
            body = Problem),
    )
)]
pub(crate) async fn delete_account(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<AccountPath>,
    ApiQuery(query): ApiQuery<DeleteAccountQuery>,
) -> Result<StatusCode, ApiError> {
    let id = Id::from_uuid(path.account_id);
    let expected = AppError::client_version(query.version)?;
    let refusal = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?;
    // a running login holds files of the folder; it ends once every refusal is behind us
    state
        .accounts
        .remove_with(
            id,
            expected,
            query.delete_dir,
            refusal,
            state.logins.as_ref(),
        )
        .await?;
    crate::claude_theme::resync(&state).await;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    put,
    path = "/accounts/{accountId}/run-token",
    tag = "accounts",
    params(AccountPath),
    request_body = SetRunToken,
    responses(
        (status = 200, body = AccountDto),
        (status = 401, body = Problem),
        (status = 403, description = "Only the person in the app sets a token: `command-change-needs-person` for tokens and agents, `step-up-required` for a session without a confirmation", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, or the secrets were reset meanwhile: `secret-vault-changed`", body = Problem),
        (status = 422, description = "The token does not look like one of `claude setup-token`",
            body = Problem),
        (status = 503, description = "The secret store did not answer (`secret-store-failed`) or the data key cannot be used: `secret-key-missing`, `secret-key-wrong`, `secret-vault-missing`", body = Problem),
    )
)]
pub(crate) async fn set_run_token(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<AccountPath>,
    body: SecretJson<SetRunToken>,
) -> Result<Json<AccountDto>, ApiError> {
    let refusal = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?;
    let input = body.open(
        refusal,
        "token",
        "an object with the string field `token` and the number field `version`",
    )?;
    let account = state
        .accounts
        .set_token(
            Id::from_uuid(path.account_id),
            &input.token,
            AppError::client_version(input.version)?,
            refusal,
        )
        .await?;
    Ok(Json(present_account(&state, account).await?))
}

#[utoipa::path(
    delete,
    path = "/accounts/{accountId}/run-token",
    tag = "accounts",
    params(AccountPath, VersionQuery),
    responses(
        (status = 200, body = AccountDto),
        (status = 401, body = Problem),
        (status = 403, description = "Only the person in the app removes a token: `command-change-needs-person` for tokens and agents, `step-up-required` for a session without a confirmation", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn clear_run_token(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<AccountPath>,
    ApiQuery(query): ApiQuery<VersionQuery>,
) -> Result<Json<AccountDto>, ApiError> {
    let refusal = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?;
    let account = state
        .accounts
        .clear_token(
            Id::from_uuid(path.account_id),
            AppError::client_version(query.version)?,
            refusal,
        )
        .await?;
    Ok(Json(present_account(&state, account).await?))
}

/// Lets the dispatcher use the account again before its pause ends.
#[utoipa::path(
    post,
    path = "/accounts/{accountId}/resume",
    tag = "accounts",
    params(AccountPath),
    responses(
        (status = 200, description = "The account has no pause now", body = AccountDto),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
    )
)]
pub(crate) async fn resume_account(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<AccountPath>,
) -> Result<Json<AccountDto>, ApiError> {
    let id = Id::from_uuid(path.account_id);
    state.account_pauses.resume_account(id).await?;
    let account = state.accounts.get(id).await?;
    Ok(Json(present_account(&state, account).await?))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use nullradix_app::secrets::repository::SecretRepository;
    use serde_json::json;

    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, open_session, send, test_api,
        test_api_beside, test_api_on_disk,
    };

    const TOKEN: &str = "sk-ant-oat01-fake-token";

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

    /// A browser session confirmed for command changes.
    async fn confirmed(api: &TestApi) -> String {
        let cookie = open_session(api).await;
        let code = api.auth.create_step_up_code().unwrap();
        let request = as_person(Request::post("/api/v1/auth/step-up"), &cookie)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "code": code.expose() }).to_string()))
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 200);
        cookie
    }

    async fn create_as(
        api: &TestApi,
        cookie: &str,
        body: serde_json::Value,
    ) -> (axum::http::StatusCode, serde_json::Value) {
        let request = as_person(Request::post("/api/v1/accounts"), cookie)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status, json)
    }

    async fn person_call(
        api: &TestApi,
        cookie: &str,
        request: axum::http::request::Builder,
        body: Option<serde_json::Value>,
    ) -> (axum::http::StatusCode, serde_json::Value) {
        let request = as_person(request, cookie);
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

    async fn max(api: &TestApi) -> String {
        let (_, created) = call(
            api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Max" })),
        )
        .await;
        created["id"].as_str().unwrap().to_owned()
    }

    fn problem(status: axum::http::StatusCode, json: &serde_json::Value) -> (u16, &str) {
        (status.as_u16(), json["code"].as_str().unwrap_or_default())
    }

    #[tokio::test]
    async fn lists_the_default_account_and_the_accounts_folder() {
        let api = test_api().await;
        let (status, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert_eq!(status, 200);
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        let default = &list["items"][0];
        assert_eq!(default["slug"], "default");
        assert_eq!(default["configDir"], serde_json::Value::Null);
        assert_eq!(default["hasRunToken"], false);
        assert_eq!(default["enabled"], true);
        assert!(list["accountsDir"].as_str().is_some());
    }

    #[tokio::test]
    async fn creates_updates_and_deletes_accounts() {
        let api = test_api().await;
        let (status, created) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Max" })),
        )
        .await;
        assert_eq!(status, 201);
        assert_eq!(created["slug"], "max");
        assert_eq!(created["version"], 1);
        let id = created["id"].as_str().unwrap().to_owned();
        let dir = created["configDir"].as_str().unwrap().to_owned();
        assert!(std::path::Path::new(&dir).is_dir());

        let (status, updated) = call(
            &api,
            Request::patch(format!("/api/v1/accounts/{id}")),
            Some(json!({ "version": 1, "enabled": false, "limitWeek": 80, "limitFiveHour": 50 })),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(updated["enabled"], false);
        assert_eq!(updated["limitWeek"], 80);
        assert_eq!(updated["version"], 2);

        let (_, cleared) = call(
            &api,
            Request::patch(format!("/api/v1/accounts/{id}")),
            Some(json!({ "version": 2, "limitWeek": null })),
        )
        .await;
        assert_eq!(cleared["limitWeek"], serde_json::Value::Null);
        assert_eq!(cleared["limitFiveHour"], 50);

        let cookie = confirmed(&api).await;
        let (status, stale) = person_call(
            &api,
            &cookie,
            Request::delete(format!("/api/v1/accounts/{id}?version=1")),
            None,
        )
        .await;
        assert_eq!(problem(status, &stale), (409, "version-conflict"));
        let (status, _) = person_call(
            &api,
            &cookie,
            Request::delete(format!("/api/v1/accounts/{id}?version=3&deleteDir=true")),
            None,
        )
        .await;
        assert_eq!(status, 204);
        assert!(!std::path::Path::new(&dir).exists());
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn removing_an_account_ends_its_running_login_first() {
        let api = test_api().await;
        let (_, created) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Max" })),
        )
        .await;
        let id = created["id"].as_str().unwrap().to_owned();
        let uuid: uuid::Uuid = id.parse().unwrap();
        let account = nullradix_domain::Id::from_uuid(uuid);
        let (status, _) = call(
            &api,
            Request::post(format!("/api/v1/accounts/{id}/login")),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, 202);
        assert!(api.logins.status(account).is_some());

        let cookie = confirmed(&api).await;
        let (status, _) = person_call(
            &api,
            &cookie,
            Request::delete(format!("/api/v1/accounts/{id}?version=7")),
            None,
        )
        .await;
        assert_eq!(status, 409);
        assert_eq!(
            api.logins.status(account).map(|login| login.state),
            Some(nullradix_app::login::LoginState::Running)
        );

        let (status, _) = person_call(
            &api,
            &cookie,
            Request::delete(format!("/api/v1/accounts/{id}?version=1&deleteDir=true")),
            None,
        )
        .await;
        assert_eq!(status, 204);
        assert!(api.logins.status(account).is_none());
    }

    #[tokio::test]
    async fn refused_removals_leave_the_running_login_alone() {
        let api = test_api().await;
        let foreign = nullradix_testkit::tempdir();
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let default = list["items"][0]["id"].as_str().unwrap().to_owned();
        let cookie = confirmed(&api).await;
        let (status, work) = create_as(
            &api,
            &cookie,
            json!({ "name": "Work", "configDir": foreign.path().to_string_lossy() }),
        )
        .await;
        assert_eq!(status, 201);
        let work = work["id"].as_str().unwrap().to_owned();
        for id in [&default, &work] {
            let (status, _) = call(
                &api,
                Request::post(format!("/api/v1/accounts/{id}/login")),
                Some(json!({})),
            )
            .await;
            assert_eq!(status, 202);
        }

        let (status, refused) = person_call(
            &api,
            &cookie,
            Request::delete(format!("/api/v1/accounts/{default}?version=1")),
            None,
        )
        .await;
        assert_eq!(problem(status, &refused), (422, "account-invalid"));
        let (status, refused) = person_call(
            &api,
            &cookie,
            Request::delete(format!("/api/v1/accounts/{work}?version=1&deleteDir=true")),
            None,
        )
        .await;
        assert_eq!(problem(status, &refused), (422, "account-invalid"));
        for id in [&default, &work] {
            let account = nullradix_domain::Id::from_uuid(id.parse().unwrap());
            assert_eq!(
                api.logins.status(account).map(|login| login.state),
                Some(nullradix_app::login::LoginState::Running)
            );
        }
        assert!(foreign.path().is_dir());
    }
    #[tokio::test]
    async fn a_folder_outside_the_accounts_folder_needs_the_person_and_a_confirmation() {
        let api = test_api().await;
        let foreign = nullradix_testkit::tempdir();
        let body = json!({ "name": "Work", "configDir": foreign.path().to_string_lossy() });
        let (status, json) =
            call(&api, Request::post("/api/v1/accounts"), Some(body.clone())).await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        assert_eq!(json["errors"][0]["field"], "configDir");
        // a run is no person either, even in the confirmed browser session
        let cookie = confirmed(&api).await;
        let request = in_run(as_person(Request::post("/api/v1/accounts"), &cookie))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        let plain = open_session(&api).await;
        let (status, json) = create_as(&api, &plain, body.clone()).await;
        assert_eq!(problem(status, &json), (403, "step-up-required"));
        assert_eq!(json["errors"][0]["field"], "configDir");
        let (status, _) = create_as(&api, &cookie, body).await;
        assert_eq!(status, 201);
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_folder_below_the_accounts_folder_is_free_for_everyone() {
        let api = test_api().await;
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let root = std::path::PathBuf::from(list["accountsDir"].as_str().unwrap());
        let own = root.join("own");
        std::fs::create_dir_all(&own).unwrap();
        let (status, _) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Own", "configDir": own.to_string_lossy() })),
        )
        .await;
        assert_eq!(status, 201);
        let plain = open_session(&api).await;
        let other = root.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let (status, _) = create_as(
            &api,
            &plain,
            json!({ "name": "Other", "configDir": other.to_string_lossy() }),
        )
        .await;
        assert_eq!(status, 201);
        // a way out of the folder does not count as below it
        let climbing = root.join("own").join("..").join("..");
        let (status, json) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Up", "configDir": climbing.to_string_lossy() })),
        )
        .await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
    }

    #[tokio::test]
    async fn validates_input_with_problem_details() {
        let api = test_api().await;
        let (status, json) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": " " })),
        )
        .await;
        assert_eq!(problem(status, &json), (422, "account-invalid"));
        let (status, json) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Max", "extra": 1 })),
        )
        .await;
        assert_eq!(problem(status, &json), (422, "input-invalid"));
        let cookie = confirmed(&api).await;
        let (status, json) = create_as(
            &api,
            &cookie,
            json!({ "name": "Max", "configDir": "relative/dir" }),
        )
        .await;
        assert_eq!(problem(status, &json), (422, "account-invalid"));
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let default = list["items"][0]["id"].as_str().unwrap().to_owned();
        let (status, json) = call(
            &api,
            Request::patch(format!("/api/v1/accounts/{default}")),
            Some(json!({ "version": 1, "limitWeek": 101 })),
        )
        .await;
        assert_eq!(problem(status, &json), (422, "account-invalid"));
        let (status, json) = call(
            &api,
            Request::patch(format!("/api/v1/accounts/{default}")),
            Some(json!({ "version": 0 })),
        )
        .await;
        assert_eq!(problem(status, &json), (422, "version-invalid"));
        let (status, json) = person_call(
            &api,
            &cookie,
            Request::delete(format!("/api/v1/accounts/{default}?version=1")),
            None,
        )
        .await;
        assert_eq!(problem(status, &json), (422, "account-invalid"));
        let (status, json) = call(
            &api,
            Request::patch("/api/v1/accounts/00000000-0000-0000-0000-000000000009"),
            Some(json!({ "version": 1 })),
        )
        .await;
        assert_eq!(problem(status, &json), (404, "account-not-found"));
        let (status, json) = call(
            &api,
            Request::patch("/api/v1/accounts/nope"),
            Some(json!({})),
        )
        .await;
        assert_eq!(problem(status, &json), (422, "path-invalid"));
    }

    #[tokio::test]
    async fn the_kind_is_chosen_when_creating_and_cannot_be_changed() {
        let api = test_api().await;
        let (status, plain) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Plain" })),
        )
        .await;
        assert_eq!(
            (status.as_u16(), plain["kind"].as_str()),
            (201, Some("claude"))
        );
        let (status, router) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Router", "kind": "openrouter" })),
        )
        .await;
        assert_eq!(
            (status.as_u16(), router["kind"].as_str()),
            (201, Some("openrouter"))
        );
        let id = router["id"].as_str().unwrap().to_owned();
        let (status, bad) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Odd", "kind": "gemini" })),
        )
        .await;
        assert_eq!(status, 422, "{bad}");
        let (status, _) = call(
            &api,
            Request::patch(format!("/api/v1/accounts/{id}")),
            Some(json!({ "version": 1, "kind": "claude" })),
        )
        .await;
        assert_eq!(status, 422);
        let (_, renamed) = call(
            &api,
            Request::patch(format!("/api/v1/accounts/{id}")),
            Some(json!({ "version": 1, "name": "Router 2" })),
        )
        .await;
        assert_eq!(renamed["kind"], "openrouter");
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let kinds: Vec<&str> = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["claude", "claude", "openrouter"]);
        let cookie = confirmed(&api).await;
        let (status, refused) = person_call(
            &api,
            &cookie,
            Request::put(format!("/api/v1/accounts/{id}/run-token")),
            Some(json!({ "token": TOKEN, "version": 2 })),
        )
        .await;
        assert_eq!(problem(status, &refused), (422, "secret-purpose-invalid"));
    }

    #[tokio::test]
    async fn run_tokens_are_stored_but_never_returned() {
        let api = test_api().await;
        let id = max(&api).await;
        let cookie = confirmed(&api).await;
        let (status, set) = person_call(
            &api,
            &cookie,
            Request::put(format!("/api/v1/accounts/{id}/run-token")),
            Some(json!({ "token": TOKEN, "version": 1 })),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(set["hasRunToken"], true);
        assert!(!set.to_string().contains(TOKEN));
        assert!(!set.to_string().contains("secret"));
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert!(!list.to_string().contains(TOKEN));
        assert!(!list.to_string().contains("account-token"));

        let (status, bad) = person_call(
            &api,
            &cookie,
            Request::put(format!("/api/v1/accounts/{id}/run-token")),
            Some(json!({ "token": "sk-ant-api03-not-a-run-token", "version": 2 })),
        )
        .await;
        assert_eq!(problem(status, &bad), (422, "run-token-invalid"));
        assert!(!bad.to_string().contains("sk-ant-api03"));

        let (status, cleared) = person_call(
            &api,
            &cookie,
            Request::delete(format!("/api/v1/accounts/{id}/run-token?version=2")),
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(cleared["hasRunToken"], false);
        assert_eq!(cleared["version"], 3);
    }

    #[tokio::test]
    async fn a_run_token_body_that_does_not_parse_is_refused_without_quoting_it() {
        let api = test_api().await;
        let id = max(&api).await;
        let cookie = confirmed(&api).await;
        for body in [
            json!(TOKEN),
            json!({ "token": 987_654_321, "version": 1 }),
            json!({ "token": TOKEN, "version": TOKEN }),
            json!({ "token": TOKEN, "version": 1, "extra": "sk-ant-oat01-extra" }),
        ] {
            let (status, json) = person_call(
                &api,
                &cookie,
                Request::put(format!("/api/v1/accounts/{id}/run-token")),
                Some(body.clone()),
            )
            .await;
            assert_eq!(problem(status, &json), (422, "input-invalid"), "{body}");
            assert_eq!(
                json["detail"],
                "the body must be an object with the string field `token` and the number field `version`",
                "{body}"
            );
            for secret in ["sk-ant-oat01", "987654321"] {
                assert!(!json.to_string().contains(secret), "{json}");
            }
        }
    }

    #[tokio::test]
    async fn a_caller_who_may_not_set_a_token_is_refused_before_its_body_is_read() {
        let api = test_api().await;
        let id = max(&api).await;
        let cookie = confirmed(&api).await;
        let unconfirmed = open_session(&api).await;
        let put = || Request::put(format!("/api/v1/accounts/{id}/run-token"));
        let (status, json) = call(&api, put(), Some(json!({}))).await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        let request = in_run(as_person(put(), &cookie))
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        let (status, json) = person_call(&api, &unconfirmed, put(), Some(json!({}))).await;
        assert_eq!(problem(status, &json), (403, "step-up-required"));
        assert_eq!(json["errors"][0]["field"], "token");
    }

    #[tokio::test]
    async fn tokens_and_agents_may_not_set_or_clear_a_token() {
        let api = test_api().await;
        let id = max(&api).await;
        let cookie = confirmed(&api).await;
        let (status, _) = person_call(
            &api,
            &cookie,
            Request::put(format!("/api/v1/accounts/{id}/run-token")),
            Some(json!({ "token": TOKEN, "version": 1 })),
        )
        .await;
        assert_eq!(status, 200);
        let put = || Request::put(format!("/api/v1/accounts/{id}/run-token"));
        let delete = || Request::delete(format!("/api/v1/accounts/{id}/run-token?version=2"));
        let body = json!({ "token": "sk-ant-oat01-other", "version": 2 });

        let (status, json) = call(&api, put(), Some(body.clone())).await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        assert_eq!(json["errors"][0]["field"], "token");
        let (status, json) = call(&api, delete(), None).await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        // a run or a Claude session is no person, even in the confirmed browser session
        for mark in [in_run, in_session] {
            let request = mark(as_person(put(), &cookie))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let (status, _, json) = send(&api.router, request).await;
            assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
            let request = mark(as_person(delete(), &cookie))
                .body(Body::empty())
                .unwrap();
            let (status, _, json) = send(&api.router, request).await;
            assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        }
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let account = &list["items"][1];
        assert_eq!(
            (account["hasRunToken"].clone(), account["version"].clone()),
            (json!(true), json!(2))
        );
    }

    #[tokio::test]
    async fn a_session_without_a_confirmation_is_asked_for_one() {
        let api = test_api().await;
        let id = max(&api).await;
        let plain = open_session(&api).await;
        let put = format!("/api/v1/accounts/{id}/run-token");
        let (status, json) = person_call(
            &api,
            &plain,
            Request::put(&put),
            Some(json!({ "token": TOKEN, "version": 1 })),
        )
        .await;
        assert_eq!(problem(status, &json), (403, "step-up-required"));
        assert_eq!(json["errors"][0]["field"], "token");
        assert!(!json.to_string().contains(TOKEN));

        let cookie = confirmed(&api).await;
        let (status, _) = person_call(
            &api,
            &cookie,
            Request::put(&put),
            Some(json!({ "token": TOKEN, "version": 1 })),
        )
        .await;
        assert_eq!(status, 200);
        let (status, json) = person_call(
            &api,
            &plain,
            Request::delete(format!("{put}?version=2")),
            None,
        )
        .await;
        assert_eq!(problem(status, &json), (403, "step-up-required"));
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert_eq!(list["items"][1]["hasRunToken"], true);
    }

    #[tokio::test]
    async fn a_confirmed_session_sets_replaces_and_clears_a_token() {
        let api = test_api().await;
        let id = max(&api).await;
        let cookie = confirmed(&api).await;
        let put = format!("/api/v1/accounts/{id}/run-token");
        for (version, token) in [(1, TOKEN), (2, "sk-ant-oat01-replacement")] {
            let (status, json) = person_call(
                &api,
                &cookie,
                Request::put(&put),
                Some(json!({ "token": token, "version": version })),
            )
            .await;
            assert_eq!(status, 200, "{json}");
            assert_eq!(json["hasRunToken"], true);
            assert_eq!(json["version"], version + 1);
        }
        let (status, json) = person_call(
            &api,
            &cookie,
            Request::delete(format!("{put}?version=3")),
            None,
        )
        .await;
        assert_eq!(status, 200, "{json}");
        assert_eq!(json["hasRunToken"], false);
    }

    #[tokio::test]
    async fn with_the_check_off_a_person_sets_a_token_and_a_token_still_may_not() {
        use nullradix_app::auth::CommandWriter;

        let api = test_api().await;
        let id = max(&api).await;
        let code = api.auth.create_turn_off_code().unwrap();
        api.auth
            .set_step_up(
                false,
                CommandWriter::Person { elevated: false },
                Some(code.expose()),
            )
            .await
            .unwrap();
        let plain = open_session(&api).await;
        let put = format!("/api/v1/accounts/{id}/run-token");
        let (status, json) = person_call(
            &api,
            &plain,
            Request::put(&put),
            Some(json!({ "token": TOKEN, "version": 1 })),
        )
        .await;
        assert_eq!(status, 200, "{json}");
        let (status, json) = call(
            &api,
            Request::put(&put),
            Some(json!({ "token": TOKEN, "version": 2 })),
        )
        .await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        let (status, json) = person_call(
            &api,
            &plain,
            Request::delete(format!("{put}?version=2")),
            None,
        )
        .await;
        assert_eq!(status, 200, "{json}");
    }

    #[tokio::test]
    async fn tokens_and_agents_may_not_remove_an_account() {
        let api = test_api().await;
        let id = max(&api).await;
        let cookie = confirmed(&api).await;
        let (status, _) = person_call(
            &api,
            &cookie,
            Request::put(format!("/api/v1/accounts/{id}/run-token")),
            Some(json!({ "token": TOKEN, "version": 1 })),
        )
        .await;
        assert_eq!(status, 200);
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let dir = list["items"][1]["configDir"].as_str().unwrap().to_owned();
        let delete = || Request::delete(format!("/api/v1/accounts/{id}?version=2&deleteDir=true"));

        let (status, json) = call(&api, delete(), None).await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        // a run or a Claude session is no person, even in the confirmed browser session
        for mark in [in_run, in_session] {
            let request = mark(as_person(delete(), &cookie))
                .body(Body::empty())
                .unwrap();
            let (status, _, json) = send(&api.router, request).await;
            assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        }
        // the refusal comes before the lookup: a stale version and an unknown id say the same
        let (status, json) = call(
            &api,
            Request::delete(format!("/api/v1/accounts/{id}?version=9")),
            None,
        )
        .await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        let unknown = "0199ffff-ffff-7fff-8fff-ffffffffffff";
        let (status, json) = call(
            &api,
            Request::delete(format!("/api/v1/accounts/{unknown}?version=1")),
            None,
        )
        .await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let account = &list["items"][1];
        assert_eq!(
            (account["hasRunToken"].clone(), account["version"].clone()),
            (json!(true), json!(2))
        );
        assert!(std::path::Path::new(&dir).is_dir());
    }

    #[tokio::test]
    async fn removing_an_account_needs_a_confirmed_session() {
        let api = test_api().await;
        let id = max(&api).await;
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let dir = list["items"][1]["configDir"].as_str().unwrap().to_owned();
        let plain = open_session(&api).await;
        let path = format!("/api/v1/accounts/{id}?version=1&deleteDir=true");
        let (status, json) = person_call(&api, &plain, Request::delete(&path), None).await;
        assert_eq!(problem(status, &json), (403, "step-up-required"));
        assert_eq!(json["errors"][0]["field"], "account");
        assert!(std::path::Path::new(&dir).is_dir());
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 2);

        let cookie = confirmed(&api).await;
        let (status, _) = person_call(&api, &cookie, Request::delete(&path), None).await;
        assert_eq!(status, 204);
        assert!(!std::path::Path::new(&dir).exists());
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn with_the_check_off_a_person_removes_an_account_and_a_token_still_may_not() {
        use nullradix_app::auth::CommandWriter;

        let api = test_api().await;
        let id = max(&api).await;
        let code = api.auth.create_turn_off_code().unwrap();
        api.auth
            .set_step_up(
                false,
                CommandWriter::Person { elevated: false },
                Some(code.expose()),
            )
            .await
            .unwrap();
        let plain = open_session(&api).await;
        let (status, json) = call(
            &api,
            Request::delete(format!("/api/v1/accounts/{id}?version=1")),
            None,
        )
        .await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        let (status, json) = person_call(
            &api,
            &plain,
            Request::delete(format!("/api/v1/accounts/{id}?version=1")),
            None,
        )
        .await;
        assert_eq!(status, 204, "{json}");
    }

    #[tokio::test]
    async fn a_paused_account_shows_its_pause_and_resume_ends_it() {
        use nullradix_app::dispatch::accounts::PauseReason;
        use nullradix_app::{Clock, SystemClock};

        let api = test_api().await;
        let (_, created) = call(
            &api,
            Request::post("/api/v1/accounts"),
            Some(json!({ "name": "Max" })),
        )
        .await;
        let id = created["id"].as_str().unwrap().to_owned();
        assert_eq!(created["pausedUntil"], serde_json::Value::Null);
        let until = SystemClock
            .now()
            .checked_add(std::time::Duration::from_hours(1))
            .unwrap();
        let account = nullradix_domain::Id::from_uuid(id.parse().unwrap());
        api.pauses
            .pause_account(account, until, PauseReason::UsageLimit, None)
            .await
            .unwrap();
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let max = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["slug"] == "max")
            .unwrap();
        assert_eq!(max["pausedUntil"], until.as_millis());
        assert_eq!(max["pauseReason"], "usage-limit");
        let (status, resumed) = call(
            &api,
            Request::post(format!("/api/v1/accounts/{id}/resume")),
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(resumed["pausedUntil"], serde_json::Value::Null);
        assert_eq!(resumed["pauseReason"], serde_json::Value::Null);
        // resuming again changes nothing
        let (status, _) = call(
            &api,
            Request::post(format!("/api/v1/accounts/{id}/resume")),
            None,
        )
        .await;
        assert_eq!(status, 200);
        let unknown = "0199ffff-ffff-7fff-8fff-ffffffffffff";
        let (status, missing) = call(
            &api,
            Request::post(format!("/api/v1/accounts/{unknown}/resume")),
            None,
        )
        .await;
        assert_eq!(problem(status, &missing), (404, "account-not-found"));
    }

    #[test]
    fn the_token_body_never_shows_in_debug_output() {
        let body = super::SetRunToken {
            token: String::from(TOKEN),
            version: 1,
        };
        assert!(!format!("{body:?}").contains(TOKEN));
    }

    #[tokio::test]
    async fn network_and_device_folders_are_refused_as_a_field_problem() {
        let api = test_api().await;
        let cookie = confirmed(&api).await;
        for dir in [
            "//attacker.example/share/claude",
            "\\\\attacker.example\\share\\claude",
            "\\\\?\\C:\\claude",
            "~/\\\\attacker.example\\share",
        ] {
            let body = json!({ "name": "Max", "configDir": dir });
            // the check for commands comes first for a token
            let (status, json) =
                call(&api, Request::post("/api/v1/accounts"), Some(body.clone())).await;
            assert_eq!(
                problem(status, &json),
                (403, "command-change-needs-person"),
                "{dir}"
            );
            let (status, json) = create_as(&api, &cookie, body).await;
            assert_eq!(
                problem(status, &json),
                (422, "network-path-refused"),
                "{dir}"
            );
            assert_eq!(json["errors"][0]["field"], "configDir", "{dir}");
        }
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
    }

    async fn reset(api: &TestApi, cookie: &str) -> (axum::http::StatusCode, serde_json::Value) {
        person_call(api, cookie, Request::post("/api/v1/secrets/reset"), None).await
    }

    #[tokio::test]
    async fn tokens_and_agents_may_not_reset_the_secrets() {
        let api = test_api().await;
        let id = max(&api).await;
        let cookie = confirmed(&api).await;
        let (status, _) = person_call(
            &api,
            &cookie,
            Request::put(format!("/api/v1/accounts/{id}/run-token")),
            Some(json!({ "token": TOKEN, "version": 1 })),
        )
        .await;
        assert_eq!(status, 200);

        let (status, json) = call(&api, Request::post("/api/v1/secrets/reset"), None).await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        // a run or a Claude session is no person, even in the confirmed browser session
        for mark in [in_run, in_session] {
            let request = mark(as_person(Request::post("/api/v1/secrets/reset"), &cookie))
                .body(Body::empty())
                .unwrap();
            let (status, _, json) = send(&api.router, request).await;
            assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        }
        let (_, list) = call(&api, Request::get("/api/v1/accounts"), None).await;
        let account = &list["items"][1];
        assert_eq!(
            (account["hasRunToken"].clone(), account["version"].clone()),
            (json!(true), json!(2))
        );
    }

    #[tokio::test]
    async fn a_session_without_a_confirmation_is_asked_for_one_before_a_reset() {
        let api = test_api().await;
        let id = max(&api).await;
        let cookie = confirmed(&api).await;
        let (status, _) = person_call(
            &api,
            &cookie,
            Request::put(format!("/api/v1/accounts/{id}/run-token")),
            Some(json!({ "token": TOKEN, "version": 1 })),
        )
        .await;
        assert_eq!(status, 200);

        let plain = open_session(&api).await;
        let (status, json) = reset(&api, &plain).await;
        assert_eq!(problem(status, &json), (403, "step-up-required"));
        assert!(api.store.has_any_secret().await.unwrap());
        let (status, json) = reset(&api, &cookie).await;
        assert_eq!(status, 200, "{json}");
        assert_eq!(json["accounts"], 1);
        assert!(!api.store.has_any_secret().await.unwrap());
    }

    #[tokio::test]
    async fn a_database_beside_an_empty_key_store_is_reset_by_a_confirmed_person() {
        let api = test_api_on_disk().await;
        let id = max(&api).await;
        let cookie = confirmed(&api).await;
        let put = format!("/api/v1/accounts/{id}/run-token");
        let (status, set) = person_call(
            &api,
            &cookie,
            Request::put(&put),
            Some(json!({ "token": TOKEN, "version": 1 })),
        )
        .await;
        assert_eq!(status, 200, "{set}");

        let copied = test_api_beside(&api).await;
        let cookie = confirmed(&copied).await;
        let (status, json) = person_call(
            &copied,
            &cookie,
            Request::put(&put),
            Some(json!({ "token": TOKEN, "version": 2 })),
        )
        .await;
        assert_eq!(problem(status, &json), (503, "secret-key-missing"));
        let text = json["detail"].as_str().unwrap();
        assert!(
            text.contains("data key this machine does not have"),
            "{text}"
        );
        assert!(text.contains("Settings > Accounts"), "{text}");

        let (status, json) = reset(&copied, &cookie).await;
        assert_eq!(status, 200, "{json}");
        assert_eq!(json["accounts"], 1);
        let (_, list) = call(&copied, Request::get("/api/v1/accounts"), None).await;
        let account = &list["items"][1];
        assert_eq!(
            (account["hasRunToken"].clone(), account["version"].clone()),
            (json!(false), json!(3)),
            "clients learn that the token is gone"
        );
        let (status, json) = person_call(
            &copied,
            &cookie,
            Request::put(&put),
            Some(json!({ "token": TOKEN, "version": 3 })),
        )
        .await;
        assert_eq!(status, 200, "{json}");
        assert_eq!(json["hasRunToken"], true);
        copied.store.close().await;
        api.store.close().await;
    }
}
