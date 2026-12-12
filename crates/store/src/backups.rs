//! Backup copies of the database, their checks and the swap of a restore.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use nullradix_app::backups::{
    BACKUPS_FEED_ID, BackupEntry, BackupFiles, BackupSettingsRepository, LastRestore,
    StoredBackupSettings, Unusable, Verdict, parse_settings, settings_json,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::backup::{BackupName, BackupSettings};
use nullradix_domain::{Timestamp, Version};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Connection, Row, SqliteConnection};

use crate::error::database;
use crate::swap::{beside, remove_if_present, remove_with_sidecars, sync_folder, wal_of};
use crate::{BUSY_TIMEOUT, MIGRATOR, Store, StoreError, change_feed};

/// Key of the backup settings in the settings table.
const SETTINGS_KEY: &str = "backups";
/// Key of the outcome of the last restore.
const RESTORE_KEY: &str = "backup-last-restore";
/// Key of the schema the last backup before migrating was taken of.
const BEFORE_MIGRATING_KEY: &str = "backup-before-migrating";
/// Finds the migrations table of a database file.
const TRACKED: &str =
    "SELECT name FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'";
/// Ends the name of a copy still being written, after a dot.
const PARTIAL: &str = "partial";
/// Names the data folder whose backups a folder holds.
const OWNER: &str = ".nullradix-owner";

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

// runtime queries: the file under check is not the schema the query cache knows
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
    let tracked: Option<String> = sqlx::query_scalar(TRACKED)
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

/// Removes copies a backup cut short left in `folder`; only the writing lock holder calls it.
fn remove_partials(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let left = name
            .to_str()
            .map(|name| {
                name.strip_suffix("-wal")
                    .or_else(|| name.strip_suffix("-shm"))
                    .unwrap_or(name)
            })
            .and_then(|name| name.strip_suffix(PARTIAL))
            .and_then(|name| name.strip_suffix('.'))
            .and_then(BackupName::parse);
        if left.is_some() && entry.file_type()?.is_file() {
            remove_if_present(&entry.path())?;
        }
    }
    Ok(())
}

/// Copies the bytes into an existing file; its owner and mode stay as they are.
fn copy_into(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = fs::File::open(from)?;
    let mut target = fs::OpenOptions::new().write(true).truncate(true).open(to)?;
    io::copy(&mut source, &mut target)?;
    target.sync_all()
}

/// Gives a fresh copy a rollback journal; checks and moves then leave no sidecars.
async fn settle_copy(path: &Path) -> Result<(), StoreError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .busy_timeout(BUSY_TIMEOUT);
    let mut connection = SqliteConnection::connect_with(&options).await?;
    let settled = sqlx::query("PRAGMA journal_mode = DELETE")
        .execute(&mut connection)
        .await;
    // a dropped connection closes later, and Windows refuses to remove an open file
    connection.close().await?;
    settled?;
    Ok(())
}

/// Drops the code map from a fresh copy: it is rebuilt from the checkouts, and big.
async fn leave_out_code_map(path: &Path) -> Result<(), StoreError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(false)
        .busy_timeout(BUSY_TIMEOUT);
    let mut connection = SqliteConnection::connect_with(&options).await?;
    let emptied = empty_code_map(&mut connection).await;
    // a dropped connection closes later, and Windows refuses to remove an open file
    connection.close().await?;
    emptied?;
    Ok(())
}

async fn empty_code_map(connection: &mut SqliteConnection) -> Result<(), sqlx::Error> {
    // a copy of an older release has no such table yet
    let present: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'code_indexes'",
    )
    .fetch_one(&mut *connection)
    .await?;
    if present == 0 {
        return Ok(());
    }
    // row by row the cascades and the search triggers take long; the trigger is put back as it was
    let trigger: Option<String> = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = 'code_symbols_ad'",
    )
    .fetch_optional(&mut *connection)
    .await?;
    let mut tx = connection.begin().await?;
    sqlx::query("DROP TRIGGER IF EXISTS code_symbols_ad")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM code_edges")
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO code_symbol_search (code_symbol_search) VALUES ('delete-all')")
        .execute(&mut *tx)
        .await?;
    for table in ["code_symbols", "code_files", "code_indexes"] {
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table}")))
            .execute(&mut *tx)
            .await?;
    }
    if let Some(sql) = trigger {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    sqlx::query("VACUUM").execute(&mut *connection).await?;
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
            // a restore may rely on this copy: its content first, then its name
            fs::OpenOptions::new()
                .write(true)
                .open(&partial)?
                .sync_all()?;
            fs::rename(&partial, &target)?;
            sync_folder(&target)
        } else {
            remove_with_sidecars(&partial)
        }
    })
    .await?;
    Ok(verdict)
}

