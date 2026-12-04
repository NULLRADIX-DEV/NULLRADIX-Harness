//! The vault service: creates and loads the data key, then seals and opens secrets with it.

use std::sync::Arc;

use nullradix_domain::{Account, AccountKind, Id, Version};
use parking_lot::Mutex;

use super::repository::{SecretRepository, SecretWrite, StoredSecret, VaultRecord};
use super::secret_store_failed;
use super::vault::{
    DataKey, DataKeyProvider, KeyError, KeyVersion, MAX_PLAINTEXT_LEN, Plaintext, SecretContext,
    SecretPurpose, VaultError, VaultId, canary_opens, open, seal, seal_canary,
};
use crate::{AppError, Clock, ErrorKind};

/// How far the vault is, found without creating anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultStatus {
    /// No secret was ever sealed; the first one creates the key.
    Empty,
    Ready,
    /// The database has a vault whose key this machine does not have.
    KeyMissing,
    /// A key is stored but does not open the vault.
    KeyWrong,
    /// The secret store did not answer.
    Locked,
}

/// Why a stored data key cannot be used.
enum Fault {
    Missing,
    Wrong,
    Store(AppError),
    Repository(AppError),
}

impl From<AppError> for Fault {
    fn from(error: AppError) -> Self {
        Self::Repository(error)
    }
}

impl From<Fault> for AppError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Missing => Self::unavailable(
                "secret-key-missing",
                "this database was written with a data key this machine does not have; restore the key or reset the secrets",
            ),
            Fault::Wrong => Self::unavailable(
                "secret-key-wrong",
                "the stored data key does not open this database; restore the right key or reset the secrets",
            ),
            Fault::Store(error) | Fault::Repository(error) => error,
        }
    }
}

impl From<KeyError> for Fault {
    fn from(error: KeyError) -> Self {
        match error {
            KeyError::Missing => Self::Missing,
            KeyError::NotBase64 | KeyError::WrongLength => Self::Wrong,
            KeyError::Store(error) => Self::Store(error),
            KeyError::Exists => Self::Store(AppError::internal(error)),
        }
    }
}

fn vault_failed(error: VaultError) -> AppError {
    match error {
        VaultError::PlaintextSize => AppError::invalid(
            "secret-size",
            format!("a secret holds 1 to {MAX_PLAINTEXT_LEN} bytes"),
        ),
        VaultError::Unauthentic => AppError::new(
            ErrorKind::Internal,
            "secret-unauthentic",
            "the stored secret does not authenticate",
        ),
        other => AppError::internal(other),
    }
}

/// The data key of the database, as loaded.
struct Loaded {
    vault_id: VaultId,
    key_version: KeyVersion,
    key: DataKey,
}

/// What publishing a fresh vault row came to.
enum Published {
    Won(Arc<Loaded>),
    Lost(VaultRecord),
}

/// Creates the key on first seal and caches it; build one per daemon runtime, not per process.
pub struct SecretVault {
    repository: Arc<dyn SecretRepository>,
    keys: Arc<dyn DataKeyProvider>,
    clock: Arc<dyn Clock>,
    loaded: Mutex<Option<Arc<Loaded>>>,
}

