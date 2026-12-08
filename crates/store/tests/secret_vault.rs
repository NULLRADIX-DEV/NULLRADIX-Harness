#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    reason = "integration tests fail loudly"
)]

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use nullradix_app::accounts::AccountRepository;
use nullradix_app::secrets::repository::{
    ChannelSecretWrite, LegacyToken, SecretRepository, SecretWrite, StoredSecret, VaultInit,
    VaultRecord, VaultReset,
};
use nullradix_app::secrets::service::{SecretVault, VaultStatus};
use nullradix_app::secrets::testing::{FailingSecretStore, ForgetfulStore};
use nullradix_app::secrets::vault::{
    DataKey, DataKeyProvider, KeyError, SecretPurpose, SecretStoreKeys, VaultId,
};
use nullradix_app::secrets::{MemorySecretStore, SecretStore, SecretValue};
use nullradix_app::{AppError, ErrorKind, SystemClock};
use nullradix_domain::{
    Account, AccountKind, AccountName, AccountSlug, ConfigDir, Id, RemoteChannel, Timestamp,
    Version,
};
use nullradix_store::Store;
use tokio::sync::{Barrier, Notify};
use uuid::Uuid;

const TOKEN: &[u8] = b"sk-ant-oat01-plain-token";
const RUN_TOKEN: SecretPurpose = SecretPurpose::RunToken;

fn account_id() -> Id<Account> {
    Id::from_uuid(Uuid::from_u128(1))
}

fn vault_over(
    repository: Arc<dyn SecretRepository>,
    store: Arc<dyn SecretStore>,
) -> Arc<SecretVault> {
    vault_with_keys(repository, Arc::new(SecretStoreKeys::new(store)))
}

fn vault_with_keys(
    repository: Arc<dyn SecretRepository>,
    keys: Arc<dyn DataKeyProvider>,
) -> Arc<SecretVault> {
    Arc::new(SecretVault::new(repository, keys, Arc::new(SystemClock)))
}

async fn fresh() -> (Arc<Store>, Arc<MemorySecretStore>, Arc<SecretVault>) {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let vault = vault_over(store.clone(), keys.clone());
    (store, keys, vault)
}

async fn current_vault(store: &Store) -> VaultId {
    store.vault().await.unwrap().unwrap().vault_id
}

async fn seal(vault: &SecretVault) -> Result<StoredSecret, AppError> {
    vault
        .seal(account_id(), AccountKind::Claude, RUN_TOKEN, TOKEN)
        .await
}

async fn open(vault: &SecretVault, stored: &StoredSecret) -> Result<Vec<u8>, AppError> {
    vault
        .open(account_id(), AccountKind::Claude, RUN_TOKEN, stored)
        .await
        .map(|plaintext| plaintext.expose().to_vec())
}

fn code(result: Result<impl std::fmt::Debug, AppError>) -> &'static str {
    result.unwrap_err().code()
}

enum Shown {
    TheStoresRow,
    Row(Option<VaultRecord>),
}

/// Delegates to the store; the insert of the vault row can be made to fail and is observed.
struct Observed {
    inner: Arc<Store>,
    keys: Arc<MemorySecretStore>,
    fail_insert: AtomicBool,
    keys_when_inserted: Mutex<Vec<Vec<String>>>,
    /// What `vault()` shows instead of the store's row, as a reset would leave it.
    shown: Mutex<Shown>,
    /// Holds the next `put_secret` until it is released, after the secret was sealed.
    put_gate: Mutex<Option<Gate>>,
    /// Holds the next `get_secret` after it read the secret, until it is released.
    get_gate: Mutex<Option<Gate>>,
    /// Holds the next `vault()` after it read the row, until it is released.
    vault_gate: Mutex<Option<Gate>>,
    /// The database does not answer when the vault row is read.
    unreadable: AtomicBool,
    /// The next `init_vault` finds secrets stored without a vault.
    orphans: AtomicBool,
}

/// Lets a test act while a write waits: `reached` fires when it waits, `release` lets it go on.
#[derive(Clone)]
struct Gate {
    reached: Arc<Notify>,
    release: Arc<Notify>,
}

impl Gate {
    fn new() -> Self {
        Self {
            reached: Arc::new(Notify::new()),
            release: Arc::new(Notify::new()),
        }
    }
}

impl Observed {
    fn new(inner: Arc<Store>, keys: Arc<MemorySecretStore>, fail_insert: bool) -> Arc<Self> {
        Arc::new(Self {
            inner,
            keys,
            fail_insert: AtomicBool::new(fail_insert),
            keys_when_inserted: Mutex::new(Vec::new()),
            shown: Mutex::new(Shown::TheStoresRow),
            put_gate: Mutex::new(None),
            get_gate: Mutex::new(None),
            vault_gate: Mutex::new(None),
            unreadable: AtomicBool::new(false),
            orphans: AtomicBool::new(false),
        })
    }

