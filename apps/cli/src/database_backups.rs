//! Database backups around the daemon: before migrations, on a schedule and the swap of a restore.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use async_trait::async_trait;
use nullradix_app::backups::{
    ActiveRuns, BackupParts, BackupService, BackupSettingsRepository, LastRestore, RestoreOutcome,
    RestoreRequest, StoredBackupSettings,
};
use nullradix_app::dispatch::state::DispatcherStateService;
use nullradix_app::{AppError, Change, ChangeSignal, Clock, SystemClock};
use nullradix_domain::backup::{BackupReason, BackupSettings};
use nullradix_domain::{NetworkShares, Timestamp, Version};
use nullradix_store::Store;
use nullradix_store::backups::{
    Interrupted, finish_swap, settle_interrupted_swap, swap_back, swap_in,
};
use tokio::task;

use crate::config::Config;

/// Folder of the backups below the data folder unless the settings name another.
pub(crate) const BACKUPS_DIR: &str = "backups";
/// Folder holding the checked copy of a restore until the swap.
pub(crate) const RESTORE_DIR: &str = "restore";

pub(crate) fn database_path(config: &Config) -> PathBuf {
    config.paths.data.join("nullradix.db")
}

fn shares(config: &Config) -> NetworkShares {
    NetworkShares::new(&config.network_shares)
}

pub(crate) fn service(
    config: &Config,
    store: &Store,
    runs: Arc<dyn ActiveRuns>,
    signal: &ChangeSignal,
) -> Arc<BackupService> {
    service_with(config, store, Arc::new(store.clone()), runs, signal)
}

fn service_with(
    config: &Config,
    store: &Store,
    settings: Arc<dyn BackupSettingsRepository>,
    runs: Arc<dyn ActiveRuns>,
    signal: &ChangeSignal,
) -> Arc<BackupService> {
    Arc::new(BackupService::new(BackupParts {
        files: Arc::new(store.clone()),
        settings,
        runs,
        clock: Arc::new(SystemClock),
        signal: signal.clone(),
        default_folder: config.paths.data.join(BACKUPS_DIR),
        staging: config.paths.data.join(RESTORE_DIR),
        shares: shares(config),
    }))
}

/// No runs exist while the daemon has not started yet.
struct NoRuns;

#[async_trait]
impl ActiveRuns for NoRuns {
    async fn active_runs(&self) -> Result<usize, AppError> {
        Ok(0)
    }
}

/// The stored settings with the default folder, for when the chosen folder fails.
struct DefaultFolder(Store);

#[async_trait]
impl BackupSettingsRepository for DefaultFolder {
    async fn backup_settings(&self) -> Result<Option<StoredBackupSettings>, AppError> {
        Ok(self
            .0
            .backup_settings()
            .await?
            .map(|stored| StoredBackupSettings {
                settings: stored.settings.in_default_folder(),
                version: stored.version,
            }))
    }

