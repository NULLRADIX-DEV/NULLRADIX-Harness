//! What the daemon knows about the agent programs it starts.

use axum::Json;
use axum::extract::State;
use nullradix_app::dispatch::codex_cli::{CodexCliState, MINIMUM_VERSION};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{ApiError, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodexCliStatus {
    /// No Codex account and no Codex profile exist, so nothing was probed.
    NotChecked,
    /// The command does not exist.
    NotFound,
    /// The command started and failed, or never answered; `reason` says why.
    Failed,
    /// The command printed its version.
    Found,
}

/// The Codex CLI the dispatcher settings name, as `<command> --version` found it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodexCliDto {
    pub status: CodexCliStatus,
    /// `major.minor.patch`, when found.
    pub version: Option<String>,
    /// Found, and older than `minimum`: runs go on, with a note.
    pub outdated: bool,
    /// The version the runs are tested with.
    pub minimum: String,
    /// Why the check failed, short.
    pub reason: Option<String>,
}

impl From<CodexCliState> for CodexCliDto {
    fn from(state: CodexCliState) -> Self {
        let (major, minor, patch) = MINIMUM_VERSION;
        let minimum = format!("{major}.{minor}.{patch}");
        let none = |status| Self {
            status,
            version: None,
            outdated: false,
            minimum: minimum.clone(),
            reason: None,
        };
        match state {
            CodexCliState::NotChecked => none(CodexCliStatus::NotChecked),
            CodexCliState::NotFound => none(CodexCliStatus::NotFound),
            CodexCliState::Failed { reason } => Self {
                reason: Some(reason),
                ..none(CodexCliStatus::Failed)
            },
            CodexCliState::Found { version, outdated } => Self {
                version: Some(version),
                outdated,
                ..none(CodexCliStatus::Found)
            },
        }
    }
}

#[utoipa::path(
    get,
    path = "/agents/codex",
    tag = "agents",
    responses((status = 200, description = "The Codex CLI; it is probed at most every ten minutes", body = CodexCliDto), (status = 401, body = Problem))
)]
pub(crate) async fn codex_cli(
    State(state): State<ApiState>,
) -> Result<Json<CodexCliDto>, ApiError> {
    Ok(Json(state.dispatcher.codex_cli().state().await?.into()))
}

#[cfg(test)]
pub(crate) mod fake {
    use async_trait::async_trait;
    use nullradix_app::dispatch::codex_cli::{CliProbe, ProbeReply};
    use parking_lot::Mutex;

    /// Answers `<command> --version` as told, and remembers the commands asked.
    pub(crate) struct Probe {
        pub(crate) reply: Mutex<ProbeReply>,
        pub(crate) commands: Mutex<Vec<String>>,
    }