    fn refuse_first_vault(&self) {
        self.orphans.store(true, Ordering::SeqCst);
    }

    fn hold_next_put(&self) -> Gate {
        let gate = Gate::new();
        *self.put_gate.lock().unwrap() = Some(gate.clone());
        gate
    }

    fn hold_next_get(&self) -> Gate {
        let gate = Gate::new();
        *self.get_gate.lock().unwrap() = Some(gate.clone());
        gate
    }

    fn hold_next_vault_read(&self) -> Gate {
        let gate = Gate::new();
        *self.vault_gate.lock().unwrap() = Some(gate.clone());
        gate
    }

    fn break_the_database(&self, broken: bool) {
        self.unreadable.store(broken, Ordering::SeqCst);
    }

    fn show(&self, record: Option<VaultRecord>) {
        *self.shown.lock().unwrap() = Shown::Row(record);
    }
}

#[async_trait]
impl SecretRepository for Observed {
    async fn get_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
    ) -> Result<Option<StoredSecret>, AppError> {
        let found = self.inner.get_secret(account, purpose).await;
        let gate = self.get_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
        found
    }

    async fn has_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
    ) -> Result<bool, AppError> {
        self.inner.has_secret(account, purpose).await
    }

    async fn put_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        secret: &StoredSecret,
        vault: &VaultId,
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        let gate = self.put_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
        self.inner
            .put_secret(next, purpose, secret, vault, expected)
            .await
    }

    async fn delete_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        self.inner.delete_secret(next, purpose, expected).await
    }

    async fn get_channel_secret(
        &self,
        channel: RemoteChannel,
    ) -> Result<Option<StoredSecret>, AppError> {
        let found = self.inner.get_channel_secret(channel).await;
        let gate = self.get_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
        found
    }

    async fn channel_secrets(&self) -> Result<Vec<RemoteChannel>, AppError> {
        self.inner.channel_secrets().await
    }

    async fn put_channel_secret(
        &self,
        channel: RemoteChannel,
        secret: &StoredSecret,
        vault: &VaultId,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<ChannelSecretWrite, AppError> {
        self.inner
            .put_channel_secret(channel, secret, vault, expected, at)
            .await
    }

    async fn delete_channel_secret(
        &self,
        channel: RemoteChannel,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<ChannelSecretWrite, AppError> {
        self.inner
            .delete_channel_secret(channel, expected, at)
            .await
    }

    async fn vault(&self) -> Result<Option<VaultRecord>, AppError> {
        if self.unreadable.load(Ordering::SeqCst) {
            return Err(AppError::unavailable("database-busy", "the read failed"));
        }
        let shown = match &*self.shown.lock().unwrap() {
            Shown::Row(row) => Some(row.clone()),
            Shown::TheStoresRow => None,
        };
        let row = match shown {
            Some(row) => row,
            None => self.inner.vault().await?,
        };
        let gate = self.vault_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
        Ok(row)
    }

    async fn has_any_secret(&self) -> Result<bool, AppError> {
        self.inner.has_any_secret().await
    }

    async fn secret_holders(&self) -> Result<Vec<Id<Account>>, AppError> {
        self.inner.secret_holders().await
    }

    async fn reset_vault(
        &self,
        record: &VaultRecord,
        holders: &[(Account, Version)],
    ) -> Result<VaultReset, AppError> {
        self.inner.reset_vault(record, holders).await
    }

    async fn init_vault(&self, record: &VaultRecord) -> Result<VaultInit, AppError> {
        self.keys_when_inserted
            .lock()
            .unwrap()
            .push(self.keys.keys());
        if self.fail_insert.swap(false, Ordering::SeqCst) {
            return Err(AppError::unavailable("database-busy", "the insert failed"));
        }
        if self.orphans.swap(false, Ordering::SeqCst) {
            return Ok(VaultInit::SecretsWithoutVault);
        }
        self.inner.init_vault(record).await
    }

    async fn list_legacy(&self) -> Result<Vec<LegacyToken>, AppError> {
        self.inner.list_legacy().await
    }
}

/// Secret store that keeps something other than what it is given.
struct Garbling(MemorySecretStore);

#[async_trait]
impl SecretStore for Garbling {
    async fn get(&self, key: &str) -> Result<Option<SecretValue>, AppError> {
        self.0.get(key).await
    }

    async fn put(&self, key: &str, _value: &SecretValue) -> Result<(), AppError> {
        self.0.put(key, &SecretValue::new("not base64 ~")).await
    }

    async fn delete(&self, key: &str) -> Result<(), AppError> {
        self.0.delete(key).await
    }
}

/// Secret store that keeps what it is given until told to forget everything from then on.
#[derive(Default)]
struct Forgetting {
    inner: MemorySecretStore,
    forgetting: AtomicBool,
}

impl Forgetting {
    fn forget_from_now_on(&self) {
        self.forgetting.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl SecretStore for Forgetting {
    async fn get(&self, key: &str) -> Result<Option<SecretValue>, AppError> {
        self.inner.get(key).await
    }

    async fn put(&self, key: &str, value: &SecretValue) -> Result<(), AppError> {
        if self.forgetting.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.inner.put(key, value).await
    }

    async fn delete(&self, key: &str) -> Result<(), AppError> {
        self.inner.delete(key).await
    }
}

/// Key provider that holds every creator until all have stored their key, so they race for the row.
struct Gated {
    inner: SecretStoreKeys,
    gate: Barrier,
}

#[async_trait]
impl DataKeyProvider for Gated {
    async fn load(&self, vault_id: &VaultId) -> Result<DataKey, KeyError> {
        self.inner.load(vault_id).await
    }

    async fn create(&self, vault_id: &VaultId, key: &DataKey) -> Result<(), KeyError> {
        self.inner.create(vault_id, key).await?;
        self.gate.wait().await;
        Ok(())
    }

    async fn delete(&self, vault_id: &VaultId) -> Result<(), KeyError> {
        self.inner.delete(vault_id).await
    }
}

#[tokio::test]
async fn the_first_seal_creates_the_key_and_then_the_vault_row() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), keys.clone(), false);
    let vault = vault_over(observed.clone(), keys.clone());
    assert_eq!(vault.status().await, VaultStatus::Empty);
    assert_eq!(keys.keys(), Vec::<String>::new());
    let stored = seal(&vault).await.unwrap();
    let row = store.vault().await.unwrap().unwrap();
    assert_eq!(keys.keys(), vec![format!("data-key/{}", row.vault_id)]);
    assert_eq!(
        *observed.keys_when_inserted.lock().unwrap(),
        vec![vec![format!("data-key/{}", row.vault_id)]],
        "the key was stored before the row"
    );
    assert_eq!(open(&vault, &stored).await.unwrap(), TOKEN);
    assert_eq!(vault.status().await, VaultStatus::Ready);
}

