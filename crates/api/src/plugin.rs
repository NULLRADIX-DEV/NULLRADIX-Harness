//! The Claude plugin in the account folders: what is installed, and installing or repairing it.

use axum::Json;
use axum::extract::State;
use nullradix_app::plugin::{
    AccountInstall, AccountPlugin, AccountState, InstallOutcome, PluginInstall, PluginStatus,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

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
        (status = 500, description = "`plugin-install-failed`: the state cannot be read", body = Problem),
        (status = 503, description = "`claude-not-found`", body = Problem),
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
        (status = 409, description = "`plugin-install-running`: another install is running", body = Problem),
        (status = 500, description = "`plugin-install-failed`", body = Problem),
        (status = 503, description = "`claude-not-found`", body = Problem),
    )
)]
pub(crate) async fn install_plugin(
    State(state): State<ApiState>,
) -> Result<Json<PluginInstallDto>, ApiError> {
    Ok(Json(state.plugin.install().await?.into()))
}

#[cfg(test)]
pub(crate) mod fake {
    use async_trait::async_trait;
    use nullradix_app::plugin::{
        AccountInstall, AccountPlugin, AccountState, InstallOutcome, PluginError, PluginInstall,
        PluginInstaller, PluginStatus,
    };
    use parking_lot::Mutex;

    /// An installer with a fixed account and a switch to fail.
    #[derive(Default)]
    pub(crate) struct Installer {
        pub(crate) installed: Mutex<bool>,
        pub(crate) fail: Mutex<Option<PluginError>>,
        pub(crate) rejected: Mutex<bool>,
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

    use crate::tests::{TestApi, bearer, local, send, test_api};

    async fn call(api: &TestApi, method: &str, path: &str) -> (u16, Value) {
        let request = bearer(
            Request::builder()
                .method(method)
                .uri(format!("/api/v1/plugin{path}")),
            &api.token,
        )
        .body(Body::empty())
        .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    #[tokio::test]
    async fn the_status_lists_every_account_and_the_install_changes_it() {
        let api = test_api().await;
        let (status, before) = call(&api, "GET", "").await;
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
        let (status, done) = call(&api, "POST", "/install").await;
        assert_eq!(status, 200, "{done}");
        assert_eq!(done["version"], "0.9.1");
        assert_eq!(done["accounts"][0]["outcome"], "installed");
        let head = api.changes.head().await.unwrap();
        assert!(head > 0, "the install wakes the event streams");
        let (_, after) = call(&api, "GET", "").await;
        assert_eq!(after["accounts"][0]["state"], "current");
        let (_, again) = call(&api, "POST", "/install").await;
        assert_eq!(again["accounts"][0]["outcome"], "up-to-date");
    }

    #[tokio::test]
    async fn a_failed_account_is_a_result_not_an_error() {
        let api = test_api().await;
        *api.plugin.rejected.lock() = true;
        let (status, done) = call(&api, "POST", "/install").await;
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
        *api.plugin.fail.lock() = Some(PluginError::NoClaude(String::from("not on the path")));
        let (status, problem) = call(&api, "POST", "/install").await;
        assert_eq!(status, 503);
        assert_eq!(problem["code"], "claude-not-found");
        *api.plugin.fail.lock() = Some(PluginError::Failed(String::from("disk full")));
        let (status, problem) = call(&api, "POST", "/install").await;
        assert_eq!(status, 500);
        assert_eq!(problem["code"], "plugin-install-failed");
        let (status, problem) = call(&api, "GET", "").await;
        assert_eq!(
            (status, &problem["code"]),
            (500, &json!("plugin-install-failed"))
        );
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
