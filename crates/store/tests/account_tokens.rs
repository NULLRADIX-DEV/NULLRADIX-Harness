#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    reason = "integration tests fail loudly"
)]

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use nullradix_app::accounts::{AccountFolders, AccountPatch, AccountRepository, AccountService};
use nullradix_app::auth::CommandRefusal;
use nullradix_app::secrets::repository::{
    ChannelSecretWrite, LegacyToken, SecretRepository, SecretWrite, StoredSecret, VaultInit,
    VaultRecord, VaultReset,
};
use nullradix_app::secrets::service::{SecretVault, VaultStatus};
use nullradix_app::secrets::testing::{CountingStore, FailingSecretStore};
use nullradix_app::secrets::vault::{MAX_PLAINTEXT_LEN, SecretPurpose, SecretStoreKeys, VaultId};
use nullradix_app::secrets::{MemorySecretStore, SecretStore, SecretValue};
use nullradix_app::{AppError, ChangeFeed, ChangeSignal, ErrorKind, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Account, AccountKind, AccountSlug, ConfigDir, Id, RemoteChannel, Timestamp, Version,
};
use nullradix_store::Store;
use tokio::sync::Notify;
use tracing_subscriber::fmt::MakeWriter;

const TOKEN: &str = "sk-ant-oat01-plain-secret-token";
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

/// Platform store that holds what it has but cannot delete.
#[derive(Default)]
struct Stubborn(MemorySecretStore);

#[async_trait]
impl SecretStore for Stubborn {
    async fn get(&self, key: &str) -> Result<Option<SecretValue>, AppError> {
        self.0.get(key).await
    }

    async fn put(&self, key: &str, value: &SecretValue) -> Result<(), AppError> {
        self.0.put(key, value).await
    }

    async fn delete(&self, _key: &str) -> Result<(), AppError> {
        FailingSecretStore.delete("any").await
    }
}

struct Fixture {
    store: Arc<Store>,
    legacy: Arc<MemorySecretStore>,
    accounts: AccountService,
}

fn service(
    store: &Arc<Store>,
    legacy: Arc<dyn SecretStore>,
    keys: Arc<dyn SecretStore>,
) -> AccountService {
    let rows: Arc<dyn SecretRepository> = store.clone();
    let vault = Arc::new(SecretVault::new(
        rows,
        Arc::new(SecretStoreKeys::new(keys)),
        Arc::new(SystemClock),
    ));
    AccountService::new(
        store.clone(),
        legacy,
        vault,
        Arc::new(NoFolders),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    )
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let legacy = Arc::new(MemorySecretStore::new());
    let accounts = service(&store, legacy.clone(), Arc::new(MemorySecretStore::new()));
    Fixture {
        store,
        legacy,
        accounts,
    }
}

async fn sealed(store: &Store, account: &Account) -> bool {
    store.has_secret(account.id(), RUN_TOKEN).await.unwrap()
}

fn legacy_key(id: Id<Account>) -> String {
    format!("account-token/{id}")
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

#[tokio::test]
async fn a_run_token_is_not_plaintext_in_the_database_file_nor_in_the_platform_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let legacy = Arc::new(MemorySecretStore::new());
    let accounts = service(&store, legacy.clone(), Arc::new(MemorySecretStore::new()));
    let max = accounts.create("Max", None, None).await.unwrap();
    let set = accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    assert!(sealed(&store, &set).await);
    assert_eq!(legacy.keys(), Vec::<String>::new());
    store.close().await;
    let mut seen = 0;
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(entry.unwrap().path()).unwrap();
        seen += bytes.len();
        assert!(
            !bytes
                .windows(TOKEN.len())
                .any(|window| window == TOKEN.as_bytes())
        );
    }
    assert!(seen > 0);
}

#[tokio::test]
async fn a_set_token_comes_back_from_run_token_and_the_flag_follows() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    assert!(!max.has_run_token());
    assert_eq!(f.accounts.run_token(max.id()).await.unwrap(), None);
    let set = f
        .accounts
        .set_token(max.id(), &format!("  {TOKEN}\n"), max.version(), None)
        .await
        .unwrap();
    assert!(set.has_run_token());
    assert_eq!(set.version(), max.version().next());
    assert_eq!(set.token_ref(), None);
    let found = f.accounts.run_token(max.id()).await.unwrap().unwrap();
    assert_eq!(found.expose(), TOKEN);
    let listed = f.accounts.list().await.unwrap();
    assert!(
        listed
            .iter()
            .any(|a| a.id() == max.id() && a.has_run_token())
    );
    assert!(f.accounts.get(max.id()).await.unwrap().has_run_token());
    let again = f
        .accounts
        .set_token(max.id(), "sk-ant-oat01-other", set.version(), None)
        .await
        .unwrap();
    assert_eq!(
        f.accounts
            .run_token(max.id())
            .await
            .unwrap()
            .unwrap()
            .expose(),
        "sk-ant-oat01-other"
    );
    assert_eq!(again.version(), set.version().next());
}