#[tokio::test]
async fn a_second_instance_loads_the_key_and_opens_what_the_first_sealed() {
    let (store, keys, first) = fresh().await;
    let stored = seal(&first).await.unwrap();
    let second = vault_over(store.clone(), keys.clone());
    assert_eq!(open(&second, &stored).await.unwrap(), TOKEN);
    let again = seal(&second).await.unwrap();
    assert_eq!(open(&first, &again).await.unwrap(), TOKEN);
    assert_eq!(keys.keys().len(), 1);
}

#[tokio::test]
async fn a_sealed_secret_survives_the_database_and_a_new_instance() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let vault = vault_over(store.clone(), keys.clone());
    let base = Account::new(
        account_id(),
        AccountSlug::parse("max").unwrap(),
        AccountName::parse("Max").unwrap(),
        ConfigDir::parse("/accounts/max").unwrap(),
        1,
        Timestamp::from_millis(5),
    );
    store.insert(&base).await.unwrap();
    let sealed = seal(&vault).await.unwrap();
    let next = base.secret_changed(Timestamp::from_millis(6));
    let write = store
        .put_secret(
            &next,
            RUN_TOKEN,
            &sealed,
            &current_vault(&store).await,
            base.version(),
        )
        .await
        .unwrap();
    assert!(matches!(write, SecretWrite::Applied(_)));
    let read = store.get_secret(account_id(), RUN_TOKEN).await.unwrap();
    let restarted = vault_over(store.clone(), keys);
    assert_eq!(open(&restarted, &read.unwrap()).await.unwrap(), TOKEN);
}

#[tokio::test]
async fn a_row_without_its_key_is_key_missing_and_no_key_is_made() {
    let (store, _, first) = fresh().await;
    seal(&first).await.unwrap();
    let empty_keys = Arc::new(MemorySecretStore::new());
    let restored = vault_over(store.clone(), empty_keys.clone());
    assert_eq!(code(seal(&restored).await), "secret-key-missing");
    assert_eq!(restored.status().await, VaultStatus::KeyMissing);
    assert_eq!(empty_keys.keys(), Vec::<String>::new());
    let row = store.vault().await.unwrap();
    assert!(row.is_some());
    let error = seal(&restored).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unavailable);
    assert!(error.message().contains("reset the secrets"));
}

