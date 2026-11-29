//! Database backups around the daemon: before migrations, on a schedule and the swap of a restore.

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
        let stored = self.0.backup_settings().await?;
        Ok(stored.and_then(|stored| {
            let settings = stored.settings;
            BackupSettings::new(
                settings.enabled(),
                settings.interval_hours(),
                settings.keep(),
                None,
            )
            .ok()
            .map(|settings| StoredBackupSettings {
                settings,
                version: stored.version,
            })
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
            tracing::warn!("a restore was cut short, the previous database is back")
        }
        // the restored database only needs to open now
        Interrupted::Swapped => return Ok(()),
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
        if let Err(error) = task::spawn_blocking(move || std::fs::remove_file(staged)).await {
            tracing::warn!(%error, "cannot remove the staged restore");
        }
    }
    prepared
}

/// Puts the staged database in place of the closed one and opens it, migrating an older schema.
pub(crate) async fn swap(config: &Config, request: RestoreRequest, safety: String) -> LastRestore {
    let database = database_path(config);
    let outcome = |outcome, detail: String| LastRestore {
        at: SystemClock.now(),
        source: request.source.clone(),
        outcome,
        detail,
        safety: Some(safety.clone()),
    };
    let (path, staged) = (database.clone(), request.staged.clone());
    match task::spawn_blocking(move || swap_in(&path, &staged)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            return back_out(
                &database,
                outcome(
                    RestoreOutcome::Failed,
                    format!("cannot swap the files: {error}"),
                ),
            )
            .await;
        }
        Err(error) => {
            return back_out(
                &database,
                outcome(
                    RestoreOutcome::Failed,
                    format!("cannot swap the files: {error}"),
                ),
            )
            .await;
        }
    }
    match open_restored(&database).await {
        Ok(()) => {
            let path = database.clone();
            if let Err(error) = task::spawn_blocking(move || finish_swap(&path)).await {
                tracing::warn!(%error, "cannot remove the replaced database");
            }
            tracing::info!(source = %request.source, "database restored");
            outcome(
                RestoreOutcome::Restored,
                String::from("restored; the dispatcher stays off until you turn it on"),
            )
        }
        Err(error) => {
            back_out(
                &database,
                outcome(
                    RestoreOutcome::Failed,
                    format!("the restored database did not open: {error:#}"),
                ),
            )
            .await
        }
    }
}

async fn back_out(database: &Path, failed: LastRestore) -> LastRestore {
    tracing::error!(detail = %failed.detail, "restore failed, the previous database is back");
    let path = database.to_path_buf();
    match task::spawn_blocking(move || swap_back(&path)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::error!(%error, "cannot put the previous database back"),
        Err(error) => tracing::error!(%error, "cannot put the previous database back"),
    }
    failed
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