impl SecretVault {
    #[must_use]
    pub fn new(
        repository: Arc<dyn SecretRepository>,
        keys: Arc<dyn DataKeyProvider>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repository,
            keys,
            clock,
            loaded: Mutex::new(None),
        }
    }

    /// Seals `plaintext` for one account and purpose; the first call of a database creates its key.
    pub async fn seal(
        &self,
        account: Id<Account>,
        kind: AccountKind,
        purpose: SecretPurpose,
        plaintext: &[u8],
    ) -> Result<StoredSecret, AppError> {
        let loaded = self.key_for_sealing().await?;
        let context = SecretContext {
            account,
            kind,
            purpose,
            key_version: loaded.key_version,
        };
        let sealed = seal(&loaded.key, &context, plaintext).map_err(vault_failed)?;
        Ok(StoredSecret {
            key_version: loaded.key_version,
            sealed,
        })
    }

    /// Opens a stored secret; never creates a key, so no vault row means no key.
    pub async fn open(
        &self,
        account: Id<Account>,
        kind: AccountKind,
        purpose: SecretPurpose,
        stored: &StoredSecret,
    ) -> Result<Plaintext, AppError> {
        let loaded = self.key_for_opening().await?;
        let context = SecretContext {
            account,
            kind,
            purpose,
            key_version: stored.key_version,
        };
        open(&loaded.key, &context, &stored.sealed).map_err(vault_failed)
    }

    /// Seals `plaintext` for the account `next` and stores it with the row in one transaction.
    pub async fn put(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        plaintext: &[u8],
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        let stored = self
            .seal(next.id(), next.kind(), purpose, plaintext)
            .await?;
        self.repository
            .put_secret(next, purpose, &stored, expected)
            .await
    }

    /// The opened secret of an account; none when it has none.
    pub async fn reveal(
        &self,
        account: &Account,
        purpose: SecretPurpose,
    ) -> Result<Option<Plaintext>, AppError> {
        let Some(stored) = self.repository.get_secret(account.id(), purpose).await? else {
            return Ok(None);
        };
        self.open(account.id(), account.kind(), purpose, &stored)
            .await
            .map(Some)
    }

    pub async fn has(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
    ) -> Result<bool, AppError> {
        self.repository.has_secret(account, purpose).await
    }

    /// Removes the secret and moves the row to `next` in one transaction.
    pub async fn delete(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        self.repository.delete_secret(next, purpose, expected).await
    }

    /// Whether secrets can be sealed and opened now; creates and changes nothing.
    pub async fn status(&self) -> Result<VaultStatus, AppError> {
        match self.standing().await {
            Ok(None) => Ok(VaultStatus::Empty),
            Ok(Some(_)) => Ok(VaultStatus::Ready),
            Err(Fault::Missing) => Ok(VaultStatus::KeyMissing),
            Err(Fault::Wrong) => Ok(VaultStatus::KeyWrong),
            Err(Fault::Store(_)) => Ok(VaultStatus::Locked),
            Err(Fault::Repository(error)) => Err(error),
        }
    }

    fn cached(&self) -> Option<Arc<Loaded>> {
        self.loaded.lock().clone()
    }

    fn forget(&self) {
        *self.loaded.lock() = None;
    }

    /// Keeps the key of a vault loaded once, so every caller of one vault ends on the same key.
    fn remember(&self, loaded: Loaded) -> Arc<Loaded> {
        let mut slot = self.loaded.lock();
        match &*slot {
            Some(existing) if existing.vault_id == loaded.vault_id => existing.clone(),
            _ => {
                let loaded = Arc::new(loaded);
                *slot = Some(loaded.clone());
                loaded
            }
        }
    }

    /// The key of the vault row as it is now; none without a row.
    async fn standing(&self) -> Result<Option<Arc<Loaded>>, Fault> {
        let Some(record) = self.repository.vault().await? else {
            self.forget();
            return Ok(None);
        };
        if let Some(loaded) = self.cached() {
            if loaded.vault_id == record.vault_id {
                return Ok(Some(loaded));
            }
            self.forget();
        }
        self.load_existing(&record).await.map(Some)
    }

    async fn key_for_sealing(&self) -> Result<Arc<Loaded>, AppError> {
        match self.standing().await? {
            Some(loaded) => Ok(loaded),
            None => self.create_first().await,
        }
    }

    async fn key_for_opening(&self) -> Result<Arc<Loaded>, AppError> {
        Ok(self.standing().await?.ok_or(Fault::Missing)?)
    }

    async fn load_existing(&self, record: &VaultRecord) -> Result<Arc<Loaded>, Fault> {
        let key = self.keys.load(&record.vault_id).await?;
        if !canary_opens(&key, &record.vault_id, &record.canary) {
            return Err(Fault::Wrong);
        }
        Ok(self.remember(Loaded {
            vault_id: record.vault_id,
            key_version: record.key_version,
            key,
        }))
    }

    /// Stores a fresh key first and the vault row second, so a row never lacks its key.
    async fn create_first(&self) -> Result<Arc<Loaded>, AppError> {
        if self.repository.has_any_secret().await? {
            return Err(AppError::unavailable(
                "secret-vault-missing",
                "secrets are stored but the database has no vault row; reset the secrets",
            ));
        }
        let vault_id = VaultId::generate().map_err(vault_failed)?;
        let key = DataKey::generate().map_err(vault_failed)?;
        self.keys
            .create(&vault_id, &key)
            .await
            .map_err(Fault::from)?;
        match self.publish(vault_id).await? {
            Published::Won(loaded) => Ok(loaded),
            Published::Lost(standing) => {
                self.discard_key(&vault_id).await;
                Ok(self.load_existing(&standing).await?)
            }
        }
    }

    /// Reads the key back and writes the row; a failed insert leaves only the unused key entry.
    async fn publish(&self, vault_id: VaultId) -> Result<Published, AppError> {
        let key = match self.keys.load(&vault_id).await {
            Ok(key) => key,
            Err(KeyError::Store(error)) => return Err(error),
            Err(error) => return Err(secret_store_failed(error)),
        };
        let record = VaultRecord {
            vault_id,
            key_version: KeyVersion::FIRST,
            canary: seal_canary(&key, &vault_id).map_err(vault_failed)?,
            created_at: self.clock.now(),
        };
        let standing = self
            .repository
            .init_vault(&record)
            .await
            .inspect_err(|error| {
                tracing::warn!(vault = %vault_id, code = error.code(), "the data key stays in the secret store without a vault row");
            })?;
        if standing.vault_id == vault_id {
            return Ok(Published::Won(self.remember(Loaded {
                vault_id,
                key_version: standing.key_version,
                key,
            })));
        }
        Ok(Published::Lost(standing))
    }

    async fn discard_key(&self, vault_id: &VaultId) {
        if let Err(error) = self.keys.delete(vault_id).await {
            tracing::warn!(vault = %vault_id, %error, "an unused data key stays in the secret store");
        }
    }
}