#[tokio::test]
async fn a_stale_version_is_a_conflict_and_leaves_no_row_and_no_bump() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    let renamed = f
        .accounts
        .update(
            max.id(),
            AccountPatch {
                enabled: Some(false),
                ..AccountPatch::default()
            },
            max.version(),
        )
        .await
        .unwrap();
    for stale in [max.version(), Version::from_stored(9)] {
        let error = f
            .accounts
            .set_token(max.id(), TOKEN, stale, None)
            .await
            .unwrap_err();
        assert_eq!(
            (error.code(), error.kind()),
            ("version-conflict", ErrorKind::Conflict)
        );
    }
    assert!(!sealed(&f.store, &max).await);
    assert_eq!(
        f.accounts.get(max.id()).await.unwrap().version(),
        renamed.version()
    );
}

#[tokio::test]
async fn a_late_set_after_the_removal_is_not_found_and_stores_nothing() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    f.accounts
        .remove(max.id(), max.version(), false, None)
        .await
        .unwrap();
    let error = f
        .accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "account-not-found");
    assert!(!f.store.has_any_secret().await.unwrap());
    assert_eq!(f.legacy.keys(), Vec::<String>::new());
}

#[tokio::test]
async fn a_stale_set_leaves_the_token_that_was_stored() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    let set = f
        .accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    let stale = f
        .accounts
        .set_token(max.id(), "sk-ant-oat01-other", max.version(), None)
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    let kept = f.accounts.run_token(max.id()).await.unwrap().unwrap();
    assert_eq!(kept.expose(), TOKEN);
    assert_eq!(
        f.accounts.get(max.id()).await.unwrap().version(),
        set.version()
    );
}

#[tokio::test]
async fn clearing_and_removing_delete_the_sealed_row() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    let other = f.accounts.create("Other", None, None).await.unwrap();
    let set = f
        .accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    f.accounts
        .set_token(other.id(), TOKEN, other.version(), None)
        .await
        .unwrap();
    let cleared = f
        .accounts
        .clear_token(max.id(), set.version(), None)
        .await
        .unwrap();
    assert!(!cleared.has_run_token());
    assert_eq!(cleared.version(), set.version().next());
    assert!(!sealed(&f.store, &max).await);
    assert_eq!(f.accounts.run_token(max.id()).await.unwrap(), None);
    let twice = f
        .accounts
        .clear_token(max.id(), cleared.version(), None)
        .await
        .unwrap();
    assert_eq!(twice.version(), cleared.version());

    let other_now = f.accounts.get(other.id()).await.unwrap();
    f.accounts
        .remove(other.id(), other_now.version(), false, None)
        .await
        .unwrap();
    assert!(!sealed(&f.store, &other).await);
    assert!(!f.store.has_any_secret().await.unwrap());
}

#[tokio::test]
async fn secrets_a_non_claude_account_cannot_hold_or_unknown_purposes_are_refused() {
    let f = fixture().await;
    let router = f
        .accounts
        .create_of_kind("Router", None, AccountKind::Openrouter, None)
        .await
        .unwrap();
    let error = f
        .accounts
        .set_token(router.id(), TOKEN, router.version(), None)
        .await
        .unwrap_err();
    assert_eq!(
        (error.code(), error.kind()),
        ("secret-purpose-invalid", ErrorKind::Invalid)
    );
    let max = f.accounts.create("Max", None, None).await.unwrap();
    for purpose in [SecretPurpose::ApiKey, SecretPurpose::OauthCredentials] {
        let error = f
            .accounts
            .set_secret(max.id(), purpose, "value", max.version(), None)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "secret-purpose-invalid");
    }
    assert!(!f.store.has_any_secret().await.unwrap());
}

