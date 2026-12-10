#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read as one story"
)]

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::auth::CommandRefusal;
use nullradix_app::notification_settings::{
    Edit, NOTIFICATIONS_FEED_ID, NotificationSettingsRepository, NotificationSettingsService,
    SettingsWriter, StoredNotifications,
};
use nullradix_app::secrets::repository::{
    ChannelSecretWrite, LegacyToken, SecretRepository, SecretWrite, StoredSecret, VaultInit,
    VaultRecord, VaultReset,
};
use nullradix_app::secrets::service::SecretVault;
use nullradix_app::secrets::testing::{FailingSecretStore, counted_vault, memory_vault};
use nullradix_app::secrets::vault::{MAX_PLAINTEXT_LEN, SecretPurpose, SecretStoreKeys, VaultId};
use nullradix_app::secrets::{MemorySecretStore, SecretStore};
use nullradix_app::{
    AppError, Change, ChangeFeed, ChangeOp, ChangeSignal, Entity, ErrorKind, SystemClock,
};
use nullradix_domain::{
    Account, AccountKind, Id, NotificationPatch, NtfyPatch, RemoteChannel, Timestamp, Version,
};
use nullradix_store::Store;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use tracing_subscriber::fmt::MakeWriter;

const PERSON: SettingsWriter = SettingsWriter::Person;
const TELEGRAM_TOKEN: &str = "123456:ABCdefGHIjklMNOpqrSTUvwxYZ0123456789";
const DISCORD_WEBHOOK: &str = "https://discord.com/api/webhooks/123456789012345678/AbCdEfGhIjKlMnOpQrStUvWxYz-0123456789_AbCdEfGh";
const NTFY_TOKEN: &str = "tk_a1b2c3d4e5f6g7h8";
const OTHER_TOKEN: &str = "tk_other_0987654321";

fn secret_of(channel: RemoteChannel) -> &'static str {
    match channel {
        RemoteChannel::Telegram => TELEGRAM_TOKEN,
        RemoteChannel::Discord => DISCORD_WEBHOOK,
        RemoteChannel::Ntfy => NTFY_TOKEN,
    }
}

struct Fixture {
    service: Arc<NotificationSettingsService>,
    store: Arc<Store>,
    vault: Arc<SecretVault>,
    signal: ChangeSignal,
    raw: SqlitePool,
    _dir: tempfile::TempDir,
}

fn service_over(
    repository: Arc<dyn NotificationSettingsRepository>,
    vault: &Arc<SecretVault>,
    signal: &ChangeSignal,
) -> Arc<NotificationSettingsService> {
    Arc::new(NotificationSettingsService::new(
        repository,
        vault.clone(),
        Arc::new(SystemClock),
        signal.clone(),
    ))
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .busy_timeout(Duration::from_mins(1)),
        )
        .await
        .unwrap();
    let vault = memory_vault(store.clone());
    let signal = ChangeSignal::new();
    Fixture {
        service: service_over(store.clone(), &vault, &signal),
        store,
        vault,
        signal,
        raw,
        _dir: dir,
    }
}

impl Fixture {
    async fn feed(&self) -> Vec<(Entity, uuid::Uuid, ChangeOp)> {
        self.store
            .changes_since(0, 1000)
            .await
            .unwrap()
            .into_iter()
            .filter(|change| change.entity == Entity::Setting)
            .map(|change| (change.entity, change.entity_id, change.op))
            .collect()
    }

    async fn row(&self) -> Option<StoredNotifications> {
        self.store.read().await.unwrap()
    }

    async fn version(&self) -> Option<Version> {
        self.row().await.map(|row| row.version)
    }

    async fn channels(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT channel FROM notification_secrets ORDER BY channel")
            .fetch_all(&self.raw)
            .await
            .unwrap()
    }

    async fn opened(&self, channel: RemoteChannel) -> Option<String> {
        self.vault
            .reveal_channel(channel)
            .await
            .unwrap()
            .map(|plaintext| String::from_utf8(plaintext.expose().to_vec()).unwrap())
    }

    async fn set(&self, channel: RemoteChannel) {
        self.service
            .set_secret(channel.as_str(), secret_of(channel), None)
            .await
            .unwrap();
    }
}

fn code(result: Result<(), AppError>) -> (&'static str, ErrorKind) {
    let error = result.unwrap_err();
    (error.code(), error.kind())
}

