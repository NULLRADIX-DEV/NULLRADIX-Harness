use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::agents::CodexCliDto;
use crate::secrets::SecretsHealth;
use crate::{API_VERSION, ApiState};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub status: String,
    pub version: String,
    pub api_version: u32,
    /// What the daemon last found about stored secrets, read from memory; it runs either way.
    pub secrets: SecretsHealth,
    /// The Codex CLI as the last check found it; health runs no check and reads no database.
    pub codex: CodexCliDto,
}

#[utoipa::path(
    get,
    path = "/health",
    tag = "system",
    security(()),
    responses((status = 200, description = "The daemon is running", body = Health))
)]
pub(crate) async fn health(State(state): State<ApiState>) -> Json<Health> {
    Json(Health {
        status: String::from("ok"),
        version: String::from(env!("CARGO_PKG_VERSION")),
        api_version: API_VERSION,
        secrets: SecretsHealth::last_known(&state.accounts),
        codex: state.dispatcher.codex_cli().last_known().into(),
    })
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};

    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use nullradix_app::secrets::service::VaultStatus;
    use nullradix_app::secrets::testing::counted_vault;
    use serde_json::Value;

    use crate::tests::{
        TestApi, bearer, local, send, test_api, test_api_beside, test_api_on_disk,
        test_api_with_vault,
    };

    async fn health(api: &TestApi) -> Value {
        let request = local(Request::get("/api/v1/health"))
            .body(Body::empty())
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        assert_eq!(status, StatusCode::OK);
        json
    }

    #[tokio::test]
    async fn reports_status_and_versions_without_credentials() {
        let api = test_api().await;
        let json = health(&api).await;
        assert_eq!(json["status"], "ok");
        assert_eq!(json["apiVersion"], 1);
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
    }

    async fn secrets_status(api: &TestApi) -> (StatusCode, Value) {
        let request = bearer(Request::get("/api/v1/secrets/status"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status, json)
    }

    #[tokio::test]
    async fn health_touches_neither_the_database_nor_the_key_store() {
        let calls = Arc::new(AtomicUsize::new(0));
        let api = test_api_with_vault(|store| counted_vault(store, &calls)).await;
        let json = health(&api).await;
        assert_eq!(json["secrets"]["status"], "ready");
        assert_eq!(json["secrets"]["cause"], Value::Null);
        assert_eq!(json["secrets"]["backend"], "memory");
        assert_eq!(calls.load(Ordering::SeqCst), 0, "health read the vault");

        let max = api.accounts.create("Max", None, None).await.unwrap();
        api.accounts
            .set_token(max.id(), "sk-ant-oat01-fake-token", max.version(), None)
            .await
            .unwrap();
        assert!(calls.load(Ordering::SeqCst) > 0, "the vault was used");
        calls.store(0, Ordering::SeqCst);
        assert_eq!(health(&api).await["secrets"]["status"], "ready");
        assert_eq!(calls.load(Ordering::SeqCst), 0, "health read the vault");

        let (status, _) = secrets_status(&api).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            calls.load(Ordering::SeqCst) > 0,
            "the status route looks at the vault"
        );
    }

    #[tokio::test]
    async fn the_status_route_looks_and_creates_no_key() {
        let api = test_api().await;
        let (status, json) = secrets_status(&api).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["status"], "ready");
        assert_eq!(json["cause"], Value::Null);
        assert_eq!(json["backend"], "memory");
        assert_eq!(api.accounts.secrets_backend(), "memory");
        assert_eq!(
            api.accounts.secrets_status().await,
            VaultStatus::Empty,
            "the check made no vault"
        );
    }

    #[tokio::test]
    async fn the_status_route_needs_credentials() {
        let api = test_api().await;
        let request = local(Request::get("/api/v1/secrets/status"))
            .body(Body::empty())
            .unwrap();
        let (status, _, _) = send(&api.router, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_check_locks_the_status_and_health_then_reports_it_until_a_reset() {
        let api = test_api_on_disk().await;
        let max = api.accounts.create("Max", None, None).await.unwrap();
        api.accounts
            .set_token(max.id(), "sk-ant-oat01-fake-token", max.version(), None)
            .await
            .unwrap();
        assert_eq!(health(&api).await["secrets"]["status"], "ready");

        let beside = test_api_beside(&api).await;
        let json = health(&beside).await;
        assert_eq!(json["status"], "ok", "the daemon runs either way");
        assert_eq!(
            json["secrets"]["status"], "ready",
            "nothing looked at the vault yet"
        );

        let (status, json) = secrets_status(&beside).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["status"], "locked");
        assert_eq!(json["cause"], "key-missing");
        assert_eq!(json["backend"], "memory");
        let json = health(&beside).await;
        assert_eq!(json["secrets"]["status"], "locked");
        assert_eq!(json["secrets"]["cause"], "key-missing");

        beside.accounts.reset_secrets(None).await.unwrap();
        let json = health(&beside).await;
        assert_eq!(json["secrets"]["status"], "ready");
        assert_eq!(json["secrets"]["cause"], Value::Null);
        assert_eq!(secrets_status(&beside).await.1["status"], "ready");
        beside.store.close().await;
        api.store.close().await;
    }
}
