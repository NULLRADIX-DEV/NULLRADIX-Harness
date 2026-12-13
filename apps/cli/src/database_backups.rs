//! Database backups around the daemon: before migrations, the swap of a restore and its recovery.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, bail};
use async_trait::async_trait;
use nullradix_app::backups::{
    ActiveRuns, BackupFolder, BackupParts, BackupService, BackupSettingsRepository, LastRestore,
    RESTORE_STOPPED, RestoreAsker, RestoreOutcome, RestoreRequest, stopped_refusal,
};
use nullradix_app::dispatch::state::DispatcherStateService;
use nullradix_app::{AppError, ChangeSignal, Clock, SystemClock};
use nullradix_domain::NetworkShares;
use nullradix_domain::backup::BackupReason;
use nullradix_store::Store;
use nullradix_store::swap::{
    Interrupted, finish_swap, keeps_old, settle_interrupted_swap, swap_back, swap_in, swap_marked,
};
use serde_json::{Value, json};
use tokio::task;

use crate::config::Config;

/// Folder of the backups below the data folder unless the settings name another.
pub(crate) const BACKUPS_DIR: &str = "backups";
/// Folder holding the checked copy of a restore until the swap.
pub(crate) const RESTORE_DIR: &str = "restore";
/// What the outcome of a restore says when it worked.
const RESTORED: &str = "the dispatcher stays off until you turn it on";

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
    files: &Store,
    settings: Arc<dyn BackupSettingsRepository>,
    runs: Arc<dyn ActiveRuns>,
    signal: &ChangeSignal,
) -> Arc<BackupService> {
    Arc::new(BackupService::new(BackupParts {
        files: Arc::new(files.clone()),
        settings,
        runs,
        clock: Arc::new(SystemClock),
        signal: signal.clone(),
        default_folder: config.paths.data.join(BACKUPS_DIR),
        staging: config.paths.data.join(RESTORE_DIR),
        shares: shares(config),
        owner: config.paths.data.display().to_string(),
    }))
}

/// No run writes to the database while no daemon serves it.
struct NoRuns;

#[async_trait]
impl ActiveRuns for NoRuns {
    async fn active_runs(&self) -> Result<usize, AppError> {
        Ok(0)
    }
}

/// What the marker of a swap remembers for the outcome after a crash.
fn note(source: &str, safety: Option<&str>) -> String {
    json!({ "source": source, "safety": safety }).to_string()
}

/// The source and the safety backup a marker note names.
fn named_in(note: &str) -> (String, Option<String>) {
    let value: Value = serde_json::from_str(note).unwrap_or(Value::Null);
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    (
        text("source").unwrap_or_else(|| String::from("an unknown file")),
        text("safety"),
    )
}

/// What a restore that worked says, naming a replaced file kept beside.
fn restored_detail(kept: bool) -> String {
    if kept {
        format!(
            "{RESTORED}; the replaced database did not open for a backup and is kept next to it with a .replaced name"
        )
    } else {
        String::from(RESTORED)
    }
}

/// A restore that did not happen, for the source and safety backup a marker note names.
fn failed_from(note: &str, detail: String) -> LastRestore {
    let (source, safety) = named_in(note);
    LastRestore {
        at: SystemClock.now(),
        source,
        outcome: RestoreOutcome::Failed,
        detail,
        safety,
    }
}

/// The outcome of a restore and whether the database already holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) outcome: LastRestore,
    pub(crate) recorded: bool,
}

/// The outcome still to record: what the start settled is newer than the round before it.
pub(crate) fn to_record(settled: Option<Report>, restored: Option<Report>) -> Option<LastRestore> {
    settled
        .or(restored)
        .filter(|report| !report.recorded)
        .map(|report| report.outcome)
}

/// Blocking file work off the runtime, failing with `what` when it fails or cannot run.
async fn on_files<T: Send + 'static>(
    what: &'static str,
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    task::spawn_blocking(work)
        .await
        .context(what)?
        .context(what)
}

/// Settles a swap a crash or a failed put-back left behind.
async fn settle(database: &Path) -> anyhow::Result<Option<Report>> {
    let path = database.to_path_buf();
    let interrupted = on_files("cannot settle an interrupted restore", move || {
        settle_interrupted_swap(&path)
    })
    .await?;
    Ok(match interrupted {
        Interrupted::Nothing => None,
        Interrupted::Leftover => {
            tracing::warn!("removed the database a finished restore had replaced");
            None
        }
        Interrupted::Kept { kept } => {
            tracing::warn!(kept = %kept.display(), "kept the database a finished restore had replaced");
            None
        }
        Interrupted::PutBack { note, fresh } => {
            tracing::warn!("a restore was cut short, the data folder is as it was");
            let detail = if fresh {
                "the daemon stopped during the swap; the data folder holds no database again"
            } else {
                "the daemon stopped during the swap; the previous database is back"
            };
            Some(Report {
                outcome: failed_from(&note, String::from(detail)),
                recorded: false,
            })
        }
        Interrupted::Swapped { note } => {
            tracing::warn!("a restore was cut short after the swap, opening the restored database");
            let (source, safety) = named_in(&note);
            Some(match open_swapped(database, source, safety).await {
                Ok(restored) => Report {
                    outcome: restored,
                    recorded: true,
                },
                Err(error) => Report {
                    outcome: failed_from(&note, format!("{error:#}")),
                    recorded: false,
                },
            })
        }
    })
}

