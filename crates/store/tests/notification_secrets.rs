#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nullradix_app::notification_settings::NOTIFICATIONS_FEED_ID;
use nullradix_app::secrets::MemorySecretStore;
use nullradix_app::secrets::repository::{
    ChannelSecretWrite, SecretRepository, StoredSecret, VaultInit, VaultRecord, VaultReset,
};
use nullradix_app::secrets::service::SecretVault;
use nullradix_app::secrets::vault::{
    KeyVersion, MAX_PLAINTEXT_LEN, NONCE_LEN, Sealed, SecretPurpose, SecretStoreKeys, VAULT_ID_LEN,
    VaultId,
};
use nullradix_app::{Change, ChangeFeed, ChangeOp, Entity, SystemClock};
use nullradix_domain::{Account, AccountKind, Id, RemoteChannel, Timestamp, Version};
use nullradix_store::Store;
use sqlx::SqlitePool;
use sqlx::sqlite::SqliteConnectOptions;
use uuid::Uuid;

const TOKEN: &[u8] = b"123456789:AAH-telegram-bot-token-0123456789abcdef";
const TELEGRAM: RemoteChannel = RemoteChannel::Telegram;
const DISCORD: RemoteChannel = RemoteChannel::Discord;

struct Env {
    _dir: nullradix_testkit::TestDir,
    path: PathBuf,
    store: Arc<Store>,
    raw: SqlitePool,
}

fn at(millis: i64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn record(byte: u8, millis: i64) -> VaultRecord {
    VaultRecord {
        vault_id: VaultId::new([byte; VAULT_ID_LEN]),
        key_version: KeyVersion::FIRST,
        canary: Sealed::new([byte; NONCE_LEN], vec![byte; 22]),
        created_at: at(millis),
    }
}

fn vault_id() -> VaultId {
    VaultId::new([7; VAULT_ID_LEN])
}

fn secret(byte: u8) -> StoredSecret {
    StoredSecret {
        key_version: KeyVersion::FIRST,
        sealed: Sealed::new([byte; NONCE_LEN], vec![byte; 30]),
    }
}

/// A database whose vault row is a plain record; no data key belongs to it.
async fn env() -> Env {
    let env = bare_env().await;
    env.store.init_vault(&record(7, 1)).await.unwrap();
    env
}

/// A database without a vault row, for the service to create its own.
async fn bare_env() -> Env {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    Env {
        _dir: dir,
        path,
        store,
        raw,
    }
}

fn applied(write: ChannelSecretWrite) -> Change {
    match write {
        ChannelSecretWrite::Applied(change) => change,
        other => panic!("not applied: {other:?}"),
    }
}

async fn put(
    env: &Env,
    channel: RemoteChannel,
    byte: u8,
    expected: Option<Version>,
    millis: i64,
) -> ChannelSecretWrite {
    env.store
        .put_channel_secret(channel, &secret(byte), &vault_id(), expected, at(millis))
        .await
        .unwrap()
}

async fn remove(
    env: &Env,
    channel: RemoteChannel,
    expected: Option<Version>,
    millis: i64,
) -> ChannelSecretWrite {
    env.store
        .delete_channel_secret(channel, expected, at(millis))
        .await
        .unwrap()
}

/// Version, value and time of the `notifications` settings row.
async fn settings(env: &Env) -> Option<(i64, String, i64)> {
    sqlx::query_as("SELECT version, value, updated_at FROM settings WHERE key = 'notifications'")
        .fetch_optional(&env.raw)
        .await
        .unwrap()
}

async fn rows(env: &Env) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM notification_secrets")
        .fetch_one(&env.raw)
        .await
        .unwrap()
}

async fn feed(env: &Env) -> Vec<Change> {
    env.store.changes_since(0, 100).await.unwrap()
}

async fn setting_changes(env: &Env) -> Vec<Change> {
    feed(env)
        .await
        .into_iter()
        .filter(|change| change.entity == Entity::Setting)
        .collect()
}

async fn refused(env: &Env, sql: &str) -> bool {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(&env.raw)
        .await
        .is_err()
}

fn row_sql(channel: &str, nonce_len: usize, ciphertext_len: usize, key_version: i64) -> String {
    format!(
        "INSERT INTO notification_secrets
           (channel, key_version, nonce, ciphertext, created_at, updated_at)
         VALUES ('{channel}', {key_version}, zeroblob({nonce_len}), zeroblob({ciphertext_len}), 1, 1)"
    )
}