fn hero(on: bool) -> NotificationPatch {
    NotificationPatch {
        hero_image: Some(on),
        ..NotificationPatch::default()
    }
}

fn server(text: &str) -> NotificationPatch {
    NotificationPatch {
        ntfy: Some(NtfyPatch {
            server: Some(text.to_owned()),
            ..NtfyPatch::default()
        }),
        ..NotificationPatch::default()
    }
}

#[tokio::test]
async fn a_secret_is_sealed_for_its_channel_and_shows_in_the_state() {
    let f = fixture().await;
    for channel in [
        RemoteChannel::Telegram,
        RemoteChannel::Discord,
        RemoteChannel::Ntfy,
    ] {
        assert_eq!(f.opened(channel).await, None, "{channel:?}");
        f.set(channel).await;
        assert_eq!(
            f.opened(channel).await.as_deref(),
            Some(secret_of(channel)),
            "{channel:?}"
        );
    }
    assert_eq!(f.channels().await, ["discord", "ntfy", "telegram"]);
    let state = f.service.state().await.unwrap();
    assert!(state.saved, "a secret write saves the row");
    assert!(state.has_secret(RemoteChannel::Telegram));
    assert!(state.has_secret(RemoteChannel::Discord));
    assert!(state.has_secret(RemoteChannel::Ntfy));
    assert_eq!(f.row().await.unwrap().text, "{}");
    assert_eq!(f.feed().await.len(), 3, "one setting change per write");
}

#[tokio::test]
async fn a_value_loses_the_whitespace_around_it_and_a_second_set_replaces_the_first() {
    let f = fixture().await;
    f.service
        .set_secret("ntfy", &format!("  {NTFY_TOKEN}\n"), None)
        .await
        .unwrap();
    assert_eq!(
        f.opened(RemoteChannel::Ntfy).await.as_deref(),
        Some(NTFY_TOKEN)
    );
    f.service
        .set_secret("ntfy", OTHER_TOKEN, None)
        .await
        .unwrap();
    assert_eq!(
        f.opened(RemoteChannel::Ntfy).await.as_deref(),
        Some(OTHER_TOKEN)
    );
    assert_eq!(f.channels().await, ["ntfy"]);
    assert_eq!(f.version().await, Some(Version::INITIAL.next()));
}

#[tokio::test]
async fn the_plaintext_is_not_in_the_database_file() {
    let f = fixture().await;
    for channel in [
        RemoteChannel::Telegram,
        RemoteChannel::Discord,
        RemoteChannel::Ntfy,
    ] {
        f.set(channel).await;
    }
    let sealed: Vec<Vec<u8>> = sqlx::query_scalar("SELECT ciphertext FROM notification_secrets")
        .fetch_all(&f.raw)
        .await
        .unwrap();
    assert_eq!(sealed.len(), 3);
    for blob in sealed {
        for needle in [TELEGRAM_TOKEN, DISCORD_WEBHOOK, NTFY_TOKEN] {
            assert!(
                !blob
                    .windows(needle.len())
                    .any(|part| part == needle.as_bytes()),
                "{needle}"
            );
        }
    }
    let value: String =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'notifications'")
            .fetch_one(&f.raw)
            .await
            .unwrap();
    assert_eq!(value, "{}");
}

#[tokio::test]
async fn a_set_is_announced_after_it_is_committed() {
    let f = fixture().await;
    let mut seen = f.signal.subscribe();
    assert!(!seen.has_changed().unwrap());
    f.set(RemoteChannel::Discord).await;
    assert!(seen.has_changed().unwrap());
    let head = *seen.borrow_and_update();
    let changes = f.store.changes_since(0, 10).await.unwrap();
    assert_eq!(changes.last().map(|change| change.seq), Some(head));
    f.service.clear_secret("discord", None).await.unwrap();
    assert!(seen.has_changed().unwrap(), "a clear is announced too");
}