    impl Default for Probe {
        fn default() -> Self {
            Self {
                reply: Mutex::new(ProbeReply::Output(String::from("codex-cli 0.162.1"))),
                commands: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl CliProbe for Probe {
        async fn version(&self, command: &str) -> ProbeReply {
            self.commands.lock().push(command.to_owned());
            self.reply.lock().clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use nullradix_app::dispatch::codex_cli::ProbeReply;
    use nullradix_domain::AccountKind;
    use serde_json::Value;

    use super::*;
    use crate::tests::{TestApi, bearer, local, send, test_api};

    async fn codex(api: &TestApi) -> Value {
        let request = bearer(Request::get("/api/v1/agents/codex"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        assert_eq!(status, StatusCode::OK);
        json
    }

    async fn health_codex(api: &TestApi) -> Value {
        let request = local(Request::get("/api/v1/health"))
            .body(Body::empty())
            .unwrap();
        send(&api.router, request).await.2["codex"].clone()
    }

    async fn use_command(api: &TestApi, command: &str) {
        let view = api.dispatcher_config.get().await.unwrap();
        let mut config = view.config;
        config.codex.command = command.to_owned();
        api.dispatcher_config
            .update(config, view.version, None)
            .await
            .unwrap();
    }

    async fn add_codex_account(api: &TestApi) {
        api.accounts
            .create_of_kind("GPT", None, AccountKind::Codex, None)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn without_a_codex_account_nothing_is_probed() {
        let api = test_api().await;
        let json = codex(&api).await;
        assert_eq!(json["status"], "not-checked");
        assert_eq!(json["version"], Value::Null);
        assert_eq!(json["minimum"], "0.162.0");
        assert!(api.cli.commands.lock().is_empty());
        assert_eq!(health_codex(&api).await["status"], "not-checked");
    }

    #[tokio::test]
    async fn the_route_needs_credentials() {
        let api = test_api().await;
        let request = local(Request::get("/api/v1/agents/codex"))
            .body(Body::empty())
            .unwrap();
        let (status, _, _) = send(&api.router, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_codex_account_has_its_cli_probed_once_and_health_shows_it() {
        let api = test_api().await;
        assert_eq!(health_codex(&api).await["status"], "not-checked");
        add_codex_account(&api).await;
        assert_eq!(
            health_codex(&api).await["status"],
            "not-checked",
            "health runs no probe"
        );
        assert!(api.cli.commands.lock().is_empty());

        let json = codex(&api).await;
        assert_eq!(json["status"], "found");
        assert_eq!(json["version"], "0.162.1");
        assert_eq!(json["outdated"], false);
        codex(&api).await;
        assert_eq!(
            *api.cli.commands.lock(),
            ["codex"],
            "the second read is cached"
        );
        let health = health_codex(&api).await;
        assert_eq!(health["status"], "found");
        assert_eq!(health["version"], "0.162.1");
    }

    #[tokio::test]
    async fn a_changed_command_is_probed_again_for_each_state() {
        let api = test_api().await;
        add_codex_account(&api).await;
        codex(&api).await;

        *api.cli.reply.lock() = ProbeReply::Output(String::from("codex-cli 0.150.2"));
        use_command(&api, "codex-old").await;
        let json = codex(&api).await;
        assert_eq!(json["status"], "found");
        assert_eq!(json["version"], "0.150.2");
        assert_eq!(json["outdated"], true);

        *api.cli.reply.lock() = ProbeReply::NotFound;
        use_command(&api, "codex-missing").await;
        assert_eq!(codex(&api).await["status"], "not-found");

        *api.cli.reply.lock() = ProbeReply::Failed(String::from("ended with exit code 3: broken"));
        use_command(&api, "codex-broken").await;
        let json = codex(&api).await;
        assert_eq!(json["status"], "failed");
        assert_eq!(json["reason"], "ended with exit code 3: broken");
        assert_eq!(health_codex(&api).await["status"], "failed");
        assert_eq!(
            *api.cli.commands.lock(),
            ["codex", "codex-old", "codex-missing", "codex-broken"]
        );
    }

    #[tokio::test]
    async fn a_codex_profile_without_an_account_also_counts() {
        let api = test_api().await;
        let view = api.dispatcher_config.get().await.unwrap();
        let mut config = view.config;
        config.profiles[0].agent = nullradix_domain::AgentKind::Codex;
        config.profiles[0].model = None;
        config.profiles[0].effort = None;
        api.dispatcher_config
            .update(config, view.version, None)
            .await
            .unwrap();
        assert_eq!(codex(&api).await["status"], "found");
    }

    fn dto(state: CodexCliState) -> CodexCliDto {
        state.into()
    }

    #[test]
    fn every_state_has_its_fields() {
        let not_checked = dto(CodexCliState::NotChecked);
        assert_eq!(not_checked.status, CodexCliStatus::NotChecked);
        assert_eq!(not_checked.minimum, "0.162.0");
        assert_eq!((not_checked.version, not_checked.reason), (None, None));

        let missing = dto(CodexCliState::NotFound);
        assert_eq!(missing.status, CodexCliStatus::NotFound);
        assert!(!missing.outdated);

        let failed = dto(CodexCliState::Failed {
            reason: String::from("no answer within 10 s"),
        });
        assert_eq!(failed.status, CodexCliStatus::Failed);
        assert_eq!(failed.reason.as_deref(), Some("no answer within 10 s"));

        let found = dto(CodexCliState::Found {
            version: String::from("0.162.1"),
            outdated: false,
        });
        assert_eq!(found.status, CodexCliStatus::Found);
        assert_eq!(found.version.as_deref(), Some("0.162.1"));
        assert!(!found.outdated);

        let old = dto(CodexCliState::Found {
            version: String::from("0.150.0"),
            outdated: true,
        });
        assert!(old.outdated);
        assert_eq!(
            serde_json::to_value(&old).unwrap(),
            serde_json::json!({
                "status": "found",
                "version": "0.150.0",
                "outdated": true,
                "minimum": "0.162.0",
                "reason": null
            })
        );
    }
}