impl Store {
    /// Opens an existing database without migrating it; `None` when there is no file.
    pub async fn open_unmigrated(path: &Path) -> Result<Option<Self>, StoreError> {
        let probe = path.to_path_buf();
        let found = tokio::task::spawn_blocking(move || fs::symlink_metadata(probe))
            .await
            .map_err(|error| StoreError::Io(io::Error::other(error)))?;
        match found {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(StoreError::Io(error)),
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
            anchor: None,
        }))
    }

    /// Whether opening would apply migrations to a database that already holds some.
    pub async fn migrations_pending(&self) -> Result<bool, StoreError> {
        let tracked: Option<String> = sqlx::query_scalar(TRACKED)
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

    /// The newest migration applied; 0 for a database without any.
    async fn newest_applied(&self) -> Result<i64, StoreError> {
        let tracked: Option<String> = sqlx::query_scalar(TRACKED)
            .fetch_optional(&self.reader)
            .await?;
        if tracked.is_none() {
            return Ok(0);
        }
        let newest: Option<i64> = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(&self.reader)
            .await?;
        Ok(newest.unwrap_or(0))
    }

    /// Whether a backup before migrating was taken of the schema this database has now.
    pub async fn backed_up_before_migrating(&self) -> Result<bool, StoreError> {
        let newest = self.newest_applied().await?;
        let stored: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(BEFORE_MIGRATING_KEY)
            .fetch_optional(&self.reader)
            .await?;
        Ok(stored.is_some_and(|text| text.parse::<i64>() == Ok(newest)))
    }

    /// Remembers that a backup before migrating was taken of the schema this database has now.
    pub async fn mark_backed_up_before_migrating(&self, at: Timestamp) -> Result<(), StoreError> {
        let newest = self.newest_applied().await?;
        sqlx::query(
            "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
             ON CONFLICT (key) DO UPDATE
                 SET value = excluded.value, version = version + 1,
                     updated_at = excluded.updated_at",
        )
        .bind(BEFORE_MIGRATING_KEY)
        .bind(newest.to_string())
        .bind(at.as_millis())
        .execute(&self.writer)
        .await?;
        Ok(())
    }

    /// Moves the whole write-ahead log into the database file; a reader in the way fails it.
    pub async fn checkpoint(&self) -> Result<(), StoreError> {
        let (busy, _, _): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
            .fetch_one(&self.writer)
            .await?;
        if busy != 0 {
            return Err(StoreError::CheckpointBusy);
        }
        Ok(())
    }
}

