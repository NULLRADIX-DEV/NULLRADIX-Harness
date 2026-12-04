#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    reason = "integration tests fail loudly"
)]

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_app::accounts::{AccountFolders, AccountPatch, AccountRepository, AccountService};
use nullradix_app::auth::CommandRefusal;
use nullradix_app::secrets::MemorySecretStore;
use nullradix_app::secrets::repository::SecretRepository;
use nullradix_app::secrets::testing::memory_vault;
use nullradix_app::secrets::vault::SecretPurpose;
use nullradix_app::{
    AppError, ChangeFeed, ChangeOp, ChangeSignal, Entity, ErrorKind, SystemClock, UuidV7Generator,
};
use nullradix_domain::{Account, AccountSlug, ConfigDir, Id, Limit, Version};
use nullradix_store::Store;
use std::sync::Mutex;

/// Folders below `/accounts`; only the listed ones exist.
#[derive(Default)]
struct Folders {
    existing: Mutex<Vec<String>>,
    removed: Mutex<Vec<String>>,
    fail_remove: std::sync::atomic::AtomicBool,
    fail_once: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl AccountFolders for Folders {
    fn root(&self) -> String {
        String::from("/accounts")
    }

    async fn create(&self, slug: &AccountSlug) -> Result<ConfigDir, AppError> {
        let path = format!("/accounts/{slug}");
        self.existing.lock().unwrap().push(path.clone());
        Ok(ConfigDir::from_stored(path))
    }

    async fn check(&self, dir: &ConfigDir) -> Result<(), AppError> {
        if !dir.as_str().starts_with('/') {
            return Err(AppError::invalid("account-invalid", "not absolute"));
        }
        if self
            .existing
            .lock()
            .unwrap()
            .iter()
            .any(|path| path.to_lowercase() == dir.as_str().to_lowercase())
        {
            Ok(())
        } else {
            Err(AppError::invalid("account-invalid", "missing folder"))
        }
    }

    fn key(&self, dir: &ConfigDir) -> String {
        dir.as_str().to_lowercase()
    }

    fn slug_key(&self, slug: &AccountSlug) -> String {
        format!("/accounts/{slug}").to_lowercase()
    }

    fn owns(&self, dir: &ConfigDir) -> bool {
        dir.as_str().starts_with("/accounts/")
    }

    async fn remove(&self, dir: &ConfigDir) -> Result<(), AppError> {
        if self
            .fail_once
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(AppError::internal(std::io::Error::other("a new file")));
        }
        if self.fail_remove.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(AppError::internal(std::io::Error::other(
                "files are in use",
            )));
        }
        self.removed.lock().unwrap().push(dir.as_str().to_owned());
        Ok(())
    }
}

struct Fixture {
    accounts: AccountService,
    store: Arc<Store>,
    secrets: Arc<MemorySecretStore>,
    folders: Arc<Folders>,
}

impl Fixture {
    async fn ops(&self) -> Vec<(Entity, ChangeOp)> {
        self.store
            .changes_since(0, 100)
            .await
            .unwrap()
            .into_iter()
            .map(|change| (change.entity, change.op))
            .collect()
    }

    async fn add(&self, name: &str) -> Account {
        self.accounts.create(name, None, None).await.unwrap()
    }
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let secrets = Arc::new(MemorySecretStore::new());
    let folders = Arc::new(Folders::default());
    let accounts = AccountService::new(
        store.clone(),
        secrets.clone(),
        memory_vault(store.clone()),
        folders.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    );
    Fixture {
        accounts,
        store,
        secrets,
        folders,
    }
}

fn code(error: &AppError) -> (ErrorKind, &'static str) {
    (error.kind(), error.code())
}

const TOKEN: &str = "sk-ant-oat01-fake-token";

#[tokio::test]
async fn the_default_account_exists_from_the_start() {
    let f = fixture().await;
    let accounts = f.accounts.list().await.unwrap();
    assert_eq!(accounts.len(), 1);
    let default = &accounts[0];
    assert_eq!(default.slug().as_str(), "default");
    assert_eq!(default.name().as_str(), "Default");
    assert!(default.config_dir().is_none());
    assert!(default.enabled());
    assert!(!default.fallback());
    assert_eq!(default.version(), Version::INITIAL);
    assert_eq!(f.accounts.find("default").await.unwrap().id(), default.id());
}

