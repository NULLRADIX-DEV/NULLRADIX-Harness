#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    reason = "integration tests fail loudly"
)]

use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use nullradix_app::accounts::{AccountFolders, AccountRepository, AccountService};
use nullradix_app::secrets::migration::SecretMigration;
use nullradix_app::secrets::repository::SecretRepository;
use nullradix_app::secrets::service::SecretVault;
use nullradix_app::secrets::testing::FailingSecretStore;
use nullradix_app::secrets::vault::{SecretPurpose, SecretStoreKeys};
use nullradix_app::secrets::{MemorySecretStore, SecretStore, SecretValue};
use nullradix_app::{AppError, ChangeFeed, ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{Account, AccountKind, AccountSlug, ConfigDir, Id, Timestamp};
use nullradix_store::Store;
use tracing_subscriber::fmt::MakeWriter;

const OLD: &str = "sk-ant-oat01-from-the-keychain";
const NEWER: &str = "sk-ant-oat01-set-meanwhile";
const RUN_TOKEN: SecretPurpose = SecretPurpose::RunToken;

struct NoFolders;

#[async_trait]
impl AccountFolders for NoFolders {
    fn root(&self) -> String {
        String::from("/accounts")
    }

    async fn create(&self, slug: &AccountSlug) -> Result<ConfigDir, AppError> {
        Ok(ConfigDir::from_stored(format!("/accounts/{slug}")))
    }

    async fn check(&self, _dir: &ConfigDir) -> Result<(), AppError> {
        Ok(())
    }

    fn key(&self, dir: &ConfigDir) -> String {
        dir.as_str().to_owned()
    }

    fn slug_key(&self, slug: &AccountSlug) -> String {
        format!("/accounts/{slug}")
    }

    fn owns(&self, _dir: &ConfigDir) -> bool {
        true
    }

    async fn remove(&self, _dir: &ConfigDir) -> Result<(), AppError> {
        Ok(())
    }
}

type Hook = Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

/// Memory store that can fail its deletes and run one action at its first read or delete.
#[derive(Default)]
struct Rigged {
    inner: MemorySecretStore,
    fail_deletes: AtomicBool,
    on_get: Mutex<Option<Hook>>,
    on_delete: Mutex<Option<Hook>>,
}

#[async_trait]
impl SecretStore for Rigged {
    async fn get(&self, key: &str) -> Result<Option<SecretValue>, AppError> {
        let hook = self.on_get.lock().unwrap().take();
        if let Some(hook) = hook {
            hook().await;
        }
        self.inner.get(key).await
    }

    async fn put(&self, key: &str, value: &SecretValue) -> Result<(), AppError> {
        self.inner.put(key, value).await
    }

    async fn delete(&self, key: &str) -> Result<(), AppError> {
        let hook = self.on_delete.lock().unwrap().take();
        if let Some(hook) = hook {
            hook().await;
        }
        if self.fail_deletes.load(Ordering::SeqCst) {
            return FailingSecretStore.delete(key).await;
        }
        self.inner.delete(key).await
    }
}

struct Fixture {
    store: Arc<Store>,
    legacy: Arc<Rigged>,
    keys: Arc<MemorySecretStore>,
    accounts: Arc<AccountService>,
    migration: SecretMigration,
}

fn vault(store: &Arc<Store>, keys: Arc<dyn SecretStore>) -> Arc<SecretVault> {
    let rows: Arc<dyn SecretRepository> = store.clone();
    Arc::new(SecretVault::new(
        rows,
        Arc::new(SecretStoreKeys::new(keys)),
        Arc::new(SystemClock),
    ))
}

fn migration_over(
    store: &Arc<Store>,
    legacy: Arc<dyn SecretStore>,
    vault: Arc<SecretVault>,
) -> SecretMigration {
    SecretMigration::new(
        store.clone(),
        store.clone(),
        vault,
        legacy,
        Arc::new(SystemClock),
        ChangeSignal::new(),
    )
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let legacy = Arc::new(Rigged::default());
    let keys = Arc::new(MemorySecretStore::new());
    let shared = vault(&store, keys.clone());
    let accounts = Arc::new(AccountService::new(
        store.clone(),
        legacy.clone(),
        shared.clone(),
        Arc::new(NoFolders),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    ));
    let migration = migration_over(&store, legacy.clone(), shared);
    Fixture {
        store,
        legacy,
        keys,
        accounts,
        migration,
    }
}

fn legacy_key(id: Id<Account>) -> String {
    format!("account-token/{id}")
}

impl Fixture {
    /// An account as before the vault: its token in the platform store, the row pointing at it.
    async fn old_account(&self, name: &str, token: &str) -> Account {
        let account = self.accounts.create(name, None, None).await.unwrap();
        let reference = legacy_key(account.id());
        self.legacy
            .inner
            .put(&reference, &SecretValue::new(token))
            .await
            .unwrap();
        let pointed = account
            .with_token_ref(Some(reference), Timestamp::from_millis(99))
            .unwrap();
        AccountRepository::update(self.store.as_ref(), &pointed, account.version())
            .await
            .unwrap();
        pointed
    }

    async fn current(&self, account: &Account) -> Account {
        self.accounts.get(account.id()).await.unwrap()
    }

    async fn token(&self, account: &Account) -> Option<String> {
        self.accounts
            .run_token(account.id())
            .await
            .unwrap()
            .map(|token| token.expose().to_owned())
    }

    async fn sealed(&self, account: &Account) -> bool {
        self.store
            .has_secret(account.id(), RUN_TOKEN)
            .await
            .unwrap()
    }

    async fn changes(&self) -> usize {
        self.store.changes_since(0, 1000).await.unwrap().len()
    }
}

/// Records what the tracing macros write.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Captured {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

fn capture_logs() -> (Captured, tracing::subscriber::DefaultGuard) {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);
    (captured, guard)
}