#[async_trait]
impl BackupFiles for Store {
    async fn snapshot(&self, folder: &Path, name: &str) -> Result<Verdict, AppError> {
        let target = folder.join(name);
        let partial = beside(&target, PARTIAL);
        let (dir, empty) = (folder.to_path_buf(), partial.clone());
        blocking(move || {
            nullradix_os::create_data_dir(&dir)?;
            remove_partials(&dir)?;
            // VACUUM INTO fills an empty file and keeps its owner-only mode
            nullradix_os::ensure_private_file(&empty)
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
        match leave_out_code_map(&partial).await {
            // a damaged copy is for the check below to report
            Ok(()) | Err(StoreError::Database(sqlx::Error::Database(_))) => {}
            Err(error) => {
                let leftover = partial.clone();
                blocking(move || remove_if_present(&leftover)).await?;
                return Err(error.into());
            }
        }
        keep_if_usable(partial, target).await
    }

    async fn stage(&self, source: &Path, staged: &Path) -> Result<Verdict, AppError> {
        let partial = beside(staged, PARTIAL);
        let (from, to) = (source.to_path_buf(), partial.clone());
        blocking(move || {
            if let Some(dir) = to.parent() {
                nullradix_os::create_data_dir(dir)?;
            }
            remove_if_present(&wal_of(&to))?;
            remove_if_present(&to)?;
            nullradix_os::ensure_private_file(&to)?;
            copy_into(&from, &to)?;
            // a log beside the file holds writes not in it yet; the settle step merges them
            let logged = match fs::symlink_metadata(wal_of(&from)) {
                Ok(log) => log.len() > 0,
                Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                Err(error) => return Err(error),
            };
            if logged {
                nullradix_os::ensure_private_file(&wal_of(&to))?;
                copy_into(&wal_of(&from), &wal_of(&to))?;
            }
            Ok(())
        })
        .await?;
        keep_if_usable(partial, staged.to_path_buf()).await
    }

    async fn list(&self, folder: &Path) -> Result<Vec<BackupEntry>, AppError> {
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
                let metadata = fs::symlink_metadata(entry.path())?;
                if metadata.is_file() {
                    found.push(BackupEntry {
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

    async fn owner(
        &self,
        folder: &Path,
        owner: &str,
        mark: bool,
    ) -> Result<Option<String>, AppError> {
        let (path, owner) = (folder.join(OWNER), owner.to_owned());
        blocking(move || match fs::read_to_string(&path) {
            Ok(found) => Ok(Some(found)),
            Err(error) if error.kind() == io::ErrorKind::NotFound && mark => {
                if let Some(dir) = path.parent() {
                    nullradix_os::create_data_dir(dir)?;
                }
                nullradix_os::write_private(&path, owner.as_bytes())?;
                Ok(Some(owner))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        })
        .await
    }

    async fn exists(&self, file: &Path) -> Result<bool, AppError> {
        let file = file.to_path_buf();
        blocking(move || match fs::symlink_metadata(&file) {
            Ok(metadata) => Ok(metadata.is_file()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        })
        .await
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

#[cfg(test)]
mod tests {
    use nullradix_app::backups::RestoreOutcome;
    use nullradix_domain::backup::BackupReason;
    use sqlx::SqlitePool;

    use super::*;
    use crate::swap::{Interrupted, finish_swap, settle_interrupted_swap, swap_back, swap_in};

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
        assert!(!beside(&staged, PARTIAL).exists());
        store.close().await;
    }

    #[tokio::test]
    async fn a_log_that_cannot_be_looked_at_fails_the_stage() {
        let dir = tempfile::tempdir().unwrap();
        let (store, path) = file_store(dir.path()).await;
        store.checkpoint().await.unwrap();
        // the longest name a folder takes: the name of its log is one too long to look at
        let source = dir.path().join("a".repeat(252));
        fs::copy(&path, &source).unwrap();
        let staged = dir.path().join("restore").join("restore.db");
        assert!(store.stage(&source, &staged).await.is_err());
        assert!(!staged.exists());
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

        swap_in(&path, &staged, "note", false).unwrap();
        assert!(!staged.exists());
        assert!(matches!(
            settle_interrupted_swap(&path).unwrap(),
            Interrupted::Swapped { .. }
        ));
        let restored = Store::open(&path).await.unwrap();
        assert_eq!(project_keys(&restored.reader).await, ["OLD"]);
        assert!(!restored.migrations_pending().await.unwrap());
        restored.close().await;
        assert_eq!(finish_swap(&path).unwrap(), None);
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
    async fn a_failed_swap_puts_the_old_database_back_with_its_unmerged_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nullradix.db");
        let store = Store::open(&path).await.unwrap();
        write_project(&store, "KEEP").await;
        // the log still holds the write; it must move with the file and come back with it
        let wal = wal_of(&path);
        let staged = dir.path().join("staged.db");
        fs::write(&staged, b"not a database at all").unwrap();
        let copy = dir.path().join("copy");
        fs::create_dir_all(&copy).unwrap();
        fs::copy(&path, copy.join("nullradix.db")).unwrap();
        fs::copy(&wal, wal_of(&copy.join("nullradix.db"))).unwrap();
        store.close().await;
        let path = copy.join("nullradix.db");
        swap_in(&path, &staged, "note", false).unwrap();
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
    async fn a_folder_is_marked_once_and_read_after() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory().await.unwrap();
        let folder = dir.path().join("backups");
        assert_eq!(
            store.owner(&folder, "/data/one", false).await.unwrap(),
            None
        );
        assert!(!folder.exists());
        let marked = store.owner(&folder, "/data/one", true).await.unwrap();
        assert_eq!(marked.as_deref(), Some("/data/one"));
        let kept = store.owner(&folder, "/data/two", true).await.unwrap();
        assert_eq!(kept.as_deref(), Some("/data/one"));
        assert_eq!(store.list(&folder).await.unwrap(), Vec::new());
    }

    #[tokio::test]
    async fn the_backup_before_migrating_is_remembered_per_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nullradix.db");
        crate::testing::database_behind(&path).await.unwrap();
        let old = Store::open_unmigrated(&path).await.unwrap().unwrap();
        assert!(!old.backed_up_before_migrating().await.unwrap());
        old.mark_backed_up_before_migrating(Timestamp::from_millis(1))
            .await
            .unwrap();
        assert!(old.backed_up_before_migrating().await.unwrap());
        old.close().await;
        // the next schema needs a backup of its own
        let current = Store::open(&path).await.unwrap();
        assert!(!current.backed_up_before_migrating().await.unwrap());
        current.close().await;
    }

    #[tokio::test]
    async fn a_failed_open_lets_go_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nullradix.db");
        crate::testing::database_behind(&path).await.unwrap();
        // a writer that holds the lock makes the pending migration fail, not the connect
        let holder = SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal),
        )
        .await
        .unwrap();
        let mut held = holder.begin().await.unwrap();
        sqlx::query("CREATE TABLE held (id INTEGER)")
            .execute(&mut *held)
            .await
            .unwrap();
        let failed = Store::open(&path).await.unwrap_err();
        assert!(matches!(failed, StoreError::Migration(_)), "{failed:?}");
        held.rollback().await.unwrap();
        holder.close().await;
        // Windows refuses to rename a file a pool still holds open
        fs::rename(&path, dir.path().join("moved.db")).unwrap();
        assert!(!wal_of(&path).exists() || fs::remove_file(wal_of(&path)).is_ok());
    }

    #[tokio::test]
    async fn a_copy_cut_short_is_removed_by_the_next_backup() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = file_store(dir.path()).await;
        let folder = dir.path().join("backups");
        fs::create_dir_all(&folder).unwrap();
        let left = folder.join(format!("{}.{PARTIAL}", name(BackupReason::Scheduled)));
        let left_log = wal_of(&left);
        fs::write(&left_log, b"half log").unwrap();
        let foreign = folder.join("notes.partial");
        fs::write(&left, b"half").unwrap();
        fs::write(&foreign, b"mine").unwrap();
        let verdict = store
            .snapshot(&folder, &name(BackupReason::Manual))
            .await
            .unwrap();
        assert!(matches!(verdict, Verdict::Usable { .. }));
        assert!(!left.exists());
        assert!(!left_log.exists());
        assert!(foreign.exists());
        store.close().await;
    }

    #[tokio::test]
    async fn a_file_with_a_hot_log_is_staged_with_its_last_writes() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("live").join("nullradix.db");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        let store = Store::open(&source).await.unwrap();
        write_project(&store, "HOT").await;
        let other = dir.path().join("copy.db");
        fs::copy(&source, &other).unwrap();
        fs::copy(wal_of(&source), wal_of(&other)).unwrap();
        store.close().await;
        assert!(fs::metadata(wal_of(&other)).unwrap().len() > 0);
        let staged = dir.path().join("restore").join("restore.db");
        let verdict = Store::in_memory()
            .await
            .unwrap()
            .stage(&other, &staged)
            .await
            .unwrap();
        assert!(matches!(verdict, Verdict::Usable { .. }));
        assert!(!wal_of(&staged).exists());
        let opened = Store::open(&staged).await.unwrap();
        assert_eq!(project_keys(&opened.reader).await, ["HOT"]);
        opened.close().await;
    }

    // links need a right Windows grants only to some accounts; Linux CI runs this
    #[cfg(unix)]
    #[tokio::test]
    async fn a_symlink_is_no_backup_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory().await.unwrap();
        let target = dir.path().join("target.db");
        fs::write(&target, b"x").unwrap();
        let link = dir.path().join(name(BackupReason::Manual));
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(!store.exists(&link).await.unwrap());
        assert_eq!(store.list(dir.path()).await.unwrap(), Vec::new());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn copies_and_their_folder_are_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (store, path) = file_store(dir.path()).await;
        let folder = dir.path().join("chosen").join("backups");
        let file = name(BackupReason::Manual);
        store.snapshot(&folder, &file).await.unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder.join(&file)), 0o600);
        assert_eq!(mode(&folder), 0o700);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let staged = dir.path().join("restore").join("restore.db");
        store.checkpoint().await.unwrap();
        store.stage(&path, &staged).await.unwrap();
        assert_eq!(mode(&staged), 0o600);
        store.close().await;
    }