#[tokio::test]
async fn the_table_refuses_an_unknown_channel_and_bad_sizes() {
    let env = env().await;
    assert!(refused(&env, &row_sql("slack", 24, 30, 1)).await);
    assert!(refused(&env, &row_sql("Telegram", 24, 30, 1)).await);
    assert!(refused(&env, &row_sql("telegram", 23, 30, 1)).await);
    assert!(refused(&env, &row_sql("telegram", 24, 16, 1)).await);
    assert!(refused(&env, &row_sql("telegram", 24, 8209, 1)).await);
    assert!(refused(&env, &row_sql("telegram", 24, 30, 0)).await);
    assert!(!refused(&env, &row_sql("telegram", 24, 17, 1)).await);
    assert!(!refused(&env, &row_sql("ntfy", 24, 8208, 1)).await);
    assert!(refused(&env, &row_sql("telegram", 24, 30, 1)).await);
}

#[tokio::test]
async fn a_put_is_read_back_per_channel() {
    let env = env().await;
    assert!(
        env.store
            .get_channel_secret(TELEGRAM)
            .await
            .unwrap()
            .is_none()
    );
    applied(put(&env, TELEGRAM, 1, None, 10).await);
    assert_eq!(
        env.store.get_channel_secret(TELEGRAM).await.unwrap(),
        Some(secret(1))
    );
    assert!(
        env.store
            .get_channel_secret(DISCORD)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(env.store.channel_secrets().await.unwrap(), [TELEGRAM]);
    applied(put(&env, DISCORD, 2, Some(Version::INITIAL), 11).await);
    let mut channels = env.store.channel_secrets().await.unwrap();
    channels.sort_by_key(|channel| channel.as_str());
    assert_eq!(channels, [DISCORD, TELEGRAM]);
}

#[tokio::test]
async fn a_second_put_replaces_the_secret_and_keeps_its_creation_time() {
    let env = env().await;
    applied(put(&env, TELEGRAM, 1, None, 10).await);
    applied(put(&env, TELEGRAM, 2, Some(Version::INITIAL), 20).await);
    assert_eq!(
        env.store.get_channel_secret(TELEGRAM).await.unwrap(),
        Some(secret(2))
    );
    let times: (i64, i64) =
        sqlx::query_as("SELECT created_at, updated_at FROM notification_secrets")
            .fetch_one(&env.raw)
            .await
            .unwrap();
    assert_eq!(times, (10, 20));
}

#[tokio::test]
async fn a_put_with_a_stale_version_writes_nothing() {
    let env = env().await;
    let before = feed(&env).await.len();
    for expected in [Some(Version::INITIAL), Some(Version::from_stored(5))] {
        assert_eq!(
            put(&env, TELEGRAM, 1, expected, 10).await,
            ChannelSecretWrite::Stale
        );
    }
    assert_eq!(rows(&env).await, 0);
    assert_eq!(settings(&env).await, None);
    assert_eq!(feed(&env).await.len(), before);

    applied(put(&env, TELEGRAM, 1, None, 10).await);
    for expected in [None, Some(Version::from_stored(2))] {
        assert_eq!(
            put(&env, TELEGRAM, 2, expected, 20).await,
            ChannelSecretWrite::Stale
        );
    }
    assert_eq!(
        env.store.get_channel_secret(TELEGRAM).await.unwrap(),
        Some(secret(1))
    );
    assert_eq!(settings(&env).await.unwrap().0, 1);
    assert_eq!(setting_changes(&env).await.len(), 1);
}

#[tokio::test]
async fn a_put_that_read_the_row_before_another_write_is_stale() {
    let env = env().await;
    let read = None;
    applied(put(&env, DISCORD, 1, read, 10).await);
    assert_eq!(
        put(&env, TELEGRAM, 2, read, 20).await,
        ChannelSecretWrite::Stale
    );
    assert!(
        env.store
            .get_channel_secret(TELEGRAM)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_put_on_a_replaced_vault_changes_nothing() {
    let env = env().await;
    env.store.reset_vault(&record(8, 5), &[]).await.unwrap();
    assert_eq!(
        put(&env, TELEGRAM, 1, None, 10).await,
        ChannelSecretWrite::VaultChanged
    );
    assert_eq!(rows(&env).await, 0);
    assert_eq!(settings(&env).await, None);
    assert_eq!(setting_changes(&env).await.len(), 0);
}

#[tokio::test]
async fn a_put_creates_the_settings_row_and_each_write_bumps_it() {
    let env = env().await;
    let first = applied(put(&env, TELEGRAM, 1, None, 10).await);
    assert_eq!(settings(&env).await, Some((1, "{}".to_owned(), 10)));
    let second = applied(put(&env, DISCORD, 2, Some(Version::INITIAL), 20).await);
    assert_eq!(settings(&env).await, Some((2, "{}".to_owned(), 20)));
    let third = applied(remove(&env, TELEGRAM, Some(Version::from_stored(2)), 30).await);
    assert_eq!(settings(&env).await, Some((3, "{}".to_owned(), 30)));

    let recorded = setting_changes(&env).await;
    assert_eq!(recorded, [first, second, third]);
    for change in &recorded {
        assert_eq!(change.entity_id, NOTIFICATIONS_FEED_ID);
        assert_eq!(change.op, ChangeOp::Update);
    }
    assert_eq!(
        recorded.iter().map(|change| change.at).collect::<Vec<_>>(),
        [at(10), at(20), at(30)]
    );
}

#[tokio::test]
async fn a_write_keeps_the_stored_settings_value() {
    let env = env().await;
    sqlx::query(
        "INSERT INTO settings (key, value, version, updated_at)
         VALUES ('notifications', '{\"delivery\":\"off\"}', 4, 1)",
    )
    .execute(&env.raw)
    .await
    .unwrap();
    applied(put(&env, TELEGRAM, 1, Some(Version::from_stored(4)), 10).await);
    assert_eq!(
        settings(&env).await,
        Some((5, "{\"delivery\":\"off\"}".to_owned(), 10))
    );
    applied(remove(&env, TELEGRAM, Some(Version::from_stored(5)), 20).await);
    assert_eq!(
        settings(&env).await,
        Some((6, "{\"delivery\":\"off\"}".to_owned(), 20))
    );
}

#[tokio::test]
async fn the_settings_row_of_the_interface_is_left_alone() {
    let env = env().await;
    sqlx::query(
        "INSERT INTO settings (key, value, version, updated_at) VALUES ('interface', '{}', 3, 1)",
    )
    .execute(&env.raw)
    .await
    .unwrap();
    applied(put(&env, TELEGRAM, 1, None, 10).await);
    let interface: (i64, i64) =
        sqlx::query_as("SELECT version, updated_at FROM settings WHERE key = 'interface'")
            .fetch_one(&env.raw)
            .await
            .unwrap();
    assert_eq!(interface, (3, 1));
}

#[tokio::test]
async fn a_delete_removes_the_secret_and_records_one_change() {
    let env = env().await;
    applied(put(&env, TELEGRAM, 1, None, 10).await);
    let before = setting_changes(&env).await.len();
    let change = applied(remove(&env, TELEGRAM, Some(Version::INITIAL), 20).await);
    assert!(
        env.store
            .get_channel_secret(TELEGRAM)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(setting_changes(&env).await.len(), before + 1);
    assert_eq!(setting_changes(&env).await.last(), Some(&change));
}

#[tokio::test]
async fn a_delete_with_a_stale_version_keeps_the_secret() {
    let env = env().await;
    applied(put(&env, TELEGRAM, 1, None, 10).await);
    for expected in [None, Some(Version::from_stored(2))] {
        assert_eq!(
            remove(&env, TELEGRAM, expected, 20).await,
            ChannelSecretWrite::Stale
        );
    }
    assert_eq!(rows(&env).await, 1);
    assert_eq!(settings(&env).await.unwrap().0, 1);
}

#[tokio::test]
async fn a_delete_of_an_absent_secret_writes_nothing() {
    let env = env().await;
    assert_eq!(
        remove(&env, TELEGRAM, None, 10).await,
        ChannelSecretWrite::Absent
    );
    assert_eq!(settings(&env).await, None);
    assert_eq!(setting_changes(&env).await.len(), 0);

    applied(put(&env, DISCORD, 1, None, 20).await);
    let before = feed(&env).await.len();
    assert_eq!(
        remove(&env, TELEGRAM, Some(Version::INITIAL), 30).await,
        ChannelSecretWrite::Absent
    );
    assert_eq!(settings(&env).await, Some((1, "{}".to_owned(), 20)));
    assert_eq!(feed(&env).await.len(), before);
    assert_eq!(rows(&env).await, 1);
}

#[tokio::test]
async fn a_reset_deletes_the_channel_secrets_and_moves_the_settings_row() {
    let env = env().await;
    applied(put(&env, TELEGRAM, 1, None, 10).await);
    applied(put(&env, DISCORD, 2, Some(Version::INITIAL), 20).await);
    let before = setting_changes(&env).await.len();

    let VaultReset::Done(changes) = env.store.reset_vault(&record(8, 50), &[]).await.unwrap()
    else {
        panic!("the reset was refused");
    };
    assert_eq!(rows(&env).await, 0);
    assert!(env.store.channel_secrets().await.unwrap().is_empty());
    assert_eq!(settings(&env).await, Some((3, "{}".to_owned(), 50)));
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].entity, Entity::Setting);
    assert_eq!(changes[0].entity_id, NOTIFICATIONS_FEED_ID);
    assert_eq!(changes[0].op, ChangeOp::Update);
    let recorded = setting_changes(&env).await;
    assert_eq!(recorded.len(), before + 1);
    assert_eq!(recorded.last(), changes.first());
    assert_eq!(
        env.store.vault().await.unwrap().unwrap().vault_id,
        record(8, 50).vault_id
    );
}

#[tokio::test]
async fn a_reset_without_channel_secrets_leaves_the_settings_row() {
    let env = env().await;
    sqlx::query(
        "INSERT INTO settings (key, value, version, updated_at)
         VALUES ('notifications', '{}', 4, 1)",
    )
    .execute(&env.raw)
    .await
    .unwrap();
    let VaultReset::Done(changes) = env.store.reset_vault(&record(8, 50), &[]).await.unwrap()
    else {
        panic!("the reset was refused");
    };
    assert!(changes.is_empty());
    assert_eq!(settings(&env).await, Some((4, "{}".to_owned(), 1)));
    assert_eq!(setting_changes(&env).await.len(), 0);
}

#[tokio::test]
async fn a_channel_secret_alone_counts_as_a_stored_secret() {
    let env = env().await;
    assert!(!env.store.has_any_secret().await.unwrap());
    applied(put(&env, TELEGRAM, 1, None, 10).await);
    assert!(env.store.has_any_secret().await.unwrap());
    applied(remove(&env, TELEGRAM, Some(Version::INITIAL), 20).await);
    assert!(!env.store.has_any_secret().await.unwrap());
}

#[tokio::test]
async fn a_channel_secret_without_a_vault_row_blocks_a_new_vault() {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Store::open(&path).await.unwrap();
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(row_sql("ntfy", 24, 30, 1)))
        .execute(&raw)
        .await
        .unwrap();
    assert!(store.vault().await.unwrap().is_none());
    assert_eq!(
        store.init_vault(&record(9, 1)).await.unwrap(),
        VaultInit::SecretsWithoutVault
    );
    assert!(store.vault().await.unwrap().is_none());
}

fn vault_over(env: &Env) -> Arc<SecretVault> {
    Arc::new(SecretVault::new(
        env.store.clone(),
        Arc::new(SecretStoreKeys::new(Arc::new(MemorySecretStore::new()))),
        Arc::new(SystemClock),
    ))
}

fn file_bytes(path: &Path) -> Vec<u8> {
    let mut bytes = std::fs::read(path).unwrap_or_default();
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    bytes.extend(std::fs::read(PathBuf::from(wal)).unwrap_or_default());
    bytes
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[tokio::test]
async fn the_service_seals_a_channel_secret_and_reveals_it_again() {
    let env = bare_env().await;
    let vault = vault_over(&env);
    let written = vault.put_channel(TELEGRAM, TOKEN, None).await.unwrap();
    applied(written);
    assert!(vault.has_channel(TELEGRAM).await.unwrap());
    assert!(!vault.has_channel(DISCORD).await.unwrap());
    assert_eq!(vault.channels().await.unwrap(), [TELEGRAM]);
    let revealed = vault.reveal_channel(TELEGRAM).await.unwrap().unwrap();
    assert_eq!(revealed.expose(), TOKEN);
    assert!(vault.reveal_channel(DISCORD).await.unwrap().is_none());
    applied(
        vault
            .delete_channel(TELEGRAM, Some(Version::INITIAL))
            .await
            .unwrap(),
    );
    assert!(vault.reveal_channel(TELEGRAM).await.unwrap().is_none());
}

#[tokio::test]
async fn the_plaintext_is_not_in_the_database_file() {
    let env = bare_env().await;
    let vault = vault_over(&env);
    applied(vault.put_channel(TELEGRAM, TOKEN, None).await.unwrap());
    let stored = env
        .store
        .get_channel_secret(TELEGRAM)
        .await
        .unwrap()
        .unwrap();
    let nonce = *stored.sealed.nonce();
    env.raw.close().await;
    env.store.close().await;
    let bytes = file_bytes(&env.path);
    assert!(contains(&bytes, &nonce), "the sealed row is in the file");
    assert!(!contains(&bytes, TOKEN));
    assert!(!contains(&bytes, b"AAH-telegram-bot-token"));
}

#[tokio::test]
async fn a_channel_secret_needs_one_to_the_cap_bytes() {
    let env = bare_env().await;
    let vault = vault_over(&env);
    let code = |result: Result<ChannelSecretWrite, nullradix_app::AppError>| {
        result.unwrap_err().code().to_owned()
    };
    assert_eq!(
        code(vault.put_channel(DISCORD, b"", None).await),
        "secret-size"
    );
    let too_long = vec![b'a'; MAX_PLAINTEXT_LEN + 1];
    assert_eq!(
        code(vault.put_channel(DISCORD, &too_long, None).await),
        "secret-size"
    );
    assert_eq!(rows(&env).await, 0);
    assert!(env.store.vault().await.unwrap().is_none());
    let longest = vec![b'a'; MAX_PLAINTEXT_LEN];
    applied(vault.put_channel(DISCORD, &longest, None).await.unwrap());
    assert_eq!(
        vault
            .reveal_channel(DISCORD)
            .await
            .unwrap()
            .unwrap()
            .expose(),
        longest
    );
}

#[tokio::test]
async fn an_account_secret_moved_into_the_channel_table_does_not_open() {
    let env = bare_env().await;
    let vault = vault_over(&env);
    let account = Id::<Account>::from_uuid(Uuid::from_u128(1));
    let sealed = vault
        .seal(account, AccountKind::Claude, SecretPurpose::RunToken, TOKEN)
        .await
        .unwrap();
    let vault_id = env.store.vault().await.unwrap().unwrap().vault_id;
    applied(
        env.store
            .put_channel_secret(TELEGRAM, &sealed, &vault_id, None, at(10))
            .await
            .unwrap(),
    );
    let error = vault.reveal_channel(TELEGRAM).await.unwrap_err();
    assert_eq!(error.code(), "secret-unauthentic");
}

#[tokio::test]
async fn a_channel_secret_copied_to_another_channel_does_not_open() {
    let env = bare_env().await;
    let vault = vault_over(&env);
    applied(vault.put_channel(TELEGRAM, TOKEN, None).await.unwrap());
    sqlx::query(
        "INSERT INTO notification_secrets
           (channel, key_version, nonce, ciphertext, created_at, updated_at)
         SELECT 'discord', key_version, nonce, ciphertext, created_at, updated_at
         FROM notification_secrets WHERE channel = 'telegram'",
    )
    .execute(&env.raw)
    .await
    .unwrap();
    assert!(vault.reveal_channel(TELEGRAM).await.unwrap().is_some());
    let error = vault.reveal_channel(DISCORD).await.unwrap_err();
    assert_eq!(error.code(), "secret-unauthentic");
}

#[tokio::test]
async fn a_put_through_the_service_after_a_reset_is_stale_on_the_old_version() {
    let env = bare_env().await;
    let vault = vault_over(&env);
    applied(vault.put_channel(TELEGRAM, TOKEN, None).await.unwrap());
    let reset = vault.reset(&[]).await.unwrap();
    assert!(reset.is_some());
    assert!(vault.channels().await.unwrap().is_empty());
    assert_eq!(
        vault
            .put_channel(TELEGRAM, TOKEN, Some(Version::INITIAL))
            .await
            .unwrap(),
        ChannelSecretWrite::Stale
    );
    applied(
        vault
            .put_channel(TELEGRAM, TOKEN, Some(Version::from_stored(2)))
            .await
            .unwrap(),
    );
}