/// Refuses to go on while a marker says the database lies aside; nothing may replace it then.
async fn refuse_while_marked(database: &Path) -> anyhow::Result<()> {
    let path = database.to_path_buf();
    if on_files("cannot look for a restore marker", move || {
        swap_marked(&path)
    })
    .await?
    {
        bail!(
            "a restore left the database aside next to {}; start again to put it back, or run `nullradix backup restore` with a backup",
            database.display()
        );
    }
    Ok(())
}

/// Settles a swap left behind and backs up a database about to migrate.
pub(crate) async fn before_open(config: &Config) -> anyhow::Result<Option<Report>> {
    let database = database_path(config);
    let settled = settle(&database).await?;
    refuse_while_marked(&database).await?;
    if let Some(old) = Store::open_unmigrated(&database)
        .await
        .context("cannot open the database to check its schema")?
    {
        let backed_up = back_up_if_behind(config, &old).await;
        old.close().await;
        backed_up?;
    }
    Ok(settled)
}

/// One backup per schema: a start that failed to migrate does not back up again.
async fn back_up_if_behind(config: &Config, old: &Store) -> anyhow::Result<()> {
    if !old
        .migrations_pending()
        .await
        .context("cannot read the applied migrations")?
    {
        return Ok(());
    }
    if old
        .backed_up_before_migrating()
        .await
        .context("cannot read the backup before migrating")?
    {
        tracing::info!("this schema was backed up before an earlier try to migrate it");
        return Ok(());
    }
    let made = back_up(config, old, BackupReason::PreMigration)
        .await
        .context("cannot back up the database before migrating it")?;
    tracing::info!(backup = %made, "backed up the database before migrating it");
    old.mark_backed_up_before_migrating(SystemClock.now())
        .await
        .context("cannot remember the backup before migrating")?;
    Ok(())
}

/// Backs up into the chosen folder, or into the default one when the chosen one fails.
async fn back_up(config: &Config, store: &Store, reason: BackupReason) -> anyhow::Result<String> {
    let signal = ChangeSignal::new();
    let chosen = service(config, store, Arc::new(NoRuns), &signal);
    let error = match chosen.create(reason).await {
        Ok(made) => return Ok(made.name.to_string()),
        Err(error) => error,
    };
    let stored = store.backup_settings().await?;
    if stored.is_none_or(|stored| stored.settings.folder().is_none()) {
        return Err(error.into());
    }
    tracing::warn!(%error, "cannot back up into the chosen folder, using the default one");
    let made = chosen.create_in(reason, BackupFolder::Default).await?;
    Ok(made.name.to_string())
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
    stopping: &(dyn Fn() -> bool + Sync),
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
        Ok(_) if stopping() => refuse(String::from(RESTORE_STOPPED)),
        Ok(0) => match backups.create(BackupReason::PreRestore).await {
            Ok(safety) => match store.checkpoint().await {
                // a stop that came during the backup ends the daemon before the swap
                Ok(()) if stopping() => refuse(String::from(RESTORE_STOPPED)),
                Ok(()) => Prepared::Swap {
                    safety: safety.name.to_string(),
                    request: request.clone(),
                },
                Err(error) => refuse(format!(
                    "cannot move the database log into the file: {error}"
                )),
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
        drop_staged(&request.staged).await;
    }
    prepared
}

/// Removes the staged copy of a restore that does not happen.
async fn drop_staged(staged: &Path) {
    let staged = staged.to_path_buf();
    // the next restore copies over it; a leftover only costs disk space
    if let Err(error) = on_files("cannot remove the staged restore", move || {
        std::fs::remove_file(staged)
    })
    .await
    {
        tracing::warn!(error = %format!("{error:#}"), "the staged copy stays until the next restore");
    }
}

/// Drops a restore prepared before a stop; the database stays as it was and says so.
pub(crate) async fn refuse_stopped(config: &Config, request: RestoreRequest) -> anyhow::Result<()> {
    drop_staged(&request.staged).await;
    record(config, &stopped_refusal(request.source, SystemClock.now())).await
}

/// What the daemon does after a swap: serve again, or stop when a stop came during it.
pub(crate) enum AfterSwap {
    Serve(Option<Report>),
    Stop,
}

/// Ends the daemon after a swap a stop followed; its outcome is recorded like the next start would.
pub(crate) async fn after_swap(
    config: &Config,
    stop_asked: bool,
    restored: Option<Report>,
) -> anyhow::Result<AfterSwap> {
    if !stop_asked {
        return Ok(AfterSwap::Serve(restored));
    }
    let settled = settle(&database_path(config)).await?;
    if let Some(outcome) = to_record(settled, restored) {
        record(config, &outcome).await?;
    }
    Ok(AfterSwap::Stop)
}

/// Records `outcome` in the database while no round serves it; never while a swap stays marked.
pub(crate) async fn record(config: &Config, outcome: &LastRestore) -> anyhow::Result<()> {
    let database = database_path(config);
    // opening creates a missing file that would pass for the restored database
    refuse_while_marked(&database).await?;
    let store = Store::open(&database)
        .await
        .context("cannot open the database to record the restore")?;
    let recorded = store.put_last_restore(outcome, outcome.at).await;
    store.close().await;
    recorded.context("cannot record the restore")?;
    Ok(())
}

/// Puts the staged database in place of the closed one and opens it, migrating an older schema.
pub(crate) async fn swap(config: &Config, request: RestoreRequest, safety: String) -> Report {
    let database = database_path(config);
    let marked = note(&request.source, Some(&safety));
    let (path, staged) = (database.clone(), request.staged.clone());
    let swapped = on_files("cannot swap the files", move || {
        swap_in(&path, &staged, &marked, false)
    })
    .await;
    let result = match swapped {
        Ok(()) => open_swapped(&database, request.source.clone(), Some(safety.clone())).await,
        Err(error) => Err(error.context("the previous database is back")),
    };
    match result {
        Ok(restored) => {
            tracing::info!(source = %restored.source, "database restored");
            Report {
                outcome: restored,
                recorded: true,
            }
        }
        Err(error) => {
            tracing::error!(error = %format!("{error:#}"), "restore failed");
            Report {
                outcome: LastRestore {
                    at: SystemClock.now(),
                    source: request.source,
                    outcome: RestoreOutcome::Failed,
                    detail: format!("{error:#}"),
                    safety: Some(safety),
                },
                recorded: false,
            }
        }
    }
}

/// Opens and records the swapped database, then ends the swap; a failed open puts the old one back.
async fn open_swapped(
    database: &Path,
    source: String,
    safety: Option<String>,
) -> anyhow::Result<LastRestore> {
    let path = database.to_path_buf();
    // the marker says whether the old file stays beside; the outcome is recorded before the end
    let kept = on_files("cannot read the restore marker", move || keeps_old(&path)).await?;
    let restored = LastRestore {
        at: SystemClock.now(),
        source,
        outcome: RestoreOutcome::Restored,
        detail: restored_detail(kept),
        safety,
    };
    if let Err(error) = open_restored(database, &restored).await {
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
    match on_files("cannot end the swap", move || finish_swap(&path)).await {
        Ok(Some(kept)) => tracing::warn!(kept = %kept.display(), "kept the replaced database"),
        Ok(None) => {}
        // the restored database is in place and holds its outcome; the next start ends the swap
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "restore done, the next start ends the swap");
        }
    }
    Ok(restored)
}