#[tokio::test]
async fn opening_without_a_vault_never_creates_a_key() {
    let (store, keys, vault) = fresh().await;
    let stored = seal(&fresh().await.2).await.unwrap();
    assert_eq!(code(open(&vault, &stored).await), "secret-key-missing");
    assert_eq!(keys.keys(), Vec::<String>::new());
    assert!(store.vault().await.unwrap().is_none());
}

#[tokio::test]
async fn another_key_under_the_entry_is_key_wrong() {
    let (store, keys, first) = fresh().await;
    seal(&first).await.unwrap();
    let row = store.vault().await.unwrap().unwrap();
    let entry = format!("data-key/{}", row.vault_id);
    let other = Arc::new(MemorySecretStore::new());
    SecretStoreKeys::new(other.clone())
        .create(&row.vault_id, &DataKey::generate().unwrap())
        .await
        .unwrap();
    keys.put(&entry, &other.get(&entry).await.unwrap().unwrap())
        .await
        .unwrap();
    let restarted = vault_over(store, keys);
    assert_eq!(code(seal(&restarted).await), "secret-key-wrong");
    assert_eq!(restarted.status().await, VaultStatus::KeyWrong);
}

#[tokio::test]
async fn a_damaged_key_entry_is_key_wrong() {
    let (store, keys, first) = fresh().await;
    seal(&first).await.unwrap();
    let row = store.vault().await.unwrap().unwrap();
    keys.put(
        &format!("data-key/{}", row.vault_id),
        &SecretValue::new("not base64 ~"),
    )
    .await
    .unwrap();
    let restarted = vault_over(store, keys);
    assert_eq!(code(seal(&restarted).await), "secret-key-wrong");
}

#[tokio::test]
async fn an_unreachable_secret_store_is_secret_store_failed_on_first_use_and_on_load() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let down = vault_over(store.clone(), Arc::new(FailingSecretStore));
    assert_eq!(code(seal(&down).await), "secret-store-failed");
    assert!(store.vault().await.unwrap().is_none());

    let keys = Arc::new(MemorySecretStore::new());
    let working = vault_over(store.clone(), keys);
    seal(&working).await.unwrap();
    let locked = vault_over(store, Arc::new(FailingSecretStore));
    assert_eq!(code(seal(&locked).await), "secret-store-failed");
    assert_eq!(locked.status().await, VaultStatus::Locked);
}

#[tokio::test]
async fn a_store_that_keeps_nothing_produces_no_vault_row() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let vault = vault_over(store.clone(), Arc::new(ForgetfulStore));
    assert_eq!(code(seal(&vault).await), "secret-store-failed");
    assert!(store.vault().await.unwrap().is_none());
}

#[tokio::test]
async fn the_key_is_cached_after_the_first_load() {
    let (_, keys, vault) = fresh().await;
    let stored = seal(&vault).await.unwrap();
    for entry in keys.keys() {
        keys.delete(&entry).await.unwrap();
    }
    assert_eq!(open(&vault, &stored).await.unwrap(), TOKEN);
    assert!(seal(&vault).await.is_ok());
    assert_eq!(vault.status().await, VaultStatus::Ready);
}

#[tokio::test]
async fn a_loaded_key_is_cached_too() {
    let (store, keys, first) = fresh().await;
    let stored = seal(&first).await.unwrap();
    let second = vault_over(store, keys.clone());
    assert_eq!(open(&second, &stored).await.unwrap(), TOKEN);
    for entry in keys.keys() {
        keys.delete(&entry).await.unwrap();
    }
    assert_eq!(open(&second, &stored).await.unwrap(), TOKEN);
}

#[tokio::test]
async fn a_failed_insert_leaves_an_unused_key_and_the_next_start_works() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let crashing = Observed::new(store.clone(), keys.clone(), true);
    let first = vault_over(crashing.clone(), keys.clone());
    assert_eq!(code(seal(&first).await), "database-busy");
    assert!(store.vault().await.unwrap().is_none());
    assert_eq!(keys.keys().len(), 1, "the orphan key stays");

    let restarted = vault_over(crashing, keys.clone());
    let stored = seal(&restarted).await.unwrap();
    assert_eq!(open(&restarted, &stored).await.unwrap(), TOKEN);
    let row = store.vault().await.unwrap().unwrap();
    assert_eq!(keys.keys().len(), 2);
    assert!(keys.keys().contains(&format!("data-key/{}", row.vault_id)));
}