fn logged(captured: &Captured) -> String {
    String::from_utf8(captured.0.lock().unwrap().clone()).unwrap()
}

#[tokio::test]
async fn a_keychain_token_ends_sealed_in_the_database_and_gone_from_the_store() {
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    assert!(max.has_run_token());
    assert!(!f.sealed(&max).await);
    let before = f.changes().await;

    let report = f.migration.run().await.unwrap();
    assert_eq!((report.moved, report.skipped, report.blocked), (1, 0, None));
    let after = f.current(&max).await;
    assert!(f.sealed(&max).await);
    assert_eq!(after.token_ref(), None);
    assert!(after.has_run_token());
    assert_eq!(after.version(), max.version().next().next());
    assert_eq!(f.legacy.inner.keys(), Vec::<String>::new());
    assert_eq!(f.token(&max).await.as_deref(), Some(OLD));
    assert!(f.store.list_legacy().await.unwrap().is_empty());
    assert_eq!(
        f.changes().await,
        before + 2,
        "the put and the clear are changes"
    );
}

#[tokio::test]
async fn a_second_pass_changes_nothing() {
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    f.migration.run().await.unwrap();
    let version = f.current(&max).await.version();
    let changes = f.changes().await;
    let keys = f.keys.keys();

    let again = f.migration.run().await.unwrap();
    assert_eq!((again.moved, again.skipped, again.blocked), (0, 0, None));
    assert_eq!(f.current(&max).await.version(), version);
    assert_eq!(f.changes().await, changes);
    assert_eq!(f.keys.keys(), keys);
    assert_eq!(f.token(&max).await.as_deref(), Some(OLD));
}