#[tokio::test]
async fn a_value_of_the_wrong_format_is_refused_naming_the_field_and_writes_nothing() {
    let f = fixture().await;
    let bad = [
        ("telegram", "SECRET-not-a-token"),
        (
            "discord",
            "https://discord.com.evil.example/api/webhooks/12345/SECRET-0123456789abcdef",
        ),
        ("ntfy", "SECRET with a space"),
        ("ntfy", ""),
    ];
    for (channel, value) in bad {
        let error = f
            .service
            .set_secret(channel, value, None)
            .await
            .unwrap_err();
        assert_eq!(
            (error.code(), error.kind()),
            ("notification-secret-invalid", ErrorKind::Invalid),
            "{channel}"
        );
        let fields: Vec<&str> = error
            .fields()
            .iter()
            .map(|field| field.field.as_str())
            .collect();
        assert_eq!(fields, ["value"], "{channel}");
        let shown = format!("{error:?} {error} {} {:?}", error.message(), error.fields());
        assert!(!shown.contains("SECRET"), "{shown}");
    }
    assert_eq!(f.channels().await, Vec::<String>::new());
    assert_eq!(
        f.row().await,
        None,
        "a refused value does not even save the row"
    );
    assert_eq!(f.feed().await, []);
    assert!(
        f.store.vault().await.unwrap().is_none(),
        "no vault was made for it"
    );
}

#[tokio::test]
async fn a_channel_that_does_not_exist_is_not_found_for_set_and_clear() {
    let f = fixture().await;
    for name in ["slack", "Ntfy", "", "ntfy/secret", "telegram "] {
        let set = f.service.set_secret(name, NTFY_TOKEN, None).await;
        assert_eq!(
            code(set),
            ("notification-channel-not-found", ErrorKind::NotFound),
            "{name:?}"
        );
        let clear = f.service.clear_secret(name, None).await;
        assert_eq!(
            code(clear),
            ("notification-channel-not-found", ErrorKind::NotFound),
            "{name:?}"
        );
    }
    assert_eq!(f.row().await, None);
    assert_eq!(f.feed().await, []);
}

/// Counts every call that reaches the settings row.
struct CountingSettings {
    store: Arc<Store>,
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl NotificationSettingsRepository for CountingSettings {
    async fn read(&self) -> Result<Option<StoredNotifications>, AppError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.store.read().await
    }

    async fn edit(
        &self,
        edit: &Edit<'_>,
        at: Timestamp,
    ) -> Result<(StoredNotifications, Option<Change>), AppError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.store.edit(edit, at).await
    }
}

#[tokio::test]
async fn a_refusal_comes_before_anything_is_read_sealed_or_looked_up() {
    let f = fixture().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let rows: Arc<dyn SecretRepository> = f.store.clone();
    let service = service_over(
        Arc::new(CountingSettings {
            store: f.store.clone(),
            calls: calls.clone(),
        }),
        &counted_vault(rows, &calls),
        &f.signal,
    );
    for (refusal, expected) in [
        (CommandRefusal::NeedsPerson, "command-change-needs-person"),
        (CommandRefusal::NeedsStepUp, "step-up-required"),
    ] {
        for (channel, value) in [
            ("telegram", TELEGRAM_TOKEN),
            ("slack", NTFY_TOKEN),
            ("discord", "not a webhook"),
        ] {
            let set = service.set_secret(channel, value, Some(refusal)).await;
            assert_eq!(code(set), (expected, ErrorKind::Forbidden), "{channel}");
            let clear = service.clear_secret(channel, Some(refusal)).await;
            assert_eq!(code(clear), (expected, ErrorKind::Forbidden), "{channel}");
        }
    }
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no read, seal or key lookup"
    );
    assert_eq!(f.channels().await, Vec::<String>::new());
    assert_eq!(f.row().await, None);
    assert_eq!(f.feed().await, []);
}

#[tokio::test]
async fn a_clear_removes_the_secret_and_moves_the_row_but_a_clear_of_nothing_writes_nothing() {
    let f = fixture().await;
    f.service.clear_secret("telegram", None).await.unwrap();
    assert_eq!(
        f.row().await,
        None,
        "clearing nothing does not save the row"
    );
    assert_eq!(f.feed().await, []);

    f.set(RemoteChannel::Telegram).await;
    f.set(RemoteChannel::Discord).await;
    let before = f.version().await;
    f.service.clear_secret("telegram", None).await.unwrap();
    assert_eq!(
        f.channels().await,
        ["discord"],
        "only that channel's secret goes"
    );
    assert_eq!(f.version().await, before.map(Version::next));
    assert_eq!(f.feed().await.len(), 3);

    let again = f.version().await;
    f.service.clear_secret("telegram", None).await.unwrap();
    assert_eq!(f.version().await, again, "the second clear changed nothing");
    assert_eq!(f.feed().await.len(), 3);
    assert!(
        !f.service
            .state()
            .await
            .unwrap()
            .has_secret(RemoteChannel::Telegram)
    );
}