async fn race(shared_instance: bool) {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let memory = Arc::new(MemorySecretStore::new());
    let keys = Arc::new(Gated {
        inner: SecretStoreKeys::new(memory.clone()),
        gate: Barrier::new(2),
    });
    let first = vault_with_keys(store.clone(), keys.clone());
    let second = if shared_instance {
        first.clone()
    } else {
        vault_with_keys(store.clone(), keys)
    };
    let (one, two) = tokio::join!(seal(&first), seal(&second));
    let (one, two) = (one.unwrap(), two.unwrap());
    let row = store.vault().await.unwrap().unwrap();
    assert_eq!(
        memory.keys(),
        vec![format!("data-key/{}", row.vault_id)],
        "the loser's key is gone"
    );
    assert_eq!(open(&first, &two).await.unwrap(), TOKEN);
    assert_eq!(open(&second, &one).await.unwrap(), TOKEN);
    let later = vault_over(store, memory);
    assert_eq!(open(&later, &one).await.unwrap(), TOKEN);
    assert_eq!(open(&later, &two).await.unwrap(), TOKEN);
}

#[tokio::test]
async fn two_first_uses_of_two_instances_end_with_one_vault_and_a_working_key() {
    race(false).await;
}

#[tokio::test]
async fn two_first_uses_of_one_instance_end_with_one_vault_and_a_working_key() {
    race(true).await;
}

#[tokio::test]
async fn a_secret_opens_only_for_the_account_kind_and_purpose_it_was_sealed_for() {
    let (_, _, vault) = fresh().await;
    let stored = seal(&vault).await.unwrap();
    for (account, kind, purpose) in [
        (
            Id::from_uuid(Uuid::from_u128(2)),
            AccountKind::Claude,
            RUN_TOKEN,
        ),
        (account_id(), AccountKind::Openrouter, RUN_TOKEN),
        (account_id(), AccountKind::Claude, SecretPurpose::ApiKey),
    ] {
        let error = vault
            .open(account, kind, purpose, &stored)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "secret-unauthentic");
    }
}

#[tokio::test]
async fn secrets_outside_one_to_the_cap_bytes_are_refused() {
    let (_, _, vault) = fresh().await;
    for plaintext in [Vec::new(), vec![b'a'; 8193]] {
        let error = vault
            .seal(account_id(), AccountKind::Claude, RUN_TOKEN, &plaintext)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "secret-size");
        assert_eq!(error.kind(), ErrorKind::Invalid);
    }
}

#[tokio::test]
async fn a_key_read_back_damaged_on_first_use_is_a_store_failure_and_makes_no_vault() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let vault = vault_over(store.clone(), Arc::new(Garbling(MemorySecretStore::new())));
    assert_eq!(code(seal(&vault).await), "secret-store-failed");
    assert!(store.vault().await.unwrap().is_none());
}

/// A second database with its own vault, as a reset would put in place of the first.
async fn other_vault(keys: Arc<MemorySecretStore>) -> (Arc<SecretVault>, VaultRecord) {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let vault = vault_over(store.clone(), keys);
    seal(&vault).await.unwrap();
    let record = store.vault().await.unwrap().unwrap();
    (vault, record)
}

#[tokio::test]
async fn a_replaced_vault_is_used_by_a_running_instance() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), keys.clone(), false);
    let running = vault_over(observed.clone(), keys.clone());
    let old = seal(&running).await.unwrap();
    assert_eq!(running.status().await, VaultStatus::Ready);

    let (replacement, record) = other_vault(keys.clone()).await;
    observed.show(Some(record.clone()));
    assert_eq!(running.status().await, VaultStatus::Ready);
    let fresh = seal(&running).await.unwrap();
    assert_eq!(open(&replacement, &fresh).await.unwrap(), TOKEN);
    assert_eq!(open(&running, &fresh).await.unwrap(), TOKEN);
    assert_eq!(code(open(&running, &old).await), "secret-unauthentic");
}

#[tokio::test]
async fn a_replaced_vault_without_its_key_fails_closed() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), keys.clone(), false);
    let running = vault_over(observed.clone(), keys.clone());
    let old = seal(&running).await.unwrap();

    let elsewhere = Arc::new(MemorySecretStore::new());
    let (_, record) = other_vault(elsewhere).await;
    observed.show(Some(record));
    assert_eq!(running.status().await, VaultStatus::KeyMissing);
    assert_eq!(code(seal(&running).await), "secret-key-missing");
    assert_eq!(code(open(&running, &old).await), "secret-key-missing");
}