#[tokio::test]
async fn a_failed_delete_leaves_both_and_the_next_pass_finishes() {
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    f.legacy.fail_deletes.store(true, Ordering::SeqCst);

    let first = f.migration.run().await.unwrap();
    assert_eq!((first.moved, first.skipped), (0, 1));
    let kept = f.current(&max).await;
    assert!(f.sealed(&max).await);
    assert!(
        kept.token_ref().is_some(),
        "the reference stays with the old entry"
    );
    assert_eq!(f.legacy.inner.keys(), vec![legacy_key(max.id())]);
    assert_eq!(f.token(&max).await.as_deref(), Some(OLD));

    f.legacy.fail_deletes.store(false, Ordering::SeqCst);
    let second = f.migration.run().await.unwrap();
    assert_eq!((second.moved, second.skipped), (1, 0));
    assert_eq!(f.current(&max).await.token_ref(), None);
    assert_eq!(f.legacy.inner.keys(), Vec::<String>::new());
    assert_eq!(f.token(&max).await.as_deref(), Some(OLD));
}

#[tokio::test]
async fn a_pass_after_the_old_entry_went_but_the_reference_stayed_clears_the_reference() {
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    f.legacy.fail_deletes.store(true, Ordering::SeqCst);
    f.migration.run().await.unwrap();
    f.legacy.fail_deletes.store(false, Ordering::SeqCst);
    f.legacy.inner.delete(&legacy_key(max.id())).await.unwrap();

    let report = f.migration.run().await.unwrap();
    assert_eq!((report.moved, report.skipped), (1, 0));
    assert_eq!(f.current(&max).await.token_ref(), None);
    assert_eq!(f.token(&max).await.as_deref(), Some(OLD));
}

#[tokio::test]
async fn a_sealed_token_that_differs_from_the_old_one_leaves_both() {
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    f.legacy.fail_deletes.store(true, Ordering::SeqCst);
    f.migration.run().await.unwrap();
    f.legacy.fail_deletes.store(false, Ordering::SeqCst);
    f.legacy
        .inner
        .put(
            &legacy_key(max.id()),
            &SecretValue::new("sk-ant-oat01-other"),
        )
        .await
        .unwrap();

    let report = f.migration.run().await.unwrap();
    assert_eq!((report.moved, report.skipped), (0, 1));
    assert_eq!(f.legacy.inner.keys(), vec![legacy_key(max.id())]);
    assert!(f.current(&max).await.token_ref().is_some());
    assert_eq!(f.token(&max).await.as_deref(), Some(OLD));
}

#[tokio::test]
async fn a_missing_old_value_is_logged_with_the_account_and_skipped() {
    let (captured, _guard) = capture_logs();
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    f.legacy.inner.delete(&legacy_key(max.id())).await.unwrap();
    let version = f.current(&max).await.version();

    let report = f.migration.run().await.unwrap();
    assert_eq!((report.moved, report.skipped, report.blocked), (0, 1, None));
    assert!(!f.sealed(&max).await);
    let kept = f.current(&max).await;
    assert_eq!(kept.version(), version);
    assert!(kept.token_ref().is_some());
    let logs = logged(&captured);
    let lines: Vec<&str> = logs
        .lines()
        .filter(|line| line.contains("missing from the secret store"))
        .collect();
    assert_eq!(lines.len(), 1, "{logs}");
    assert!(lines[0].contains(&max.id().to_string()), "{logs}");
    assert!(!logs.contains(OLD));
}

#[tokio::test]
async fn a_vault_that_cannot_be_used_deletes_nothing_and_logs_once() {
    let (captured, _guard) = capture_logs();
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    let work = f.old_account("Work", "sk-ant-oat01-work").await;
    let down = migration_over(
        &f.store,
        f.legacy.clone(),
        vault(&f.store, Arc::new(FailingSecretStore)),
    );

    let report = down.run().await.unwrap();
    assert_eq!(report.moved, 0);
    assert_eq!(report.blocked, Some("secret-store-failed"));
    assert_eq!(f.legacy.inner.keys().len(), 2);
    assert!(!f.store.has_any_secret().await.unwrap());
    for account in [&max, &work] {
        assert!(f.current(account).await.token_ref().is_some());
    }
    let logs = logged(&captured);
    assert_eq!(
        logs.matches("run tokens stay in the secret store").count(),
        1,
        "{logs}"
    );
    assert!(!logs.contains(OLD));

    // a vault row whose key this machine lacks stops it the same way
    let seed = f.accounts.create("Seed", None, None).await.unwrap();
    f.accounts
        .set_token(seed.id(), "sk-ant-oat01-seed", seed.version(), None)
        .await
        .unwrap();
    let missing_key = migration_over(
        &f.store,
        f.legacy.clone(),
        vault(&f.store, Arc::new(MemorySecretStore::new())),
    );
    let report = missing_key.run().await.unwrap();
    assert_eq!(report.blocked, Some("secret-key-missing"));
    assert_eq!(f.legacy.inner.keys().len(), 2);
    assert!(!f.sealed(&max).await);
}