/// Migrates the swapped database, switches the dispatcher off in it and records the restore.
async fn open_restored(database: &Path, restored: &LastRestore) -> anyhow::Result<()> {
    let store = Store::open(database).await?;
    let state = DispatcherStateService::new(
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        ChangeSignal::new(),
    );
    let done = match state.set_enabled(Some(false)).await {
        Ok(_) => store
            .put_last_restore(restored, restored.at)
            .await
            .map(|_| ()),
        Err(error) => Err(error),
    };
    store.close().await;
    done?;
    Ok(())
}

/// Restores while no daemon runs, under the caller's profile lock; see decisions for the details.
pub(crate) async fn restore_offline(
    config: &Config,
    file: &str,
    confirm: &str,
) -> anyhow::Result<LastRestore> {
    let database = database_path(config);
    if let Some(report) = settle(&database).await? {
        tracing::warn!(detail = %report.outcome.detail, "an earlier restore was settled first");
        if !report.recorded {
            tracing::warn!(
                "the outcome of the earlier restore is not recorded; this restore replaces it"
            );
        }
    }
    refuse_while_marked(&database).await?;
    let current = match Store::open_unmigrated(&database).await {
        Ok(current) => current,
        Err(error) => {
            tracing::warn!(%error, "the current database does not open; it is kept instead of backed up");
            None
        }
    };
    let files = Store::in_memory().await?;
    let signal = ChangeSignal::new();
    let settings: Arc<dyn BackupSettingsRepository> = match &current {
        Some(current) => Arc::new(current.clone()),
        None => Arc::new(files.clone()),
    };
    let staging = service_with(config, &files, settings, Arc::new(NoRuns), &signal);
    let source = BackupService::source(file, RestoreAsker::Terminal)?;
    let requested = staging.request_restore(source, confirm).await;
    let safety = match (&current, &requested) {
        (Some(current), Ok(_)) => {
            let safety = safety_copy(config, current).await;
            current.close().await;
            safety?
        }
        (Some(current), Err(_)) => {
            current.close().await;
            None
        }
        (None, _) => None,
    };
    let request = requested?;
    let marked = note(&request.source, safety.as_deref());
    let keep_old = safety.is_none();
    let (path, staged) = (database.clone(), request.staged.clone());
    on_files("cannot swap the files", move || {
        swap_in(&path, &staged, &marked, keep_old)
    })
    .await
    .context("the previous database is back")?;
    open_swapped(&database, request.source, safety).await
}