#[tokio::test]
async fn new_accounts_get_their_own_folder_slug_and_position() {
    let f = fixture().await;
    let max = f.add("Max (private)").await;
    let again = f.add("Max (private)").await;
    assert_eq!(max.slug().as_str(), "max-private");
    assert_eq!(again.slug().as_str(), "max-private-2");
    assert_eq!(max.config_dir().unwrap().as_str(), "/accounts/max-private");
    assert_eq!(max.position(), 1);
    assert_eq!(again.position(), 2);
    let slugs: Vec<String> = f
        .accounts
        .list()
        .await
        .unwrap()
        .iter()
        .map(|account| account.slug().to_string())
        .collect();
    assert_eq!(slugs, ["default", "max-private", "max-private-2"]);
    assert_eq!(f.accounts.get(max.id()).await.unwrap(), max);
}

#[tokio::test]
async fn an_existing_folder_can_be_taken_over_once() {
    let f = fixture().await;
    f.folders
        .existing
        .lock()
        .unwrap()
        .push(String::from("/profiles/work"));
    let work = f
        .accounts
        .create("Work", Some(" /profiles/work "), None)
        .await
        .unwrap();
    assert_eq!(work.config_dir().unwrap().as_str(), "/profiles/work");

    let taken = f
        .accounts
        .create("Other", Some("/PROFILES/work"), None)
        .await
        .unwrap_err();
    assert_eq!(code(&taken), (ErrorKind::Conflict, "account-dir-taken"));
    let relative = f.accounts.create("Rel", Some("profiles/work"), None).await;
    assert_eq!(
        code(&relative.unwrap_err()),
        (ErrorKind::Invalid, "account-invalid")
    );
    let missing = f
        .accounts
        .create("Gone", Some("/profiles/gone"), None)
        .await;
    assert_eq!(
        code(&missing.unwrap_err()),
        (ErrorKind::Invalid, "account-invalid")
    );
    assert_eq!(f.accounts.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_folder_outside_the_accounts_folder_is_refused_when_commands_are_closed() {
    let f = fixture().await;
    f.folders
        .existing
        .lock()
        .unwrap()
        .push(String::from("/profiles/work"));
    let before = f.accounts.list().await.unwrap().len();
    let unconfirmed = f
        .accounts
        .create(
            "Work",
            Some("/profiles/work"),
            Some(CommandRefusal::NeedsStepUp),
        )
        .await
        .unwrap_err();
    assert_eq!(
        code(&unconfirmed),
        (ErrorKind::Forbidden, "step-up-required")
    );
    let token = f
        .accounts
        .create(
            "Work",
            Some("/profiles/work"),
            Some(CommandRefusal::NeedsPerson),
        )
        .await
        .unwrap_err();
    assert_eq!(
        code(&token),
        (ErrorKind::Forbidden, "command-change-needs-person")
    );
    assert_eq!(f.accounts.list().await.unwrap().len(), before);

    let own = f
        .accounts
        .create("Own", None, Some(CommandRefusal::NeedsStepUp))
        .await
        .unwrap();
    assert!(own.config_dir().unwrap().as_str().starts_with("/accounts/"));
    f.folders
        .existing
        .lock()
        .unwrap()
        .push(String::from("/accounts/bob"));
    f.accounts
        .create(
            "Bob",
            Some("/accounts/bob"),
            Some(CommandRefusal::NeedsStepUp),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn names_are_validated() {
    let f = fixture().await;
    let blank = f.accounts.create("  ", None, None).await.unwrap_err();
    assert_eq!(code(&blank), (ErrorKind::Invalid, "account-invalid"));
    let long = f
        .accounts
        .create(&"x".repeat(61), None, None)
        .await
        .unwrap_err();
    assert_eq!(code(&long), (ErrorKind::Invalid, "value-too-long"));
    assert!(f.folders.existing.lock().unwrap().is_empty());
}

#[tokio::test]
async fn updates_change_limits_flags_and_name() {
    let f = fixture().await;
    let max = f.add("Max").await;
    let patch = AccountPatch {
        name: Some(String::from(" Max Pro ")),
        enabled: Some(false),
        fallback: Some(true),
        limit_five_hour: Some(Some(50)),
        limit_week: Some(Some(80)),
    };
    let updated = f
        .accounts
        .update(max.id(), patch, max.version())
        .await
        .unwrap();
    assert_eq!(updated.name().as_str(), "Max Pro");
    assert!(!updated.enabled());
    assert!(updated.fallback());
    assert_eq!(updated.limit_five_hour().map(Limit::percent), Some(50));
    assert_eq!(updated.limit_week().map(Limit::percent), Some(80));
    assert_eq!(updated.version(), max.version().next());
    assert_eq!(f.accounts.get(max.id()).await.unwrap(), updated);

    let cleared = f
        .accounts
        .update(
            max.id(),
            AccountPatch {
                limit_week: Some(None),
                ..AccountPatch::default()
            },
            updated.version(),
        )
        .await
        .unwrap();
    assert_eq!(cleared.limit_week(), None);
    assert_eq!(cleared.limit_five_hour().map(Limit::percent), Some(50));
}

#[tokio::test]
async fn stale_and_invalid_updates_change_nothing() {
    let f = fixture().await;
    let max = f.add("Max").await;
    let stale = f
        .accounts
        .update(
            max.id(),
            AccountPatch {
                enabled: Some(false),
                ..AccountPatch::default()
            },
            Version::from_stored(7),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&stale), (ErrorKind::Conflict, "version-conflict"));
    for bad in [0, 101, -1] {
        let invalid = f
            .accounts
            .update(
                max.id(),
                AccountPatch {
                    limit_five_hour: Some(Some(bad)),
                    ..AccountPatch::default()
                },
                max.version(),
            )
            .await
            .unwrap_err();
        assert_eq!(code(&invalid), (ErrorKind::Invalid, "account-invalid"));
    }
    assert_eq!(f.accounts.get(max.id()).await.unwrap(), max);
    let unknown = Id::from_uuid(uuid::Uuid::from_u128(9));
    let missing = f
        .accounts
        .update(unknown, AccountPatch::default(), Version::INITIAL)
        .await
        .unwrap_err();
    assert_eq!(code(&missing), (ErrorKind::NotFound, "account-not-found"));
}

#[tokio::test]
async fn an_update_that_changes_nothing_writes_nothing() {
    let f = fixture().await;
    let max = f.add("Max").await;
    let same = f
        .accounts
        .update(
            max.id(),
            AccountPatch {
                name: Some(String::from("Max")),
                enabled: Some(true),
                ..AccountPatch::default()
            },
            max.version(),
        )
        .await
        .unwrap();
    assert_eq!(same, max);
    assert_eq!(f.ops().await, [(Entity::Account, ChangeOp::Insert)]);
}

#[tokio::test]
async fn the_default_account_can_be_disabled_but_not_removed() {
    let f = fixture().await;
    let default = f.accounts.find("default").await.unwrap();
    let disabled = f
        .accounts
        .update(
            default.id(),
            AccountPatch {
                enabled: Some(false),
                ..AccountPatch::default()
            },
            default.version(),
        )
        .await
        .unwrap();
    assert!(!disabled.enabled());
    let refused = f
        .accounts
        .remove(default.id(), disabled.version(), false, None)
        .await
        .unwrap_err();
    assert_eq!(code(&refused), (ErrorKind::Invalid, "account-invalid"));
    assert_eq!(f.accounts.list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn removing_deletes_the_row_the_token_and_on_request_the_folder() {
    let f = fixture().await;
    let max = f.add("Max").await;
    let with_token = f
        .accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    assert!(
        f.store
            .has_secret(max.id(), SecretPurpose::RunToken)
            .await
            .unwrap()
    );
    let stale = f
        .accounts
        .remove(max.id(), max.version(), true, None)
        .await
        .unwrap_err();
    assert_eq!(code(&stale), (ErrorKind::Conflict, "version-conflict"));
    assert!(f.folders.removed.lock().unwrap().is_empty());

    f.accounts
        .remove(max.id(), with_token.version(), true, None)
        .await
        .unwrap();
    assert!(!f.store.has_any_secret().await.unwrap());
    assert_eq!(*f.folders.removed.lock().unwrap(), ["/accounts/max"]);
    let gone = f.accounts.get(max.id()).await.unwrap_err();
    assert_eq!(code(&gone), (ErrorKind::NotFound, "account-not-found"));
    assert_eq!(
        f.ops().await,
        [
            (Entity::Account, ChangeOp::Insert),
            (Entity::Account, ChangeOp::Update),
            (Entity::Account, ChangeOp::Delete),
        ]
    );
}

#[tokio::test]
async fn a_refused_removal_leaves_the_account_its_token_and_its_folder() {
    let f = fixture().await;
    let max = f.add("Max").await;
    let with_token = f
        .accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    for (refusal, expected) in [
        (CommandRefusal::NeedsPerson, "command-change-needs-person"),
        (CommandRefusal::NeedsStepUp, "step-up-required"),
    ] {
        let refused = f
            .accounts
            .remove(max.id(), with_token.version(), true, Some(refusal))
            .await
            .unwrap_err();
        assert_eq!(code(&refused), (ErrorKind::Forbidden, expected));
        // the refusal comes before the lookup, so a stale version says the same
        let stale = f
            .accounts
            .remove(max.id(), max.version(), true, Some(refusal))
            .await
            .unwrap_err();
        assert_eq!(code(&stale), (ErrorKind::Forbidden, expected));
    }
    assert!(f.accounts.get(max.id()).await.is_ok());
    assert!(
        f.store
            .has_secret(max.id(), SecretPurpose::RunToken)
            .await
            .unwrap()
    );
    assert!(f.folders.removed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn folders_outside_the_accounts_folder_are_never_deleted() {
    let f = fixture().await;
    f.folders
        .existing
        .lock()
        .unwrap()
        .push(String::from("/profiles/work"));
    let work = f
        .accounts
        .create("Work", Some("/profiles/work"), None)
        .await
        .unwrap();
    let refused = f
        .accounts
        .remove(work.id(), work.version(), true, None)
        .await
        .unwrap_err();
    assert_eq!(code(&refused), (ErrorKind::Invalid, "account-invalid"));
    assert!(f.accounts.get(work.id()).await.is_ok());
    f.accounts
        .remove(work.id(), work.version(), false, None)
        .await
        .unwrap();
    assert!(f.folders.removed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn tokens_of_the_wrong_shape_are_refused_before_anything_is_stored() {
    let f = fixture().await;
    let max = f.add("Max").await;
    for bad in ["", "sk-ant-api03-key", "sk-ant-oat01 abc", "sk-ant-oat"] {
        let refused = f
            .accounts
            .set_token(max.id(), bad, max.version(), None)
            .await
            .unwrap_err();
        assert_eq!(code(&refused), (ErrorKind::Invalid, "run-token-invalid"));
        assert!(!refused.message().contains("sk-ant-api03-key"));
    }
    let stale = f
        .accounts
        .set_token(max.id(), TOKEN, Version::from_stored(5), None)
        .await
        .unwrap_err();
    assert_eq!(code(&stale), (ErrorKind::Conflict, "version-conflict"));
    assert_eq!(f.secrets.keys(), Vec::<String>::new());
    assert_eq!(f.accounts.get(max.id()).await.unwrap(), max);
}

#[tokio::test]
async fn disabled_accounts_and_lost_old_tokens_are_unavailable_for_runs() {
    let f = fixture().await;
    let max = f.add("Max").await;
    let reference = format!("account-token/{}", max.id());
    let pointed = max
        .with_token_ref(
            Some(reference),
            nullradix_domain::Timestamp::from_millis(99),
        )
        .unwrap();
    AccountRepository::update(f.store.as_ref(), &pointed, max.version())
        .await
        .unwrap();
    let lost = f.accounts.run_token(max.id()).await.unwrap_err();
    assert_eq!(code(&lost), (ErrorKind::Conflict, "account-unavailable"));
    let off = f
        .accounts
        .update(
            max.id(),
            AccountPatch {
                enabled: Some(false),
                ..AccountPatch::default()
            },
            pointed.version(),
        )
        .await
        .unwrap();
    assert!(!off.enabled());
    let disabled = f.accounts.run_token(max.id()).await.unwrap_err();
    assert_eq!(
        code(&disabled),
        (ErrorKind::Conflict, "account-unavailable")
    );
}

#[tokio::test]
async fn changes_name_the_account_entity_and_never_carry_secrets() {
    let f = fixture().await;
    let max = f.add("Max").await;
    f.accounts
        .set_token(max.id(), TOKEN, max.version(), None)
        .await
        .unwrap();
    let changes = f.store.changes_since(0, 100).await.unwrap();
    assert_eq!(changes.len(), 2);
    for change in &changes {
        assert_eq!(change.entity, Entity::Account);
        assert_eq!(change.entity_id, max.id().as_uuid());
        assert!(!format!("{change:?}").contains(TOKEN));
    }
}

#[tokio::test]
async fn the_slug_is_unique_in_the_database() {
    let f = fixture().await;
    let max = f.add("Max").await;
    let twin = Account::new(
        Id::from_uuid(uuid::Uuid::now_v7()),
        max.slug().clone(),
        max.name().clone(),
        ConfigDir::from_stored(String::from("/accounts/twin")),
        9,
        max.created_at(),
    );
    let refused = nullradix_app::accounts::AccountRepository::insert(f.store.as_ref(), &twin)
        .await
        .unwrap_err();
    assert_eq!(code(&refused), (ErrorKind::Conflict, "account-exists"));
}

#[tokio::test]
async fn a_new_slug_never_gets_the_folder_of_another_account() {
    let f = fixture().await;
    f.folders
        .existing
        .lock()
        .unwrap()
        .push(String::from("/Accounts/BOB"));
    let work = f
        .accounts
        .create("Work", Some("/Accounts/BOB"), None)
        .await
        .unwrap();
    assert_eq!(work.config_dir().unwrap().as_str(), "/Accounts/BOB");
    let bob = f.add("Bob").await;
    assert_eq!(bob.slug().as_str(), "bob-2");
    assert_eq!(bob.config_dir().unwrap().as_str(), "/accounts/bob-2");
    let other = f.add("Bob").await;
    assert_eq!(other.slug().as_str(), "bob-3");
}

#[tokio::test]
async fn a_folder_that_cannot_be_deleted_keeps_the_account() {
    let f = fixture().await;
    let max = f.add("Max").await;
    f.folders
        .fail_remove
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let refused = f.accounts.remove(max.id(), max.version(), true, None).await;
    assert!(refused.is_err());
    assert_eq!(f.accounts.get(max.id()).await.unwrap(), max);
    f.folders
        .fail_remove
        .store(false, std::sync::atomic::Ordering::SeqCst);
    f.accounts
        .remove(max.id(), max.version(), true, None)
        .await
        .unwrap();
    assert_eq!(*f.folders.removed.lock().unwrap(), ["/accounts/max"]);
}

#[tokio::test]
async fn a_folder_that_gains_a_file_during_removal_goes_on_the_second_try() {
    let f = fixture().await;
    let max = f.add("Max").await;
    f.folders
        .fail_once
        .store(true, std::sync::atomic::Ordering::SeqCst);
    f.accounts
        .remove(max.id(), max.version(), true, None)
        .await
        .unwrap();
    assert_eq!(*f.folders.removed.lock().unwrap(), ["/accounts/max"]);
}

/// Records when a folder is held and released around its removal.
struct Renewer {
    events: Arc<Mutex<Vec<&'static str>>>,
}

struct Release(Arc<Mutex<Vec<&'static str>>>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.lock().unwrap().push("released");
    }
}

#[async_trait]
impl nullradix_app::usage::LoginRenewal for Renewer {
    async fn renew(&self, _dir: Option<&ConfigDir>) -> nullradix_app::usage::Renewal {
        nullradix_app::usage::Renewal::Failed
    }

    async fn hold(&self, _dir: Option<&ConfigDir>) -> Box<dyn Send> {
        self.events.lock().unwrap().push("held");
        Box::new(Release(self.events.clone()))
    }
}

#[tokio::test]
async fn a_removal_holds_the_login_renewal_of_the_folder_until_it_is_done() {
    let f = fixture().await;
    let events = Arc::new(Mutex::new(Vec::new()));
    let accounts = AccountService::new(
        f.store.clone(),
        f.secrets.clone(),
        memory_vault(f.store.clone()),
        f.folders.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    )
    .with_renewal(Arc::new(Renewer {
        events: events.clone(),
    }));
    let max = accounts.create("Max", None, None).await.unwrap();
    f.folders
        .fail_once
        .store(true, std::sync::atomic::Ordering::SeqCst);
    accounts
        .remove(max.id(), max.version(), true, None)
        .await
        .unwrap();
    assert_eq!(*f.folders.removed.lock().unwrap(), ["/accounts/max"]);
    assert_eq!(*events.lock().unwrap(), ["held", "released"]);
}

mod dispatch_accounts {
    use nullradix_app::dispatch::accounts::{
        AccountPause, AccountPauseRepository, NewSample, PauseReason, SamplePhase,
        UsageSampleRepository,
    };
    use nullradix_domain::{Timestamp, UsageSnapshot};

    use super::*;

    const AT: i64 = 1_800_000_000_000;
    const DAY: i64 = 24 * 60 * 60 * 1000;

    fn pause(account: Id<Account>, until: i64, reason: PauseReason) -> AccountPause {
        AccountPause {
            account,
            until: Timestamp::from_millis(until),
            reason,
            run: None,
            created_at: Timestamp::from_millis(AT),
        }
    }

    fn poll(account: Id<Account>, five: i64, at: i64) -> NewSample {
        NewSample {
            id: uuid::Uuid::now_v7(),
            account,
            run: None,
            phase: SamplePhase::Poll,
            usage: UsageSnapshot {
                five_hour: Some(five),
                seven_day: Some(1),
                five_hour_resets_at: Some(Timestamp::from_millis(AT + DAY)),
                seven_day_resets_at: None,
            },
            at: Timestamp::from_millis(at),
        }
    }

    #[tokio::test]
    async fn a_pause_is_replaced_removed_and_reported_as_an_account_change() {
        let f = fixture().await;
        let max = f.add("Max").await;
        let store = f.store.as_ref();
        store
            .put(&pause(max.id(), AT + 1000, PauseReason::UsageLimit))
            .await
            .unwrap();
        store
            .put(&pause(max.id(), AT + 5000, PauseReason::Manual))
            .await
            .unwrap();
        let all = store.all().await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].until.as_millis(), AT + 5000);
        assert_eq!(all[0].reason, PauseReason::Manual);
        let removed = store
            .remove(max.id(), Timestamp::from_millis(AT))
            .await
            .unwrap();
        assert!(removed.is_some());
        assert!(
            store
                .remove(max.id(), Timestamp::from_millis(AT))
                .await
                .unwrap()
                .is_none()
        );
        let ops = f.ops().await;
        assert_eq!(
            ops.iter()
                .filter(|op| **op == (Entity::Account, ChangeOp::Update))
                .count(),
            3,
            "two puts and one remove: {ops:?}"
        );
    }

    #[tokio::test]
    async fn clearing_removes_every_pause_and_deleting_an_account_removes_its_pause() {
        let f = fixture().await;
        let max = f.add("Max").await;
        let pro = f.add("Pro").await;
        let store = f.store.as_ref();
        for account in [&max, &pro] {
            store
                .put(&pause(account.id(), AT + 1000, PauseReason::UsageLimit))
                .await
                .unwrap();
        }
        f.accounts
            .remove(pro.id(), pro.version(), false, None)
            .await
            .unwrap();
        assert_eq!(store.all().await.unwrap().len(), 1);
        let changes = store.clear(Timestamp::from_millis(AT)).await.unwrap();
        assert_eq!(changes.len(), 1);
        assert!(store.all().await.unwrap().is_empty());
        assert!(
            store
                .clear(Timestamp::from_millis(AT))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_poll_is_kept_only_when_the_numbers_changed() {
        let f = fixture().await;
        let max = f.add("Max").await;
        let store = f.store.as_ref();
        assert!(store.record_poll(&poll(max.id(), 10, AT)).await.unwrap());
        assert!(
            !store
                .record_poll(&poll(max.id(), 10, AT + 1000))
                .await
                .unwrap()
        );
        assert!(
            store
                .record_poll(&poll(max.id(), 11, AT + 2000))
                .await
                .unwrap()
        );
        // the other account has its own latest reading
        let pro = f.add("Pro").await;
        assert!(
            store
                .record_poll(&poll(pro.id(), 11, AT + 3000))
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn polls_older_than_ninety_days_go_when_a_new_one_is_kept() {
        let f = fixture().await;
        let max = f.add("Max").await;
        let store = f.store.as_ref();
        store.record_poll(&poll(max.id(), 10, AT)).await.unwrap();
        // the old poll is removed; its numbers are new again
        let later = AT + 91 * DAY;
        assert!(store.record_poll(&poll(max.id(), 12, later)).await.unwrap());
        assert!(
            store
                .record_poll(&poll(max.id(), 10, later + 1000))
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn an_account_without_finished_runs_has_no_history_and_no_starts() {
        let f = fixture().await;
        let max = f.add("Max").await;
        let store = f.store.as_ref();
        store.record_poll(&poll(max.id(), 10, AT)).await.unwrap();
        assert!(store.history(500).await.unwrap().is_empty());
        let run = Id::from_uuid(uuid::Uuid::from_u128(5));
        assert!(store.starts(&[run]).await.unwrap().is_empty());
    }
}