#[tokio::test]
async fn a_token_set_while_the_old_one_is_read_is_kept() {
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    let accounts = f.accounts.clone();
    let (id, version) = (max.id(), max.version());
    *f.legacy.on_get.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            accounts.set_token(id, NEWER, version, None).await.unwrap();
        })
    }));

    let report = f.migration.run().await.unwrap();
    assert_eq!((report.moved, report.skipped), (0, 1));
    assert_eq!(f.token(&max).await.as_deref(), Some(NEWER));
    assert_eq!(f.current(&max).await.token_ref(), None);
    assert_eq!(f.legacy.inner.keys(), Vec::<String>::new());
    let again = f.migration.run().await.unwrap();
    assert_eq!((again.moved, again.skipped), (0, 0));
    assert_eq!(f.token(&max).await.as_deref(), Some(NEWER));
}

#[tokio::test]
async fn a_token_set_between_the_put_and_the_delete_is_kept() {
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    let accounts = f.accounts.clone();
    // the migration's own put moved the version once
    let (id, version) = (max.id(), max.version().next());
    *f.legacy.on_delete.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            accounts.set_token(id, NEWER, version, None).await.unwrap();
        })
    }));

    let report = f.migration.run().await.unwrap();
    assert_eq!((report.moved, report.skipped), (0, 1));
    assert_eq!(f.token(&max).await.as_deref(), Some(NEWER));
    assert_eq!(f.current(&max).await.token_ref(), None);
    assert_eq!(f.legacy.inner.keys(), Vec::<String>::new());
    let again = f.migration.run().await.unwrap();
    assert_eq!((again.moved, again.skipped), (0, 0));
}

#[tokio::test]
async fn accounts_of_other_kinds_and_without_a_reference_are_left_alone() {
    let f = fixture().await;
    let plain = f.accounts.create("Plain", None, None).await.unwrap();
    let router = f
        .accounts
        .create_of_kind("Router", None, AccountKind::Openrouter, None)
        .await
        .unwrap();
    let changes = f.changes().await;
    let report = f.migration.run().await.unwrap();
    assert_eq!((report.moved, report.skipped, report.blocked), (0, 0, None));
    assert_eq!(f.changes().await, changes);
    assert_eq!(f.current(&plain).await.version(), plain.version());
    assert_eq!(f.current(&router).await.version(), router.version());
    assert!(f.keys.keys().is_empty(), "no vault is made without a token");
}

#[tokio::test]
async fn a_sealed_token_whose_key_is_gone_keeps_its_old_entry() {
    let f = fixture().await;
    let max = f.old_account("Max", OLD).await;
    f.legacy.fail_deletes.store(true, Ordering::SeqCst);
    f.migration.run().await.unwrap();
    f.legacy.fail_deletes.store(false, Ordering::SeqCst);
    let without_key = migration_over(
        &f.store,
        f.legacy.clone(),
        vault(&f.store, Arc::new(MemorySecretStore::new())),
    );

    let report = without_key.run().await.unwrap();
    assert_eq!(report.blocked, Some("secret-key-missing"));
    assert_eq!(f.legacy.inner.keys(), vec![legacy_key(max.id())]);
    assert!(f.current(&max).await.token_ref().is_some());
}