/// Backs up the database an offline restore replaces; `None` keeps it beside instead.
async fn safety_copy(config: &Config, current: &Store) -> anyhow::Result<Option<String>> {
    let name = match back_up(config, current, BackupReason::PreRestore).await {
        Ok(name) => name,
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "cannot back up the current database; it is kept beside the restored one");
            return Ok(None);
        }
    };
    current
        .checkpoint()
        .await
        .context("cannot move the database log into the file; nothing was changed")?;
    Ok(Some(name))
}

#[cfg(test)]
mod tests {
    use nullradix_app::dispatch::state::DispatcherStateRepository;
    use nullradix_domain::Timestamp;
    use nullradix_domain::backup::BackupName;
    use nullradix_domain::backup::BackupSettings;

    use super::*;
    use crate::config::{Overrides, Profile};

    struct Home {
        _dir: nullradix_testkit::TestDir,
        config: Config,
    }

    fn home() -> Home {
        let dir = nullradix_testkit::tempdir();
        let config =
            Config::load(Profile::Release, Some(dir.path()), Overrides::default()).unwrap();
        std::fs::create_dir_all(&config.paths.data).unwrap();
        Home { _dir: dir, config }
    }

    async fn project_keys(database: &Path) -> Vec<String> {
        let store = Store::open_unmigrated(database).await.unwrap().unwrap();
        let keys = sqlx_keys(&store).await;
        store.close().await;
        keys
    }

    async fn sqlx_keys(store: &Store) -> Vec<String> {
        let projects = nullradix_app::projects::ProjectRepository::list(store)
            .await
            .unwrap();
        projects
            .iter()
            .map(|project| project.key().as_str().to_owned())
            .collect()
    }

    async fn with_project(database: &Path, key: &str) {
        let store = Store::open(database).await.unwrap();
        let project = nullradix_domain::Project::new(
            nullradix_domain::Id::from_uuid(uuid::Uuid::now_v7()),
            nullradix_domain::ProjectKey::parse(key).unwrap(),
            nullradix_domain::ProjectName::parse(&format!("Project {key}")).unwrap(),
            Timestamp::from_millis(1),
        );
        nullradix_app::projects::ProjectRepository::insert(&store, &project)
            .await
            .unwrap();
        store.checkpoint().await.unwrap();
        store.close().await;
    }

    fn backups_in(folder: &Path) -> Vec<BackupName> {
        if !folder.exists() {
            return Vec::new();
        }
        std::fs::read_dir(folder)
            .unwrap()
            .filter_map(|entry| BackupName::parse(&entry.unwrap().file_name().to_string_lossy()))
            .collect()
    }

