use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::secrets::SecretsHealth;
use crate::{API_VERSION, ApiState};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub status: String,
    pub version: String,
    pub api_version: u32,
    /// Whether stored secrets can be read; the daemon runs either way.
    pub secrets: SecretsHealth,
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
        secrets: SecretsHealth::read(&state.accounts).await,
    })
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};

    use serde_json::Value;

    use crate::tests::{TestApi, local, send, test_api, test_api_beside, test_api_on_disk};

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

    #[tokio::test]
    async fn secrets_are_ready_without_a_vault_and_the_check_creates_no_key() {
        let api = test_api().await;
        let json = health(&api).await;
        assert_eq!(json["secrets"]["status"], "ready");
        assert_eq!(json["secrets"]["cause"], Value::Null);
        assert_eq!(json["secrets"]["backend"], "memory");
        assert_eq!(health(&api).await["secrets"]["status"], "ready");
        assert_eq!(api.accounts.secrets_backend(), "memory");
        let status = api.accounts.secrets_status().await.unwrap();
        assert_eq!(
            status,
            nullradix_app::secrets::service::VaultStatus::Empty,
            "reading the health made no vault"
        );
    }

    #[tokio::test]
    async fn secrets_are_locked_next_to_an_empty_key_store_and_ready_again_after_a_reset() {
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
        assert_eq!(json["secrets"]["status"], "locked");
        assert_eq!(json["secrets"]["cause"], "key-missing");
        assert_eq!(json["secrets"]["backend"], "memory");

        beside.accounts.reset_secrets(None).await.unwrap();
        let json = health(&beside).await;
        assert_eq!(json["secrets"]["status"], "ready");
        assert_eq!(json["secrets"]["cause"], Value::Null);
    }
}