    #[tokio::test]
    async fn a_checkpoint_with_a_reader_in_the_way_fails() {
        let dir = tempfile::tempdir().unwrap();
        let (store, path) = file_store(dir.path()).await;
        write_project(&store, "AAA").await;
        let reader = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
            .await
            .unwrap();
        let mut held = reader.begin().await.unwrap();
        let _: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
            .fetch_one(&mut *held)
            .await
            .unwrap();
        write_project(&store, "BBB").await;
        assert!(matches!(
            store.checkpoint().await,
            Err(StoreError::CheckpointBusy)
        ));
        held.rollback().await.unwrap();
        reader.close().await;
        store.checkpoint().await.unwrap();
        store.close().await;
    }

    #[tokio::test]
    async fn a_snapshot_leaves_the_code_map_out_and_a_restored_database_indexes_again() {
        use nullradix_app::code_map::CodeIndexRepository;

        let dir = tempfile::tempdir().unwrap();
        let (store, _) = file_store(dir.path()).await;
        write_project(&store, "ARC").await;
        let repository = uuid::Uuid::from_u128(1);
        for sql in [
            "INSERT INTO repositories (id, name, created_at, updated_at) VALUES (x'00000000000000000000000000000001', 'arches', 1, 1)",
            "INSERT INTO code_indexes (id, repository_id, root, state, created_at, updated_at) VALUES (1, x'00000000000000000000000000000001', '/work', 'idle', 1, 1)",
            "INSERT INTO code_files (id, index_id, path, language, hash, size) VALUES (1, 1, 'a.rs', 'rust', '0000000000000000000000000000000000000000000000000000000000000000', 1)",
            "INSERT INTO code_symbols (id, file_id, kind, name, qualified_name, start_line, end_line) VALUES (1, 1, 'function', 'top', 'a::top', 1, 2)",
            "INSERT INTO code_edges (index_id, from_symbol, target_name, kind, line) VALUES (1, 1, 'x', 'calls', 1)",
        ] {
            sqlx::query(sql).execute(&store.writer).await.unwrap();
        }
        let folder = dir.path().join("backups");
        let file = name(BackupReason::Manual);
        let verdict = store.snapshot(&folder, &file).await.unwrap();
        assert!(matches!(verdict, Verdict::Usable { .. }));
        let copy = Store::open_unmigrated(&folder.join(&file))
            .await
            .unwrap()
            .unwrap();
        for table in [
            "code_indexes",
            "code_files",
            "code_symbols",
            "code_edges",
            "code_symbol_search",
        ] {
            let rows: i64 =
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                    .fetch_one(&copy.reader)
                    .await
                    .unwrap();
            assert_eq!(rows, 0, "{table}");
        }
        assert_eq!(project_keys(&copy.reader).await, ["ARC"]);
        // the search index is whole and still kept by its trigger
        sqlx::query(
            "INSERT INTO code_symbol_search (code_symbol_search) VALUES ('integrity-check')",
        )
        .execute(&copy.writer)
        .await
        .unwrap();
        let trigger: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND name = 'code_symbols_ad'",
        )
        .fetch_one(&copy.reader)
        .await
        .unwrap();
        assert_eq!(trigger, 1);
        copy.close().await;
        // the live database keeps its map
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM code_symbols")
            .fetch_one(&store.reader)
            .await
            .unwrap();
        assert_eq!(kept, 1);