#[tokio::test]
async fn secrets_without_a_vault_row_refuse_a_new_vault() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), keys.clone(), false);
    let running = vault_over(observed.clone(), keys.clone());
    let base = Account::new(
        account_id(),
        AccountSlug::parse("max").unwrap(),
        AccountName::parse("Max").unwrap(),
        ConfigDir::parse("/accounts/max").unwrap(),
        1,
        Timestamp::from_millis(5),
    );
    store.insert(&base).await.unwrap();
    let sealed = seal(&running).await.unwrap();
    let next = base.secret_changed(Timestamp::from_millis(6));
    store
        .put_secret(
            &next,
            RUN_TOKEN,
            &sealed,
            &current_vault(&store).await,
            base.version(),
        )
        .await
        .unwrap();

    observed.show(None);
    let before = keys.keys();
    assert_eq!(code(seal(&running).await), "secret-vault-missing");
    assert_eq!(keys.keys(), before, "no key was made");
    assert_eq!(running.status().await, VaultStatus::VaultMissing);
    assert_eq!(code(open(&running, &sealed).await), "secret-vault-missing");
    assert_eq!(VaultStatus::VaultMissing.key_present(), Some(false));
}

#[tokio::test]
async fn secrets_found_while_the_first_vault_is_made_refuse_it_and_drop_its_key() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), keys.clone(), false);
    observed.refuse_first_vault();
    let vault = vault_over(observed, keys.clone());
    assert_eq!(code(seal(&vault).await), "secret-vault-missing");
    assert_eq!(
        keys.keys(),
        Vec::<String>::new(),
        "the key made for it is gone"
    );
    assert!(store.vault().await.unwrap().is_none());
}

fn max() -> Account {
    Account::new(
        account_id(),
        AccountSlug::parse("max").unwrap(),
        AccountName::parse("Max").unwrap(),
        ConfigDir::parse("/accounts/max").unwrap(),
        1,
        Timestamp::from_millis(5),
    )
}

/// A vault that holds one token of `max`, stored through the service as the account service does.
async fn holding_one() -> (
    Arc<Store>,
    Arc<MemorySecretStore>,
    Arc<SecretVault>,
    Account,
) {
    let (store, keys, vault) = fresh().await;
    let base = max();
    store.insert(&base).await.unwrap();
    let next = base.secret_changed(Timestamp::from_millis(6));
    let write = vault
        .put(&next, RUN_TOKEN, TOKEN, base.version())
        .await
        .unwrap();
    assert!(matches!(write, SecretWrite::Applied(_)));
    (store, keys, vault, next)
}

#[tokio::test]
async fn a_secret_sealed_before_a_reset_is_not_stored_into_the_new_vault() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), keys.clone(), false);
    let vault = vault_over(observed.clone(), keys.clone());
    let base = max();
    store.insert(&base).await.unwrap();
    seal(&vault).await.unwrap();
    let old = current_vault(&store).await;

    let gate = observed.hold_next_put();
    let next = base.secret_changed(Timestamp::from_millis(6));
    let pending = tokio::spawn({
        let vault = vault.clone();
        let next = next.clone();
        async move { vault.put(&next, RUN_TOKEN, TOKEN, Version::INITIAL).await }
    });
    gate.reached.notified().await;
    assert!(vault.reset(&[]).await.unwrap().is_some());
    gate.release.notify_one();

    assert_eq!(pending.await.unwrap().unwrap(), SecretWrite::VaultChanged);
    assert_ne!(current_vault(&store).await, old);
    assert!(!store.has_any_secret().await.unwrap());
    let stored = store.get(next.id()).await.unwrap().unwrap();
    assert_eq!(
        stored.version(),
        Version::INITIAL,
        "the refused write moved nothing"
    );
    let again = vault
        .put(&next, RUN_TOKEN, TOKEN, Version::INITIAL)
        .await
        .unwrap();
    assert!(matches!(again, SecretWrite::Applied(_)));
}

#[tokio::test]
async fn a_reset_deletes_every_secret_and_starts_a_vault_with_a_new_key() {
    let (store, keys, vault, holder) = holding_one().await;
    let old = current_vault(&store).await;
    let old_secret = store
        .get_secret(holder.id(), RUN_TOKEN)
        .await
        .unwrap()
        .unwrap();
    let before = store.get(holder.id()).await.unwrap().unwrap();
    assert!(before.has_run_token());

    let next = before.secret_changed(Timestamp::from_millis(9));
    let changes = vault
        .reset(&[(next, before.version())])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(changes.len(), 1);
    assert!(!store.has_any_secret().await.unwrap());
    let row = store.vault().await.unwrap().unwrap();
    assert_ne!(row.vault_id, old);
    assert_eq!(row.key_version.get(), 1);
    assert!(keys.keys().contains(&format!("data-key/{}", row.vault_id)));
    let after = store.get(holder.id()).await.unwrap().unwrap();
    assert_eq!(after.version(), before.version().next());
    assert!(!after.has_run_token());

    assert_eq!(vault.status().await, VaultStatus::Ready);
    assert_eq!(code(open(&vault, &old_secret).await), "secret-unauthentic");
    let next = after.secret_changed(Timestamp::from_millis(10));
    let again = vault
        .put(&next, RUN_TOKEN, TOKEN, after.version())
        .await
        .unwrap();
    assert!(matches!(again, SecretWrite::Applied(_)));
    let restarted = vault_over(store.clone(), keys);
    let stored = store
        .get_secret(holder.id(), RUN_TOKEN)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(open(&restarted, &stored).await.unwrap(), TOKEN);
}