    async fn put_backup_settings(
        &self,
        settings: &BackupSettings,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<(Version, Change), AppError> {
        self.0.put_backup_settings(settings, expected, at).await
    }

    async fn last_restore(&self) -> Result<Option<LastRestore>, AppError> {
        self.0.last_restore().await
    }

    async fn put_last_restore(
        &self,
        restore: &LastRestore,
        at: Timestamp,
    ) -> Result<Change, AppError> {
        self.0.put_last_restore(restore, at).await
    }
}

/// Settles a swap a crash cut short, then backs up a database the open is about to migrate.
pub(crate) async fn before_open(config: &Config) -> anyhow::Result<()> {
    let database = database_path(config);
    let path = database.clone();
    let interrupted = task::spawn_blocking(move || settle_interrupted_swap(&path))
        .await?
        .context("cannot settle an interrupted restore")?;
    match interrupted {
        Interrupted::Nothing => {}
        Interrupted::PutBack => {
            tracing::warn!("a restore was cut short, the previous database is back");
        }
        Interrupted::Swapped => {
            tracing::warn!("a restore was cut short after the swap, opening the restored database");
            open_swapped(&database).await?;
        }
    }
    let Some(old) = Store::open_unmigrated(&database)
        .await
        .context("cannot open the database to check its schema")?
    else {
        return Ok(());
    };
    let backed_up = back_up_if_behind(config, &old).await;
    old.close().await;
    backed_up
}

async fn back_up_if_behind(config: &Config, old: &Store) -> anyhow::Result<()> {
    if !old
        .migrations_pending()
        .await
        .context("cannot read the applied migrations")?
    {
        return Ok(());
    }
    let signal = ChangeSignal::new();
    let chosen = service(config, old, Arc::new(NoRuns), &signal);
    let error = match chosen.create(BackupReason::PreMigration).await {
        Ok(made) => {
            tracing::info!(backup = %made.name, "backed up the database before migrating it");
            return Ok(());
        }
        Err(error) => error,
    };
    let folder = chosen.folder().await?;
    let fallback = config.paths.data.join(BACKUPS_DIR);
    if folder == fallback {
        return Err(error).context("cannot back up the database before migrating it");
    }
    tracing::warn!(%error, folder = %folder.display(), "cannot back up into the chosen folder, using the default one");
    let default = service_with(
        config,
        old,
        Arc::new(DefaultFolder(old.clone())),
        Arc::new(NoRuns),
        &signal,
    );
    default
        .create(BackupReason::PreMigration)
        .await
        .context("cannot back up the database before migrating it")?;
    Ok(())
}

/// What the stopped daemon found before swapping: the request with its safety copy, or a refusal.
pub(crate) enum Prepared {
    Swap {
        request: RestoreRequest,
        safety: String,
    },
    Refused(LastRestore),
}

/// Checks once more that no run writes, then backs up the database a restore replaces.
pub(crate) async fn prepare(
    backups: &BackupService,
    runs: &dyn ActiveRuns,
    store: &Store,
    request: RestoreRequest,
) -> Prepared {
    let refuse = |detail: String| {
        Prepared::Refused(LastRestore {
            at: SystemClock.now(),
            source: request.source.clone(),
            outcome: RestoreOutcome::Refused,
            detail,
            safety: None,
        })
    };
    let prepared = match runs.active_runs().await {
        Ok(0) => match backups.create(BackupReason::PreRestore).await {
            Ok(safety) => match store.checkpoint().await {
                Ok(()) => Prepared::Swap {
                    safety: safety.name.to_string(),
                    request: request.clone(),
                },
                Err(error) => refuse(format!("cannot flush the database log: {error}")),
            },
            Err(error) => refuse(format!(
                "cannot back up the current database first: {}",
                error.message()
            )),
        },
        Ok(count) => refuse(format!(
            "{count} run(s) started while the restore waited; nothing was changed"
        )),
        Err(error) => refuse(format!("cannot count the active runs: {}", error.message())),
    };
    if let Prepared::Refused(_) = &prepared {
        let staged = request.staged.clone();
        // the next restore stages over it, so a leftover copy only costs disk space
        if let Err(error) = on_files("cannot remove the staged restore", move || {
            std::fs::remove_file(staged)
        })
        .await
        {
            tracing::warn!(error = %format!("{error:#}"), "the staged copy stays until the next restore");
        }
    }
    prepared
}

/// Blocking file work off the runtime, failing with `what` when it fails or cannot run.
async fn on_files(
    what: &'static str,
    work: impl FnOnce() -> io::Result<()> + Send + 'static,
) -> anyhow::Result<()> {
    task::spawn_blocking(work)
        .await
        .context(what)?
        .context(what)
}

/// Puts the staged database in place of the closed one and opens it, migrating an older schema.
pub(crate) async fn swap(config: &Config, request: RestoreRequest, safety: String) -> LastRestore {
    let database = database_path(config);
    let (path, staged) = (database.clone(), request.staged.clone());
    let swapped = on_files("cannot swap the files", move || swap_in(&path, &staged)).await;
    let result = match swapped {
        Ok(()) => open_swapped(&database).await,
        Err(error) => Err(error),
    };
    let (outcome, detail) = match result {
        Ok(()) => {
            tracing::info!(source = %request.source, "database restored");
            (
                RestoreOutcome::Restored,
                String::from("restored; the dispatcher stays off until you turn it on"),
            )
        }
        Err(error) => {
            tracing::error!(error = %format!("{error:#}"), "restore failed");
            (RestoreOutcome::Failed, format!("{error:#}"))
        }
    };
    LastRestore {
        at: SystemClock.now(),
        source: request.source,
        outcome,
        detail,
        safety: Some(safety),
    }
}

/// Opens the database a swap put in place; a failed open brings the replaced one back.
async fn open_swapped(database: &Path) -> anyhow::Result<()> {
    if let Err(error) = open_restored(database).await {
        let path = database.to_path_buf();
        let failed = error.context("the restored database did not open");
        return Err(
            match on_files("cannot put the previous database back", move || {
                swap_back(&path)
            })
            .await
            {
                Ok(()) => failed.context("the previous database is back"),
                Err(back) => failed.context(format!("{back:#}")),
            },
        );
    }
    let path = database.to_path_buf();
    // a replaced file left behind is dropped at the next start, which opens it as swapped
    if let Err(error) = on_files("cannot remove the replaced database", move || {
        finish_swap(&path)
    })
    .await
    {
        tracing::warn!(error = %format!("{error:#}"), "restore done, the replaced file stays until the next start");
    }
    Ok(())
}

/// Opens the swapped database once, which migrates it, and switches the dispatcher off in it.
async fn open_restored(database: &Path) -> anyhow::Result<()> {
    let store = Store::open(database).await?;
    let state = DispatcherStateService::new(
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        ChangeSignal::new(),
    );
    let switched = state.set_enabled(Some(false)).await;
    store.close().await;
    switched?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use nullradix_app::dispatch::state::DispatcherStateRepository;

    use super::*;

    async fn closed_database(dir: &Path) -> PathBuf {
        let path = dir.join("nullradix.db");
        let store = Store::open(&path).await.unwrap();
        store.checkpoint().await.unwrap();
        store.close().await;
        path
    }

    #[tokio::test]
    async fn a_swapped_database_opens_with_the_dispatcher_off_and_drops_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let database = closed_database(dir.path()).await;
        let staged = dir.path().join("restore.db");
        std::fs::copy(&database, &staged).unwrap();
        swap_in(&database, &staged).unwrap();
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Swapped
        );
        open_swapped(&database).await.unwrap();
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Nothing
        );
        let store = Store::open(&database).await.unwrap();
        let state = store.load().await.unwrap();
        assert_eq!(state.record().enabled_override, Some(false));
        store.close().await;
    }

    #[tokio::test]
    async fn a_swapped_file_that_does_not_open_gives_way_to_the_old_database() {
        let dir = tempfile::tempdir().unwrap();
        let database = closed_database(dir.path()).await;
        let staged = dir.path().join("restore.db");
        std::fs::write(&staged, b"no database").unwrap();
        swap_in(&database, &staged).unwrap();
        let error = open_swapped(&database).await.unwrap_err();
        assert!(format!("{error:#}").contains("the previous database is back"));
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Nothing
        );
        let store = Store::open(&database).await.unwrap();
        let state = store.load().await.unwrap();
        assert_eq!(state.record().enabled_override, None);
        store.close().await;
    }
}
