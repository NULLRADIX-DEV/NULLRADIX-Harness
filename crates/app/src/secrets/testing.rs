//! Secret storage doubles for tests; they sit beside `MemorySecretStore`.

use std::sync::Arc;

use async_trait::async_trait;

use super::repository::SecretRepository;
use super::service::SecretVault;
use super::vault::SecretStoreKeys;
use super::{MemorySecretStore, SecretStore, SecretValue, secret_store_failed};
use crate::{AppError, SystemClock};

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