#[tokio::test]
async fn a_reset_with_a_stale_holder_or_a_missing_one_changes_nothing() {
    let (store, keys, vault, holder) = holding_one().await;
    let old = current_vault(&store).await;
    let entries = keys.keys();
    let current = store.get(holder.id()).await.unwrap().unwrap();
    let next = current.secret_changed(Timestamp::from_millis(9));

    let stale = vault.reset(&[(next, Version::INITIAL)]).await.unwrap();
    assert!(stale.is_none());
    let left_out = vault.reset(&[]).await.unwrap();
    assert!(left_out.is_none(), "a holder not named stays whole");
    assert!(store.has_any_secret().await.unwrap());
    assert_eq!(current_vault(&store).await, old);
    assert_eq!(keys.keys(), entries, "the keys made for them are gone");
    let still = store.get(holder.id()).await.unwrap().unwrap();
    assert_eq!(still.version(), current.version());
}

#[tokio::test]
async fn a_reset_that_cannot_store_its_key_changes_nothing() {
    let (store, _, _, holder) = holding_one().await;
    let old = current_vault(&store).await;
    let current = store.get(holder.id()).await.unwrap().unwrap();
    let down = vault_over(store.clone(), Arc::new(FailingSecretStore));
    let next = current.secret_changed(Timestamp::from_millis(9));
    let error = down.reset(&[(next, current.version())]).await.unwrap_err();
    assert_eq!(error.code(), "secret-store-failed");
    assert!(store.has_any_secret().await.unwrap());
    assert_eq!(current_vault(&store).await, old);
}

#[tokio::test]
async fn a_reset_repairs_a_database_whose_key_is_not_on_this_machine() {
    let (store, _, _, holder) = holding_one().await;
    let empty_keys = Arc::new(MemorySecretStore::new());
    let elsewhere = vault_over(store.clone(), empty_keys.clone());
    assert_eq!(elsewhere.status().await, VaultStatus::KeyMissing);
    let current = store.get(holder.id()).await.unwrap().unwrap();
    let next = current.secret_changed(Timestamp::from_millis(9));
    elsewhere
        .reset(&[(next, current.version())])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(elsewhere.status().await, VaultStatus::Ready);
    assert_eq!(empty_keys.keys().len(), 1);
    assert!(seal(&elsewhere).await.is_ok());
}

#[test]
fn only_a_store_or_database_that_does_not_answer_leaves_the_key_unknown() {
    for (status, present) in [
        (VaultStatus::Empty, Some(true)),
        (VaultStatus::Ready, Some(true)),
        (VaultStatus::KeyWrong, Some(false)),
        (VaultStatus::KeyMissing, Some(false)),
        (VaultStatus::VaultMissing, Some(false)),
        (VaultStatus::Locked, None),
        (VaultStatus::DatabaseFailed, None),
    ] {
        assert_eq!(status.key_present(), present, "{status:?}");
    }
}

#[tokio::test]
async fn a_reset_over_a_store_that_keeps_nothing_changes_nothing() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(Forgetting::default());
    let vault = vault_over(store.clone(), keys.clone());
    let base = max();
    store.insert(&base).await.unwrap();
    let next = base.secret_changed(Timestamp::from_millis(6));
    vault
        .put(&next, RUN_TOKEN, TOKEN, base.version())
        .await
        .unwrap();
    let old = current_vault(&store).await;
    let before = store.get(base.id()).await.unwrap().unwrap();
    let stored = store
        .get_secret(base.id(), RUN_TOKEN)
        .await
        .unwrap()
        .unwrap();

    keys.forget_from_now_on();
    let moving = before.secret_changed(Timestamp::from_millis(9));
    let outcome = vault.reset(&[(moving, before.version())]).await;
    assert_eq!(code(outcome), "secret-store-failed");

    assert_eq!(current_vault(&store).await, old, "the old vault row stays");
    assert!(store.has_any_secret().await.unwrap(), "no token was lost");
    let after = store.get(base.id()).await.unwrap().unwrap();
    assert_eq!(after.version(), before.version());
    assert_eq!(vault.status().await, VaultStatus::Ready);
    assert_eq!(open(&vault, &stored).await.unwrap(), TOKEN);
}

