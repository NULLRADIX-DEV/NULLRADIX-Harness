//! Port to the sealed secrets kept beside their accounts in the database.

use async_trait::async_trait;
use nullradix_domain::{Account, Id, Timestamp, Version};

use super::vault::{KeyVersion, Sealed, SecretPurpose, VaultId};
use crate::{AppError, Change};

/// A sealed secret with the version of the data key that sealed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSecret {
    pub key_version: KeyVersion,
    pub sealed: Sealed,
}

/// The one row that names the data key of the database and proves the key right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultRecord {
    pub vault_id: VaultId,
    pub key_version: KeyVersion,
    pub canary: Sealed,
    pub created_at: Timestamp,
}

/// How a write guarded by the account version ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretWrite {
    /// The secret changed and the account row moved to the given state.
    Applied(Change),
    /// The account has no such secret; nothing was written.
    Absent,
    /// The account no longer has the expected version; nothing was written.
    Stale,
    /// There is no such account; nothing was written.
    NoAccount,
}

/// An account whose run token is still referenced in the platform secret store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyToken {
    pub account: Account,
    /// The sealed run token is in the database already; only the old entry and reference remain.
    pub sealed: bool,
}

/// Secrets by (account, purpose); every change moves the account row in the same transaction.
#[async_trait]
pub trait SecretRepository: Send + Sync {
    async fn get_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
    ) -> Result<Option<StoredSecret>, AppError>;

    async fn has_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
    ) -> Result<bool, AppError>;

    /// Stores the secret and moves the row to `next` (token reference too) at version `expected`.
    async fn put_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        secret: &StoredSecret,
        expected: Version,
    ) -> Result<SecretWrite, AppError>;

    /// Removes the secret like [`put_secret`](Self::put_secret); none there is `Absent`.
    async fn delete_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        expected: Version,
    ) -> Result<SecretWrite, AppError>;

    /// The vault row, none before the first secret.
    async fn vault(&self) -> Result<Option<VaultRecord>, AppError>;

    /// Writes the vault row unless there is one; returns the row that stands.
    async fn init_vault(&self, record: &VaultRecord) -> Result<VaultRecord, AppError>;

    /// Whether any account holds a sealed secret.
    async fn has_any_secret(&self) -> Result<bool, AppError>;

    /// Every account with a token reference, and whether its run token is sealed already.
    async fn list_legacy(&self) -> Result<Vec<LegacyToken>, AppError>;
}
