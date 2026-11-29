//! Backup copies of the database, their checks and the swap of a restore.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use nullradix_app::backups::{
    BACKUPS_FEED_ID, BackupFiles, BackupSettingsRepository, FoundBackup, LastRestore,
    StoredBackupSettings, Unusable, Verdict, parse_settings, settings_json,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::backup::{BackupName, BackupSettings};
use nullradix_domain::{Timestamp, Version};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Connection, Row, SqliteConnection};

use crate::error::database;
use crate::{BUSY_TIMEOUT, MIGRATOR, Store, StoreError, change_feed};

/// Key of the backup settings in the settings table.
const SETTINGS_KEY: &str = "backups";
/// Key of the outcome of the last restore.
const RESTORE_KEY: &str = "backup-last-restore";
/// Suffix of the replaced database while a restore swaps files.
const ASIDE: &str = "before-restore";

fn io_error(error: io::Error) -> AppError {
    AppError::internal(error)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(AppError::internal)?
        .map_err(io_error)
}

/// Checks a database file without writing to it or beside it.
pub async fn check_file(path: &Path) -> Result<Verdict, StoreError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .immutable(true);
    let mut connection = match SqliteConnection::connect_with(&options).await {
        Ok(connection) => connection,
        Err(error) => return Ok(Verdict::Unusable(Unusable::Damaged(error.to_string()))),
    };
    let verdict = inspect(&mut connection).await;
    connection.close().await?;
    verdict
}

// the file under check is not the schema the query cache knows, so these stay runtime queries
async fn inspect(connection: &mut SqliteConnection) -> Result<Verdict, StoreError> {
    let findings: Vec<String> = match sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(&mut *connection)
        .await
    {
        Ok(findings) => findings,
        Err(sqlx::Error::Database(error)) => {
            return Ok(Verdict::Unusable(Unusable::Damaged(
                error.message().to_owned(),
            )));
        }
        Err(error) => return Err(error.into()),
    };
    if findings != ["ok"] {
        let detail = findings.into_iter().take(3).collect::<Vec<_>>().join("; ");
        return Ok(Verdict::Unusable(Unusable::Damaged(detail)));
    }
    let tracked: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
    )
    .fetch_optional(&mut *connection)
    .await?;
    if tracked.is_none() {
        return Ok(Verdict::Unusable(Unusable::Foreign));
    }
    let applied = sqlx::query("SELECT version, success, checksum FROM _sqlx_migrations")
        .fetch_all(&mut *connection)
        .await?;
    Ok(judge(&applied))
}

fn judge(applied: &[sqlx::sqlite::SqliteRow]) -> Verdict {
    let known: Vec<_> = MIGRATOR
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
        .collect();
    let newest_known = known.iter().map(|migration| migration.version).max();
    let mut schema = 0;
    for row in applied {
        let (Ok(version), Ok(success), Ok(checksum)) = (
            row.try_get::<i64, _>("version"),
            row.try_get::<bool, _>("success"),
            row.try_get::<Vec<u8>, _>("checksum"),
        ) else {
            return Verdict::Unusable(Unusable::Foreign);
        };
        if !success {
            return Verdict::Unusable(Unusable::Unfinished);
        }
        match known.iter().find(|migration| migration.version == version) {
            Some(migration) if *migration.checksum == *checksum => {}
            None if newest_known.is_some_and(|newest| version > newest) => {
                return Verdict::Unusable(Unusable::Newer { version });
            }
            // another checksum or a version this release never had
            _ => return Verdict::Unusable(Unusable::Foreign),
        }
        schema = schema.max(version);
    }
    if schema == 0 {
        return Verdict::Unusable(Unusable::Foreign);
    }
    Verdict::Usable {
        schema,
        behind: applied.len() < known.len(),
    }
}

fn partial_of(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(".partial");
    target.with_file_name(name)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn owner_only(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps, reason = "same shape as the unix variant")]
const fn owner_only(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Gives a fresh copy a rollback journal, so checks and moves leave no sidecars.
async fn settle_copy(path: &Path) -> Result<(), StoreError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .busy_timeout(BUSY_TIMEOUT);
    let mut connection = SqliteConnection::connect_with(&options).await?;
    let settled = sqlx::query("PRAGMA journal_mode = DELETE")
        .execute(&mut connection)
        .await;
    // a dropped connection closes later; Windows refuses to remove a file still open
    connection.close().await?;
    settled?;
    Ok(())
}