#[tokio::test]
async fn the_kind_is_chosen_at_creation_and_never_changes() {
    let f = fixture().await;
    let default = f.accounts.create("Plain", None, None).await.unwrap();
    assert_eq!(default.kind(), AccountKind::Claude);
    let mut created = Vec::new();
    for (name, kind) in [
        ("Cx", AccountKind::Codex),
        ("Or", AccountKind::Openrouter),
        ("Cl", AccountKind::Claude),
    ] {
        let account = f
            .accounts
            .create_of_kind(name, None, kind, None)
            .await
            .unwrap();
        assert_eq!(account.kind(), kind);
        created.push(account);
    }
    for account in &created {
        let stored = f.accounts.get(account.id()).await.unwrap();
        assert_eq!(stored.kind(), account.kind());
        let changed = f
            .accounts
            .update(
                account.id(),
                AccountPatch {
                    fallback: Some(true),
                    name: Some(String::from("Renamed")),
                    ..AccountPatch::default()
                },
                stored.version(),
            )
            .await
            .unwrap();
        assert_eq!(changed.kind(), account.kind());
        assert_eq!(
            f.accounts.get(account.id()).await.unwrap().kind(),
            account.kind()
        );
    }
    let kinds: Vec<AccountKind> = f
        .accounts
        .list()
        .await
        .unwrap()
        .iter()
        .filter(|account| !account.is_default())
        .map(Account::kind)
        .collect();
    assert_eq!(
        kinds,
        [
            AccountKind::Claude,
            AccountKind::Codex,
            AccountKind::Openrouter,
            AccountKind::Claude
        ]
    );
}

#[tokio::test]
async fn a_token_still_in_the_platform_store_is_found_until_it_is_moved() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    let reference = legacy_key(max.id());
    f.legacy
        .put(&reference, &SecretValue::new("sk-ant-oat01-from-before"))
        .await
        .unwrap();
    let pointed = max
        .with_token_ref(Some(reference.clone()), Timestamp::from_millis(99))
        .unwrap();
    AccountRepository::update(f.store.as_ref(), &pointed, max.version())
        .await
        .unwrap();
    let old = f.accounts.get(max.id()).await.unwrap();
    assert!(old.has_run_token());
    assert!(!sealed(&f.store, &old).await);
    assert_eq!(
        f.accounts
            .run_token(max.id())
            .await
            .unwrap()
            .unwrap()
            .expose(),
        "sk-ant-oat01-from-before"
    );

    let set = f
        .accounts
        .set_token(max.id(), TOKEN, old.version(), None)
        .await
        .unwrap();
    assert_eq!(set.token_ref(), None);
    assert_eq!(
        f.legacy.keys(),
        Vec::<String>::new(),
        "the old entry is gone"
    );
    assert_eq!(
        f.accounts
            .run_token(max.id())
            .await
            .unwrap()
            .unwrap()
            .expose(),
        TOKEN
    );

    let again = set
        .with_token_ref(Some(reference.clone()), Timestamp::from_millis(120))
        .unwrap();
    f.legacy
        .put(&reference, &SecretValue::new("sk-ant-oat01-from-before"))
        .await
        .unwrap();
    AccountRepository::update(f.store.as_ref(), &again, set.version())
        .await
        .unwrap();
    assert_eq!(
        f.accounts
            .run_token(max.id())
            .await
            .unwrap()
            .unwrap()
            .expose(),
        TOKEN,
        "the vault wins over an old entry"
    );
    let set = again;

    let cleared = f
        .accounts
        .clear_token(max.id(), set.version(), None)
        .await
        .unwrap();
    assert!(!cleared.has_run_token());
    assert_eq!(cleared.token_ref(), None);
    assert_eq!(f.legacy.keys(), Vec::<String>::new());
    assert!(!sealed(&f.store, &max).await);
}

#[tokio::test]
async fn a_stray_entry_without_a_row_reference_is_cleared_and_removed_too() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    let key = legacy_key(max.id());
    let stray = SecretValue::new("sk-ant-oat01-stray");
    f.legacy.put(&key, &stray).await.unwrap();
    let cleared = f
        .accounts
        .clear_token(max.id(), max.version(), None)
        .await
        .unwrap();
    assert_eq!(cleared.version(), max.version());
    assert_eq!(f.legacy.keys(), Vec::<String>::new());

    f.legacy.put(&key, &stray).await.unwrap();
    f.accounts
        .remove(max.id(), max.version(), false, None)
        .await
        .unwrap();
    assert_eq!(f.legacy.keys(), Vec::<String>::new());
}

