//! Moves run tokens from the platform secret store into the vault, in an order that loses none.

use std::sync::Arc;

use nullradix_domain::Account;

use super::SecretStore;
use super::repository::{LegacyToken, SecretRepository, SecretWrite};
use super::service::SecretVault;
use super::vault::SecretPurpose;
use crate::accounts::{AccountRepository, legacy_refs};
use crate::{AppError, ChangeSignal, Clock};

const PURPOSE: SecretPurpose = SecretPurpose::RunToken;

/// What one pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// Tokens now in the vault only, with the old entry and reference gone.
    pub moved: usize,
    /// Accounts left for the next pass.
    pub skipped: usize,
    /// Why the vault stopped the pass, as an error code.
    pub blocked: Option<&'static str>,
}

enum Step {
    Moved,
    Skipped,
}

/// Seals the old run tokens into the vault, then deletes the old entries, then the references.
pub struct SecretMigration {
    accounts: Arc<dyn AccountRepository>,
    rows: Arc<dyn SecretRepository>,
    vault: Arc<SecretVault>,
    legacy: Arc<dyn SecretStore>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
}

impl SecretMigration {
    #[must_use]
    pub fn new(
        accounts: Arc<dyn AccountRepository>,
        rows: Arc<dyn SecretRepository>,
        vault: Arc<SecretVault>,
        legacy: Arc<dyn SecretStore>,
        clock: Arc<dyn Clock>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            accounts,
            rows,
            vault,
            legacy,
            clock,
            signal,
        }
    }

    /// One pass over the accounts that still point at an old token; running it again is safe.
    pub async fn run(&self) -> Result<MigrationReport, AppError> {
        let mut report = MigrationReport::default();
        for token in self.rows.list_legacy().await? {
            match self.migrate(token).await {
                Ok(Step::Moved) => report.moved += 1,
                Ok(Step::Skipped) => report.skipped += 1,
                Err(error) => {
                    tracing::warn!(
                        code = error.code(),
                        "run tokens stay in the secret store, the vault is not usable"
                    );
                    report.skipped += 1;
                    report.blocked = Some(error.code());
                    break;
                }
            }
        }
        Ok(report)
    }

    /// An error is the vault refusing; nothing was deleted then.
    async fn migrate(&self, token: LegacyToken) -> Result<Step, AppError> {
        let mut account = token.account;
        let Some(reference) = account.token_ref().map(str::to_owned) else {
            return Ok(Step::Skipped);
        };
        let old = match self.legacy.get(&reference).await {
            Ok(old) => old,
            Err(error) => {
                tracing::warn!(account = %account.id(), code = error.code(), "an old run token cannot be read, it stays");
                return Ok(Step::Skipped);
            }
        };
        if token.sealed {
            // a sealed token must open before its old entry goes
            let Some(sealed) = self.vault.reveal(&account, PURPOSE).await? else {
                return Ok(Step::Skipped);
            };
            if old
                .as_ref()
                .is_some_and(|old| old.expose().as_bytes() != sealed.expose())
            {
                tracing::warn!(account = %account.id(), "the sealed run token differs from the old one, both stay");
                return Ok(Step::Skipped);
            }
        } else {
            let Some(old) = old else {
                tracing::warn!(account = %account.id(), "the old run token is missing from the secret store, skipped");
                return Ok(Step::Skipped);
            };
            let Some(sealed) = self.seal(&account, old.expose()).await? else {
                return Ok(Step::Skipped);
            };
            account = sealed;
        }
        self.finish(&account).await
    }

    /// Stores the token with the account row, the reference kept, and reads it back.
    async fn seal(&self, account: &Account, old: &str) -> Result<Option<Account>, AppError> {
        let next = account
            .secret_changed(self.clock.now())
            .with_sealed_run_token(true);
        let write = match self
            .vault
            .put(&next, PURPOSE, old.as_bytes(), account.version())
            .await
        {
            Ok(write) => write,
            Err(error) if error.code() == "secret-size" => {
                tracing::warn!(account = %account.id(), "the old run token cannot be sealed, it stays");
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let SecretWrite::Applied(change) = write else {
            // the account changed meanwhile; the next pass looks again
            return Ok(None);
        };
        self.signal.notify(&change);
        let readback = self.vault.reveal(&next, PURPOSE).await?;
        if readback.is_some_and(|opened| opened.expose() == old.as_bytes()) {
            Ok(Some(next))
        } else {
            tracing::warn!(account = %account.id(), "the sealed run token did not read back, the old one stays");
            Ok(None)
        }
    }

    /// Deletes the old entries, and only then the reference, guarded by the version.
    async fn finish(&self, account: &Account) -> Result<Step, AppError> {
        for reference in legacy_refs(account.id(), account) {
            if let Err(error) = self.legacy.delete(&reference).await {
                tracing::warn!(account = %account.id(), code = error.code(), "an old run token cannot be deleted, the next pass tries again");
                return Ok(Step::Skipped);
            }
        }
        let Some(next) = account.with_token_ref(None, self.clock.now()) else {
            return Ok(Step::Moved);
        };
        match self.accounts.update(&next, account.version()).await {
            Ok(change) => {
                self.signal.notify(&change);
                Ok(Step::Moved)
            }
            Err(error) => {
                tracing::debug!(account = %account.id(), code = error.code(), "the account changed, its reference is left to the next pass");
                Ok(Step::Skipped)
            }
        }
    }
}