/// Applies a patch once, right after the settings row was read.
struct PatchAfterRead {
    store: Arc<Store>,
    patcher: Arc<NotificationSettingsService>,
    patch: NotificationPatch,
    done: AtomicBool,
}

#[async_trait]
impl NotificationSettingsRepository for PatchAfterRead {
    async fn read(&self) -> Result<Option<StoredNotifications>, AppError> {
        let row = self.store.read().await?;
        if !self.done.swap(true, Ordering::SeqCst) {
            self.patcher.patch(&self.patch, PERSON).await?;
        }
        Ok(row)
    }

    async fn edit(
        &self,
        edit: &Edit<'_>,
        at: Timestamp,
    ) -> Result<(StoredNotifications, Option<Change>), AppError> {
        self.store.edit(edit, at).await
    }
}

fn racing(f: &Fixture, patch: NotificationPatch) -> Arc<NotificationSettingsService> {
    service_over(
        Arc::new(PatchAfterRead {
            store: f.store.clone(),
            patcher: f.service.clone(),
            patch,
            done: AtomicBool::new(false),
        }),
        &f.vault,
        &f.signal,
    )
}

fn conflict(result: Result<(), AppError>) {
    let error = result.unwrap_err();
    assert_eq!(
        (error.code(), error.kind()),
        ("version-conflict", ErrorKind::Conflict)
    );
    assert_eq!(
        error.message(),
        "the notification settings changed meanwhile; try again"
    );
}

#[tokio::test]
async fn a_patch_between_the_version_read_and_the_write_makes_the_set_a_conflict_and_stores_nothing()
 {
    let f = fixture().await;
    f.service.patch(&hero(false), PERSON).await.unwrap();
    f.service.patch(&hero(true), PERSON).await.unwrap();
    let before = f.version().await;
    let racing = racing(&f, hero(false));
    conflict(racing.set_secret("telegram", TELEGRAM_TOKEN, None).await);
    assert_eq!(f.channels().await, Vec::<String>::new());
    assert_eq!(
        f.version().await,
        before.map(Version::next),
        "only the patch moved the row"
    );
    assert!(
        !f.service.state().await.unwrap().settings.hero_image,
        "the patch stays"
    );
    assert_eq!(f.feed().await.len(), 3);

    f.service
        .set_secret("telegram", TELEGRAM_TOKEN, None)
        .await
        .unwrap();
    assert_eq!(
        f.channels().await,
        ["telegram"],
        "a retry after the conflict succeeds"
    );
}

#[tokio::test]
async fn a_patch_that_creates_the_row_between_a_read_of_no_row_and_the_write_is_a_conflict() {
    let f = fixture().await;
    assert_eq!(f.row().await, None);
    let racing = racing(&f, hero(true));
    conflict(racing.set_secret("discord", DISCORD_WEBHOOK, None).await);
    assert_eq!(f.channels().await, Vec::<String>::new());
    assert_eq!(f.version().await, Some(Version::INITIAL));
}

#[tokio::test]
async fn an_ntfy_token_set_while_the_server_changes_is_not_kept_for_the_new_server() {
    let f = fixture().await;
    f.service.patch(&hero(true), PERSON).await.unwrap();
    let racing = racing(&f, server("https://ntfy.example.org"));
    conflict(racing.set_secret("ntfy", NTFY_TOKEN, None).await);
    assert_eq!(
        f.channels().await,
        Vec::<String>::new(),
        "no token for the new server"
    );
    assert_eq!(
        f.service.state().await.unwrap().settings.ntfy.server,
        "https://ntfy.example.org"
    );
}

#[tokio::test]
async fn a_patch_between_the_version_read_and_the_delete_makes_the_clear_a_conflict_and_keeps_the_secret()
 {
    let f = fixture().await;
    f.set(RemoteChannel::Telegram).await;
    let racing = racing(&f, hero(true));
    conflict(racing.clear_secret("telegram", None).await);
    assert_eq!(f.channels().await, ["telegram"]);
    assert_eq!(
        f.opened(RemoteChannel::Telegram).await.as_deref(),
        Some(TELEGRAM_TOKEN)
    );
    assert!(
        f.service.state().await.unwrap().settings.hero_image,
        "the patch stays"
    );
}

