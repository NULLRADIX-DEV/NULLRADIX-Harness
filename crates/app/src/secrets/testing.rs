//! Secret storage doubles for tests; they sit beside `MemorySecretStore`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use nullradix_domain::{Account, Id, RemoteChannel, Timestamp, Version};

use super::repository::{
    ChannelSecretWrite, LegacyToken, SecretRepository, SecretWrite, StoredSecret, VaultInit,
    VaultRecord, VaultReset,
};
use super::service::SecretVault;
use super::vault::{Plaintext, SecretPurpose, SecretStoreKeys, VaultId};
use super::{MemorySecretStore, SecretStore, SecretValue, secret_store_failed};
use crate::{AppError, SystemClock};

/// A secret holding `bytes`, as an opened one does.
#[must_use]
pub fn plaintext(bytes: &[u8]) -> Plaintext {
    Plaintext::new(bytes.to_vec())
}

/// A vault over `repository` with its data key in a memory store.
#[must_use]
pub fn memory_vault(repository: Arc<dyn SecretRepository>) -> Arc<SecretVault> {
    Arc::new(SecretVault::new(
        repository,
        Arc::new(SecretStoreKeys::new(Arc::new(MemorySecretStore::new()))),
        Arc::new(SystemClock),
    ))
}

fn unreachable_store() -> AppError {
    secret_store_failed(std::io::Error::other("secret store unreachable"))
}

/// Secret store whose every call fails.
#[derive(Debug, Default)]
pub struct FailingSecretStore;

#[async_trait]
impl SecretStore for FailingSecretStore {
    async fn get(&self, _key: &str) -> Result<Option<SecretValue>, AppError> {
        Err(unreachable_store())
    }

    async fn put(&self, _key: &str, _value: &SecretValue) -> Result<(), AppError> {
        Err(unreachable_store())
    }

    async fn delete(&self, _key: &str) -> Result<(), AppError> {
        Err(unreachable_store())
    }
}

/// Secret store that accepts every write and keeps nothing, like a wiped keychain.
#[derive(Debug, Default)]
pub struct ForgetfulStore;

#[async_trait]
impl SecretStore for ForgetfulStore {
    async fn get(&self, _key: &str) -> Result<Option<SecretValue>, AppError> {
        Ok(None)
    }

    async fn put(&self, _key: &str, _value: &SecretValue) -> Result<(), AppError> {
        Ok(())
    }

    async fn delete(&self, _key: &str) -> Result<(), AppError> {
        Ok(())
    }
}

/// Counts every call that reaches a secret store; the calls go on to the store inside.
pub struct CountingStore {
    inner: Arc<dyn SecretStore>,
    calls: Arc<AtomicUsize>,
}

impl CountingStore {
    #[must_use]
    pub fn new(inner: Arc<dyn SecretStore>, calls: Arc<AtomicUsize>) -> Self {
        Self { inner, calls }
    }
}

#[async_trait]
impl SecretStore for CountingStore {
    async fn get(&self, key: &str) -> Result<Option<SecretValue>, AppError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.get(key).await
    }

    async fn put(&self, key: &str, value: &SecretValue) -> Result<(), AppError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.put(key, value).await
    }

    async fn delete(&self, key: &str) -> Result<(), AppError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.delete(key).await
    }

    fn backend(&self) -> &'static str {
        self.inner.backend()
    }
}

/// Counts every call that reaches a secret repository; the calls go on to the one inside.
pub struct CountingRepository {
    inner: Arc<dyn SecretRepository>,
    calls: Arc<AtomicUsize>,
}

impl CountingRepository {
    #[must_use]
    pub fn new(inner: Arc<dyn SecretRepository>, calls: Arc<AtomicUsize>) -> Self {
        Self { inner, calls }
    }

    fn counted(&self) -> &dyn SecretRepository {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.as_ref()
    }
}

#[async_trait]
impl SecretRepository for CountingRepository {
    async fn get_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
    ) -> Result<Option<StoredSecret>, AppError> {
        self.counted().get_secret(account, purpose).await
    }

    async fn has_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
    ) -> Result<bool, AppError> {
        self.counted().has_secret(account, purpose).await
    }

    async fn put_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        secret: &StoredSecret,
        vault: &VaultId,
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        self.counted()
            .put_secret(next, purpose, secret, vault, expected)
            .await
    }

    async fn delete_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        self.counted().delete_secret(next, purpose, expected).await
    }

    async fn get_channel_secret(
        &self,
        channel: RemoteChannel,
    ) -> Result<Option<StoredSecret>, AppError> {
        self.counted().get_channel_secret(channel).await
    }

    async fn channel_secrets(&self) -> Result<Vec<RemoteChannel>, AppError> {
        self.counted().channel_secrets().await
    }

    async fn put_channel_secret(
        &self,
        channel: RemoteChannel,
        secret: &StoredSecret,
        vault: &VaultId,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<ChannelSecretWrite, AppError> {
        self.counted()
            .put_channel_secret(channel, secret, vault, expected, at)
            .await
    }

    async fn delete_channel_secret(
        &self,
        channel: RemoteChannel,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<ChannelSecretWrite, AppError> {
        self.counted()
            .delete_channel_secret(channel, expected, at)
            .await
    }

    async fn vault(&self) -> Result<Option<VaultRecord>, AppError> {
        self.counted().vault().await
    }

    async fn init_vault(&self, record: &VaultRecord) -> Result<VaultInit, AppError> {
        self.counted().init_vault(record).await
    }

    async fn has_any_secret(&self) -> Result<bool, AppError> {
        self.counted().has_any_secret().await
    }

    async fn secret_holders(&self) -> Result<Vec<Id<Account>>, AppError> {
        self.counted().secret_holders().await
    }

    async fn reset_vault(
        &self,
        record: &VaultRecord,
        holders: &[(Account, Version)],
    ) -> Result<VaultReset, AppError> {
        self.counted().reset_vault(record, holders).await
    }

    async fn list_legacy(&self) -> Result<Vec<LegacyToken>, AppError> {
        self.counted().list_legacy().await
    }
}

/// A vault whose database and key store calls are counted in `calls`.
#[must_use]
pub fn counted_vault(
    repository: Arc<dyn SecretRepository>,
    calls: &Arc<AtomicUsize>,
) -> Arc<SecretVault> {
    let store = CountingStore::new(Arc::new(MemorySecretStore::new()), calls.clone());
    Arc::new(SecretVault::new(
        Arc::new(CountingRepository::new(repository, calls.clone())),
        Arc::new(SecretStoreKeys::new(Arc::new(store))),
        Arc::new(SystemClock),
    ))
}