#[tokio::test]
async fn a_set_clears_a_stray_entry_too() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    f.legacy
        .put(
            &legacy_key(max.id()),
            &SecretValue::new("sk-ant-oat01-stray"),
        )
        .await
        .unwrap();
    f.accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    assert_eq!(f.legacy.keys(), Vec::<String>::new());
}

#[tokio::test]
async fn a_stale_clear_leaves_the_row_the_reference_and_the_old_entry() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    let set = f
        .accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    let reference = legacy_key(max.id());
    f.legacy
        .put(&reference, &SecretValue::new("sk-ant-oat01-from-before"))
        .await
        .unwrap();
    let pointed = set
        .with_token_ref(Some(reference.clone()), Timestamp::from_millis(150))
        .unwrap();
    AccountRepository::update(f.store.as_ref(), &pointed, set.version())
        .await
        .unwrap();
    let changes = f.store.changes_since(0, 100).await.unwrap().len();

    let stale = f
        .accounts
        .clear_token(max.id(), set.version(), None)
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version-conflict");
    let kept = f.accounts.get(max.id()).await.unwrap();
    assert_eq!(kept, pointed);
    assert_eq!(kept.token_ref(), Some(reference.as_str()));
    assert!(sealed(&f.store, &kept).await);
    assert_eq!(f.legacy.keys(), vec![reference]);
    assert_eq!(f.store.changes_since(0, 100).await.unwrap().len(), changes);

    let cleared = f
        .accounts
        .clear_token(max.id(), pointed.version(), None)
        .await
        .unwrap();
    assert_eq!(cleared.version(), pointed.version().next());
    assert_eq!(cleared.token_ref(), None);
    assert!(!sealed(&f.store, &kept).await);
    assert_eq!(f.legacy.keys(), Vec::<String>::new());
}

#[tokio::test]
async fn a_token_only_in_the_platform_store_is_cleared_too() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    let reference = legacy_key(max.id());
    f.legacy
        .put(&reference, &SecretValue::new("sk-ant-oat01-from-before"))
        .await
        .unwrap();
    let pointed = max
        .with_token_ref(Some(reference), Timestamp::from_millis(99))
        .unwrap();
    AccountRepository::update(f.store.as_ref(), &pointed, max.version())
        .await
        .unwrap();
    let cleared = f
        .accounts
        .clear_token(max.id(), pointed.version(), None)
        .await
        .unwrap();
    assert!(!cleared.has_run_token());
    assert_eq!(f.legacy.keys(), Vec::<String>::new());
    assert_eq!(f.accounts.run_token(max.id()).await.unwrap(), None);
}

#[tokio::test]
async fn an_unreachable_key_store_fails_the_set_and_changes_nothing() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let accounts = service(
        &store,
        Arc::new(MemorySecretStore::new()),
        Arc::new(FailingSecretStore),
    );
    let max = accounts.create("Max", None, None).await.unwrap();
    let error = accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "secret-store-failed");
    assert!(!error.to_string().contains(TOKEN));
    assert!(!error.message().contains(TOKEN));
    assert!(!sealed(&store, &max).await);
    assert_eq!(
        accounts.get(max.id()).await.unwrap().version(),
        max.version()
    );
}

#[tokio::test]
async fn a_token_over_the_size_limit_is_refused_before_the_key_store_is_asked() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let keys = CountingStore::new(Arc::new(MemorySecretStore::new()), calls.clone());
    let accounts = service(&store, Arc::new(MemorySecretStore::new()), Arc::new(keys));
    let max = accounts.create("Max", None, None).await.unwrap();
    let longest = format!("sk-ant-oat01-{}", "a".repeat(MAX_PLAINTEXT_LEN - 13));
    let too_long = format!("{longest}a");
    let error = accounts
        .set_token(max.id(), &too_long, max.version(), None)
        .await
        .unwrap_err();
    assert_eq!(
        (error.code(), error.kind()),
        ("secret-size", ErrorKind::Invalid)
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no key was looked for or made"
    );
    assert!(!store.has_any_secret().await.unwrap());
    assert!(
        store.vault().await.unwrap().is_none(),
        "no vault was made for it"
    );
    let set = accounts
        .set_token(max.id(), &longest, max.version(), None)
        .await
        .unwrap();
    assert!(sealed(&store, &set).await, "the longest secret still fits");
}

