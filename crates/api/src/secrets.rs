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
    /// The secret store or the database did not answer.
    StoreUnreachable,
}

/// Whether secrets can be stored and read; no vault yet counts as ready.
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
    /// Reads the state without creating a key.
    pub(crate) async fn read(accounts: &AccountService) -> Self {
        Self::of(&accounts.secrets_status().await, accounts.secrets_backend())
    }

    fn of(status: &Result<VaultStatus, AppError>, backend: &str) -> Self {
        let cause = match status {
            Ok(VaultStatus::Empty | VaultStatus::Ready) => None,
            Ok(VaultStatus::KeyMissing) => Some(SecretsCauseDto::KeyMissing),
            Ok(VaultStatus::KeyWrong) => Some(SecretsCauseDto::KeyWrong),
            Ok(VaultStatus::VaultMissing) => Some(SecretsCauseDto::VaultMissing),
            Ok(VaultStatus::Locked) | Err(_) => Some(SecretsCauseDto::StoreUnreachable),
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
    Ok(Json(SecretsReset {
        accounts: u64::try_from(accounts).unwrap_or(u64::MAX),
    }))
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
        ];
        for (status, expected, cause) in cases {
            let health = SecretsHealth::of(&Ok(status), "memory");
            assert_eq!(
                (health.status, health.cause),
                (expected, cause),
                "{status:?}"
            );
            assert_eq!(health.backend, "memory");
        }
    }

    #[test]
    fn a_database_that_does_not_answer_locks_the_secrets() {
        let health = SecretsHealth::of(
            &Err(AppError::internal(std::io::Error::other("down"))),
            "file",
        );
        assert_eq!(health.status, SecretsStatusDto::Locked);
        assert_eq!(health.cause, Some(SecretsCauseDto::StoreUnreachable));
    }
}