    async fn older_database(database: &Path) {
        nullradix_store::testing::database_behind(database)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_database_behind_is_backed_up_before_it_is_migrated() {
        let home = home();
        let database = database_path(&home.config);
        older_database(&database).await;
        assert_eq!(before_open(&home.config).await.unwrap(), None);
        let made = backups_in(&home.config.paths.data.join(BACKUPS_DIR));
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].reason(), BackupReason::PreMigration);
        // a current database needs none
        Store::open(&database).await.unwrap().close().await;
        before_open(&home.config).await.unwrap();
        assert_eq!(
            backups_in(&home.config.paths.data.join(BACKUPS_DIR)).len(),
            1
        );
    }

    async fn choose_folder(database: &Path, folder: &Path) {
        let store = Store::open_unmigrated(database).await.unwrap().unwrap();
        let settings = BackupSettings::new(true, 24, 7, Some(&folder.to_string_lossy())).unwrap();
        store
            .put_backup_settings(&settings, None, Timestamp::from_millis(1))
            .await
            .unwrap();
        store.close().await;
    }

    #[tokio::test]
    async fn a_chosen_folder_that_fails_falls_back_to_the_default_one() {
        let home = home();
        let database = database_path(&home.config);
        older_database(&database).await;
        let blocker = home.config.paths.data.join("a-file");
        std::fs::write(&blocker, b"x").unwrap();
        choose_folder(&database, &blocker.join("backups")).await;
        before_open(&home.config).await.unwrap();
        assert_eq!(
            backups_in(&home.config.paths.data.join(BACKUPS_DIR)).len(),
            1
        );
    }

    #[tokio::test]
    async fn a_second_failure_stops_the_start_before_any_migration() {
        let home = home();
        let database = database_path(&home.config);
        older_database(&database).await;
        let blocker = home.config.paths.data.join("a-file");
        std::fs::write(&blocker, b"x").unwrap();
        choose_folder(&database, &blocker.join("backups")).await;
        std::fs::write(home.config.paths.data.join(BACKUPS_DIR), b"in the way").unwrap();
        let error = before_open(&home.config).await.unwrap_err();
        assert!(format!("{error:#}").contains("before migrating it"));
        let old = Store::open_unmigrated(&database).await.unwrap().unwrap();
        assert!(old.migrations_pending().await.unwrap());
        old.close().await;
    }

    #[tokio::test]
    async fn the_default_folder_failing_stops_the_start_without_a_second_try() {
        let home = home();
        let database = database_path(&home.config);
        older_database(&database).await;
        std::fs::write(home.config.paths.data.join(BACKUPS_DIR), b"in the way").unwrap();
        assert!(before_open(&home.config).await.is_err());
    }

    struct Runs(usize);

    #[async_trait]
    impl ActiveRuns for Runs {
        async fn active_runs(&self) -> Result<usize, AppError> {
            Ok(self.0)
        }
    }

    async fn staged_request(home: &Home, store: &Store) -> RestoreRequest {
        let backups = service(&home.config, store, Arc::new(NoRuns), &ChangeSignal::new());
        let made = backups.create(BackupReason::Manual).await.unwrap();
        let name = made.name.to_string();
        let source = BackupService::source(&name, RestoreAsker::Person).unwrap();
        backups.request_restore(source, &name).await.unwrap()
    }

    #[tokio::test]
    async fn a_run_started_while_the_restore_waited_refuses_it() {
        let home = home();
        let store = Store::open(&database_path(&home.config)).await.unwrap();
        let request = staged_request(&home, &store).await;
        let staged = request.staged.clone();
        let backups = service(&home.config, &store, Arc::new(NoRuns), &ChangeSignal::new());
        let Prepared::Refused(refusal) =
            prepare(&backups, &Runs(1), &store, request, &|| false).await
        else {
            panic!("a run is active");
        };
        assert_eq!(refusal.outcome, RestoreOutcome::Refused);
        assert!(refusal.detail.contains("1 run(s) started"));
        assert!(!staged.exists());
        store.close().await;
    }

    #[tokio::test]
    async fn a_failing_safety_copy_refuses_the_restore() {
        let home = home();
        let store = Store::open(&database_path(&home.config)).await.unwrap();
        let request = staged_request(&home, &store).await;
        let blocker = home.config.paths.data.join("a-file");
        std::fs::write(&blocker, b"x").unwrap();
        let settings =
            BackupSettings::new(true, 24, 7, Some(&blocker.join("b").to_string_lossy())).unwrap();
        store
            .put_backup_settings(&settings, None, Timestamp::from_millis(1))
            .await
            .unwrap();
        let backups = service(&home.config, &store, Arc::new(NoRuns), &ChangeSignal::new());
        let Prepared::Refused(refusal) =
            prepare(&backups, &NoRuns, &store, request, &|| false).await
        else {
            panic!("the safety copy cannot be written");
        };
        assert!(
            refusal
                .detail
                .contains("cannot back up the current database first")
        );
        store.close().await;
    }

    #[tokio::test]
    async fn a_stop_during_the_preparation_drops_the_restore() {
        let home = home();
        let store = Store::open(&database_path(&home.config)).await.unwrap();
        let request = staged_request(&home, &store).await;
        let staged = request.staged.clone();
        let backups = service(&home.config, &store, Arc::new(NoRuns), &ChangeSignal::new());
        let Prepared::Refused(refusal) =
            prepare(&backups, &NoRuns, &store, request, &|| true).await
        else {
            panic!("the daemon stops");
        };
        assert_eq!(refusal.outcome, RestoreOutcome::Refused);
        assert_eq!(refusal.detail, RESTORE_STOPPED);
        assert!(!staged.exists());
        store.close().await;
    }

    #[tokio::test]
    async fn a_stop_during_the_safety_backup_drops_the_restore() {
        let home = home();
        let store = Store::open(&database_path(&home.config)).await.unwrap();
        let request = staged_request(&home, &store).await;
        let staged = request.staged.clone();
        let backups = service(&home.config, &store, Arc::new(NoRuns), &ChangeSignal::new());
        // no stop yet when the runs are counted; one came while the backup was written
        let looks = std::sync::atomic::AtomicU32::new(0);
        let stopping = || looks.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0;
        let Prepared::Refused(refusal) =
            prepare(&backups, &NoRuns, &store, request, &stopping).await
        else {
            panic!("the daemon stops");
        };
        assert_eq!(refusal.detail, RESTORE_STOPPED);
        assert!(!staged.exists());
        store.close().await;
    }

    #[tokio::test]
    async fn a_reader_in_the_log_refuses_the_restore() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "KEEP").await;
        let store = Store::open(&database).await.unwrap();
        let request = staged_request(&home, &store).await;
        // a reader of the log keeps the checkpoint from emptying it
        let reader = nullradix_store::testing::ReaderInLog::open(&database)
            .await
            .unwrap();
        with_more(&store).await;
        let backups = service(&home.config, &store, Arc::new(NoRuns), &ChangeSignal::new());
        let prepared = prepare(&backups, &NoRuns, &store, request, &|| false).await;
        reader.release().await.unwrap();
        let Prepared::Refused(refusal) = prepared else {
            panic!("the log is in use");
        };
        assert!(
            refusal.detail.contains("cannot move the database log"),
            "{}",
            refusal.detail
        );
        store.close().await;
    }

    async fn with_more(store: &Store) {
        let project = nullradix_domain::Project::new(
            nullradix_domain::Id::from_uuid(uuid::Uuid::now_v7()),
            nullradix_domain::ProjectKey::parse("MORE").unwrap(),
            nullradix_domain::ProjectName::parse("Project MORE").unwrap(),
            Timestamp::from_millis(2),
        );
        nullradix_app::projects::ProjectRepository::insert(store, &project)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_restore_dropped_by_a_stop_is_recorded_and_changes_nothing() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "KEEP").await;
        let store = Store::open(&database).await.unwrap();
        let request = staged_request(&home, &store).await;
        store.close().await;
        let staged = request.staged.clone();
        refuse_stopped(&home.config, request).await.unwrap();
        assert!(!staged.exists());
        assert_eq!(project_keys(&database).await, ["KEEP"]);
        let store = Store::open(&database).await.unwrap();
        let recorded = store.last_restore().await.unwrap().unwrap();
        store.close().await;
        assert_eq!(recorded.outcome, RestoreOutcome::Refused);
        assert_eq!(recorded.detail, RESTORE_STOPPED);
    }

    #[tokio::test]
    async fn a_signal_drops_a_waiting_restore_and_stops_the_round() {
        let home = home();
        let store = Store::open(&database_path(&home.config)).await.unwrap();
        let backups = service(&home.config, &store, Arc::new(NoRuns), &ChangeSignal::new());
        let made = backups.create(BackupReason::Manual).await.unwrap();
        let name = made.name.to_string();
        let source = BackupService::source(&name, RestoreAsker::Person).unwrap();
        let request = backups.request_restore(source, &name).await.unwrap();
        let (asked, stop) = crate::stop_signal::Stop::channel();
        let shutdown = tokio_util::sync::CancellationToken::new();
        asked.send_replace(true);
        crate::stop_signal::stop_round(stop, &backups, &shutdown).await;
        assert!(shutdown.is_cancelled());
        // the end of the round records what the stop dropped
        assert_eq!(backups.take_restore().await.unwrap(), None);
        // dropped like a restore a stop meets later: recorded, its copy gone
        assert!(!request.staged.exists());
        let last = store.last_restore().await.unwrap().unwrap();
        assert_eq!(last.detail, RESTORE_STOPPED);
        store.close().await;
    }

    #[tokio::test]
    async fn a_stop_after_a_failed_swap_records_it_and_ends_the_daemon() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "KEEP").await;
        let request = RestoreRequest {
            staged: home.config.paths.data.join(RESTORE_DIR).join("gone.db"),
            source: String::from("gone.db"),
            schema: 1,
        };
        let report = swap(&home.config, request, String::from("safety.db")).await;
        let served = after_swap(&home.config, false, Some(report.clone()))
            .await
            .unwrap();
        assert!(matches!(served, AfterSwap::Serve(Some(_))));
        let stopped = after_swap(&home.config, true, Some(report)).await.unwrap();
        assert!(matches!(stopped, AfterSwap::Stop));
        let store = Store::open(&database).await.unwrap();
        let last = store.last_restore().await.unwrap().unwrap();
        store.close().await;
        assert_eq!(last.outcome, RestoreOutcome::Failed);
        assert_eq!(project_keys(&database).await, ["KEEP"]);
    }

    #[tokio::test]
    async fn a_stop_never_creates_a_database_while_the_old_one_lies_aside() {
        let home = home();
        let data = &home.config.paths.data;
        let database = database_path(&home.config);
        let aside = data.join("nullradix.db.before-restore");
        with_project(&aside, "KEEP").await;
        // a swap whose end cannot be settled: its kept place lies below a file
        let blocker = data.join("a-file");
        std::fs::write(&blocker, b"x").unwrap();
        let marker = data.join("nullradix.db.restoring");
        let kept = blocker.join("nullradix.db.replaced");
        std::fs::write(
            &marker,
            format!("kept {}\n{}", kept.display(), note("a.db", None)),
        )
        .unwrap();
        let failed = Report {
            outcome: LastRestore {
                at: Timestamp::from_millis(1),
                source: String::from("a.db"),
                outcome: RestoreOutcome::Failed,
                detail: String::from("the restored database did not open"),
                safety: None,
            },
            recorded: false,
        };
        assert!(after_swap(&home.config, true, Some(failed)).await.is_err());
        assert!(!database.exists());
        assert_eq!(project_keys(&aside).await, ["KEEP"]);
    }

    #[tokio::test]
    async fn an_outcome_is_not_recorded_while_a_swap_stays_marked() {
        let home = home();
        let data = &home.config.paths.data;
        let database = database_path(&home.config);
        let aside = data.join("nullradix.db.before-restore");
        with_project(&aside, "KEEP").await;
        std::fs::write(
            data.join("nullradix.db.restoring"),
            format!("drop\n{}", note("a.db", Some("safety.db"))),
        )
        .unwrap();
        let failed = LastRestore {
            at: Timestamp::from_millis(1),
            source: String::from("a.db"),
            outcome: RestoreOutcome::Failed,
            detail: String::from("the restored database did not open"),
            safety: Some(String::from("safety.db")),
        };
        assert!(record(&home.config, &failed).await.is_err());
        // no empty database took the place of the one aside
        assert!(!database.exists());
        assert_eq!(project_keys(&aside).await, ["KEEP"]);
    }

    #[tokio::test]
    async fn a_crash_during_a_swap_into_an_empty_folder_says_no_database_is_back() {
        let home = home();
        let database = database_path(&home.config);
        let staged = home.config.paths.data.join("good.db");
        with_project(&staged, "OLD").await;
        swap_in(&database, &staged, &note("good.db", None), false).unwrap();
        // the crash came before the rename: the restored file never arrived
        std::fs::rename(&database, &staged).unwrap();
        let report = before_open(&home.config).await.unwrap().unwrap();
        assert_eq!(report.outcome.outcome, RestoreOutcome::Failed);
        assert!(
            report.outcome.detail.contains("holds no database again"),
            "{}",
            report.outcome.detail
        );
    }

    #[tokio::test]
    async fn a_failing_swap_keeps_the_old_database_and_creates_no_new_one() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "KEEP").await;
        let request = RestoreRequest {
            staged: home.config.paths.data.join(RESTORE_DIR).join("gone.db"),
            source: String::from("gone.db"),
            schema: 1,
        };
        let report = swap(&home.config, request, String::from("safety.db")).await;
        assert!(!report.recorded);
        let outcome = report.outcome;
        assert_eq!(outcome.outcome, RestoreOutcome::Failed);
        assert!(outcome.detail.contains("the previous database is back"));
        assert_eq!(before_open(&home.config).await.unwrap(), None);
        assert_eq!(project_keys(&database).await, ["KEEP"]);
    }

    #[tokio::test]
    async fn a_leftover_old_file_neither_swaps_nor_skips_the_backup_before_migrating() {
        let home = home();
        let database = database_path(&home.config);
        older_database(&database).await;
        let leftover = home.config.paths.data.join("nullradix.db.before-restore");
        std::fs::write(&leftover, b"stale").unwrap();
        assert_eq!(before_open(&home.config).await.unwrap(), None);
        assert!(!leftover.exists());
        assert_eq!(
            backups_in(&home.config.paths.data.join(BACKUPS_DIR)).len(),
            1
        );
    }

    #[tokio::test]
    async fn a_crash_after_a_swap_to_a_bad_file_brings_the_old_database_back_and_says_so() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "KEEP").await;
        let staged = home.config.paths.data.join("bad.db");
        std::fs::write(&staged, b"no database").unwrap();
        swap_in(
            &database,
            &staged,
            &note("bad.db", Some("safety.db")),
            false,
        )
        .unwrap();
        let report = before_open(&home.config).await.unwrap().unwrap();
        assert!(!report.recorded);
        let outcome = report.outcome;
        assert_eq!(outcome.outcome, RestoreOutcome::Failed);
        assert_eq!(outcome.source, "bad.db");
        assert_eq!(project_keys(&database).await, ["KEEP"]);
    }

    #[tokio::test]
    async fn a_swapped_database_opens_with_the_dispatcher_off_and_drops_the_old_file() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "KEEP").await;
        let staged = home.config.paths.data.join("restore.db");
        std::fs::copy(&database, &staged).unwrap();
        swap_in(
            &database,
            &staged,
            &note("restore.db", Some("safety.db")),
            false,
        )
        .unwrap();
        let report = before_open(&home.config).await.unwrap().unwrap();
        assert!(report.recorded);
        let outcome = report.outcome;
        assert_eq!(outcome.outcome, RestoreOutcome::Restored);
        assert_eq!(outcome.safety.as_deref(), Some("safety.db"));
        assert!(
            !home
                .config
                .paths
                .data
                .join("nullradix.db.before-restore")
                .exists()
        );
        let store = Store::open(&database).await.unwrap();
        let state = store.load().await.unwrap();
        assert_eq!(state.record().enabled_override, Some(false));
        assert_eq!(store.last_restore().await.unwrap(), Some(outcome));
        store.close().await;
    }

    #[tokio::test]
    async fn an_offline_restore_brings_a_backup_back_and_records_it() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "OLD").await;
        let store = Store::open(&database).await.unwrap();
        let made = service(&home.config, &store, Arc::new(NoRuns), &ChangeSignal::new())
            .create(BackupReason::Manual)
            .await
            .unwrap();
        store.close().await;
        with_project(&database, "NEW").await;
        let name = made.name.to_string();
        let outcome = restore_offline(&home.config, &name, &name).await.unwrap();
        assert_eq!(outcome.outcome, RestoreOutcome::Restored);
        assert!(outcome.safety.is_some());
        assert_eq!(project_keys(&database).await, ["OLD"]);
        let store = Store::open(&database).await.unwrap();
        assert_eq!(store.last_restore().await.unwrap(), Some(outcome));
        store.close().await;
    }

    #[tokio::test]
    async fn an_offline_restore_keeps_a_database_that_does_not_open() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "OLD").await;
        let good = home.config.paths.data.join("good.db");
        std::fs::copy(&database, &good).unwrap();
        std::fs::write(&database, b"broken beyond repair").unwrap();
        let file = good.to_string_lossy().into_owned();
        let outcome = restore_offline(&home.config, &file, "good.db")
            .await
            .unwrap();
        assert_eq!(outcome.safety, None);
        let kept = home.config.paths.data.join("nullradix.db.replaced");
        assert_eq!(std::fs::read(&kept).unwrap(), b"broken beyond repair");
        assert!(outcome.detail.contains(".replaced"));
        assert_eq!(project_keys(&database).await, ["OLD"]);
    }

    #[tokio::test]
    async fn an_offline_restore_into_a_profile_without_a_database_keeps_nothing() {
        let home = home();
        let database = database_path(&home.config);
        let good = home.config.paths.data.join("good.db");
        with_project(&good, "OLD").await;
        let file = good.to_string_lossy().into_owned();
        let outcome = restore_offline(&home.config, &file, "good.db")
            .await
            .unwrap();
        assert_eq!(outcome.detail, RESTORED);
        assert_eq!(project_keys(&database).await, ["OLD"]);
        assert!(
            !home
                .config
                .paths
                .data
                .join("nullradix.db.replaced")
                .exists()
        );
    }

    #[tokio::test]
    async fn a_crash_after_a_swap_into_a_profile_without_a_database_opens_the_restored_one() {
        let home = home();
        let database = database_path(&home.config);
        let staged = home.config.paths.data.join("good.db");
        with_project(&staged, "OLD").await;
        swap_in(&database, &staged, &note("good.db", None), false).unwrap();
        let report = before_open(&home.config).await.unwrap().unwrap();
        assert!(report.recorded);
        assert_eq!(report.outcome.outcome, RestoreOutcome::Restored);
        assert_eq!(report.outcome.detail, RESTORED);
        let store = Store::open(&database).await.unwrap();
        let state = store.load().await.unwrap();
        assert_eq!(state.record().enabled_override, Some(false));
        store.close().await;
        assert_eq!(project_keys(&database).await, ["OLD"]);
    }

    #[tokio::test]
    async fn a_crash_in_an_offline_restore_without_a_backup_keeps_the_old_database() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "OLD").await;
        let staged = home.config.paths.data.join("good.db");
        std::fs::copy(&database, &staged).unwrap();
        std::fs::write(&database, b"broken beyond repair").unwrap();
        // the swap of the offline restore went through, then the process died
        swap_in(&database, &staged, &note("good.db", None), true).unwrap();
        let report = before_open(&home.config).await.unwrap().unwrap();
        assert!(report.recorded);
        assert_eq!(report.outcome.outcome, RestoreOutcome::Restored);
        assert!(report.outcome.detail.contains(".replaced"));
        let kept = home.config.paths.data.join("nullradix.db.replaced");
        assert_eq!(std::fs::read(&kept).unwrap(), b"broken beyond repair");
        assert_eq!(project_keys(&database).await, ["OLD"]);
    }

    #[tokio::test]
    async fn an_offline_restore_stops_while_a_swap_stays_marked() {
        let home = home();
        let database = database_path(&home.config);
        with_project(&database, "OLD").await;
        let good = home.config.paths.data.join("good.db");
        std::fs::copy(&database, &good).unwrap();
        // the marker stays: a folder in place of the database neither opens nor goes
        let blocker = home.config.paths.data.join("blocker");
        std::fs::create_dir_all(blocker.join("inside")).unwrap();
        swap_in(
            &database,
            &blocker,
            &note("blocker", Some("safety.db")),
            false,
        )
        .unwrap();
        let file = good.to_string_lossy().into_owned();
        let error = restore_offline(&home.config, &file, "good.db")
            .await
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("left the database aside"),
            "{error:#}"
        );
        let aside = home.config.paths.data.join("nullradix.db.before-restore");
        assert_eq!(project_keys(&aside).await, ["OLD"]);
    }

    #[tokio::test]
    async fn a_start_that_failed_to_migrate_does_not_back_up_the_same_schema_again() {
        let home = home();
        let database = database_path(&home.config);
        older_database(&database).await;
        before_open(&home.config).await.unwrap();
        // the migration never ran; the next start finds the same schema
        before_open(&home.config).await.unwrap();
        let folder = home.config.paths.data.join(BACKUPS_DIR);
        assert_eq!(backups_in(&folder).len(), 1);
    }

    fn report(outcome: RestoreOutcome, recorded: bool) -> Report {
        Report {
            outcome: LastRestore {
                at: Timestamp::from_millis(1),
                source: String::from("a.db"),
                outcome,
                detail: String::new(),
                safety: None,
            },
            recorded,
        }
    }

    #[test]
    fn a_restore_settled_at_the_start_wins_over_the_round_before() {
        let failed = report(RestoreOutcome::Failed, false);
        let fixed = report(RestoreOutcome::Restored, true);
        assert_eq!(to_record(Some(fixed), Some(failed.clone())), None);
        assert_eq!(
            to_record(None, Some(failed.clone())),
            Some(failed.outcome.clone())
        );
        assert_eq!(to_record(Some(failed.clone()), None), Some(failed.outcome));
        assert_eq!(
            to_record(None, Some(report(RestoreOutcome::Restored, true))),
            None
        );
    }
}