#[tokio::test]
async fn the_token_never_shows_in_events_debug_output_errors_or_logs() {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let store = Arc::new(Store::in_memory().await.unwrap());
    let stubborn = Arc::new(Stubborn::default());
    let accounts = service(&store, stubborn.clone(), Arc::new(MemorySecretStore::new()));
    let max = accounts.create("Max", None, None).await.unwrap();
    let reference = legacy_key(max.id());
    stubborn
        .put(&reference, &SecretValue::new(TOKEN))
        .await
        .unwrap();
    let pointed = max
        .with_token_ref(Some(reference), Timestamp::from_millis(99))
        .unwrap();
    AccountRepository::update(store.as_ref(), &pointed, max.version())
        .await
        .unwrap();

    let mut seen = Vec::new();
    let set = accounts
        .set_token(max.id(), TOKEN, pointed.version(), None)
        .await
        .unwrap();
    seen.push(format!("{set:?}"));
    let found = accounts.run_token(max.id()).await.unwrap().unwrap();
    seen.push(format!("{found:?}"));
    let wrong = accounts
        .set_token(max.id(), &format!("{TOKEN} x"), set.version(), None)
        .await;
    seen.push(format!("{:?}", wrong.unwrap_err()));
    let stale = accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await;
    seen.push(format!("{:?}", stale.unwrap_err()));
    let cleared = accounts
        .clear_token(max.id(), set.version(), None)
        .await
        .unwrap();
    seen.push(format!("{cleared:?}"));
    for change in store.changes_since(0, 100).await.unwrap() {
        seen.push(format!("{change:?}"));
    }
    let rendered = seen.join("\n");
    assert!(!rendered.contains(TOKEN));
    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("token left in the secret store"),
        "the failing delete was logged: {logs}"
    );
    assert!(!logs.contains(TOKEN));
}

#[tokio::test]
async fn racing_token_writes_leave_the_token_of_the_one_that_won() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let accounts = Arc::new(service(
        &store,
        Arc::new(MemorySecretStore::new()),
        Arc::new(MemorySecretStore::new()),
    ));
    let max = accounts.create("Max", None, None).await.unwrap();
    let (id, version) = (max.id(), max.version());
    let first = tokio::spawn({
        let accounts = accounts.clone();
        async move {
            accounts
                .set_token(id, "sk-ant-oat01-first", version, None)
                .await
        }
    });
    let second = tokio::spawn({
        let accounts = accounts.clone();
        async move {
            accounts
                .set_token(id, "sk-ant-oat01-second", version, None)
                .await
        }
    });
    let results = [first.await.unwrap(), second.await.unwrap()];
    let winners: Vec<usize> = (0..2).filter(|at| results[*at].is_ok()).collect();
    assert_eq!(winners.len(), 1);
    let expected = ["sk-ant-oat01-first", "sk-ant-oat01-second"][winners[0]];
    let stored = accounts.run_token(id).await.unwrap().unwrap();
    assert_eq!(stored.expose(), expected);
}

/// The store, but the next `put_secret` waits after the secret was sealed until it is released.
struct HoldingPut {
    inner: Arc<Store>,
    reached: Arc<Notify>,
    release: Arc<Notify>,
    armed: AtomicBool,
}

#[async_trait]
impl SecretRepository for HoldingPut {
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
        vault: &VaultId,
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            self.reached.notify_one();
            self.release.notified().await;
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
        self.inner.get_channel_secret(channel).await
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
        self.inner.vault().await
    }

    async fn init_vault(&self, record: &VaultRecord) -> Result<VaultInit, AppError> {
        self.inner.init_vault(record).await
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

    async fn list_legacy(&self) -> Result<Vec<LegacyToken>, AppError> {
        self.inner.list_legacy().await
    }
}

#[tokio::test]
async fn a_database_next_to_an_empty_key_provider_refuses_set_and_open_and_says_what_to_do() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    f.accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    let empty = Arc::new(MemorySecretStore::new());
    let copied = service(&f.store, f.legacy.clone(), empty.clone());
    let current = copied.get(max.id()).await.unwrap();

    let set = copied
        .set_token(max.id(), TOKEN, current.version(), None)
        .await
        .unwrap_err();
    let open = copied.run_token(max.id()).await.unwrap_err();
    for error in [set, open] {
        assert_eq!(
            (error.code(), error.kind()),
            ("secret-key-missing", ErrorKind::Unavailable)
        );
        let text = error.message();
        assert!(
            text.contains("data key this machine does not have"),
            "{text}"
        );
        assert!(
            text.contains("reset the secrets in Settings > Accounts"),
            "{text}"
        );
        assert!(text.contains("nullradix confirm"), "{text}");
    }
    assert_eq!(empty.keys(), Vec::<String>::new(), "no key was made");
    assert_eq!(copied.secrets_status().await, VaultStatus::KeyMissing);
    assert!(copied.get(max.id()).await.unwrap().has_run_token());
}

