//! Port to the sealed secrets kept beside their accounts in the database.

use async_trait::async_trait;
use nullradix_domain::{Account, Id, RemoteChannel, Timestamp, Version};
use uuid::Uuid;

use super::vault::{KeyVersion, Sealed, SecretPurpose, VaultId};
use crate::{AppError, Change};

/// Entity id of the notification settings row in the change feed; the feed takes only UUIDs.
pub const NOTIFICATIONS_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_6e6f_7469_6679);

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
    /// The vault that sealed the secret was replaced meanwhile; nothing was written.
    VaultChanged,
}

/// How a channel secret write guarded by the version of the `notifications` settings row ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelSecretWrite {
    /// The secret changed and the settings row moved; the change is the row's.
    Applied(Change),
    /// The channel has no such secret; nothing was written.
    Absent,
    /// The settings row is not at the expected version; nothing was written.
    Stale,
    /// The vault that sealed the secret was replaced meanwhile; nothing was written.
    VaultChanged,
}

/// How writing the first vault row ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultInit {
    /// The row that stands: the one just written, or the one another writer was first with.
    Standing(VaultRecord),
    /// There is no vault row but secrets are stored; no key may be made for them.
    SecretsWithoutVault,
}

/// How replacing the vault ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultReset {
    /// Every secret is gone, the vault is replaced and each holder moved to its next state.
    Done(Vec<Change>),
    /// A holder changed, was removed or appeared meanwhile; nothing was written.
    Stale,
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

    /// Stores the secret and moves the row to `next`, only while `vault` is still the vault.
    async fn put_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        secret: &StoredSecret,
        vault: &VaultId,
        expected: Version,
    ) -> Result<SecretWrite, AppError>;

    /// Removes the secret like [`put_secret`](Self::put_secret); none there is `Absent`.
    async fn delete_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        expected: Version,
    ) -> Result<SecretWrite, AppError>;

    async fn get_channel_secret(
        &self,
        channel: RemoteChannel,
    ) -> Result<Option<StoredSecret>, AppError>;

    /// The channels that hold a sealed secret, in no order.
    async fn channel_secrets(&self) -> Result<Vec<RemoteChannel>, AppError>;

    /// Stores the secret and moves the settings row at `expected` (none: no row) on this vault.
    async fn put_channel_secret(
        &self,
        channel: RemoteChannel,
        secret: &StoredSecret,
        vault: &VaultId,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<ChannelSecretWrite, AppError>;

    /// Removes the secret like `put_channel_secret`; none there is `Absent` and nothing is written.
    async fn delete_channel_secret(
        &self,
        channel: RemoteChannel,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<ChannelSecretWrite, AppError>;

    /// The vault row, none before the first secret.
    async fn vault(&self) -> Result<Option<VaultRecord>, AppError>;

    /// Writes the vault row unless there is one or secrets are stored without one.
    async fn init_vault(&self, record: &VaultRecord) -> Result<VaultInit, AppError>;

    /// Whether any account or channel holds a sealed secret.
    async fn has_any_secret(&self) -> Result<bool, AppError>;

    /// The accounts that hold a sealed secret, in no order.
    async fn secret_holders(&self) -> Result<Vec<Id<Account>>, AppError>;

    /// Deletes all account and channel secrets, replaces the vault, moves holders and settings row.
    async fn reset_vault(
        &self,
        record: &VaultRecord,
        holders: &[(Account, Version)],
    ) -> Result<VaultReset, AppError>;

    /// Every account with a token reference, and whether its run token is sealed already.
    async fn list_legacy(&self) -> Result<Vec<LegacyToken>, AppError>;
}
