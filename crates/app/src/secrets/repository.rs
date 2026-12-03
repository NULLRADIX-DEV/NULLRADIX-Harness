//! Port to the sealed secrets kept beside their accounts in the database.

use async_trait::async_trait;
use nullradix_domain::{Account, Id, Timestamp, Version};

use super::vault::{KeyVersion, Sealed, SecretPurpose};
use crate::{AppError, Change};

/// A sealed secret with the version of the data key that sealed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSecret {
    pub key_version: KeyVersion,
    pub sealed: Sealed,
}

/// How a write guarded by the account version ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretWrite {
    /// The secret changed and the account is now at `version`.
    Applied { version: Version, change: Change },
    /// The account has no such secret; nothing was written.
    Absent,
    /// The account no longer has the expected version; nothing was written.
    Stale,
    /// There is no such account; nothing was written.
    NoAccount,
}

/// Secrets by (account, purpose); every change moves the account version in the same transaction.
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

    /// Stores or replaces the secret if the account still has version `expected`.
    async fn put_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
        secret: &StoredSecret,
        expected: Version,
        at: Timestamp,
    ) -> Result<SecretWrite, AppError>;

    /// Removes the secret if the account still has version `expected`; none there is `Absent`.
    async fn delete_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
        expected: Version,
        at: Timestamp,
    ) -> Result<SecretWrite, AppError>;

    /// Accounts whose run token still sits in the platform secret store, not in the database.
    async fn list_legacy(&self) -> Result<Vec<Account>, AppError>;
}