/// Checks the copy at `partial`; a usable one takes the name `target`, any other is removed.
async fn keep_if_usable(partial: PathBuf, target: PathBuf) -> Result<Verdict, AppError> {
    let settled = settle_copy(&partial).await;
    let verdict = match settled {
        Ok(()) => check_file(&partial).await?,
        Err(StoreError::Database(sqlx::Error::Database(error))) => {
            Verdict::Unusable(Unusable::Damaged(error.message().to_owned()))
        }
        Err(error) => {
            let leftover = partial.clone();
            blocking(move || remove_if_present(&leftover)).await?;
            return Err(error.into());
        }
    };
    let usable = matches!(verdict, Verdict::Usable { .. });
    blocking(move || {
        if usable {
            owner_only(&partial)?;
            fs::rename(&partial, &target)
        } else {
            remove_if_present(&partial)
        }
    })
    .await?;
    Ok(verdict)
}

impl Store {
    /// Opens an existing database without migrating it; `None` when there is no file.
    pub async fn open_unmigrated(path: &Path) -> Result<Option<Self>, StoreError> {
        if !path.exists() {
            return Ok(None);
        }
        let options = SqliteConnectOptions::new()
            .filename(path)
            .foreign_keys(true)
            .busy_timeout(BUSY_TIMEOUT);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        Ok(Some(Self {
            writer: pool.clone(),
            reader: pool,
        }))
    }

    /// Whether opening would apply migrations to a database that already holds some.
    pub async fn migrations_pending(&self) -> Result<bool, StoreError> {
        let tracked: Option<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
        )
        .fetch_optional(&self.reader)
        .await?;
        if tracked.is_none() {
            return Ok(false);
        }
        let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations")
            .fetch_all(&self.reader)
            .await?;
        Ok(!applied.is_empty()
            && MIGRATOR
                .iter()
                .filter(|migration| !migration.migration_type.is_down_migration())
                .any(|migration| !applied.contains(&migration.version)))
    }

    /// Moves the write-ahead log into the database file, so the file alone holds every write.
    pub async fn checkpoint(&self) -> Result<(), StoreError> {
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.writer)
            .await?;
        Ok(())
    }
}

#[async_trait]
impl BackupFiles for Store {
    async fn snapshot(&self, folder: &Path, name: &str) -> Result<Verdict, AppError> {
        let target = folder.join(name);
        let partial = partial_of(&target);
        let (dir, leftover) = (folder.to_path_buf(), partial.clone());
        blocking(move || {
            fs::create_dir_all(&dir)?;
            remove_if_present(&leftover)
        })
        .await?;
        let into = partial.to_string_lossy().into_owned();
        // a read transaction on the reader: writers go on while the copy is taken
        let copied = sqlx::query("VACUUM INTO ?")
            .bind(into)
            .execute(&self.reader)
            .await;
        if let Err(error) = copied {
            let leftover = partial.clone();
            blocking(move || remove_if_present(&leftover)).await?;
            return Err(database(error));
        }
        keep_if_usable(partial, target).await
    }

    async fn stage(&self, source: &Path, staged: &Path) -> Result<Verdict, AppError> {
        let partial = partial_of(staged);
        let (from, to) = (source.to_path_buf(), partial.clone());
        blocking(move || {
            if let Some(dir) = to.parent() {
                fs::create_dir_all(dir)?;
            }
            remove_if_present(&to)?;
            fs::copy(&from, &to).map(drop)
        })
        .await?;
        keep_if_usable(partial, staged.to_path_buf()).await
    }

    async fn list(&self, folder: &Path) -> Result<Vec<FoundBackup>, AppError> {
        let folder = folder.to_path_buf();
        blocking(move || {
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                Err(error) => return Err(error),
            };
            let mut found = Vec::new();
            for entry in entries {
                let entry = entry?;
                let Some(name) = entry.file_name().to_str().and_then(BackupName::parse) else {
                    continue;
                };
                let metadata = entry.metadata()?;
                if metadata.is_file() {
                    found.push(FoundBackup {
                        name,
                        size: metadata.len(),
                    });
                }
            }
            Ok(found)
        })
        .await
    }

    async fn remove(&self, file: &Path) -> Result<(), AppError> {
        let file = file.to_path_buf();
        blocking(move || remove_if_present(&file)).await
    }

    async fn exists(&self, file: &Path) -> Result<bool, AppError> {
        let file = file.to_path_buf();
        blocking(move || Ok(file.is_file())).await
    }
}

fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("invalid {what}"))
}

