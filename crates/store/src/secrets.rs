use async_trait::async_trait;
use nullradix_app::notification_settings::{NOTIFICATIONS_FEED_ID, NOTIFICATIONS_KEY};
use nullradix_app::secrets::repository::{
    ChannelSecretWrite, LegacyToken, SecretRepository, SecretWrite, StoredSecret, VaultInit,
    VaultRecord, VaultReset,
};
use nullradix_app::secrets::vault::{
    KeyVersion, NONCE_LEN, Sealed, SecretPurpose, VAULT_ID_LEN, VaultId,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{Account, Id, RemoteChannel, Timestamp, Version};
use sqlx::SqliteConnection;
use std::str::FromStr;
use uuid::Uuid;

use crate::error::database;
use crate::{Store, StoreError, accounts, change_feed};

/// Writes version, time and token reference of `next` at version `expected`; `Some` is the refusal.
async fn move_account(
    connection: &mut SqliteConnection,
    next: &Account,
    expected: Version,
) -> Result<Option<SecretWrite>, AppError> {
    let id = next.id().as_uuid();
    let version = next.version().value();
    let updated_at = next.updated_at().as_millis();
    let expected = expected.value();
    let moved = sqlx::query!(
        "UPDATE claude_accounts SET version = ?, updated_at = ?, token_secret_ref = ?
         WHERE id = ? AND version = ?",
        version,
        updated_at,
        next.token_ref(),
        id,
        expected,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    if moved.rows_affected() == 1 {
        return Ok(None);
    }
    let exists = sqlx::query_scalar!("SELECT 1 FROM claude_accounts WHERE id = ?", id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(database)?;
    Ok(Some(if exists.is_some() {
        SecretWrite::Stale
    } else {
        SecretWrite::NoAccount
    }))
}

async fn record_update(
    connection: &mut SqliteConnection,
    next: &Account,
) -> Result<Change, AppError> {
    Ok(change_feed::record(
        connection,
        Entity::Account,
        next.id().as_uuid(),
        ChangeOp::Update,
        next.updated_at(),
    )
    .await?)
}

async fn write_vault(
    connection: &mut SqliteConnection,
    record: &VaultRecord,
) -> Result<(), AppError> {
    let vault_id = record.vault_id.as_bytes().as_slice();
    let key_version = i64::from(record.key_version.get());
    let nonce = record.canary.nonce().as_slice();
    let canary = record.canary.ciphertext();
    let created_at = record.created_at.as_millis();
    sqlx::query!(
        "INSERT INTO secret_vault (id, vault_id, key_version, canary_nonce, canary, created_at)
         VALUES (1, ?, ?, ?, ?, ?)",
        vault_id,
        key_version,
        nonce,
        canary,
        created_at,
    )
    .execute(connection)
    .await
    .map_err(database)?;
    Ok(())
}

fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("invalid stored secret {what}"))
}

/// Whether `vault_id` is the vault row of the database.
async fn is_current(
    connection: &mut SqliteConnection,
    vault_id: &VaultId,
) -> Result<bool, AppError> {
    let vault_id = vault_id.as_bytes().as_slice();
    let found = sqlx::query_scalar!(
        "SELECT 1 FROM secret_vault WHERE id = 1 AND vault_id = ?",
        vault_id,
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    Ok(found.is_some())
}

async fn any_secret(connection: &mut SqliteConnection) -> Result<bool, AppError> {
    let found = sqlx::query_scalar!(
        "SELECT 1 FROM account_secrets UNION ALL SELECT 1 FROM notification_secrets LIMIT 1"
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    Ok(found.is_some())
}

/// Whether the `notifications` settings row stands at `expected`; none for no row.
async fn settings_at(
    connection: &mut SqliteConnection,
    expected: Option<Version>,
) -> Result<bool, AppError> {
    let stored = sqlx::query_scalar!(
        "SELECT version FROM settings WHERE key = ?",
        NOTIFICATIONS_KEY
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    Ok(stored.map(Version::from_stored) == expected)
}

/// Inserts the `notifications` row as `{}` or bumps its version, and records the change.
async fn move_settings(
    connection: &mut SqliteConnection,
    at: Timestamp,
) -> Result<Change, AppError> {
    let millis = at.as_millis();
    sqlx::query!(
        "INSERT INTO settings (key, value, version, updated_at) VALUES (?, '{}', 1, ?)
         ON CONFLICT (key) DO UPDATE
             SET version = version + 1, updated_at = excluded.updated_at",
        NOTIFICATIONS_KEY,
        millis,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(change_feed::record(
        connection,
        Entity::Setting,
        NOTIFICATIONS_FEED_ID,
        ChangeOp::Update,
        at,
    )
    .await?)
}

async fn holders(connection: &mut SqliteConnection) -> Result<Vec<Uuid>, AppError> {
    sqlx::query_scalar!(r#"SELECT DISTINCT account_id AS "account_id: Uuid" FROM account_secrets"#)
        .fetch_all(connection)
        .await
        .map_err(database)
}

async fn read_vault(connection: &mut SqliteConnection) -> Result<Option<VaultRecord>, AppError> {
    let row = sqlx::query!(
        "SELECT vault_id, key_version, canary_nonce, canary, created_at FROM secret_vault
         WHERE id = 1",
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let vault_id = <[u8; VAULT_ID_LEN]>::try_from(row.vault_id).map_err(|_| corrupt("vault id"))?;
    let key_version = u32::try_from(row.key_version)
        .ok()
        .and_then(KeyVersion::new)
        .ok_or_else(|| corrupt("key version"))?;
    let nonce =
        <[u8; NONCE_LEN]>::try_from(row.canary_nonce).map_err(|_| corrupt("canary nonce"))?;
    Ok(Some(VaultRecord {
        vault_id: VaultId::new(vault_id),
        key_version,
        canary: Sealed::new(nonce, row.canary),
        created_at: Timestamp::from_millis(row.created_at),
    }))
}

#[async_trait]
impl SecretRepository for Store {
    async fn get_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
    ) -> Result<Option<StoredSecret>, AppError> {
        let id = account.as_uuid();
        let purpose = purpose.as_str();
        let row = sqlx::query!(
            "SELECT key_version, nonce, ciphertext FROM account_secrets
             WHERE account_id = ? AND purpose = ?",
            id,
            purpose,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let key_version = u32::try_from(row.key_version)
            .ok()
            .and_then(KeyVersion::new)
            .ok_or_else(|| corrupt("key version"))?;
        let nonce = <[u8; NONCE_LEN]>::try_from(row.nonce).map_err(|_| corrupt("nonce"))?;
        Ok(Some(StoredSecret {
            key_version,
            sealed: Sealed::new(nonce, row.ciphertext),
        }))
    }

    async fn has_secret(
        &self,
        account: Id<Account>,
        purpose: SecretPurpose,
    ) -> Result<bool, AppError> {
        let id = account.as_uuid();
        let purpose = purpose.as_str();
        let found = sqlx::query_scalar!(
            "SELECT 1 FROM account_secrets WHERE account_id = ? AND purpose = ?",
            id,
            purpose,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        Ok(found.is_some())
    }

    async fn put_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        secret: &StoredSecret,
        vault: &VaultId,
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        let id = next.id().as_uuid();
        let purpose = purpose.as_str();
        let key_version = i64::from(secret.key_version.get());
        let nonce = secret.sealed.nonce().as_slice();
        let ciphertext = secret.sealed.ciphertext();
        let millis = next.updated_at().as_millis();
        let mut tx = self.begin().await?;
        if !is_current(&mut tx, vault).await? {
            return Ok(SecretWrite::VaultChanged);
        }
        if let Some(refused) = move_account(&mut tx, next, expected).await? {
            return Ok(refused);
        }
        sqlx::query!(
            "INSERT INTO account_secrets
               (account_id, purpose, key_version, nonce, ciphertext, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT (account_id, purpose) DO UPDATE SET
               key_version = excluded.key_version, nonce = excluded.nonce,
               ciphertext = excluded.ciphertext, updated_at = excluded.updated_at",
            id,
            purpose,
            key_version,
            nonce,
            ciphertext,
            millis,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = record_update(&mut tx, next).await?;
        tx.commit().await.map_err(database)?;
        Ok(SecretWrite::Applied(change))
    }

    async fn delete_secret(
        &self,
        next: &Account,
        purpose: SecretPurpose,
        expected: Version,
    ) -> Result<SecretWrite, AppError> {
        let id = next.id().as_uuid();
        let purpose = purpose.as_str();
        let mut tx = self.begin().await?;
        if let Some(refused) = move_account(&mut tx, next, expected).await? {
            return Ok(refused);
        }
        let removed = sqlx::query!(
            "DELETE FROM account_secrets WHERE account_id = ? AND purpose = ?",
            id,
            purpose,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        if removed.rows_affected() == 0 {
            return Ok(SecretWrite::Absent);
        }
        let change = record_update(&mut tx, next).await?;
        tx.commit().await.map_err(database)?;
        Ok(SecretWrite::Applied(change))
    }

    async fn get_channel_secret(
        &self,
        channel: RemoteChannel,
    ) -> Result<Option<StoredSecret>, AppError> {
        let channel = channel.as_str();
        let row = sqlx::query!(
            "SELECT key_version, nonce, ciphertext FROM notification_secrets WHERE channel = ?",
            channel,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let key_version = u32::try_from(row.key_version)
            .ok()
            .and_then(KeyVersion::new)
            .ok_or_else(|| corrupt("key version"))?;
        let nonce = <[u8; NONCE_LEN]>::try_from(row.nonce).map_err(|_| corrupt("nonce"))?;
        Ok(Some(StoredSecret {
            key_version,
            sealed: Sealed::new(nonce, row.ciphertext),
        }))
    }

    async fn channel_secrets(&self) -> Result<Vec<RemoteChannel>, AppError> {
        let names = sqlx::query_scalar!("SELECT channel FROM notification_secrets")
            .fetch_all(&self.reader)
            .await
            .map_err(database)?;
        names
            .iter()
            .map(|name| RemoteChannel::from_str(name).map_err(|_| corrupt("channel").into()))
            .collect()
    }

    async fn put_channel_secret(
        &self,
        channel: RemoteChannel,
        secret: &StoredSecret,
        vault: &VaultId,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<ChannelSecretWrite, AppError> {
        let channel = channel.as_str();
        let key_version = i64::from(secret.key_version.get());
        let nonce = secret.sealed.nonce().as_slice();
        let ciphertext = secret.sealed.ciphertext();
        let millis = at.as_millis();
        let mut tx = self.begin().await?;
        if !is_current(&mut tx, vault).await? {
            return Ok(ChannelSecretWrite::VaultChanged);
        }
        if !settings_at(&mut tx, expected).await? {
            return Ok(ChannelSecretWrite::Stale);
        }
        sqlx::query!(
            "INSERT INTO notification_secrets
               (channel, key_version, nonce, ciphertext, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT (channel) DO UPDATE SET
               key_version = excluded.key_version, nonce = excluded.nonce,
               ciphertext = excluded.ciphertext, updated_at = excluded.updated_at",
            channel,
            key_version,
            nonce,
            ciphertext,
            millis,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = move_settings(&mut tx, at).await?;
        tx.commit().await.map_err(database)?;
        Ok(ChannelSecretWrite::Applied(change))
    }

    async fn delete_channel_secret(
        &self,
        channel: RemoteChannel,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<ChannelSecretWrite, AppError> {
        let channel = channel.as_str();
        let mut tx = self.begin().await?;
        let removed = sqlx::query!(
            "DELETE FROM notification_secrets WHERE channel = ?",
            channel
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        if removed.rows_affected() == 0 {
            // No secret: nothing a settings change could have outdated, whatever the version.
            return Ok(ChannelSecretWrite::Absent);
        }
        if !settings_at(&mut tx, expected).await? {
            // Dropping the transaction puts the secret back.
            return Ok(ChannelSecretWrite::Stale);
        }
        let change = move_settings(&mut tx, at).await?;
        tx.commit().await.map_err(database)?;
        Ok(ChannelSecretWrite::Applied(change))
    }

    async fn vault(&self) -> Result<Option<VaultRecord>, AppError> {
        let mut connection = self.reader.acquire().await.map_err(database)?;
        read_vault(&mut connection).await
    }

    async fn init_vault(&self, record: &VaultRecord) -> Result<VaultInit, AppError> {
        let mut tx = self.begin().await?;
        let standing = match read_vault(&mut tx).await? {
            Some(standing) => standing,
            None if any_secret(&mut tx).await? => return Ok(VaultInit::SecretsWithoutVault),
            None => {
                write_vault(&mut tx, record).await?;
                record.clone()
            }
        };
        tx.commit().await.map_err(database)?;
        Ok(VaultInit::Standing(standing))
    }

    async fn has_any_secret(&self) -> Result<bool, AppError> {
        let mut connection = self.reader.acquire().await.map_err(database)?;
        any_secret(&mut connection).await
    }

    async fn secret_holders(&self) -> Result<Vec<Id<Account>>, AppError> {
        let mut connection = self.reader.acquire().await.map_err(database)?;
        let found = holders(&mut connection).await?;
        Ok(found.into_iter().map(Id::from_uuid).collect())
    }

    async fn reset_vault(
        &self,
        record: &VaultRecord,
        moving: &[(Account, Version)],
    ) -> Result<VaultReset, AppError> {
        let mut tx = self.begin().await?;
        let mut changes = Vec::with_capacity(moving.len());
        for (next, expected) in moving {
            if move_account(&mut tx, next, *expected).await?.is_some() {
                return Ok(VaultReset::Stale);
            }
            changes.push(record_update(&mut tx, next).await?);
        }
        let moved: Vec<Uuid> = moving.iter().map(|(next, _)| next.id().as_uuid()).collect();
        if holders(&mut tx)
            .await?
            .iter()
            .any(|holder| !moved.contains(holder))
        {
            return Ok(VaultReset::Stale);
        }
        sqlx::query!("DELETE FROM account_secrets")
            .execute(&mut *tx)
            .await
            .map_err(database)?;
        let channels = sqlx::query!("DELETE FROM notification_secrets")
            .execute(&mut *tx)
            .await
            .map_err(database)?;
        if channels.rows_affected() > 0 {
            changes.push(move_settings(&mut tx, record.created_at).await?);
        }
        sqlx::query!("DELETE FROM secret_vault")
            .execute(&mut *tx)
            .await
            .map_err(database)?;
        write_vault(&mut tx, record).await?;
        tx.commit().await.map_err(database)?;
        Ok(VaultReset::Done(changes))
    }

    async fn list_legacy(&self) -> Result<Vec<LegacyToken>, AppError> {
        accounts::legacy_tokens(&self.reader).await
    }
}

#[cfg(test)]
mod tests {
    use nullradix_app::accounts::AccountRepository;
    use nullradix_app::secrets::vault::{MAX_PLAINTEXT_LEN, TAG_LEN};
    use nullradix_app::{Change, ChangeFeed};
    use nullradix_domain::{
        AccountChanges, AccountKind, AccountName, AccountSlug, ConfigDir, Timestamp,
    };
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use uuid::Uuid;

    use super::*;
    use crate::MIGRATOR;

    const MAX_CIPHERTEXT_LEN: usize = MAX_PLAINTEXT_LEN + TAG_LEN;

    const RUN_TOKEN: SecretPurpose = SecretPurpose::RunToken;
    const API_KEY: SecretPurpose = SecretPurpose::ApiKey;
    const ID: &str = "x'11111111111111111111111111111111'";

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    fn account(n: u128, slug: &str, kind: AccountKind) -> Account {
        Account::restore(
            Id::from_uuid(Uuid::from_u128(n)),
            (AccountSlug::parse(slug).unwrap(), kind),
            AccountName::parse(slug).unwrap(),
            Some(ConfigDir::parse("/accounts/x").unwrap()),
            true,
            false,
            1,
            (None, None),
            None,
            (at(5), at(5)),
            Version::INITIAL,
        )
    }

    fn vault_id() -> VaultId {
        VaultId::new([7; VAULT_ID_LEN])
    }

    async fn store_with_vault() -> Store {
        let store = Store::in_memory().await.unwrap();
        store.init_vault(&record(7, 1)).await.unwrap();
        store
    }

    async fn store_with(account: &Account) -> Store {
        let store = store_with_vault().await;
        store.insert(account).await.unwrap();
        store
    }

    fn secret(byte: u8, ciphertext_len: usize) -> StoredSecret {
        StoredSecret {
            key_version: KeyVersion::FIRST,
            sealed: Sealed::new([byte; NONCE_LEN], vec![byte; ciphertext_len]),
        }
    }

    async fn stored(store: &Store, account: &Account) -> Account {
        store.get(account.id()).await.unwrap().unwrap()
    }

    async fn version_of(store: &Store, account: &Account) -> Version {
        stored(store, account).await.version()
    }

    fn applied(write: SecretWrite) -> Change {
        match write {
            SecretWrite::Applied(change) => change,
            other => panic!("not applied: {other:?}"),
        }
    }

    /// Puts a secret as the service will: next state from the domain, guard on what is stored.
    async fn put(
        store: &Store,
        account: &Account,
        purpose: SecretPurpose,
        secret: &StoredSecret,
        millis: i64,
    ) -> SecretWrite {
        let current = stored(store, account).await;
        let next = current.secret_changed(at(millis));
        store
            .put_secret(&next, purpose, secret, &vault_id(), current.version())
            .await
            .unwrap()
    }

    async fn remove(
        store: &Store,
        account: &Account,
        purpose: SecretPurpose,
        millis: i64,
    ) -> SecretWrite {
        let current = stored(store, account).await;
        let next = current.secret_changed(at(millis));
        store
            .delete_secret(&next, purpose, current.version())
            .await
            .unwrap()
    }

    async fn rows(store: &Store) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM account_secrets")
            .fetch_one(&store.writer)
            .await
            .unwrap()
    }

    async fn feed_len(store: &Store) -> usize {
        store.changes_since(0, 100).await.unwrap().len()
    }

    async fn refused(store: &Store, sql: &str) -> bool {
        sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
            .execute(&store.writer)
            .await
            .is_err()
    }

    fn account_row(kind: &str) -> String {
        format!(
            "INSERT INTO claude_accounts (id, slug, name, position, created_at, updated_at, kind)
             VALUES ({ID}, 'max', 'Max', 1, 1, 1, '{kind}')"
        )
    }

    fn secret_row(nonce_len: usize, ciphertext_len: usize) -> String {
        format!(
            "INSERT INTO account_secrets
               (account_id, purpose, key_version, nonce, ciphertext, created_at, updated_at)
             VALUES ({ID}, 'api-key', 1, zeroblob({nonce_len}), zeroblob({ciphertext_len}), 1, 1)"
        )
    }

    #[tokio::test]
    async fn the_kind_check_rejects_an_unknown_kind() {
        let store = Store::in_memory().await.unwrap();
        assert!(refused(&store, &account_row("gemini")).await);
        assert!(refused(&store, &account_row("Claude")).await);
        assert!(refused(&store, "UPDATE claude_accounts SET kind = 'gemini'").await);
        assert!(!refused(&store, &account_row("codex")).await);
    }

    #[tokio::test]
    async fn accounts_keep_the_kind_they_were_created_with() {
        let codex = account(1, "codex-one", AccountKind::Codex);
        let store = store_with(&codex).await;
        store
            .insert(&account(2, "router", AccountKind::Openrouter))
            .await
            .unwrap();
        let kinds: Vec<(String, AccountKind)> = store
            .list()
            .await
            .unwrap()
            .iter()
            .map(|account| (account.slug().to_string(), account.kind()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("default".to_owned(), AccountKind::Claude),
                ("codex-one".to_owned(), AccountKind::Codex),
                ("router".to_owned(), AccountKind::Openrouter),
            ]
        );
        let renamed = codex
            .changed(
                AccountChanges {
                    name: Some(AccountName::parse("Renamed").unwrap()),
                    ..AccountChanges::default()
                },
                at(9),
            )
            .unwrap();
        store.update(&renamed, codex.version()).await.unwrap();
        let stored = store.get(codex.id()).await.unwrap().unwrap();
        assert_eq!(stored.kind(), AccountKind::Codex);
        assert_eq!(stored.name().as_str(), "Renamed");
    }

    #[tokio::test]
    async fn rows_from_before_the_migration_read_as_claude_and_the_default_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nullradix.db");
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        MIGRATOR.run_to(20_261_202_000_000, &pool).await.unwrap();
        sqlx::query(
            "INSERT INTO claude_accounts
               (id, slug, name, config_dir, position, created_at, updated_at, version)
             VALUES (x'22222222222222222222222222222222', 'max', 'Max', '/accounts/max', 1, 7, 8, 4)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let before: (i64, i64) = sqlx::query_as(
            "SELECT created_at, version FROM claude_accounts WHERE slug = 'default'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        pool.close().await;

        let store = Store::open(&path).await.unwrap();
        let accounts = store.list().await.unwrap();
        let seen: Vec<_> = accounts
            .iter()
            .map(|account| {
                (
                    account.slug().to_string(),
                    account.kind(),
                    account.version().value(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("default".to_owned(), AccountKind::Claude, before.1),
                ("max".to_owned(), AccountKind::Claude, 4),
            ]
        );
        assert_eq!(accounts[0].created_at().as_millis(), before.0);
        assert!(accounts[0].config_dir().is_none());
        store.close().await;
    }

    #[tokio::test]
    async fn deleting_an_account_removes_its_secrets() {
        let max = account(1, "max", AccountKind::Claude);
        let other = account(2, "other", AccountKind::Claude);
        let store = store_with(&max).await;
        store.insert(&other).await.unwrap();
        for (account, purpose) in [(&max, RUN_TOKEN), (&max, API_KEY), (&other, RUN_TOKEN)] {
            applied(put(&store, account, purpose, &secret(1, 20), 6).await);
        }
        assert_eq!(rows(&store).await, 3);
        let version = version_of(&store, &max).await;
        AccountRepository::delete(&store, max.id(), version, at(7))
            .await
            .unwrap();
        assert_eq!(rows(&store).await, 1);
        assert!(!store.has_secret(max.id(), RUN_TOKEN).await.unwrap());
        assert!(store.has_secret(other.id(), RUN_TOKEN).await.unwrap());
    }

    #[tokio::test]
    async fn the_vault_table_holds_a_single_valid_row() {
        let store = Store::in_memory().await.unwrap();
        let vault = |id: i64| {
            format!(
                "INSERT INTO secret_vault (id, vault_id, key_version, canary_nonce, canary, created_at)
                 VALUES ({id}, zeroblob(16), 1, zeroblob(24), zeroblob(20), 1)"
            )
        };
        assert!(!refused(&store, &vault(1)).await);
        assert!(refused(&store, &vault(2)).await);
        assert!(refused(&store, &vault(1)).await);
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM secret_vault")
            .fetch_one(&store.writer)
            .await
            .unwrap();
        assert_eq!(count, 1);
        for bad in [
            "vault_id = zeroblob(15)",
            "canary_nonce = zeroblob(23)",
            "canary = zeroblob(16)",
            "canary = zeroblob(65)",
            "key_version = 0",
        ] {
            assert!(
                refused(&store, &format!("UPDATE secret_vault SET {bad}")).await,
                "{bad}"
            );
        }
    }

    #[tokio::test]
    async fn the_secret_table_checks_sizes_purposes_and_owners() {
        let store = Store::in_memory().await.unwrap();
        assert!(!refused(&store, &account_row("claude")).await);
        assert!(refused(&store, &secret_row(23, 20)).await);
        assert!(refused(&store, &secret_row(25, 20)).await);
        assert!(refused(&store, &secret_row(24, TAG_LEN)).await);
        assert!(refused(&store, &secret_row(24, MAX_CIPHERTEXT_LEN + 1)).await);
        assert!(!refused(&store, &secret_row(24, TAG_LEN + 1)).await);
        assert!(
            refused(&store, &secret_row(24, 20)).await,
            "one row per purpose"
        );
        assert!(!refused(&store, "DELETE FROM account_secrets").await);
        assert!(!refused(&store, &secret_row(24, MAX_CIPHERTEXT_LEN)).await);
        for bad in [
            "key_version = 0",
            "purpose = 'password'",
            "account_id = x'33333333333333333333333333333333'",
        ] {
            assert!(
                refused(&store, &format!("UPDATE account_secrets SET {bad}")).await,
                "{bad}"
            );
        }
    }

    #[tokio::test]
    async fn a_stored_secret_reads_back_and_a_second_put_replaces_it() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        assert_eq!(store.get_secret(max.id(), API_KEY).await.unwrap(), None);
        let first = secret(1, 30);
        let change = applied(put(&store, &max, API_KEY, &first, 6).await);
        let version = Version::INITIAL.next();
        assert_eq!(version_of(&store, &max).await, version);
        assert_eq!(stored(&store, &max).await.updated_at(), at(6));
        assert_eq!(change.at, at(6));
        assert_eq!(
            (change.entity, change.op, change.entity_id),
            (Entity::Account, ChangeOp::Update, max.id().as_uuid())
        );
        assert_eq!(
            store.get_secret(max.id(), API_KEY).await.unwrap(),
            Some(first)
        );
        assert!(store.has_secret(max.id(), API_KEY).await.unwrap());
        assert!(!store.has_secret(max.id(), RUN_TOKEN).await.unwrap());

        let second = StoredSecret {
            key_version: KeyVersion::new(2).unwrap(),
            sealed: Sealed::new([9; NONCE_LEN], vec![9; 40]),
        };
        applied(put(&store, &max, API_KEY, &second, 8).await);
        assert_eq!(version_of(&store, &max).await, version.next());
        assert_eq!(
            store.get_secret(max.id(), API_KEY).await.unwrap(),
            Some(second)
        );
        let times: (i64, i64) =
            sqlx::query_as("SELECT created_at, updated_at FROM account_secrets")
                .fetch_one(&store.writer)
                .await
                .unwrap();
        assert_eq!(times, (6, 8));
        assert_eq!(rows(&store).await, 1);
    }

    #[tokio::test]
    async fn a_stale_put_leaves_no_row_no_bump_and_no_change() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        let feed = feed_len(&store).await;
        let next = max.secret_changed(at(6));
        let write = store
            .put_secret(
                &next,
                RUN_TOKEN,
                &secret(1, 20),
                &vault_id(),
                Version::from_stored(7),
            )
            .await
            .unwrap();
        assert_eq!(write, SecretWrite::Stale);
        assert_eq!(rows(&store).await, 0);
        assert_eq!(version_of(&store, &max).await, Version::INITIAL);
        assert_eq!(feed_len(&store).await, feed);
    }

    #[tokio::test]
    async fn a_missing_account_gets_no_secret() {
        let store = store_with_vault().await;
        let ghost = account(99, "ghost", AccountKind::Claude);
        let next = ghost.secret_changed(at(6));
        let put = store
            .put_secret(
                &next,
                RUN_TOKEN,
                &secret(1, 20),
                &vault_id(),
                ghost.version(),
            )
            .await
            .unwrap();
        assert_eq!(put, SecretWrite::NoAccount);
        let delete = store
            .delete_secret(&next, RUN_TOKEN, ghost.version())
            .await
            .unwrap();
        assert_eq!(delete, SecretWrite::NoAccount);
        assert_eq!(rows(&store).await, 0);
    }

    #[tokio::test]
    async fn a_put_the_table_refuses_rolls_the_version_back() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        let feed = feed_len(&store).await;
        let too_short = secret(1, 3);
        let next = max.secret_changed(at(6));
        let write = store
            .put_secret(&next, RUN_TOKEN, &too_short, &vault_id(), Version::INITIAL)
            .await;
        assert!(write.is_err());
        assert_eq!(rows(&store).await, 0);
        assert_eq!(version_of(&store, &max).await, Version::INITIAL);
        assert_eq!(feed_len(&store).await, feed);
    }

    #[tokio::test]
    async fn a_stale_delete_keeps_the_row_and_a_fresh_one_removes_it() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        applied(put(&store, &max, RUN_TOKEN, &secret(1, 20), 6).await);
        let version = version_of(&store, &max).await;
        let feed = feed_len(&store).await;
        let next = max.secret_changed(at(7));
        let stale = store
            .delete_secret(&next, RUN_TOKEN, Version::INITIAL)
            .await
            .unwrap();
        assert_eq!(stale, SecretWrite::Stale);
        assert!(store.has_secret(max.id(), RUN_TOKEN).await.unwrap());
        assert_eq!(version_of(&store, &max).await, version);
        assert_eq!(feed_len(&store).await, feed);

        applied(remove(&store, &max, RUN_TOKEN, 8).await);
        assert_eq!(version_of(&store, &max).await, version.next());
        assert!(!store.has_secret(max.id(), RUN_TOKEN).await.unwrap());
        assert_eq!(feed_len(&store).await, feed + 1);
    }

    #[tokio::test]
    async fn deleting_a_secret_that_is_not_there_changes_nothing() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        applied(put(&store, &max, API_KEY, &secret(1, 20), 6).await);
        let version = version_of(&store, &max).await;
        let feed = feed_len(&store).await;
        let write = remove(&store, &max, RUN_TOKEN, 7).await;
        assert_eq!(write, SecretWrite::Absent);
        assert_eq!(version_of(&store, &max).await, version);
        assert_eq!(feed_len(&store).await, feed);
        assert!(store.has_secret(max.id(), API_KEY).await.unwrap());
    }

    #[tokio::test]
    async fn the_change_and_the_row_carry_the_time_the_domain_chose() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        let change = applied(put(&store, &max, RUN_TOKEN, &secret(1, 20), 1).await);
        assert_eq!(stored(&store, &max).await.updated_at(), at(5));
        assert_eq!(change.at, at(5));
    }

    #[tokio::test]
    async fn every_purpose_passes_the_table_check() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        for purpose in [
            SecretPurpose::RunToken,
            SecretPurpose::ApiKey,
            SecretPurpose::OauthCredentials,
        ] {
            applied(put(&store, &max, purpose, &secret(1, 20), 6).await);
            assert!(store.has_secret(max.id(), purpose).await.unwrap());
        }
        assert_eq!(rows(&store).await, 3);
    }

    #[tokio::test]
    async fn legacy_lists_every_reference_and_says_which_run_tokens_are_sealed() {
        let store = store_with_vault().await;
        let mut accounts = Vec::new();
        for (n, slug, referenced) in [
            (1, "plain", false),
            (2, "legacy", true),
            (3, "sealed", true),
            (4, "key-only", true),
            (5, "cleared", false),
        ] {
            let base = account(n, slug, AccountKind::Claude);
            store.insert(&base).await.unwrap();
            if referenced {
                let reference = format!("account-token/{n}");
                let next = base.with_token_ref(Some(reference), at(6)).unwrap();
                store.update(&next, base.version()).await.unwrap();
                accounts.push(next);
            } else {
                accounts.push(base);
            }
        }
        for (index, purpose) in [(2, RUN_TOKEN), (3, API_KEY), (4, RUN_TOKEN)] {
            applied(put(&store, &accounts[index], purpose, &secret(1, 20), 7).await);
        }
        let listed: Vec<(String, bool)> = store
            .list_legacy()
            .await
            .unwrap()
            .iter()
            .map(|legacy| (legacy.account.slug().to_string(), legacy.sealed))
            .collect();
        assert_eq!(
            listed,
            [
                ("key-only".to_owned(), false),
                ("legacy".to_owned(), false),
                ("sealed".to_owned(), true),
            ]
        );
        let first = &store.list_legacy().await.unwrap()[1];
        assert_eq!(first.account.token_ref(), Some("account-token/2"));
        assert_eq!(first.account.kind(), AccountKind::Claude);
    }

    fn record(byte: u8, millis: i64) -> VaultRecord {
        VaultRecord {
            vault_id: VaultId::new([byte; VAULT_ID_LEN]),
            key_version: KeyVersion::FIRST,
            canary: Sealed::new([byte; NONCE_LEN], vec![byte; 22]),
            created_at: at(millis),
        }
    }

    #[tokio::test]
    async fn there_is_no_vault_before_the_first_secret() {
        let store = Store::in_memory().await.unwrap();
        assert_eq!(store.vault().await.unwrap(), None);
    }

    #[tokio::test]
    async fn the_vault_row_reads_back_as_written() {
        let store = Store::in_memory().await.unwrap();
        let first = record(7, 40);
        assert_eq!(
            store.init_vault(&first).await.unwrap(),
            VaultInit::Standing(first.clone())
        );
        assert_eq!(store.vault().await.unwrap(), Some(first));
    }

    #[tokio::test]
    async fn a_second_init_keeps_the_first_vault_and_returns_it() {
        let store = Store::in_memory().await.unwrap();
        let first = record(1, 40);
        store.init_vault(&first).await.unwrap();
        let standing = store.init_vault(&record(2, 50)).await.unwrap();
        assert_eq!(standing, VaultInit::Standing(first.clone()));
        assert_eq!(store.vault().await.unwrap(), Some(first));
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM secret_vault")
            .fetch_one(&store.writer)
            .await
            .unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn a_vault_row_the_table_refuses_is_an_error_and_leaves_none() {
        let store = Store::in_memory().await.unwrap();
        let mut bad = record(3, 40);
        bad.canary = Sealed::new([3; NONCE_LEN], vec![3; 5]);
        assert!(store.init_vault(&bad).await.is_err());
        assert_eq!(store.vault().await.unwrap(), None);
    }

    #[tokio::test]
    async fn any_secret_is_told_from_none() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        assert!(!store.has_any_secret().await.unwrap());
        applied(put(&store, &max, RUN_TOKEN, &secret(1, 20), 6).await);
        assert!(store.has_any_secret().await.unwrap());
        applied(remove(&store, &max, RUN_TOKEN, 7).await);
        assert!(!store.has_any_secret().await.unwrap());
    }

    async fn pointed(store: &Store, base: &Account) -> Account {
        let next = base
            .with_token_ref(Some(String::from("account-token/x")), at(6))
            .unwrap();
        store.update(&next, base.version()).await.unwrap();
        next
    }

    #[tokio::test]
    async fn a_put_and_a_delete_write_the_token_reference_of_the_next_state() {
        let base = account(1, "max", AccountKind::Claude);
        let store = store_with(&base).await;
        let current = pointed(&store, &base).await;
        let kept = current.secret_changed(at(6));
        applied(
            store
                .put_secret(
                    &kept,
                    RUN_TOKEN,
                    &secret(2, 20),
                    &vault_id(),
                    current.version(),
                )
                .await
                .unwrap(),
        );
        let current = stored(&store, &base).await;
        assert_eq!(current.token_ref(), Some("account-token/x"));
        let next = current.secret_changed(at(7)).without_token_ref();
        let write = store
            .put_secret(
                &next,
                RUN_TOKEN,
                &secret(1, 20),
                &vault_id(),
                current.version(),
            )
            .await
            .unwrap();
        applied(write);
        let after_put = stored(&store, &base).await;
        assert_eq!(after_put.token_ref(), None);
        assert_eq!(after_put.version(), current.version().next());

        let again = pointed(&store, &after_put).await;
        let next = again.secret_changed(at(9)).without_token_ref();
        applied(
            store
                .delete_secret(&next, RUN_TOKEN, again.version())
                .await
                .unwrap(),
        );
        let after_delete = stored(&store, &base).await;
        assert_eq!(after_delete.token_ref(), None);
        assert!(!store.has_secret(base.id(), RUN_TOKEN).await.unwrap());
    }

    #[tokio::test]
    async fn a_stale_write_leaves_the_token_reference_as_it_was() {
        let base = account(1, "max", AccountKind::Claude);
        let store = store_with(&base).await;
        let current = pointed(&store, &base).await;
        let next = current.secret_changed(at(7)).without_token_ref();
        let stale = store
            .put_secret(
                &next,
                RUN_TOKEN,
                &secret(1, 20),
                &vault_id(),
                base.version(),
            )
            .await
            .unwrap();
        assert_eq!(stale, SecretWrite::Stale);
        assert_eq!(
            stored(&store, &base).await.token_ref(),
            Some("account-token/x")
        );
        assert_eq!(rows(&store).await, 0);
    }

    #[tokio::test]
    async fn a_put_sealed_for_another_vault_is_refused_and_writes_nothing() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        let feed = feed_len(&store).await;
        let next = max.secret_changed(at(6));
        let other = VaultId::new([9; VAULT_ID_LEN]);
        let write = store
            .put_secret(&next, RUN_TOKEN, &secret(1, 20), &other, Version::INITIAL)
            .await
            .unwrap();
        assert_eq!(write, SecretWrite::VaultChanged);
        assert_eq!(rows(&store).await, 0);
        assert_eq!(version_of(&store, &max).await, Version::INITIAL);
        assert_eq!(feed_len(&store).await, feed);
    }

    #[tokio::test]
    async fn a_put_without_any_vault_row_is_refused() {
        let max = account(1, "max", AccountKind::Claude);
        let store = Store::in_memory().await.unwrap();
        store.insert(&max).await.unwrap();
        let next = max.secret_changed(at(6));
        let write = store
            .put_secret(
                &next,
                RUN_TOKEN,
                &secret(1, 20),
                &vault_id(),
                Version::INITIAL,
            )
            .await
            .unwrap();
        assert_eq!(write, SecretWrite::VaultChanged);
        assert_eq!(rows(&store).await, 0);
    }

    #[tokio::test]
    async fn no_first_vault_is_written_while_secrets_stand_without_one() {
        let store = Store::in_memory().await.unwrap();
        assert!(!refused(&store, &account_row("claude")).await);
        assert!(!refused(&store, &secret_row(24, 20)).await);
        let standing = store.init_vault(&record(3, 40)).await.unwrap();
        assert_eq!(standing, VaultInit::SecretsWithoutVault);
        assert_eq!(store.vault().await.unwrap(), None);
        assert!(store.has_any_secret().await.unwrap());
    }

    #[tokio::test]
    async fn a_reset_moves_holders_and_replaces_the_vault_in_one_transaction() {
        let max = account(1, "max", AccountKind::Claude);
        let other = account(2, "other", AccountKind::Claude);
        let idle = account(3, "idle", AccountKind::Claude);
        let store = store_with(&max).await;
        store.insert(&other).await.unwrap();
        store.insert(&idle).await.unwrap();
        applied(put(&store, &max, RUN_TOKEN, &secret(1, 20), 6).await);
        applied(put(&store, &other, API_KEY, &secret(2, 20), 6).await);
        let feed = feed_len(&store).await;
        let (max, other) = (stored(&store, &max).await, stored(&store, &other).await);
        let moving = [
            (max.secret_changed(at(9)), max.version()),
            (other.secret_changed(at(9)), other.version()),
        ];

        let reset = store.reset_vault(&record(8, 50), &moving).await.unwrap();
        let VaultReset::Done(changes) = reset else {
            panic!("not done: {reset:?}");
        };
        assert_eq!(changes.len(), 2);
        assert_eq!(rows(&store).await, 0);
        assert_eq!(store.vault().await.unwrap(), Some(record(8, 50)));
        assert_eq!(version_of(&store, &max).await, max.version().next());
        assert_eq!(version_of(&store, &other).await, other.version().next());
        assert_eq!(version_of(&store, &idle).await, Version::INITIAL);
        assert_eq!(feed_len(&store).await, feed + 2);
        assert!(!store.has_any_secret().await.unwrap());
    }

    #[tokio::test]
    async fn a_reset_that_misses_a_holder_or_meets_a_stale_one_writes_nothing() {
        let max = account(1, "max", AccountKind::Claude);
        let other = account(2, "other", AccountKind::Claude);
        let store = store_with(&max).await;
        store.insert(&other).await.unwrap();
        applied(put(&store, &max, RUN_TOKEN, &secret(1, 20), 6).await);
        applied(put(&store, &other, RUN_TOKEN, &secret(2, 20), 6).await);
        let feed = feed_len(&store).await;
        let (max, other) = (stored(&store, &max).await, stored(&store, &other).await);

        let missing = [(max.secret_changed(at(9)), max.version())];
        let outcome = store.reset_vault(&record(8, 50), &missing).await.unwrap();
        assert_eq!(outcome, VaultReset::Stale);
        let stale = [
            (max.secret_changed(at(9)), max.version()),
            (other.secret_changed(at(9)), Version::from_stored(40)),
        ];
        let outcome = store.reset_vault(&record(8, 50), &stale).await.unwrap();
        assert_eq!(outcome, VaultReset::Stale);
        assert_eq!(rows(&store).await, 2);
        assert_eq!(store.vault().await.unwrap(), Some(record(7, 1)));
        assert_eq!(version_of(&store, &max).await, max.version());
        assert_eq!(feed_len(&store).await, feed);
    }

    #[tokio::test]
    async fn a_reset_the_table_refuses_leaves_everything_as_it_was() {
        let max = account(1, "max", AccountKind::Claude);
        let store = store_with(&max).await;
        applied(put(&store, &max, RUN_TOKEN, &secret(1, 20), 6).await);
        let feed = feed_len(&store).await;
        let current = stored(&store, &max).await;
        let mut bad = record(8, 50);
        bad.canary = Sealed::new([8; NONCE_LEN], vec![8; 5]);
        let moving = [(current.secret_changed(at(9)), current.version())];

        assert!(store.reset_vault(&bad, &moving).await.is_err());
        assert_eq!(rows(&store).await, 1);
        assert_eq!(store.vault().await.unwrap(), Some(record(7, 1)));
        assert_eq!(version_of(&store, &max).await, current.version());
        assert_eq!(feed_len(&store).await, feed);
    }

    #[tokio::test]
    async fn a_reset_without_holders_still_starts_the_new_vault() {
        let store = store_with_vault().await;
        let outcome = store.reset_vault(&record(8, 50), &[]).await.unwrap();
        assert_eq!(outcome, VaultReset::Done(Vec::new()));
        assert_eq!(store.vault().await.unwrap(), Some(record(8, 50)));
    }

    #[tokio::test]
    async fn the_holders_are_the_accounts_with_a_secret_each_listed_once() {
        let max = account(1, "max", AccountKind::Claude);
        let other = account(2, "other", AccountKind::Claude);
        let store = store_with(&max).await;
        store.insert(&other).await.unwrap();
        assert_eq!(store.secret_holders().await.unwrap(), Vec::new());
        applied(put(&store, &max, RUN_TOKEN, &secret(1, 20), 6).await);
        applied(put(&store, &max, API_KEY, &secret(1, 20), 7).await);
        assert_eq!(store.secret_holders().await.unwrap(), vec![max.id()]);
    }
}