#[tokio::test]
async fn a_reset_clears_the_secrets_moves_their_accounts_and_lets_set_work_again() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    let idle = f.accounts.create("Idle", None, None).await.unwrap();
    let set = f
        .accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    let empty = Arc::new(MemorySecretStore::new());
    let copied = service(&f.store, f.legacy.clone(), empty.clone());
    let feed = f.store.changes_since(0, 1000).await.unwrap().len();

    assert_eq!(copied.reset_secrets(None).await.unwrap(), 1);

    assert!(!f.store.has_any_secret().await.unwrap());
    let after = copied.get(max.id()).await.unwrap();
    assert_eq!(after.version(), set.version().next());
    assert!(!after.has_run_token());
    assert_eq!(
        copied.get(idle.id()).await.unwrap().version(),
        idle.version(),
        "an account without a secret does not move"
    );
    let changes = f.store.changes_since(0, 1000).await.unwrap().len();
    assert_eq!(changes, feed + 1, "the clients learn of the account");
    assert_eq!(copied.secrets_status().await, VaultStatus::Ready);
    assert_eq!(empty.keys().len(), 1, "the new key is on this machine");

    let again = copied
        .set_token(max.id(), "sk-ant-oat01-new", after.version(), None)
        .await
        .unwrap();
    assert!(again.has_run_token());
    let opened = copied.run_token(max.id()).await.unwrap().unwrap();
    assert_eq!(opened.expose(), "sk-ant-oat01-new");
}

#[tokio::test]
async fn a_reset_by_anyone_but_a_confirmed_person_changes_nothing() {
    let f = fixture().await;
    let max = f.accounts.create("Max", None, None).await.unwrap();
    f.accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    for (refusal, code) in [
        (CommandRefusal::NeedsPerson, "command-change-needs-person"),
        (CommandRefusal::NeedsStepUp, "step-up-required"),
    ] {
        let error = f.accounts.reset_secrets(Some(refusal)).await.unwrap_err();
        assert_eq!((error.code(), error.kind()), (code, ErrorKind::Forbidden));
    }
    assert!(f.store.has_any_secret().await.unwrap());
    let opened = f.accounts.run_token(max.id()).await.unwrap().unwrap();
    assert_eq!(opened.expose(), TOKEN);
}

#[tokio::test]
async fn a_set_that_sealed_before_a_reset_is_a_conflict_and_stores_nothing() {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let holding = Arc::new(HoldingPut {
        inner: store.clone(),
        reached: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
        armed: AtomicBool::new(false),
    });
    let rows: Arc<dyn SecretRepository> = holding.clone();
    let vault = Arc::new(SecretVault::new(
        rows,
        Arc::new(SecretStoreKeys::new(Arc::new(MemorySecretStore::new()))),
        Arc::new(SystemClock),
    ));
    let accounts = Arc::new(AccountService::new(
        store.clone(),
        Arc::new(MemorySecretStore::new()),
        vault,
        Arc::new(NoFolders),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    ));
    let max = accounts.create("Max", None, None).await.unwrap();
    let first = accounts.create("First", None, None).await.unwrap();
    accounts
        .set_token(first.id(), TOKEN, first.version(), None)
        .await
        .unwrap();

    holding.armed.store(true, Ordering::SeqCst);
    let (id, version) = (max.id(), max.version());
    let pending = tokio::spawn({
        let accounts = accounts.clone();
        async move {
            accounts
                .set_token(id, "sk-ant-oat01-late", version, None)
                .await
        }
    });
    holding.reached.notified().await;
    accounts.reset_secrets(None).await.unwrap();
    holding.release.notify_one();

    let error = pending.await.unwrap().unwrap_err();
    assert_eq!(
        (error.code(), error.kind()),
        ("secret-vault-changed", ErrorKind::Conflict)
    );
    assert!(!store.has_any_secret().await.unwrap());
    assert!(!accounts.get(max.id()).await.unwrap().has_run_token());
}