#[tokio::test]
async fn a_secret_read_before_a_reset_is_a_conflict_not_an_unauthentic_secret() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), keys.clone(), false);
    let vault = vault_over(observed.clone(), keys);
    let base = max();
    store.insert(&base).await.unwrap();
    let held = base.secret_changed(Timestamp::from_millis(6));
    vault
        .put(&held, RUN_TOKEN, TOKEN, base.version())
        .await
        .unwrap();
    let before = store.get(base.id()).await.unwrap().unwrap();

    let gate = observed.hold_next_get();
    let reading = tokio::spawn({
        let vault = vault.clone();
        let account = before.clone();
        async move { vault.reveal(&account, RUN_TOKEN).await }
    });
    gate.reached.notified().await;
    let moving = before.secret_changed(Timestamp::from_millis(9));
    assert!(
        vault
            .reset(&[(moving, before.version())])
            .await
            .unwrap()
            .is_some()
    );
    gate.release.notify_one();

    assert_eq!(code(reading.await.unwrap()), "secret-vault-changed");
    let again = store.get(base.id()).await.unwrap().unwrap();
    assert!(vault.reveal(&again, RUN_TOKEN).await.unwrap().is_none());
}

#[tokio::test]
async fn a_channel_secret_read_before_a_reset_is_a_conflict_not_an_unauthentic_secret() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), keys.clone(), false);
    let vault = vault_over(observed.clone(), keys);
    vault
        .put_channel(RemoteChannel::Telegram, TOKEN, None)
        .await
        .unwrap();

    let gate = observed.hold_next_get();
    let reading = tokio::spawn({
        let vault = vault.clone();
        async move { vault.reveal_channel(RemoteChannel::Telegram).await }
    });
    gate.reached.notified().await;
    assert!(vault.reset(&[]).await.unwrap().is_some());
    gate.release.notify_one();

    assert_eq!(code(reading.await.unwrap()), "secret-vault-changed");
    assert!(
        vault
            .reveal_channel(RemoteChannel::Telegram)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn the_last_known_status_follows_every_use_of_the_vault_and_needs_no_io() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), keys.clone(), false);
    let vault = vault_over(observed.clone(), keys);
    assert_eq!(vault.last_known(), None, "nothing was looked at yet");
    assert_eq!(vault.status().await, VaultStatus::Empty);
    assert_eq!(vault.last_known(), Some(VaultStatus::Empty));

    let stored = seal(&vault).await.unwrap();
    assert_eq!(vault.last_known(), Some(VaultStatus::Ready));

    let elsewhere = vault_over(store.clone(), Arc::new(MemorySecretStore::new()));
    assert_eq!(elsewhere.last_known(), None);
    assert_eq!(code(open(&elsewhere, &stored).await), "secret-key-missing");
    assert_eq!(elsewhere.last_known(), Some(VaultStatus::KeyMissing));
    assert!(elsewhere.reset(&[]).await.unwrap().is_some());
    assert_eq!(elsewhere.last_known(), Some(VaultStatus::Ready));

    observed.break_the_database(true);
    assert_eq!(vault.status().await, VaultStatus::DatabaseFailed);
    assert_eq!(vault.last_known(), Some(VaultStatus::DatabaseFailed));
    observed.break_the_database(false);
    assert_eq!(
        vault.status().await,
        VaultStatus::KeyMissing,
        "the reset made another vault whose key is not in this key store"
    );
}

#[tokio::test]
async fn a_status_read_that_began_before_a_reset_does_not_undo_its_ready_note() {
    let (store, _, first) = fresh().await;
    seal(&first).await.unwrap();
    let empty_keys = Arc::new(MemorySecretStore::new());
    let observed = Observed::new(store.clone(), empty_keys.clone(), false);
    let restored = vault_over(observed.clone(), empty_keys);

    let gate = observed.hold_next_vault_read();
    let reading = tokio::spawn({
        let restored = restored.clone();
        async move { restored.status().await }
    });
    gate.reached.notified().await;
    assert!(restored.reset(&[]).await.unwrap().is_some());
    assert_eq!(restored.last_known(), Some(VaultStatus::Ready));
    gate.release.notify_one();

    assert_eq!(
        reading.await.unwrap(),
        VaultStatus::KeyMissing,
        "the read itself saw the old row and no old key"
    );
    assert_eq!(
        restored.last_known(),
        Some(VaultStatus::Ready),
        "an observation that began earlier never replaces a later note"
    );
}
