//! Secret storage doubles for tests; they sit beside `MemorySecretStore`.

use async_trait::async_trait;

use super::vault::{DataKey, DataKeyProvider, KeyError, VaultId};
use super::{SecretStore, SecretValue, secret_store_failed};
use crate::AppError;

fn unreachable_store() -> AppError {
    secret_store_failed(std::io::Error::other("secret store unreachable"))
}

/// Key provider whose every call fails like an unreachable secret store.
#[derive(Debug, Default)]
pub struct FailingKeys;

#[async_trait]
impl DataKeyProvider for FailingKeys {
    async fn load(&self, _vault_id: &VaultId) -> Result<DataKey, KeyError> {
        Err(KeyError::Store(unreachable_store()))
    }

    async fn create(&self, _vault_id: &VaultId, _key: &DataKey) -> Result<(), KeyError> {
        Err(KeyError::Store(unreachable_store()))
    }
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