        // restoring it and indexing again works
        let staged = dir.path().join("restore").join("restore.db");
        store.stage(&folder.join(&file), &staged).await.unwrap();
        store.checkpoint().await.unwrap();
        store.close().await;
        let path = dir.path().join("nullradix.db");
        swap_in(&path, &staged, "note", false).unwrap();
        settle_interrupted_swap(&path).unwrap();
        let restored = Store::open(&path).await.unwrap();
        let new = nullradix_domain::CodeIndex::initial(
            nullradix_domain::Id::from_uuid(repository),
            "/work",
            Timestamp::from_millis(5),
        )
        .unwrap();
        let index = restored.ensure(&new).await.unwrap();
        assert_eq!(index.state(), nullradix_domain::IndexState::Idle);
        assert_eq!(index.counts().files, 0);
        restored.close().await;
    }

    #[tokio::test]
    async fn a_copy_of_a_database_before_the_code_map_is_taken_as_it_is() {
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
        MIGRATOR.run_to(20_261_201_000_000, &pool).await.unwrap();
        pool.close().await;
        let old = Store::open_unmigrated(&path).await.unwrap().unwrap();
        write_project(&old, "OLD").await;
        let folder = dir.path().join("backups");
        let file = name(BackupReason::Manual);
        let verdict = old.snapshot(&folder, &file).await.unwrap();
        assert!(matches!(verdict, Verdict::Usable { behind: true, .. }));
        let copy = Store::open_unmigrated(&folder.join(&file))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(project_keys(&copy.reader).await, ["OLD"]);
        copy.close().await;
        old.close().await;
    }
}