#[tokio::test]
async fn a_clear_of_a_secret_that_is_not_there_is_done_even_when_a_patch_races_it() {
    let f = fixture().await;
    f.set(RemoteChannel::Discord).await;
    let before = f.version().await;
    let racing = racing(&f, hero(true));
    racing
        .clear_secret("telegram", None)
        .await
        .expect("with no secret there is nothing the patch could have outdated");
    assert_eq!(
        f.version().await,
        before.map(Version::next),
        "only the patch moved the row"
    );
    assert_eq!(f.channels().await, ["discord"], "the other secret stays");
    assert_eq!(f.feed().await.len(), 2);
}

#[tokio::test]
async fn a_key_this_machine_does_not_have_refuses_the_set_but_not_the_clear() {
    let f = fixture().await;
    f.set(RemoteChannel::Telegram).await;
    let forgetful = memory_vault(f.store.clone());
    let service = service_over(f.store.clone(), &forgetful, &f.signal);

    let error = service
        .set_secret("discord", DISCORD_WEBHOOK, None)
        .await
        .unwrap_err();
    assert_eq!(
        (error.code(), error.kind()),
        ("secret-key-missing", ErrorKind::Unavailable)
    );
    assert_eq!(f.channels().await, ["telegram"], "nothing was stored");

    service.clear_secret("telegram", None).await.unwrap();
    assert_eq!(
        f.channels().await,
        Vec::<String>::new(),
        "a clear needs no key"
    );
}

#[tokio::test]
async fn an_unreachable_key_store_fails_the_set_and_changes_nothing() {
    let f = fixture().await;
    let rows: Arc<dyn SecretRepository> = f.store.clone();
    let vault = Arc::new(SecretVault::new(
        rows,
        Arc::new(SecretStoreKeys::new(Arc::new(FailingSecretStore))),
        Arc::new(SystemClock),
    ));
    let service = service_over(f.store.clone(), &vault, &f.signal);
    let error = service
        .set_secret("ntfy", NTFY_TOKEN, None)
        .await
        .unwrap_err();
    assert_eq!(
        (error.code(), error.kind()),
        ("secret-store-failed", ErrorKind::Unavailable)
    );
    assert!(!error.message().contains(NTFY_TOKEN));
    assert_eq!(f.channels().await, Vec::<String>::new());
    assert_eq!(f.row().await, None);
    assert!(f.store.vault().await.unwrap().is_none());
}

/// Misbehaves once on a channel secret put: resets the vault first, or answers `answer` unwritten.
struct FaultyPut {
    inner: Arc<Store>,
    rival: Option<Arc<SecretVault>>,
    answer: Option<ChannelSecretWrite>,
    done: AtomicBool,
}

#[async_trait]
impl SecretRepository for FaultyPut {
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
        if !self.done.swap(true, Ordering::SeqCst) {
            if let Some(rival) = &self.rival {
                rival.reset(&[]).await?.unwrap();
            }
            if let Some(answer) = &self.answer {
                return Ok(answer.clone());
            }
        }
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
async fn a_set_sealed_before_a_reset_is_a_conflict_and_stores_nothing() {
    let f = fixture().await;
    let repository = Arc::new(FaultyPut {
        inner: f.store.clone(),
        rival: Some(memory_vault(f.store.clone())),
        answer: None,
        done: AtomicBool::new(false),
    });
    let keys: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());
    let vault = Arc::new(SecretVault::new(
        repository,
        Arc::new(SecretStoreKeys::new(keys)),
        Arc::new(SystemClock),
    ));
    let service = service_over(f.store.clone(), &vault, &f.signal);
    let error = service
        .set_secret("discord", DISCORD_WEBHOOK, None)
        .await
        .unwrap_err();
    assert_eq!(
        (error.code(), error.kind()),
        ("secret-vault-changed", ErrorKind::Conflict)
    );
    assert_eq!(f.channels().await, Vec::<String>::new());
}

