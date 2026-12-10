//! The vault service: creates and loads the data key, then seals and opens secrets with it.

use std::sync::Arc;

use nullradix_domain::{Account, AccountKind, Id, RemoteChannel, Version};
use parking_lot::Mutex;

use super::repository::{
    ChannelSecretWrite, SecretRepository, SecretWrite, StoredSecret, VaultInit, VaultRecord,
    VaultReset,
};
use super::secret_store_failed;
use super::vault::{
    ChannelSecretContext, DataKey, DataKeyProvider, KeyError, KeyVersion, MAX_PLAINTEXT_LEN,
    Plaintext, SecretContext, SecretPurpose, VaultError, VaultId, canary_opens, open, open_channel,
    seal, seal_canary, seal_channel,
};
use crate::{AppError, Change, Clock, ErrorKind};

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
    /// Secrets are stored but the database has no vault row.
    VaultMissing,
    /// The database did not answer, so nothing is known about the vault.
    DatabaseFailed,
}

impl VaultStatus {
    /// Whether this machine's key store holds the key of the database's vault; none when unknown.
    #[must_use]
    pub const fn key_present(self) -> Option<bool> {
        match self {
            Self::Empty | Self::Ready => Some(true),
            Self::KeyMissing | Self::KeyWrong | Self::VaultMissing => Some(false),
            Self::Locked | Self::DatabaseFailed => None,
        }
    }
}

/// Why a stored data key cannot be used.
enum Fault {
    Missing,
    Wrong,
    VaultMissing,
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
                "this database was written with a data key this machine does not have; restore the key, or delete every stored token and start over: run `nullradix confirm`, then reset the secrets in Settings > Accounts",
            ),
            Fault::Wrong => Self::unavailable(
                "secret-key-wrong",
                "the data key stored on this machine does not open this database; restore the right key, or delete every stored token and start over: run `nullradix confirm`, then reset the secrets in Settings > Accounts",
            ),
            Fault::VaultMissing => vault_missing(),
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

fn vault_missing() -> AppError {
    AppError::unavailable(
        "secret-vault-missing",
        "secrets are stored but the database has no vault row for their key; delete every stored token and start over: run `nullradix confirm`, then reset the secrets in Settings > Accounts",
    )
}

