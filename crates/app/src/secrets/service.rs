//! The vault service: creates and loads the data key, then seals and opens secrets with it.

use std::sync::Arc;

use nullradix_domain::{Account, AccountKind, Id};
use parking_lot::Mutex;

use super::repository::{SecretRepository, StoredSecret, VaultRecord};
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
            Fault::Store(error) => error,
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
    key_version: KeyVersion,
    key: DataKey,
}

/// What publishing a fresh vault row came to.
enum Published {
    Won(Arc<Loaded>),
    Lost(VaultRecord),
}

/// Seals and opens secrets; the key is created on the first seal and cached once loaded.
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

    /// Whether secrets can be sealed and opened now; creates and changes nothing.
    pub async fn status(&self) -> Result<VaultStatus, AppError> {
        if self.loaded.lock().is_some() {
            return Ok(VaultStatus::Ready);
        }
        let Some(record) = self.repository.vault().await? else {
            return Ok(VaultStatus::Empty);
        };
        match self.load_existing(&record).await {
            Ok(_) => Ok(VaultStatus::Ready),
            Err(Fault::Missing) => Ok(VaultStatus::KeyMissing),
            Err(Fault::Wrong) => Ok(VaultStatus::KeyWrong),
            Err(Fault::Store(_)) => Ok(VaultStatus::Locked),
        }
    }

    fn cached(&self) -> Option<Arc<Loaded>> {
        self.loaded.lock().clone()
    }

    /// Keeps the first key loaded, so every caller of this instance ends on the same one.
    fn remember(&self, loaded: Loaded) -> Arc<Loaded> {
        self.loaded
            .lock()
            .get_or_insert_with(|| Arc::new(loaded))
            .clone()
    }

    async fn key_for_sealing(&self) -> Result<Arc<Loaded>, AppError> {
        if let Some(loaded) = self.cached() {
            return Ok(loaded);
        }
        match self.repository.vault().await? {
            Some(record) => Ok(self.load_existing(&record).await?),
            None => self.create_first().await,
        }
    }

    async fn key_for_opening(&self) -> Result<Arc<Loaded>, AppError> {
        if let Some(loaded) = self.cached() {
            return Ok(loaded);
        }
        let record = self.repository.vault().await?.ok_or(Fault::Missing)?;
        Ok(self.load_existing(&record).await?)
    }

    async fn load_existing(&self, record: &VaultRecord) -> Result<Arc<Loaded>, Fault> {
        let key = self.keys.load(&record.vault_id).await?;
        if !canary_opens(&key, &record.vault_id, &record.canary) {
            return Err(Fault::Wrong);
        }
        Ok(self.remember(Loaded {
            key_version: record.key_version,
            key,
        }))
    }

    /// Stores a fresh key first and the vault row second, so a row never lacks its key.
    async fn create_first(&self) -> Result<Arc<Loaded>, AppError> {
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
            Err(KeyError::Missing) => {
                return Err(secret_store_failed(std::io::Error::other(
                    "the secret store did not keep the data key",
                )));
            }
            Err(error) => return Err(Fault::from(error).into()),
        };
        let record = VaultRecord {
            vault_id,
            key_version: KeyVersion::FIRST,
            canary: seal_canary(&key, &vault_id).map_err(vault_failed)?,
            created_at: self.clock.now(),
        };
        let standing = self.repository.init_vault(&record).await?;
        if standing.vault_id == vault_id {
            return Ok(Published::Won(self.remember(Loaded {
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