#[tokio::test]
async fn a_store_that_finds_no_secret_after_a_put_is_an_internal_error_not_a_conflict() {
    let f = fixture().await;
    let repository = Arc::new(FaultyPut {
        inner: f.store.clone(),
        rival: None,
        answer: Some(ChannelSecretWrite::Absent),
        done: AtomicBool::new(false),
    });
    let keys: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());
    let vault = Arc::new(SecretVault::new(
        repository,
        Arc::new(SecretStoreKeys::new(keys)),
        Arc::new(SystemClock),
    ));
    let service = service_over(f.store.clone(), &vault, &f.signal);
    let error = service
        .set_secret("discord", DISCORD_WEBHOOK, None)
        .await
        .unwrap_err();
    assert_eq!(
        (error.code(), error.kind()),
        ("internal", ErrorKind::Internal),
        "a put cannot find nothing; a retry would not help"
    );
    assert!(!error.message().contains(DISCORD_WEBHOOK));
}
#[tokio::test]
async fn a_secret_of_the_wrong_size_is_refused_before_a_key_is_looked_for_or_made() {
    let f = fixture().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let rows: Arc<dyn SecretRepository> = f.store.clone();
    let vault = counted_vault(rows, &calls);
    for plaintext in [Vec::new(), vec![b'a'; MAX_PLAINTEXT_LEN + 1]] {
        let error = vault
            .put_channel(RemoteChannel::Ntfy, &plaintext, None)
            .await
            .unwrap_err();
        assert_eq!(
            (error.code(), error.kind()),
            ("secret-size", ErrorKind::Invalid)
        );
        let error = vault
            .seal(
                Id::from_uuid(uuid::Uuid::from_u128(1)),
                AccountKind::Claude,
                SecretPurpose::RunToken,
                &plaintext,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "secret-size");
    }
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no database or key store call"
    );
    assert!(f.store.vault().await.unwrap().is_none());
}

#[tokio::test]
async fn asking_whether_a_channel_has_a_secret_does_not_read_its_ciphertext() {
    let f = fixture().await;
    sqlx::query(
        "INSERT INTO notification_secrets
           (channel, key_version, nonce, ciphertext, created_at, updated_at)
         VALUES ('telegram', 4294967296, zeroblob(24), zeroblob(20), 1, 1)",
    )
    .execute(&f.raw)
    .await
    .unwrap();
    assert!(
        f.store
            .get_channel_secret(RemoteChannel::Telegram)
            .await
            .is_err(),
        "reading this row fails, so only a read that skips it can answer"
    );
    assert!(f.vault.has_channel(RemoteChannel::Telegram).await.unwrap());
    assert!(!f.vault.has_channel(RemoteChannel::Discord).await.unwrap());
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
async fn no_secret_shows_in_a_log_an_error_a_debug_output_or_the_feed() {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let f = fixture().await;
    let mut shown: Vec<String> = Vec::new();
    for channel in [
        RemoteChannel::Telegram,
        RemoteChannel::Discord,
        RemoteChannel::Ntfy,
    ] {
        f.set(channel).await;
        let state = f.service.state().await.unwrap();
        shown.push(format!("{state:?}"));
    }
    let refused = f
        .service
        .set_secret("telegram", "SECRET-bad-value", None)
        .await
        .unwrap_err();
    shown.push(format!("{refused:?} {refused}"));
    let forgetful = service_over(f.store.clone(), &memory_vault(f.store.clone()), &f.signal);
    let missing = forgetful
        .set_secret("ntfy", OTHER_TOKEN, None)
        .await
        .unwrap_err();
    shown.push(format!("{missing:?} {missing}"));
    for change in f.store.changes_since(0, 100).await.unwrap() {
        shown.push(format!("{change:?}"));
    }
    f.service.clear_secret("ntfy", None).await.unwrap();

    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    for text in [&logs, &shown.join(" ")] {
        for needle in [
            TELEGRAM_TOKEN,
            DISCORD_WEBHOOK,
            NTFY_TOKEN,
            OTHER_TOKEN,
            "SECRET-bad-value",
            "ABCdefGHIjklMNOpqrSTUvwxYZ",
            "AbCdEfGhIjKlMnOpQrStUvWxYz",
        ] {
            assert!(!text.contains(needle), "{needle}");
        }
    }
    assert_eq!(
        f.feed()
            .await
            .iter()
            .map(|(_, id, _)| *id)
            .collect::<Vec<_>>(),
        vec![NOTIFICATIONS_FEED_ID; 4]
    );
}
