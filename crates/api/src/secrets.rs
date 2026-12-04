//! The state of the secret vault and its reset.

use axum::Json;
use axum::extract::{Extension, State};
use nullradix_app::AppError;
use nullradix_app::accounts::AccountService;
use nullradix_app::auth::Principal;
use nullradix_app::secrets::service::VaultStatus;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::{AgentContext, command_writer};
use crate::{ApiError, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SecretsStatusDto {
    Ready,
    Locked,
}

/// Why stored secrets cannot be read or written now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SecretsCauseDto {
    /// The database was written with a data key this machine does not have.
    KeyMissing,
    /// The data key stored on this machine does not open the database.
    KeyWrong,
    /// Secrets are stored but the database has no vault row for their key.
    VaultMissing,
    /// The secret store did not answer; nothing needs to be reset.
    StoreUnreachable,
    /// The database did not answer, so the vault could not be looked at.
    DatabaseFailed,
}

/// Whether secrets can be stored and read; health shows the last finding, ready until a check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SecretsHealth {
    pub status: SecretsStatusDto,
    /// Set while the status is `locked`.
    pub cause: Option<SecretsCauseDto>,
    /// Where the data key is kept, such as `Credential Manager` or `private file`.
    pub backend: String,
}

impl SecretsHealth {
    /// What the daemon last found, without any I/O: the liveness probe must never wait on a store.
    pub(crate) fn last_known(accounts: &AccountService) -> Self {
        let status = accounts.secrets_last_known().unwrap_or(VaultStatus::Empty);
        Self::of(status, accounts.secrets_backend())
    }

    /// Reads the database and the key store now; creates and changes nothing.
    async fn checked(accounts: &AccountService) -> Self {
        Self::of(accounts.secrets_status().await, accounts.secrets_backend())
    }

    fn of(status: VaultStatus, backend: &str) -> Self {
        let cause = match status {
            VaultStatus::Empty | VaultStatus::Ready => None,
            VaultStatus::KeyMissing => Some(SecretsCauseDto::KeyMissing),
            VaultStatus::KeyWrong => Some(SecretsCauseDto::KeyWrong),
            VaultStatus::VaultMissing => Some(SecretsCauseDto::VaultMissing),
            VaultStatus::Locked => Some(SecretsCauseDto::StoreUnreachable),
            VaultStatus::DatabaseFailed => Some(SecretsCauseDto::DatabaseFailed),
        };
        Self {
            status: if cause.is_some() {
                SecretsStatusDto::Locked
            } else {
                SecretsStatusDto::Ready
            },
            cause,
            backend: backend.to_owned(),
        }
    }
}

/// What a reset did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SecretsReset {
    /// Accounts that held a stored secret; their versions moved.
    pub accounts: u64,
}

/// Looks at the vault now: reads the database and the key store, and changes nothing.
#[utoipa::path(
    get,
    path = "/secrets/status",
    tag = "secrets",
    responses(
        (status = 200, body = SecretsHealth),
        (status = 401, body = Problem),
    )
)]
pub(crate) async fn secrets_status(State(state): State<ApiState>) -> Json<SecretsHealth> {
    Json(SecretsHealth::checked(&state.accounts).await)
}

/// Deletes every stored token and starts a new data key, for a database whose key is gone.
#[utoipa::path(
    post,
    path = "/secrets/reset",
    tag = "secrets",
    responses(
        (status = 200, body = SecretsReset),
        (status = 401, body = Problem),
        (status = 403, description = "Only the person in the app resets the secrets: `command-change-needs-person` for tokens and agents, `step-up-required` for a session without a confirmation", body = Problem),
        (status = 409, description = "An account changed meanwhile, try again: `secret-reset-conflict`", body = Problem),
        (status = 503, description = "The secret store did not answer: `secret-store-failed`", body = Problem),
    )
)]
pub(crate) async fn reset_secrets(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
) -> Result<Json<SecretsReset>, ApiError> {
    let refusal = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?;
    let accounts = state.accounts.reset_secrets(refusal).await?;
    let accounts = u64::try_from(accounts).map_err(AppError::internal)?;
    Ok(Json(SecretsReset { accounts }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_status_maps_to_ready_or_to_its_own_cause() {
        let cases = [
            (VaultStatus::Empty, SecretsStatusDto::Ready, None),
            (VaultStatus::Ready, SecretsStatusDto::Ready, None),
            (
                VaultStatus::KeyMissing,
                SecretsStatusDto::Locked,
                Some(SecretsCauseDto::KeyMissing),
            ),
            (
                VaultStatus::KeyWrong,
                SecretsStatusDto::Locked,
                Some(SecretsCauseDto::KeyWrong),
            ),
            (
                VaultStatus::VaultMissing,
                SecretsStatusDto::Locked,
                Some(SecretsCauseDto::VaultMissing),
            ),
            (
                VaultStatus::Locked,
                SecretsStatusDto::Locked,
                Some(SecretsCauseDto::StoreUnreachable),
            ),
            (
                VaultStatus::DatabaseFailed,
                SecretsStatusDto::Locked,
                Some(SecretsCauseDto::DatabaseFailed),
            ),
        ];
        for (status, expected, cause) in cases {
            let health = SecretsHealth::of(status, "memory");
            assert_eq!(
                (health.status, health.cause),
                (expected, cause),
                "{status:?}"
            );
            assert_eq!(health.backend, "memory");
        }
    }
}