#[async_trait]
impl BackupSettingsRepository for Store {
    async fn backup_settings(&self) -> Result<Option<StoredBackupSettings>, AppError> {
        let row = sqlx::query!(
            "SELECT value, version FROM settings WHERE key = ?",
            SETTINGS_KEY
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        row.map(|row| {
            let settings = parse_settings(&row.value).ok_or_else(|| corrupt("backup settings"))?;
            Ok(StoredBackupSettings {
                settings,
                version: Version::from_stored(row.version),
            })
        })
        .transpose()
    }

    async fn put_backup_settings(
        &self,
        settings: &BackupSettings,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<(Version, Change), AppError> {
        let json = settings_json(settings).to_string();
        let millis = at.as_millis();
        let conflict = || AppError::version_conflict("backup settings", "settings");
        let mut tx = self.begin().await?;
        let (version, op) = if let Some(expected) = expected {
            let next = expected.next();
            let (next_value, expected_value) = (next.value(), expected.value());
            let updated = sqlx::query!(
                "UPDATE settings SET value = ?, version = ?, updated_at = ?
                 WHERE key = ? AND version = ?",
                json,
                next_value,
                millis,
                SETTINGS_KEY,
                expected_value,
            )
            .execute(&mut *tx)
            .await
            .map_err(database)?;
            if updated.rows_affected() == 0 {
                return Err(conflict());
            }
            (next, ChangeOp::Update)
        } else {
            let inserted = sqlx::query!(
                "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
                 ON CONFLICT (key) DO NOTHING",
                SETTINGS_KEY,
                json,
                millis,
            )
            .execute(&mut *tx)
            .await
            .map_err(database)?;
            if inserted.rows_affected() == 0 {
                return Err(conflict());
            }
            (Version::INITIAL, ChangeOp::Insert)
        };
        let change = change_feed::record(&mut tx, Entity::Setting, BACKUPS_FEED_ID, op, at).await?;
        tx.commit().await.map_err(database)?;
        Ok((version, change))
    }

    async fn last_restore(&self) -> Result<Option<LastRestore>, AppError> {
        let value = sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?", RESTORE_KEY)
            .fetch_optional(&self.reader)
            .await
            .map_err(database)?;
        value
            .map(|text| LastRestore::parse(&text).ok_or_else(|| corrupt("last restore").into()))
            .transpose()
    }

    async fn put_last_restore(
        &self,
        restore: &LastRestore,
        at: Timestamp,
    ) -> Result<Change, AppError> {
        let json = restore.to_json().to_string();
        let millis = at.as_millis();
        let mut tx = self.begin().await?;
        sqlx::query!(
            "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
             ON CONFLICT (key) DO UPDATE
                 SET value = excluded.value, version = version + 1,
                     updated_at = excluded.updated_at",
            RESTORE_KEY,
            json,
            millis,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = change_feed::record(
            &mut tx,
            Entity::Setting,
            BACKUPS_FEED_ID,
            ChangeOp::Update,
            at,
        )
        .await?;
        tx.commit().await.map_err(database)?;
        Ok(change)
    }
}

fn aside_of(database: &Path) -> PathBuf {
    let mut name = database.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(ASIDE);
    database.with_file_name(name)
}

fn sidecars(database: &Path) -> [PathBuf; 2] {
    ["-wal", "-shm"].map(|suffix| {
        let mut name = database.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    })
}

/// Puts `staged` in place of the closed `database`; the old file stays aside for now.
pub fn swap_in(database: &Path, staged: &Path) -> io::Result<()> {
    let aside = aside_of(database);
    remove_if_present(&aside)?;
    // a log of the old file would be replayed into the new one
    for sidecar in sidecars(database) {
        remove_if_present(&sidecar)?;
    }
    if database.exists() {
        fs::rename(database, &aside)?;
    }
    fs::rename(staged, database)
}

/// Brings the old database back after the swapped one failed to open.
pub fn swap_back(database: &Path) -> io::Result<()> {
    let aside = aside_of(database);
    if !aside.exists() {
        return Ok(());
    }
    for sidecar in sidecars(database) {
        remove_if_present(&sidecar)?;
    }
    remove_if_present(database)?;
    fs::rename(aside, database)
}

/// Drops the old database once the swapped one opened.
pub fn finish_swap(database: &Path) -> io::Result<()> {
    remove_if_present(&aside_of(database))
}

/// What a swap a crash interrupted left behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interrupted {
    Nothing,
    /// The old database was aside and the new one never arrived: the old one is back.
    PutBack,
    /// The new database is in place; opening it decides, then [`finish_swap`] drops the old one.
    Swapped,
}

/// Settles a swap a crash cut short; called before the database opens.
pub fn settle_interrupted_swap(database: &Path) -> io::Result<Interrupted> {
    if !aside_of(database).exists() {
        return Ok(Interrupted::Nothing);
    }
    if database.exists() {
        return Ok(Interrupted::Swapped);
    }
    swap_back(database)?;
    Ok(Interrupted::PutBack)
}

#[cfg(test)]
mod tests {
    use nullradix_app::backups::RestoreOutcome;
    use nullradix_domain::backup::BackupReason;
    use sqlx::SqlitePool;

    use super::*;

    const BEFORE_LAST: i64 = 20_261_128_000_000;

    async fn file_store(dir: &Path) -> (Store, PathBuf) {
        let path = dir.join("nullradix.db");
        (Store::open(&path).await.unwrap(), path)
    }

    async fn write_project(store: &Store, key: &str) {
        sqlx::query(
            "INSERT INTO projects (id, key, name, created_at, updated_at) VALUES (?, ?, ?, 1, 1)",
        )
        .bind(uuid::Uuid::now_v7().as_bytes().to_vec())
        .bind(key)
        .bind(format!("Project {key}"))
        .execute(&store.writer)
        .await
        .unwrap();
    }

    async fn project_keys(pool: &SqlitePool) -> Vec<String> {
        sqlx::query_scalar("SELECT key FROM projects ORDER BY key")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    fn name(reason: BackupReason) -> String {
        BackupName::new(Timestamp::from_millis(1_764_411_300_000), reason).to_string()
    }

    #[tokio::test]
    async fn a_snapshot_is_a_checked_plain_copy_and_writers_go_on() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = file_store(dir.path()).await;
        write_project(&store, "ARC").await;
        let folder = dir.path().join("backups");
        // an open write keeps the writer busy; the copy reads beside it
        let mut tx = store.begin().await.unwrap();
        sqlx::query("UPDATE projects SET name = 'Busy'")
            .execute(&mut *tx)
            .await
            .unwrap();
        let file = name(BackupReason::Manual);
        let verdict = store.snapshot(&folder, &file).await.unwrap();
        tx.commit().await.unwrap();
        assert!(matches!(verdict, Verdict::Usable { behind: false, .. }));
        let listed: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(listed, vec![file.clone()]);
        let copy = Store::open_unmigrated(&folder.join(&file))
            .await
            .unwrap()
            .unwrap();
        let (mode, name): (String, String) = (
            sqlx::query_scalar("PRAGMA journal_mode")
                .fetch_one(&copy.reader)
                .await
                .unwrap(),
            sqlx::query_scalar("SELECT name FROM projects")
                .fetch_one(&copy.reader)
                .await
                .unwrap(),
        );
        assert_eq!(mode, "delete");
        assert_eq!(name, "Project ARC");
        copy.close().await;
        store.close().await;
    }

    #[tokio::test]
    async fn checks_tell_damaged_foreign_unfinished_and_newer_files() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("notes.db");
        fs::write(&text, b"just some text, no database").unwrap();
        assert!(matches!(
            check_file(&text).await.unwrap(),
            Verdict::Unusable(Unusable::Damaged(_))
        ));

        let foreign = dir.path().join("foreign.db");
        let pool = SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&foreign)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        sqlx::query("CREATE TABLE things (id INTEGER)")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        assert_eq!(
            check_file(&foreign).await.unwrap(),
            Verdict::Unusable(Unusable::Foreign)
        );

        let (store, path) = file_store(dir.path()).await;
        store.close().await;
        assert!(matches!(
            check_file(&path).await.unwrap(),
            Verdict::Usable { behind: false, .. }
        ));
        let edit = |sql: &'static str| {
            let path = path.clone();
            async move {
                let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
                    .await
                    .unwrap();
                sqlx::query(sql).execute(&pool).await.unwrap();
                pool.close().await;
            }
        };
        edit("INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (99991231000000, 'future', 1, x'00', 0)").await;
        assert_eq!(
            check_file(&path).await.unwrap(),
            Verdict::Unusable(Unusable::Newer {
                version: 99_991_231_000_000
            })
        );
        edit("UPDATE _sqlx_migrations SET success = 0 WHERE version = 99991231000000").await;
        assert_eq!(
            check_file(&path).await.unwrap(),
            Verdict::Unusable(Unusable::Unfinished)
        );
        edit("DELETE FROM _sqlx_migrations WHERE version = 99991231000000").await;
        edit("UPDATE _sqlx_migrations SET checksum = x'00' WHERE version = (SELECT min(version) FROM _sqlx_migrations)").await;
        assert_eq!(
            check_file(&path).await.unwrap(),
            Verdict::Unusable(Unusable::Foreign)
        );
        assert!(!dir.path().join("nullradix.db-wal").exists());
    }

    #[tokio::test]
    async fn a_damaged_page_fails_the_integrity_check() {
        let dir = tempfile::tempdir().unwrap();
        let (store, path) = file_store(dir.path()).await;
        for key in ["AAA", "BBB", "CCC"] {
            write_project(&store, key).await;
        }
        store.checkpoint().await.unwrap();
        store.close().await;
        let mut bytes = fs::read(&path).unwrap();
        let page = 4096;
        // the second page onwards holds tables; scramble one in the middle
        let middle = (bytes.len() / page / 2).max(1) * page;
        for byte in &mut bytes[middle..middle + 200] {
            *byte = 0xa5;
        }
        fs::write(&path, bytes).unwrap();
        assert!(matches!(
            check_file(&path).await.unwrap(),
            Verdict::Unusable(Unusable::Damaged(_))
        ));
    }

    #[tokio::test]
    async fn staging_copies_and_checks_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let (store, path) = file_store(dir.path()).await;
        store.checkpoint().await.unwrap();
        let staged = dir.path().join("restore").join("restore.db");
        let verdict = store.stage(&path, &staged).await.unwrap();
        assert!(matches!(verdict, Verdict::Usable { .. }));
        assert!(staged.is_file());
        let junk = dir.path().join("junk.db");
        fs::write(&junk, b"no database").unwrap();
        let verdict = store.stage(&junk, &staged).await.unwrap();
        assert!(matches!(verdict, Verdict::Unusable(Unusable::Damaged(_))));
        assert!(!partial_of(&staged).exists());
        store.close().await;
    }

    #[tokio::test]
    async fn lists_only_backup_names_and_a_missing_folder_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory().await.unwrap();
        let folder = dir.path().join("backups");
        assert_eq!(store.list(&folder).await.unwrap(), Vec::new());
        fs::create_dir_all(folder.join(name(BackupReason::Scheduled))).unwrap();
        fs::write(folder.join("notes.txt"), b"x").unwrap();
        fs::write(
            folder.join(format!("{}.partial", name(BackupReason::Manual))),
            b"x",
        )
        .unwrap();
        fs::write(folder.join(name(BackupReason::Manual)), b"12345").unwrap();
        let found = store.list(&folder).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].size, 5);
        assert_eq!(found[0].name.reason(), BackupReason::Manual);
        assert!(
            store
                .exists(&folder.join(name(BackupReason::Manual)))
                .await
                .unwrap()
        );
        store
            .remove(&folder.join(name(BackupReason::Manual)))
            .await
            .unwrap();
        store
            .remove(&folder.join(name(BackupReason::Manual)))
            .await
            .unwrap();
        assert!(
            !store
                .exists(&folder.join(name(BackupReason::Manual)))
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn settings_and_the_last_restore_live_in_the_settings_table() {
        let store = Store::in_memory().await.unwrap();
        assert_eq!(store.backup_settings().await.unwrap(), None);
        let settings = BackupSettings::new(false, 6, 3, None).unwrap();
        let at = Timestamp::from_millis(5);
        let (version, change) = store
            .put_backup_settings(&settings, None, at)
            .await
            .unwrap();
        assert_eq!(
            (change.entity, change.entity_id, change.op),
            (Entity::Setting, BACKUPS_FEED_ID, ChangeOp::Insert)
        );
        let stale = store.put_backup_settings(&settings, None, at).await;
        assert_eq!(stale.unwrap_err().code(), "version-conflict");
        let (next, _) = store
            .put_backup_settings(&settings, Some(version), at)
            .await
            .unwrap();
        assert_eq!(next, version.next());
        let stale = store
            .put_backup_settings(&settings, Some(version), at)
            .await;
        assert_eq!(stale.unwrap_err().code(), "version-conflict");
        assert_eq!(
            store.backup_settings().await.unwrap(),
            Some(StoredBackupSettings {
                settings,
                version: next
            })
        );
        let restore = LastRestore {
            at,
            source: String::from("old.db"),
            outcome: RestoreOutcome::Restored,
            detail: String::from("restored"),
            safety: None,
        };
        store.put_last_restore(&restore, at).await.unwrap();
        store.put_last_restore(&restore, at).await.unwrap();
        assert_eq!(store.last_restore().await.unwrap(), Some(restore));
    }

    #[tokio::test]
    async fn pending_migrations_are_seen_before_opening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nullradix.db");
        assert!(Store::open_unmigrated(&path).await.unwrap().is_none());
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        MIGRATOR.run_to(BEFORE_LAST, &pool).await.unwrap();
        pool.close().await;
        let old = Store::open_unmigrated(&path).await.unwrap().unwrap();
        assert!(old.migrations_pending().await.unwrap());
        old.close().await;
        Store::open(&path).await.unwrap().close().await;
        let current = Store::open_unmigrated(&path).await.unwrap().unwrap();
        assert!(!current.migrations_pending().await.unwrap());
        current.close().await;
        let empty = dir.path().join("empty.db");
        fs::write(&empty, b"").unwrap();
        let fresh = Store::open_unmigrated(&empty).await.unwrap().unwrap();
        assert!(!fresh.migrations_pending().await.unwrap());
        fresh.close().await;
    }

    #[tokio::test]
    async fn a_restore_round_trip_brings_old_data_back_and_migrates_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nullradix.db");
        // an older release wrote the backup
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
        MIGRATOR.run_to(BEFORE_LAST, &pool).await.unwrap();
        pool.close().await;
        let old = Store::open_unmigrated(&path).await.unwrap().unwrap();
        write_project(&old, "OLD").await;
        let folder = dir.path().join("backups");
        let backup = name(BackupReason::PreMigration);
        let verdict = old.snapshot(&folder, &backup).await.unwrap();
        assert!(matches!(verdict, Verdict::Usable { behind: true, .. }));
        old.close().await;

        // the current release moves on and writes more
        let store = Store::open(&path).await.unwrap();
        write_project(&store, "NEW").await;
        assert_eq!(project_keys(&store.reader).await, ["NEW", "OLD"]);
        let staged = dir.path().join("restore").join("restore.db");
        let verdict = store.stage(&folder.join(&backup), &staged).await.unwrap();
        assert!(matches!(verdict, Verdict::Usable { behind: true, .. }));
        store.checkpoint().await.unwrap();
        store.close().await;

        swap_in(&path, &staged).unwrap();
        assert!(!staged.exists());
        assert_eq!(
            settle_interrupted_swap(&path).unwrap(),
            Interrupted::Swapped
        );
        let restored = Store::open(&path).await.unwrap();
        assert_eq!(project_keys(&restored.reader).await, ["OLD"]);
        assert!(!restored.migrations_pending().await.unwrap());
        restored.close().await;
        finish_swap(&path).unwrap();
        assert_eq!(
            settle_interrupted_swap(&path).unwrap(),
            Interrupted::Nothing
        );
        assert!(matches!(
            check_file(&path).await.unwrap(),
            Verdict::Usable { behind: false, .. }
        ));
    }

    #[tokio::test]
    async fn a_failed_swap_puts_the_old_database_back() {
        let dir = tempfile::tempdir().unwrap();
        let (store, path) = file_store(dir.path()).await;
        write_project(&store, "KEEP").await;
        store.checkpoint().await.unwrap();
        store.close().await;
        let staged = dir.path().join("staged.db");
        fs::write(&staged, b"not a database at all").unwrap();
        swap_in(&path, &staged).unwrap();
        assert!(Store::open(&path).await.is_err());
        swap_back(&path).unwrap();
        let back = Store::open(&path).await.unwrap();
        assert_eq!(project_keys(&back.reader).await, ["KEEP"]);
        back.close().await;
        assert_eq!(
            settle_interrupted_swap(&path).unwrap(),
            Interrupted::Nothing
        );
    }

    #[tokio::test]
    async fn a_crash_between_the_two_moves_puts_the_old_database_back() {
        let dir = tempfile::tempdir().unwrap();
        let (store, path) = file_store(dir.path()).await;
        write_project(&store, "KEEP").await;
        store.checkpoint().await.unwrap();
        store.close().await;
        fs::rename(&path, aside_of(&path)).unwrap();
        assert_eq!(
            settle_interrupted_swap(&path).unwrap(),
            Interrupted::PutBack
        );
        let back = Store::open(&path).await.unwrap();
        assert_eq!(project_keys(&back.reader).await, ["KEEP"]);
        back.close().await;
    }
}
