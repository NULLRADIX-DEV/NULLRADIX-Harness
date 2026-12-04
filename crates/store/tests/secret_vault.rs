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
    LegacyToken, SecretRepository, SecretWrite, StoredSecret, VaultRecord,
};
use nullradix_app::secrets::service::{SecretVault, VaultStatus};
use nullradix_app::secrets::testing::{FailingSecretStore, ForgetfulStore};
use nullradix_app::secrets::vault::{
    DataKey, DataKeyProvider, KeyError, SecretPurpose, SecretStoreKeys, VaultId,
};
use nullradix_app::secrets::{MemorySecretStore, SecretStore, SecretValue};
use nullradix_app::{AppError, ErrorKind, SystemClock};
use nullradix_domain::{
    Account, AccountKind, AccountName, AccountSlug, ConfigDir, Id, Timestamp, Version,
};
use nullradix_store::Store;
use tokio::sync::Barrier;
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
}

impl Observed {
    fn new(inner: Arc<Store>, keys: Arc<MemorySecretStore>, fail_insert: bool) -> Arc<Self> {
        Arc::new(Self {
            inner,
            keys,
            fail_insert: AtomicBool::new(fail_insert),
            keys_when_inserted: Mutex::new(Vec::new()),
            shown: Mutex::new(Shown::TheStoresRow),
        })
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
        self.inner.get_secret(account, purpose).await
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
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        self.inner.put_secret(next, purpose, secret, expected).await
    }

    async fn delete_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        self.inner.delete_secret(next, purpose, expected).await
    }

    async fn vault(&self) -> Result<Option<VaultRecord>, AppError> {
        if let Shown::Row(row) = &*self.shown.lock().unwrap() {
            return Ok(row.clone());
        }
        self.inner.vault().await
    }

    async fn has_any_secret(&self) -> Result<bool, AppError> {
        self.inner.has_any_secret().await
    }

    async fn init_vault(&self, record: &VaultRecord) -> Result<VaultRecord, AppError> {
        self.keys_when_inserted
            .lock()
            .unwrap()
            .push(self.keys.keys());
        if self.fail_insert.swap(false, Ordering::SeqCst) {
            return Err(AppError::unavailable("database-busy", "the insert failed"));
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
    assert_eq!(vault.status().await.unwrap(), VaultStatus::Empty);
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
    assert_eq!(vault.status().await.unwrap(), VaultStatus::Ready);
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
        .put_secret(&next, RUN_TOKEN, &sealed, base.version())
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
    assert_eq!(restored.status().await.unwrap(), VaultStatus::KeyMissing);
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
    assert_eq!(restarted.status().await.unwrap(), VaultStatus::KeyWrong);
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
    assert_eq!(locked.status().await.unwrap(), VaultStatus::Locked);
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
    assert_eq!(vault.status().await.unwrap(), VaultStatus::Ready);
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
    assert_eq!(running.status().await.unwrap(), VaultStatus::Ready);

    let (replacement, record) = other_vault(keys.clone()).await;
    observed.show(Some(record.clone()));
    assert_eq!(running.status().await.unwrap(), VaultStatus::Ready);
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
    assert_eq!(running.status().await.unwrap(), VaultStatus::KeyMissing);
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
        .put_secret(&next, RUN_TOKEN, &sealed, base.version())
        .await
        .unwrap();

    observed.show(None);
    let before = keys.keys();
    assert_eq!(code(seal(&running).await), "secret-vault-missing");
    assert_eq!(keys.keys(), before, "no key was made");
    assert_eq!(running.status().await.unwrap(), VaultStatus::Empty);
    assert_eq!(code(open(&running, &sealed).await), "secret-key-missing");
}
