//! The Claude plugin in the account folders: what is installed, and installing or repairing it.

use axum::Json;
use axum::extract::{Extension, State};
use nullradix_app::auth::{Principal, decision_needs_person};
use nullradix_app::plugin::{
    AccountInstall, AccountPlugin, AccountState, InstallOutcome, PluginInstall, PluginStatus,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::{AgentContext, command_writer, refuse_agent};
use crate::{ApiError, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PluginAccountStateDto {
    /// The account has no plugin yet.
    NotInstalled,
    /// The installed plugin differs from the one this program ships.
    Outdated,
    /// The installed plugin is the one this program ships.
    Current,
    /// The folder of the account cannot be used.
    Failed,
}

impl From<AccountState> for PluginAccountStateDto {
    fn from(state: AccountState) -> Self {
        match state {
            AccountState::NotInstalled => Self::NotInstalled,
            AccountState::Outdated => Self::Outdated,
            AccountState::Current => Self::Current,
            AccountState::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginAccountDto {
    pub name: String,
    /// Claude config folder of the account.
    pub folder: String,
    /// Version Claude has installed; none when the account has no plugin.
    pub installed_version: Option<String>,
    pub state: PluginAccountStateDto,
    /// Why the folder cannot be used.
    pub problem: Option<String>,
}

impl From<AccountPlugin> for PluginAccountDto {
    fn from(account: AccountPlugin) -> Self {
        Self {
            name: account.name,
            folder: account.folder,
            installed_version: account.installed_version,
            state: account.state.into(),
            problem: account.problem,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginDto {
    /// Version of this program.
    pub daemon_version: String,
    /// Version of the plugin laid out for Claude; none before the first install.
    pub staged_version: Option<String>,
    pub accounts: Vec<PluginAccountDto>,
}

impl From<PluginStatus> for PluginDto {
    fn from(status: PluginStatus) -> Self {
        Self {
            daemon_version: status.daemon_version,
            staged_version: status.staged_version,
            accounts: status.accounts.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PluginOutcomeDto {
    Installed,
    Updated,
    UpToDate,
    Failed,
}

impl From<InstallOutcome> for PluginOutcomeDto {
    fn from(outcome: InstallOutcome) -> Self {
        match outcome {
            InstallOutcome::Installed => Self::Installed,
            InstallOutcome::Updated => Self::Updated,
            InstallOutcome::UpToDate => Self::UpToDate,
            InstallOutcome::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginAccountResultDto {
    pub name: String,
    pub folder: String,
    pub outcome: PluginOutcomeDto,
    /// Why the install failed.
    pub problem: Option<String>,
}

impl From<AccountInstall> for PluginAccountResultDto {
    fn from(account: AccountInstall) -> Self {
        Self {
            name: account.name,
            folder: account.folder,
            outcome: account.outcome.into(),
            problem: account.problem,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginInstallDto {
    /// Version of the plugin laid out for Claude.
    pub version: String,
    pub accounts: Vec<PluginAccountResultDto>,
}

impl From<PluginInstall> for PluginInstallDto {
    fn from(done: PluginInstall) -> Self {
        Self {
            version: done.version,
            accounts: done.accounts.into_iter().map(Into::into).collect(),
        }
    }
}

#[utoipa::path(
    get,
    path = "/plugin",
    tag = "settings",
    responses(
        (status = 200, body = PluginDto),
        (status = 401, body = Problem),
        (status = 500, description = "`plugin-status-failed`", body = Problem),
    )
)]
pub(crate) async fn plugin(State(state): State<ApiState>) -> Result<Json<PluginDto>, ApiError> {
    Ok(Json(state.plugin.status().await?.into()))
}

#[utoipa::path(
    post,
    path = "/plugin/install",
    tag = "settings",
    responses(
        (status = 200, description = "Every account was tried; failed ones say why", body = PluginInstallDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent, `command-change-needs-person` for tokens, `step-up-required` without a confirmation", body = Problem),
        (status = 409, description = "`plugin-install-running`: another install is running", body = Problem),
        (status = 500, description = "`plugin-install-failed`", body = Problem),
        (status = 503, description = "`claude-not-found` or `claude-failed`", body = Problem),
    )
)]
pub(crate) async fn install_plugin(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
) -> Result<Json<PluginInstallDto>, ApiError> {
    refuse_agent(context, || decision_needs_person("installing the plugin"))?;
    if let Some(refusal) = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?
    {
        return Err(refusal.error(&[]).into());
    }
    Ok(Json(state.plugin.install().await?.into()))
}

#[cfg(test)]
pub(crate) mod fake {
    use std::sync::Arc;

    use async_trait::async_trait;
    use nullradix_app::plugin::{
        AccountInstall, AccountPlugin, AccountState, InstallOutcome, PluginError, PluginInstall,
        PluginInstaller, PluginStatus,
    };
    use parking_lot::Mutex;
    use tokio::sync::Notify;

    /// Stops an install until the test lets it go.
    #[derive(Default)]
    pub(crate) struct Hold {
        pub(crate) entered: Notify,
        pub(crate) release: Notify,
    }

    /// An installer with a fixed account and switches to fail or to wait.
    #[derive(Default)]
    pub(crate) struct Installer {
        pub(crate) installed: Mutex<bool>,
        pub(crate) fail: Mutex<Option<PluginError>>,
        pub(crate) rejected: Mutex<bool>,
        held: Mutex<Option<Arc<Hold>>>,
    }

    impl Installer {
        /// Makes the next install wait at its start.
        pub(crate) fn hold(&self) -> Arc<Hold> {
            let hold = Arc::new(Hold::default());
            *self.held.lock() = Some(hold.clone());
            hold
        }
    }

    #[async_trait]
    impl PluginInstaller for Installer {
        async fn status(&self) -> Result<PluginStatus, PluginError> {
            if let Some(error) = self.fail.lock().clone() {
                return Err(error);
            }
            let installed = *self.installed.lock();
            Ok(PluginStatus {
                daemon_version: String::from("0.9.0"),
                staged_version: installed.then(|| String::from("0.9.1")),
                accounts: vec![AccountPlugin {
                    name: String::from("Main"),
                    folder: String::from("/claude"),
                    installed_version: installed.then(|| String::from("0.9.1")),
                    state: if installed {
                        AccountState::Current
                    } else {
                        AccountState::NotInstalled
                    },
                    problem: None,
                }],
            })
        }

        async fn install(&self) -> Result<PluginInstall, PluginError> {
            let held = self.held.lock().take();
            if let Some(hold) = held {
                hold.entered.notify_one();
                hold.release.notified().await;
            }
            if let Some(error) = self.fail.lock().clone() {
                return Err(error);
            }
            let was = std::mem::replace(&mut *self.installed.lock(), true);
            let failed = *self.rejected.lock();
            let (outcome, problem) = if failed {
                (
                    InstallOutcome::Failed,
                    Some(String::from("cannot add the marketplace: no")),
                )
            } else if was {
                (InstallOutcome::UpToDate, None)
            } else {
                (InstallOutcome::Installed, None)
            };
            Ok(PluginInstall {
                version: String::from("0.9.1"),
                accounts: vec![AccountInstall {
                    name: String::from("Main"),
                    folder: String::from("/claude"),
                    outcome,
                    problem,
                }],
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use nullradix_app::plugin::PluginError;
    use serde_json::{Value, json};

    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, local, open_session, send, test_api,
    };

    async fn read(api: &TestApi) -> (u16, Value) {
        let request = bearer(Request::get("/api/v1/plugin"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    /// A browser session confirmed by a step-up code.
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

    async fn install(api: &TestApi, cookie: &str) -> (u16, Value) {
        let request = as_person(Request::post("/api/v1/plugin/install"), cookie)
            .body(Body::empty())
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    fn code_of(answer: &(u16, Value)) -> (u16, Option<&str>) {
        (answer.0, answer.1["code"].as_str())
    }

    #[tokio::test]
    async fn the_status_lists_every_account_and_the_install_changes_it() {
        let api = test_api().await;
        let (status, before) = read(&api).await;
        assert_eq!(status, 200);
        assert_eq!(
            before,
            json!({
                "daemonVersion": "0.9.0",
                "stagedVersion": null,
                "accounts": [{
                    "name": "Main", "folder": "/claude", "installedVersion": null,
                    "state": "not-installed", "problem": null
                }]
            })
        );
        let cookie = confirmed(&api).await;
        let (status, done) = install(&api, &cookie).await;
        assert_eq!(status, 200, "{done}");
        assert_eq!(done["version"], "0.9.1");
        assert_eq!(done["accounts"][0]["outcome"], "installed");
        let head = api.changes.head().await.unwrap();
        assert!(head > 0, "the install wakes the event streams");
        let (_, after) = read(&api).await;
        assert_eq!(after["accounts"][0]["state"], "current");
        let (_, again) = install(&api, &cookie).await;
        assert_eq!(again["accounts"][0]["outcome"], "up-to-date");
    }

    #[tokio::test]
    async fn a_failed_account_is_a_result_not_an_error() {
        let api = test_api().await;
        *api.plugin.rejected.lock() = true;
        let cookie = confirmed(&api).await;
        let (status, done) = install(&api, &cookie).await;
        assert_eq!(status, 200, "{done}");
        assert_eq!(done["accounts"][0]["outcome"], "failed");
        assert_eq!(
            done["accounts"][0]["problem"],
            "cannot add the marketplace: no"
        );
    }

    #[tokio::test]
    async fn a_failure_of_the_whole_install_is_a_problem() {
        let api = test_api().await;
        let cookie = confirmed(&api).await;
        let cases = [
            (
                PluginError::NoClaude(String::from("not on the path")),
                503,
                "claude-not-found",
            ),
            (
                PluginError::ClaudeFailed(String::from("timed out")),
                503,
                "claude-failed",
            ),
            (
                PluginError::Failed(String::from("disk full")),
                500,
                "plugin-install-failed",
            ),
        ];
        for (error, expected, code) in cases {
            *api.plugin.fail.lock() = Some(error);
            let answer = install(&api, &cookie).await;
            assert_eq!(code_of(&answer), (expected, Some(code)));
        }
        let answer = read(&api).await;
        assert_eq!(code_of(&answer), (500, Some("plugin-status-failed")));
    }

    #[tokio::test]
    async fn a_second_install_while_one_runs_is_a_conflict() {
        let api = test_api().await;
        let cookie = confirmed(&api).await;
        let held = api.plugin.hold();
        let router = api.router.clone();
        let first = tokio::spawn({
            let cookie = cookie.clone();
            async move {
                let request = as_person(Request::post("/api/v1/plugin/install"), &cookie)
                    .body(Body::empty())
                    .unwrap();
                send(&router, request).await.0
            }
        });
        held.entered.notified().await;
        let answer = install(&api, &cookie).await;
        assert_eq!(code_of(&answer), (409, Some("plugin-install-running")));
        held.release.notify_one();
        assert_eq!(first.await.unwrap(), 200);
    }

    #[tokio::test]
    async fn only_a_confirmed_person_installs_not_tokens_or_agents() {
        let api = test_api().await;
        let plain = || Request::post("/api/v1/plugin/install");
        let request = bearer(plain(), &api.token).body(Body::empty()).unwrap();
        let (status, _, json) = send(&api.router, request).await;
        assert_eq!(
            (status.as_u16(), json["code"].as_str()),
            (403, Some("command-change-needs-person"))
        );
        for mark in [in_run, in_session] {
            let request = mark(bearer(plain(), &api.token))
                .body(Body::empty())
                .unwrap();
            let (status, _, json) = send(&api.router, request).await;
            assert_eq!(
                (status.as_u16(), json["code"].as_str()),
                (403, Some("decision-needs-person"))
            );
        }
        let unconfirmed = open_session(&api).await;
        let answer = install(&api, &unconfirmed).await;
        assert_eq!(code_of(&answer), (403, Some("step-up-required")));
        assert!(!*api.plugin.installed.lock(), "nothing ran");
        let cookie = confirmed(&api).await;
        assert_eq!(install(&api, &cookie).await.0, 200);
    }

    #[tokio::test]
    async fn the_plugin_needs_a_login() {
        let api = test_api().await;
        for request in [
            local(Request::get("/api/v1/plugin")),
            local(Request::post("/api/v1/plugin/install")),
        ] {
            let (status, _, _) = send(&api.router, request.body(Body::empty()).unwrap()).await;
            assert_eq!(status, 401);
        }
    }
}