/// A reset replaced the vault between two steps of one call; the caller looks again.
#[must_use]
pub fn vault_changed() -> AppError {
    AppError::conflict(
        "secret-vault-changed",
        "the secrets were reset while this was under way; try again",
    )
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

/// Refuses a secret of the wrong size before any key is looked for or made.
fn check_size(plaintext: &[u8]) -> Result<(), AppError> {
    if plaintext.is_empty() || plaintext.len() > MAX_PLAINTEXT_LEN {
        return Err(vault_failed(VaultError::PlaintextSize));
    }
    Ok(())
}

fn status_of(found: &Result<Option<Arc<Loaded>>, Fault>) -> VaultStatus {
    match found {
        Ok(None) => VaultStatus::Empty,
        Ok(Some(_)) => VaultStatus::Ready,
        Err(Fault::Missing) => VaultStatus::KeyMissing,
        Err(Fault::Wrong) => VaultStatus::KeyWrong,
        Err(Fault::Store(_)) => VaultStatus::Locked,
        Err(Fault::VaultMissing) => VaultStatus::VaultMissing,
        Err(Fault::Repository(_)) => VaultStatus::DatabaseFailed,
    }
}

fn open_stored(
    loaded: &Loaded,
    account: Id<Account>,
    kind: AccountKind,
    purpose: SecretPurpose,
    stored: &StoredSecret,
) -> Result<Plaintext, AppError> {
    let context = SecretContext {
        account,
        kind,
        purpose,
        key_version: stored.key_version,
    };
    open(&loaded.key, &context, &stored.sealed).map_err(vault_failed)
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
    /// Secrets are stored without a vault row, so no vault may be made.
    Orphaned,
}

/// The shared last-known status; an observation that began earlier never replaces a later one.
#[derive(Default)]
struct LastStatus {
    /// Tickets handed out so far, one per observation, in the order they began.
    started: u64,
    /// The ticket of the observation whose status is stored.
    noted: u64,
    status: Option<VaultStatus>,
}

/// Creates the key on first seal and caches it; build one per daemon runtime, not per process.
pub struct SecretVault {
    repository: Arc<dyn SecretRepository>,
    keys: Arc<dyn DataKeyProvider>,
    clock: Arc<dyn Clock>,
    loaded: Mutex<Option<Arc<Loaded>>>,
    /// What the last check, seal, open or reset found; read without any I/O.
    last: Mutex<LastStatus>,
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
            last: Mutex::new(LastStatus::default()),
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
        self.seal_in_vault(account, kind, purpose, plaintext)
            .await
            .map(|(_, stored)| stored)
    }

    /// Like [`seal`](Self::seal), and names the vault whose key sealed the secret.
    async fn seal_in_vault(
        &self,
        account: Id<Account>,
        kind: AccountKind,
        purpose: SecretPurpose,
        plaintext: &[u8],
    ) -> Result<(VaultId, StoredSecret), AppError> {
        check_size(plaintext)?;
        let loaded = self.key_for_sealing().await?;
        let context = SecretContext {
            account,
            kind,
            purpose,
            key_version: loaded.key_version,
        };
        let sealed = seal(&loaded.key, &context, plaintext).map_err(vault_failed)?;
        let stored = StoredSecret {
            key_version: loaded.key_version,
            sealed,
        };
        Ok((loaded.vault_id, stored))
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
        open_stored(&loaded, account, kind, purpose, stored)
    }

    /// Seals `plaintext` and stores it with the row; a vault replaced meanwhile is `VaultChanged`.
    pub async fn put(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        plaintext: &[u8],
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        let (vault, stored) = self
            .seal_in_vault(next.id(), next.kind(), purpose, plaintext)
            .await?;
        self.repository
            .put_secret(next, purpose, &stored, &vault, expected)
            .await
    }

    /// The opened secret of an account; none when it has none.
    pub async fn reveal(
        &self,
        account: &Account,
        purpose: SecretPurpose,
    ) -> Result<Option<Plaintext>, AppError> {
        let before = self.repository.vault().await?.map(|record| record.vault_id);
        let Some(stored) = self.repository.get_secret(account.id(), purpose).await? else {
            return Ok(None);
        };
        let loaded = self.key_for_opening().await?;
        if before != Some(loaded.vault_id) {
            return Err(vault_changed());
        }
        open_stored(&loaded, account.id(), account.kind(), purpose, &stored).map(Some)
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

    /// Seals and stores a channel secret with the settings row at `expected`.
    pub async fn put_channel(
        &self,
        channel: RemoteChannel,
        plaintext: &[u8],
        expected: Option<Version>,
    ) -> Result<ChannelSecretWrite, AppError> {
        check_size(plaintext)?;
        let loaded = self.key_for_sealing().await?;
        let context = ChannelSecretContext {
            channel,
            key_version: loaded.key_version,
        };
        let sealed = seal_channel(&loaded.key, context, plaintext).map_err(vault_failed)?;
        let stored = StoredSecret {
            key_version: loaded.key_version,
            sealed,
        };
        self.repository
            .put_channel_secret(
                channel,
                &stored,
                &loaded.vault_id,
                expected,
                self.clock.now(),
            )
            .await
    }

    /// The opened secret of a channel; none when it has none.
    pub async fn reveal_channel(
        &self,
        channel: RemoteChannel,
    ) -> Result<Option<Plaintext>, AppError> {
        let before = self.repository.vault().await?.map(|record| record.vault_id);
        let Some(stored) = self.repository.get_channel_secret(channel).await? else {
            return Ok(None);
        };
        let loaded = self.key_for_opening().await?;
        if before != Some(loaded.vault_id) {
            return Err(vault_changed());
        }
        let context = ChannelSecretContext {
            channel,
            key_version: stored.key_version,
        };
        open_channel(&loaded.key, context, &stored.sealed)
            .map(Some)
            .map_err(vault_failed)
    }

    pub async fn has_channel(&self, channel: RemoteChannel) -> Result<bool, AppError> {
        Ok(self.repository.channel_secrets().await?.contains(&channel))
    }

    /// The channels that hold a secret.
    pub async fn channels(&self) -> Result<Vec<RemoteChannel>, AppError> {
        self.repository.channel_secrets().await
    }

    /// Removes the channel secret and moves the `notifications` settings row in one transaction.
    pub async fn delete_channel(
        &self,
        channel: RemoteChannel,
        expected: Option<Version>,
    ) -> Result<ChannelSecretWrite, AppError> {
        self.repository
            .delete_channel_secret(channel, expected, self.clock.now())
            .await
    }

    /// Whether secrets can be sealed and opened now; reads the stores, creates nothing.
    pub async fn status(&self) -> VaultStatus {
        let found = self.standing().await;
        if let Err(Fault::Repository(error)) = &found {
            tracing::warn!(code = error.code(), "the vault state could not be read");
        }
        status_of(&found)
    }

    /// What the last check, seal, open or reset found; none before the first one. Does no I/O.
    #[must_use]
    pub fn last_known(&self) -> Option<VaultStatus> {
        self.last.lock().status
    }

    /// Starts an observation; its status is noted with the ticket it gets here.
    fn ticket(&self) -> u64 {
        let mut last = self.last.lock();
        last.started += 1;
        last.started
    }

    /// Stores `status` unless an observation that began later already noted its own.
    fn note(&self, ticket: u64, status: VaultStatus) {
        let mut last = self.last.lock();
        if ticket > last.noted {
            last.noted = ticket;
            last.status = Some(status);
        }
    }

    /// The name of the place the data key is kept in.
    #[must_use]
    pub fn backend(&self) -> &'static str {
        self.keys.backend()
    }

    /// The accounts that hold a secret.
    pub async fn holders(&self) -> Result<Vec<Id<Account>>, AppError> {
        self.repository.secret_holders().await
    }

    /// Deletes every secret and moves the vault to a new key; `None` when a holder changed.
    pub async fn reset(
        &self,
        holders: &[(Account, Version)],
    ) -> Result<Option<Vec<Change>>, AppError> {
        let (record, key) = self.fresh_key().await?;
        let vault_id = record.vault_id;
        match self.repository.reset_vault(&record, holders).await {
            Ok(VaultReset::Done(changes)) => {
                self.remember(Loaded {
                    vault_id,
                    key_version: record.key_version,
                    key,
                });
                self.note(self.ticket(), VaultStatus::Ready);
                Ok(Some(changes))
            }
            Ok(VaultReset::Stale) => {
                self.discard_key(&vault_id).await;
                Ok(None)
            }
            Err(error) => {
                tracing::warn!(vault = %vault_id, code = error.code(), "the data key stays in the secret store, the reset may or may not have been written");
                Err(error)
            }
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

    /// The key of the vault row as it is now, noted as the last known state; none without a row.
    async fn standing(&self) -> Result<Option<Arc<Loaded>>, Fault> {
        let ticket = self.ticket();
        let found = self.read_standing().await;
        self.note(ticket, status_of(&found));
        found
    }

    async fn read_standing(&self) -> Result<Option<Arc<Loaded>>, Fault> {
        let Some(record) = self.repository.vault().await? else {
            self.forget();
            if self.repository.has_any_secret().await? {
                return Err(Fault::VaultMissing);
            }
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
        if let Some(loaded) = self.standing().await? {
            return Ok(loaded);
        }
        let loaded = self.create_first().await?;
        self.note(self.ticket(), VaultStatus::Ready);
        Ok(loaded)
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

    /// Stores a fresh key and reads it back, so no row is built from a key that was not kept.
    async fn fresh_key(&self) -> Result<(VaultRecord, DataKey), AppError> {
        let vault_id = VaultId::generate().map_err(vault_failed)?;
        let key = DataKey::generate().map_err(vault_failed)?;
        self.keys
            .create(&vault_id, &key)
            .await
            .map_err(Fault::from)?;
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
        Ok((record, key))
    }

    /// Stores a fresh key first and the vault row second, so a row never lacks its key.
    async fn create_first(&self) -> Result<Arc<Loaded>, AppError> {
        let (record, key) = self.fresh_key().await?;
        let vault_id = record.vault_id;
        match self.publish(record, key).await? {
            Published::Won(loaded) => Ok(loaded),
            Published::Lost(standing) => {
                self.discard_key(&vault_id).await;
                Ok(self.load_existing(&standing).await?)
            }
            Published::Orphaned => {
                self.discard_key(&vault_id).await;
                Err(vault_missing())
            }
        }
    }

    /// Writes the row; a failed insert leaves only the unused key entry.
    async fn publish(&self, record: VaultRecord, key: DataKey) -> Result<Published, AppError> {
        let vault_id = record.vault_id;
        let initiated = self
            .repository
            .init_vault(&record)
            .await
            .inspect_err(|error| {
                tracing::warn!(vault = %vault_id, code = error.code(), "the data key stays in the secret store without a vault row");
            })?;
        let VaultInit::Standing(standing) = initiated else {
            return Ok(Published::Orphaned);
        };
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
