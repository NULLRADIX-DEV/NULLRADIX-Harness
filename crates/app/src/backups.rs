//! Database backups: the schedule, retention, settings and the request to restore one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::backup::{BackupName, BackupReason, BackupSettings, expired};
use nullradix_domain::{NetworkShares, Timestamp, Version};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::repositories::{network_path_refused, refusal_on};
use crate::runs::RunService;
use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem};

/// Change feed id of the backup settings and the last restore.
pub const BACKUPS_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_6261_636b_7570);
/// How often the schedule looks whether a backup is due.
pub const SCHEDULE_TICK: Duration = Duration::from_mins(10);

/// Why a file cannot be restored or kept as a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    /// The integrity check failed or the file is no SQLite database.
    Damaged(String),
    /// A SQLite database, but not one of NULLRADIX or with migrations this release does not know.
    Foreign,
    /// A migration in it failed half way.
    Unfinished,
    /// Written by a newer release; this one cannot run its schema.
    Newer { version: i64 },
}

/// What checking a database file found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// `schema` is the newest applied migration; `behind` when this release has newer ones.
    Usable {
        schema: i64,
        behind: bool,
    },
    Unusable(Unusable),
}

/// Copies of the database and the files holding them; paths are absolute.
#[async_trait]
pub trait BackupFiles: Send + Sync {
    /// Writes a consistent copy of the live database as `folder/name`, kept if its check passes.
    async fn snapshot(&self, folder: &Path, name: &str) -> Result<Verdict, AppError>;
    /// Copies `source` to `staged` and checks the copy; an unusable copy is removed.
    async fn stage(&self, source: &Path, staged: &Path) -> Result<Verdict, AppError>;
    /// The backups in `folder` by their names; other files are ignored, a missing folder is empty.
    async fn list(&self, folder: &Path) -> Result<Vec<BackupEntry>, AppError>;
    /// Deletes a file; a missing one is fine.
    async fn remove(&self, file: &Path) -> Result<(), AppError>;
    /// Whether `file` is a regular file; a link is none.
    async fn exists(&self, file: &Path) -> Result<bool, AppError>;
    /// Who owns `folder`: its owner mark, written as `owner` first when `mark` and none is there.
    async fn owner(
        &self,
        folder: &Path,
        owner: &str,
        mark: bool,
    ) -> Result<Option<String>, AppError>;
}

/// The backup settings in the store, with the version guarding them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBackupSettings {
    pub settings: BackupSettings,
    pub version: Version,
}

#[async_trait]
pub trait BackupSettingsRepository: Send + Sync {
    async fn backup_settings(&self) -> Result<Option<StoredBackupSettings>, AppError>;
    /// Stores the settings if `expected` still matches; `None` expects no row yet.
    async fn put_backup_settings(
        &self,
        settings: &BackupSettings,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<(Version, Change), AppError>;
    async fn last_restore(&self) -> Result<Option<LastRestore>, AppError>;
    async fn put_last_restore(
        &self,
        restore: &LastRestore,
        at: Timestamp,
    ) -> Result<Change, AppError>;
}

/// How many runs still write; a restore waits for none.
#[async_trait]
pub trait ActiveRuns: Send + Sync {
    async fn active_runs(&self) -> Result<usize, AppError>;
}

#[async_trait]
impl ActiveRuns for RunService {
    async fn active_runs(&self) -> Result<usize, AppError> {
        Ok(self.active().await?.len())
    }
}

/// The settings as stored in the settings table.
#[must_use]
pub fn settings_json(settings: &BackupSettings) -> Value {
    json!({
        "enabled": settings.enabled(),
        "intervalHours": settings.interval_hours(),
        "keep": settings.keep(),
        "keepSafety": settings.keep_safety(),
        "folder": settings.folder(),
    })
}

#[must_use]
pub fn parse_settings(text: &str) -> Option<BackupSettings> {
    let value: Value = serde_json::from_str(text).ok()?;
    let number = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let folder = match value.get("folder") {
        None | Some(Value::Null) => None,
        Some(Value::String(folder)) => Some(folder.as_str()),
        Some(_) => return None,
    };
    let keep = number("keep")?;
    let settings = BackupSettings::new(
        value.get("enabled")?.as_bool()?,
        number("intervalHours")?,
        keep,
        folder,
    )
    .ok()?;
    // rows written before safety copies had a count of their own keep them alike
    match value.get("keepSafety") {
        None => Some(settings),
        Some(_) => settings.with_keep_safety(number("keepSafety")?).ok(),
    }
}

/// How a restore ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreOutcome {
    Restored,
    /// Nothing changed; `detail` says why.
    Refused,
    /// The restored database did not open and the previous one is back.
    Failed,
}

impl RestoreOutcome {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Restored => "restored",
            Self::Refused => "refused",
            Self::Failed => "failed",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "restored" => Some(Self::Restored),
            "refused" => Some(Self::Refused),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// The last restore, kept in the database that runs after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastRestore {
    pub at: Timestamp,
    /// The backup name or the file name of the restored file.
    pub source: String,
    pub outcome: RestoreOutcome,
    pub detail: String,
    /// The backup taken of the replaced database, if one was taken.
    pub safety: Option<String>,
}

impl LastRestore {
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "at": self.at.as_millis(),
            "source": self.source,
            "outcome": self.outcome.as_str(),
            "detail": self.detail,
            "safety": self.safety,
        })
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        Some(Self {
            at: Timestamp::from_millis(value.get("at")?.as_i64()?),
            source: text("source")?,
            outcome: RestoreOutcome::parse(value.get("outcome")?.as_str()?)?,
            detail: text("detail")?,
            safety: text("safety"),
        })
    }
}

/// A backup file in the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntry {
    pub name: BackupName,
    pub size: u64,
}

/// Where [`BackupService::create_in`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupFolder {
    /// The folder the settings name.
    Settings,
    /// The folder below the data folder, whatever the settings name.
    Default,
}

/// Everything the backup panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupOverview {
    pub settings: BackupSettings,
    /// `None` while the defaults apply and nothing is stored.
    pub version: Option<Version>,
    pub folder: PathBuf,
    /// Why the folder is not used, such as a share host no longer allowed.
    pub folder_problem: Option<String>,
    /// Newest first.
    pub backups: Vec<BackupEntry>,
    pub next_due: Option<Timestamp>,
    pub last_restore: Option<LastRestore>,
    pub last_failure: Option<BackupFailure>,
    /// A restore waits for the daemon to stop and swap the database.
    pub restoring: bool,
}

/// What to restore: a backup in the folder or, for a terminal, any local file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreSource {
    Name(BackupName),
    Path(PathBuf),
}

/// Who asks for a restore; only a terminal may name a file outside the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreAsker {
    Person,
    Terminal,
}

/// A checked copy waiting for the daemon to stop, then to take its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreRequest {
    pub staged: PathBuf,
    pub source: String,
    pub schema: i64,
}

/// Longest restore source accepted, a name or a path.
pub const SOURCE_MAX: usize = 4096;

/// Settings from a request; a refusal names the field.
pub fn settings_from(
    enabled: bool,
    interval_hours: u32,
    keep: u32,
    keep_safety: u32,
    folder: Option<&str>,
) -> Result<BackupSettings, AppError> {
    BackupSettings::new(enabled, interval_hours, keep, folder)
        .and_then(|settings| settings.with_keep_safety(keep_safety))
        .map_err(|error| {
            field(
                AppError::invalid("backup-settings-invalid", error.to_string()),
                error.field(),
            )
        })
}

/// The backup does not exist.
#[must_use]
pub fn backup_not_found(name: &str) -> AppError {
    AppError::not_found("backup-not-found", format!("there is no backup {name}"))
}

fn field(error: AppError, field: &str) -> AppError {
    let message = error.message().to_owned();
    error.with_fields(vec![FieldProblem {
        field: field.to_owned(),
        message,
    }])
}

/// The refusal of a file that cannot be restored.
#[must_use]
pub fn unusable_error(source: &str, unusable: &Unusable) -> AppError {
    let error = match unusable {
        Unusable::Damaged(detail) => AppError::invalid(
            "backup-damaged",
            format!("{source} failed the integrity check: {detail}"),
        ),
        Unusable::Foreign => AppError::invalid(
            "backup-foreign",
            format!("{source} is no NULLRADIX database this release knows"),
        ),
        Unusable::Unfinished => AppError::invalid(
            "backup-unfinished",
            format!("{source} holds a migration that failed half way"),
        ),
        Unusable::Newer { version } => AppError::invalid(
            "backup-newer",
            format!(
                "{source} comes from a newer release (schema {version}); update NULLRADIX first"
            ),
        ),
    };
    field(error, "file")
}

/// A restore waits already.
#[must_use]
pub fn restore_pending() -> AppError {
    AppError::conflict(
        "backup-restore-pending",
        "a restore is already under way; the daemon restarts in a moment",
    )
}

/// Runs still write to the database.
#[must_use]
pub fn runs_active(count: usize) -> AppError {
    AppError::conflict(
        "backup-restore-runs-active",
        format!(
            "{count} run(s) still write to the database; cancel them or wait until they end, then restore"
        ),
    )
}

/// The parts of a backup service.
pub struct BackupParts {
    pub files: Arc<dyn BackupFiles>,
    pub settings: Arc<dyn BackupSettingsRepository>,
    pub runs: Arc<dyn ActiveRuns>,
    pub clock: Arc<dyn Clock>,
    pub signal: ChangeSignal,
    /// Where backups go when the settings name no folder.
    pub default_folder: PathBuf,
    /// Where a restore puts its checked copy until the swap.
    pub staging: PathBuf,
    pub shares: NetworkShares,
    /// Names this data folder in the folder it backs up into; another one is refused there.
    pub owner: String,
}

/// The last scheduled backup that failed, kept until one succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupFailure {
    pub at: Timestamp,
    pub detail: String,
}

pub struct BackupService {
    parts: BackupParts,
    /// Held while a backup is written and pruned: two never share a name or prune each other.
    writing: tokio::sync::Mutex<()>,
    restore: Mutex<Restore>,
    failure: Mutex<Option<BackupFailure>>,
}

/// Where a restore stands until the daemon stops.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Restore {
    Idle,
    /// A request checks and copies its file; no second one may touch the staged copy.
    Staging,
    Ready(RestoreRequest),
    /// The daemon stops for good; no restore may start or wait any more.
    Stopping,
    /// The daemon stops; the restore that waited is dropped and not recorded yet.
    Dropped(RestoreRequest),
}

/// Frees the staging again when a request ends before it decided, also when it is dropped.
struct StagingGuard<'a>(&'a Mutex<Restore>);

impl StagingGuard<'_> {
    fn settle(self, next: Restore) {
        let mut restore = self.0.lock();
        if *restore == Restore::Staging {
            *restore = next;
        }
        drop(restore);
        std::mem::forget(self);
    }
}

impl Drop for StagingGuard<'_> {
    fn drop(&mut self) {
        let mut restore = self.0.lock();
        if *restore == Restore::Staging {
            *restore = Restore::Idle;
        }
    }
}

/// What a settings change touches that only the person with a confirmation may touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardedChange {
    Folder,
    Keep,
    KeepSafety,
    Schedule,
}

impl GuardedChange {
    #[must_use]
    pub const fn field(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Keep => "keep",
            Self::KeepSafety => "keepSafety",
            Self::Schedule => "enabled",
        }
    }
}

impl BackupService {
    #[must_use]
    pub fn new(parts: BackupParts) -> Self {
        Self {
            parts,
            writing: tokio::sync::Mutex::new(()),
            restore: Mutex::new(Restore::Idle),
            failure: Mutex::new(None),
        }
    }

    async fn stored(&self) -> Result<(BackupSettings, Option<Version>), AppError> {
        Ok(self.parts.settings.backup_settings().await?.map_or_else(
            || (BackupSettings::default(), None),
            |stored| (stored.settings, Some(stored.version)),
        ))
    }

    fn folder_of(&self, settings: &BackupSettings) -> PathBuf {
        settings
            .folder()
            .map_or_else(|| self.parts.default_folder.clone(), PathBuf::from)
    }

    /// The folder, refused before any file call when it reaches a host no longer allowed.
    fn checked(&self, folder: &Path) -> Result<(), AppError> {
        let text = folder.to_string_lossy();
        if self.parts.shares.refuses(&text) {
            return Err(refusal_on(network_path_refused(&text), "folder"));
        }
        Ok(())
    }

    /// Refuses a folder another data folder backs up into; `mark` claims an unmarked one.
    async fn owned(&self, folder: &Path, mark: bool) -> Result<(), AppError> {
        // the folder below the data folder moves with it and belongs to it wherever it is
        if folder == self.parts.default_folder {
            return Ok(());
        }
        let owner = &self.parts.owner;
        match self.parts.files.owner(folder, owner, mark).await? {
            Some(found) if &found != owner => Err(field(
                AppError::conflict(
                    "backup-folder-taken",
                    format!(
                        "{} holds the backups of {found}; choose a folder of its own for this profile",
                        folder.display()
                    ),
                ),
                "folder",
            )),
            _ => Ok(()),
        }
    }

    /// The folder backups go to now, checked against the allowed shares and its owner.
    pub async fn folder(&self) -> Result<PathBuf, AppError> {
        let folder = self.folder_of(&self.stored().await?.0);
        self.checked(&folder)?;
        self.owned(&folder, false).await?;
        Ok(folder)
    }

    async fn found(&self, folder: &Path) -> Result<Vec<BackupEntry>, AppError> {
        let mut found = self.parts.files.list(folder).await?;
        found.sort_by_key(|backup| std::cmp::Reverse(backup.name.at()));
        Ok(found)
    }

    pub async fn overview(&self) -> Result<BackupOverview, AppError> {
        let (settings, version) = self.stored().await?;
        let folder = self.folder_of(&settings);
        let usable = match self.checked(&folder) {
            Ok(()) => self.owned(&folder, false).await,
            Err(refused) => Err(refused),
        };
        let (backups, folder_problem) = match usable {
            Ok(()) => (self.found(&folder).await?, None),
            Err(refused) => (Vec::new(), Some(refused.message().to_owned())),
        };
        let now = self.parts.clock.now();
        let newest = backups.iter().map(|backup| backup.name.at()).max();
        Ok(BackupOverview {
            next_due: settings.next_due(newest, now),
            settings,
            version,
            folder,
            folder_problem,
            backups,
            last_restore: self.parts.settings.last_restore().await?,
            last_failure: self.failure.lock().clone(),
            restoring: matches!(*self.restore.lock(), Restore::Staging | Restore::Ready(_)),
        })
    }

    /// The first change in `next` that needs the person with a confirmation, if any.
    pub async fn guarded_change(
        &self,
        next: &BackupSettings,
    ) -> Result<Option<GuardedChange>, AppError> {
        let current = self.stored().await?.0;
        Ok(if current.folder() != next.folder() {
            Some(GuardedChange::Folder)
        } else if next.keep() < current.keep() {
            Some(GuardedChange::Keep)
        } else if next.keep_safety() < current.keep_safety() {
            Some(GuardedChange::KeepSafety)
        } else if current.enabled() && !next.enabled() {
            Some(GuardedChange::Schedule)
        } else {
            None
        })
    }

    /// Stores new settings; a network folder needs its host in the allowed shares.
    pub async fn set_settings(
        &self,
        settings: BackupSettings,
        expected: Option<Version>,
    ) -> Result<BackupOverview, AppError> {
        if let Some(folder) = settings.folder() {
            self.checked(Path::new(folder))?;
        }
        let (_, change) = self
            .parts
            .settings
            .put_backup_settings(&settings, expected, self.parts.clock.now())
            .await?;
        self.parts.signal.notify(&change);
        self.overview().await
    }

    /// Writes a backup now, then removes the oldest beyond the number to keep.
    pub async fn create(&self, reason: BackupReason) -> Result<BackupEntry, AppError> {
        self.create_in(reason, BackupFolder::Settings).await
    }

    /// Backs up into `folder`, pruning there by the stored counts.
    pub async fn create_in(
        &self,
        reason: BackupReason,
        folder: BackupFolder,
    ) -> Result<BackupEntry, AppError> {
        let _writing = self.writing.lock().await;
        let stored = self.stored().await?.0;
        let settings = match folder {
            BackupFolder::Settings => stored,
            BackupFolder::Default => stored.in_default_folder(),
        };
        let folder = self.folder_of(&settings);
        self.checked(&folder)?;
        self.owned(&folder, true).await?;
        let name = self.free_name(&folder, reason).await?;
        let text = name.to_string();
        match self.parts.files.snapshot(&folder, &text).await? {
            Verdict::Usable { .. } => {}
            Verdict::Unusable(unusable) => {
                return Err(AppError::unavailable(
                    "backup-check-failed",
                    unusable_error(&text, &unusable).message(),
                ));
            }
        }
        let found = self.found(&folder).await?;
        let size = found
            .iter()
            .find(|backup| backup.name == name)
            .map_or(0, |backup| backup.size);
        let names: Vec<BackupName> = found.into_iter().map(|backup| backup.name).collect();
        for old in expired(&names, &settings, self.parts.clock.now()) {
            if let Err(error) = self.parts.files.remove(&folder.join(old.to_string())).await {
                tracing::warn!(%error, backup = %old, "cannot remove an old backup");
            }
        }
        tracing::info!(backup = %text, size, "backup written");
        Ok(BackupEntry { name, size })
    }

    /// A name no backup in `folder` has, a millisecond later when the clock repeats itself.
    async fn free_name(&self, folder: &Path, reason: BackupReason) -> Result<BackupName, AppError> {
        let mut at = self.parts.clock.now();
        loop {
            let name = BackupName::new(at, reason);
            if !self
                .parts
                .files
                .exists(&folder.join(name.to_string()))
                .await?
            {
                return Ok(name);
            }
            at = Timestamp::from_millis(at.as_millis() + 1);
        }
    }

    /// Writes a scheduled backup when one is due; a failure is kept for the panel.
    pub async fn run_schedule(&self) -> Result<Option<BackupEntry>, AppError> {
        let made = self.scheduled().await;
        *self.failure.lock() = made.as_ref().err().map(|error| BackupFailure {
            at: self.parts.clock.now(),
            detail: error.message().to_owned(),
        });
        made
    }

    async fn scheduled(&self) -> Result<Option<BackupEntry>, AppError> {
        // the refusal of a folder that cannot be used, before any file call
        self.folder().await?;
        let overview = self.overview().await?;
        match overview.next_due {
            Some(due) if due <= self.parts.clock.now() => {
                self.create(BackupReason::Scheduled).await.map(Some)
            }
            _ => Ok(None),
        }
    }

    /// The path of a backup in the folder.
    pub async fn file(&self, name: &str) -> Result<PathBuf, AppError> {
        let parsed = BackupName::parse(name).ok_or_else(|| backup_not_found(name))?;
        let path = self.folder().await?.join(parsed.to_string());
        if self.parts.files.exists(&path).await? {
            Ok(path)
        } else {
            Err(backup_not_found(name))
        }
    }

    /// Deletes a backup of the folder.
    pub async fn delete(&self, name: &str) -> Result<(), AppError> {
        let _writing = self.writing.lock().await;
        let path = self.file(name).await?;
        self.parts.files.remove(&path).await?;
        tracing::info!(backup = %name, "backup deleted");
        Ok(())
    }

    /// Reads what to restore: a backup name, or an absolute local path from a terminal.
    pub fn source(text: &str, asker: RestoreAsker) -> Result<RestoreSource, AppError> {
        if text.chars().count() > SOURCE_MAX {
            return Err(field(
                AppError::invalid(
                    "backup-name-invalid",
                    format!("the file is longer than {SOURCE_MAX} characters"),
                ),
                "file",
            ));
        }
        if let Some(name) = BackupName::parse(text) {
            return Ok(RestoreSource::Name(name));
        }
        if asker == RestoreAsker::Terminal && Path::new(text).is_absolute() {
            return Ok(RestoreSource::Path(PathBuf::from(text)));
        }
        let message = match asker {
            RestoreAsker::Person => "name one of the backups in the list",
            RestoreAsker::Terminal => "name a backup of the list or give an absolute path",
        };
        Err(field(
            AppError::invalid(
                "backup-name-invalid",
                format!("{text} is no backup name; {message}"),
            ),
            "file",
        ))
    }

    /// Checks and stages the file, then waits for the daemon to stop and swap it in.
    pub async fn request_restore(
        &self,
        source: RestoreSource,
        confirm: &str,
    ) -> Result<RestoreRequest, AppError> {
        let (path, shown) = match &source {
            RestoreSource::Name(name) => {
                let shown = name.to_string();
                (self.folder().await?.join(&shown), shown)
            }
            RestoreSource::Path(path) => {
                let text = path.to_string_lossy().into_owned();
                if self.parts.shares.refuses(&text) {
                    return Err(refusal_on(network_path_refused(&text), "file"));
                }
                let shown = path
                    .file_name()
                    .map_or_else(|| text.clone(), |name| name.to_string_lossy().into_owned());
                (path.clone(), shown)
            }
        };
        if confirm != shown {
            return Err(field(
                AppError::invalid(
                    "backup-confirm-mismatch",
                    format!("type {shown} to confirm the restore"),
                ),
                "confirm",
            ));
        }
        let guard = {
            let mut restore = self.restore.lock();
            match *restore {
                Restore::Idle => *restore = Restore::Staging,
                Restore::Stopping | Restore::Dropped(_) => return Err(daemon_stopping()),
                Restore::Staging | Restore::Ready(_) => return Err(restore_pending()),
            }
            StagingGuard(&self.restore)
        };
        let staged = self.stage_restore(&path, shown).await;
        match &staged {
            Ok(request) => guard.settle(Restore::Ready(request.clone())),
            Err(_) => guard.settle(Restore::Idle),
        }
        let stopping = matches!(
            *self.restore.lock(),
            Restore::Stopping | Restore::Dropped(_)
        );
        if stopping {
            // a stop came while the file was copied; the copy goes like every dropped one
            if let Ok(request) = &staged {
                self.parts.files.remove(&request.staged).await?;
            }
            return Err(daemon_stopping());
        }
        staged
    }

    async fn stage_restore(&self, path: &Path, shown: String) -> Result<RestoreRequest, AppError> {
        let active = self.parts.runs.active_runs().await?;
        if active > 0 {
            return Err(runs_active(active));
        }
        if !self.parts.files.exists(path).await? {
            return Err(field(backup_not_found(&shown), "file"));
        }
        let staged = self.parts.staging.join("restore.db");
        let schema = match self.parts.files.stage(path, &staged).await? {
            Verdict::Usable { schema, .. } => schema,
            Verdict::Unusable(unusable) => return Err(unusable_error(&shown, &unusable)),
        };
        Ok(RestoreRequest {
            staged,
            source: shown,
            schema,
        })
    }

    /// The restore the daemon swaps in once it stopped; one a stop dropped is recorded instead.
    pub async fn take_restore(&self) -> Result<Option<RestoreRequest>, AppError> {
        // one lock for both: a stop in between cannot leave a dropped restore unrecorded
        let dropped = {
            let mut restore = self.restore.lock();
            match std::mem::replace(&mut *restore, Restore::Idle) {
                Restore::Ready(request) => return Ok(Some(request)),
                Restore::Dropped(request) => {
                    *restore = Restore::Stopping;
                    request
                }
                other => {
                    *restore = other;
                    return Ok(None);
                }
            }
        };
        // the record comes first: a copy that stays must not cost it
        self.record_restore(&stopped_refusal(dropped.source, self.parts.clock.now()))
            .await?;
        self.parts.files.remove(&dropped.staged).await?;
        Ok(None)
    }

    /// The daemon stops for good: a waiting restore is dropped for [`Self::take_restore`].
    pub fn stop_restores(&self) {
        let mut restore = self.restore.lock();
        *restore = match std::mem::replace(&mut *restore, Restore::Stopping) {
            Restore::Ready(request) | Restore::Dropped(request) => {
                tracing::warn!("the daemon stops, the waiting restore is dropped");
                Restore::Dropped(request)
            }
            // a request still staging ends with `daemon-stopping` for its caller
            Restore::Idle | Restore::Staging | Restore::Stopping => Restore::Stopping,
        };
    }

    pub async fn record_restore(&self, restore: &LastRestore) -> Result<(), AppError> {
        let change = self
            .parts
            .settings
            .put_last_restore(restore, self.parts.clock.now())
            .await?;
        self.parts.signal.notify(&change);
        Ok(())
    }
}

/// What a restore dropped by a stop of the daemon says.
pub const RESTORE_STOPPED: &str = "the daemon stopped before the swap; nothing was changed";

/// The outcome of a restore of `source` the daemon dropped because it stopped.
#[must_use]
pub fn stopped_refusal(source: String, at: Timestamp) -> LastRestore {
    LastRestore {
        at,
        source,
        outcome: RestoreOutcome::Refused,
        detail: String::from(RESTORE_STOPPED),
        safety: None,
    }
}

/// The daemon stops and takes no restore any more.
#[must_use]
pub fn daemon_stopping() -> AppError {
    AppError::unavailable(
        "daemon-stopping",
        "the daemon is stopping; start it again and restore then",
    )
}

/// Writes scheduled backups until `stop` fires; a failure waits for the next tick.
pub fn spawn_schedule(
    service: Arc<BackupService>,
    stop: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SCHEDULE_TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = tick.tick() => {}
            }
            if let Err(error) = service.run_schedule().await {
                tracing::warn!(%error, "cannot write the scheduled backup");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

    use super::*;
    use crate::{ChangeOp, Entity, ErrorKind};

    struct TestClock(AtomicI64);

    impl Clock for TestClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    /// Files in memory: path to size; a staged or snapshot file takes the next verdict.
    #[derive(Default)]
    struct MemoryFiles {
        files: Mutex<BTreeMap<PathBuf, u64>>,
        verdicts: Mutex<Vec<Verdict>>,
        /// Every path a call touched, for checks that nothing was touched.
        calls: Mutex<Vec<PathBuf>>,
        owners: Mutex<BTreeMap<PathBuf, String>>,
        /// When set, the next staging tells `staging` it started and waits for `release`.
        hold: AtomicBool,
        /// When set, every removal fails.
        refuse_removal: AtomicBool,
        staging: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }

    impl MemoryFiles {
        fn verdict(&self) -> Verdict {
            self.verdicts.lock().pop().unwrap_or(Verdict::Usable {
                schema: 7,
                behind: false,
            })
        }

        fn names(&self, folder: &Path) -> Vec<String> {
            self.files
                .lock()
                .keys()
                .filter(|path| path.parent() == Some(folder))
                .filter_map(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .collect()
        }
    }

    #[async_trait]
    impl BackupFiles for MemoryFiles {
        async fn snapshot(&self, folder: &Path, name: &str) -> Result<Verdict, AppError> {
            self.calls.lock().push(folder.join(name));
            let verdict = self.verdict();
            if matches!(verdict, Verdict::Usable { .. }) {
                self.files.lock().insert(folder.join(name), 100);
            }
            Ok(verdict)
        }

        async fn stage(&self, source: &Path, staged: &Path) -> Result<Verdict, AppError> {
            if self.hold.swap(false, Ordering::SeqCst) {
                self.staging.notify_one();
                self.release.notified().await;
            }
            let size = self.files.lock().get(source).copied();
            let size = size.ok_or_else(|| AppError::not_found("missing", "missing"))?;
            let verdict = self.verdict();
            if matches!(verdict, Verdict::Usable { .. }) {
                self.files.lock().insert(staged.to_path_buf(), size);
            }
            Ok(verdict)
        }

        async fn list(&self, folder: &Path) -> Result<Vec<BackupEntry>, AppError> {
            self.calls.lock().push(folder.to_path_buf());
            Ok(self
                .files
                .lock()
                .iter()
                .filter(|(path, _)| path.parent() == Some(folder))
                .filter_map(|(path, size)| {
                    let name = BackupName::parse(&path.file_name()?.to_string_lossy())?;
                    Some(BackupEntry { name, size: *size })
                })
                .collect())
        }

        async fn remove(&self, file: &Path) -> Result<(), AppError> {
            self.calls.lock().push(file.to_path_buf());
            if self.refuse_removal.load(Ordering::SeqCst) {
                return Err(AppError::internal(std::io::Error::other("removal refused")));
            }
            self.files.lock().remove(file);
            Ok(())
        }

        async fn exists(&self, file: &Path) -> Result<bool, AppError> {
            self.calls.lock().push(file.to_path_buf());
            Ok(self.files.lock().contains_key(file))
        }

        async fn owner(
            &self,
            folder: &Path,
            owner: &str,
            mark: bool,
        ) -> Result<Option<String>, AppError> {
            self.calls.lock().push(folder.to_path_buf());
            let mut owners = self.owners.lock();
            if mark {
                owners
                    .entry(folder.to_path_buf())
                    .or_insert_with(|| owner.to_owned());
            }
            Ok(owners.get(folder).cloned())
        }
    }

    #[derive(Default)]
    struct MemorySettings {
        settings: Mutex<Option<StoredBackupSettings>>,
        restore: Mutex<Option<LastRestore>>,
    }

    fn change() -> Change {
        Change {
            seq: 1,
            entity: Entity::Setting,
            entity_id: BACKUPS_FEED_ID,
            op: ChangeOp::Update,
            at: Timestamp::from_millis(0),
        }
    }

    #[async_trait]
    impl BackupSettingsRepository for MemorySettings {
        async fn backup_settings(&self) -> Result<Option<StoredBackupSettings>, AppError> {
            Ok(self.settings.lock().clone())
        }

        async fn put_backup_settings(
            &self,
            settings: &BackupSettings,
            expected: Option<Version>,
            _at: Timestamp,
        ) -> Result<(Version, Change), AppError> {
            let mut stored = self.settings.lock();
            let current = stored.as_ref().map(|stored| stored.version);
            if current != expected {
                return Err(AppError::version_conflict("backup settings", "settings"));
            }
            let version = expected.map_or(Version::INITIAL, Version::next);
            *stored = Some(StoredBackupSettings {
                settings: settings.clone(),
                version,
            });
            Ok((version, change()))
        }

        async fn last_restore(&self) -> Result<Option<LastRestore>, AppError> {
            Ok(self.restore.lock().clone())
        }

        async fn put_last_restore(
            &self,
            restore: &LastRestore,
            _at: Timestamp,
        ) -> Result<Change, AppError> {
            *self.restore.lock() = Some(restore.clone());
            Ok(change())
        }
    }

    #[derive(Default)]
    struct Runs(AtomicUsize);

    #[async_trait]
    impl ActiveRuns for Runs {
        async fn active_runs(&self) -> Result<usize, AppError> {
            Ok(self.0.load(Ordering::SeqCst))
        }
    }

    struct Fixture {
        service: BackupService,
        files: Arc<MemoryFiles>,
        settings: Arc<MemorySettings>,
        runs: Arc<Runs>,
        clock: Arc<TestClock>,
        folder: PathBuf,
    }

    const HOUR: i64 = 3_600_000;
    const START: i64 = 1_764_411_300_000;

    fn fixture_with(shares: NetworkShares) -> Fixture {
        let files = Arc::new(MemoryFiles::default());
        let settings = Arc::new(MemorySettings::default());
        let runs = Arc::new(Runs::default());
        let clock = Arc::new(TestClock(AtomicI64::new(START)));
        let folder = std::env::temp_dir()
            .join("nullradix-backup-tests")
            .join("backups");
        let service = BackupService::new(BackupParts {
            files: files.clone(),
            settings: settings.clone(),
            runs: runs.clone(),
            clock: clock.clone(),
            signal: ChangeSignal::new(),
            default_folder: folder.clone(),
            staging: folder.with_file_name("restore"),
            shares,
            owner: String::from("/data/one"),
        });
        Fixture {
            service,
            files,
            settings,
            runs,
            clock,
            folder,
        }
    }

    fn fixture() -> Fixture {
        fixture_with(NetworkShares::default())
    }

    impl Fixture {
        fn advance(&self, millis: i64) {
            self.clock.0.fetch_add(millis, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn defaults_apply_until_settings_are_stored() {
        let fixture = fixture();
        let overview = fixture.service.overview().await.unwrap();
        assert_eq!(overview.settings, BackupSettings::default());
        assert_eq!(overview.version, None);
        assert_eq!(overview.folder, fixture.folder);
        assert_eq!(overview.backups, Vec::new());
        assert_eq!(overview.next_due, Some(Timestamp::from_millis(START)));
        assert!(!overview.restoring);
    }

    #[tokio::test]
    async fn a_backup_gets_a_free_name_and_the_oldest_beyond_keep_go() {
        let fixture = fixture();
        let settings = BackupSettings::new(true, 24, 2, None).unwrap();
        fixture.service.set_settings(settings, None).await.unwrap();
        let first = fixture.service.create(BackupReason::Manual).await.unwrap();
        // the clock stands still: the second backup moves on by a millisecond
        let second = fixture.service.create(BackupReason::Manual).await.unwrap();
        assert_eq!(
            second.name.at().as_millis(),
            first.name.at().as_millis() + 1
        );
        fixture.advance(HOUR);
        let third = fixture
            .service
            .create(BackupReason::Scheduled)
            .await
            .unwrap();
        let mut names = fixture.files.names(&fixture.folder);
        names.sort();
        assert_eq!(names, vec![second.name.to_string(), third.name.to_string()]);
        let overview = fixture.service.overview().await.unwrap();
        assert_eq!(overview.backups[0].name, third.name);
        assert_eq!(overview.backups[0].size, 100);
    }

    #[tokio::test]
    async fn a_copy_failing_its_check_is_no_backup() {
        let fixture = fixture();
        fixture
            .files
            .verdicts
            .lock()
            .push(Verdict::Unusable(Unusable::Damaged(String::from("page 3"))));
        let error = fixture
            .service
            .create(BackupReason::Manual)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "backup-check-failed");
        assert_eq!(error.kind(), ErrorKind::Unavailable);
        assert_eq!(fixture.files.names(&fixture.folder), Vec::<String>::new());
    }

    #[tokio::test]
    async fn the_schedule_waits_for_the_interval_after_the_newest_backup() {
        let fixture = fixture();
        let settings = BackupSettings::new(true, 2, 7, None).unwrap();
        fixture.service.set_settings(settings, None).await.unwrap();
        assert!(fixture.service.run_schedule().await.unwrap().is_some());
        fixture.advance(HOUR);
        assert!(fixture.service.run_schedule().await.unwrap().is_none());
        fixture.service.create(BackupReason::Manual).await.unwrap();
        fixture.advance(HOUR + 1);
        assert!(fixture.service.run_schedule().await.unwrap().is_none());
        fixture.advance(HOUR);
        let made = fixture.service.run_schedule().await.unwrap().unwrap();
        assert_eq!(made.name.reason(), BackupReason::Scheduled);
    }

    #[tokio::test]
    async fn a_switched_off_schedule_writes_nothing() {
        let fixture = fixture();
        let off = BackupSettings::new(false, 1, 7, None).unwrap();
        let overview = fixture.service.set_settings(off, None).await.unwrap();
        assert_eq!(overview.next_due, None);
        fixture.advance(100 * HOUR);
        assert!(fixture.service.run_schedule().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn settings_are_guarded_by_their_version() {
        let fixture = fixture();
        let settings = BackupSettings::new(true, 6, 3, None).unwrap();
        let stored = fixture
            .service
            .set_settings(settings.clone(), None)
            .await
            .unwrap();
        assert_eq!(stored.version, Some(Version::INITIAL));
        let stale = fixture
            .service
            .set_settings(settings, None)
            .await
            .unwrap_err();
        assert_eq!(stale.code(), "version-conflict");
    }

    #[tokio::test]
    async fn a_network_folder_needs_an_allowed_host() {
        let refused = fixture();
        let nas = BackupSettings::new(true, 24, 7, Some("//nas/backups")).unwrap();
        let error = refused
            .service
            .set_settings(nas.clone(), None)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "network-path-refused");
        assert_eq!(error.fields()[0].field, "folder");
        assert!(refused.settings.settings.lock().is_none());
        let allowed = fixture_with(NetworkShares::new(["nas"]));
        let overview = allowed.service.set_settings(nas, None).await.unwrap();
        assert_eq!(overview.folder, PathBuf::from("//nas/backups"));
    }

    #[tokio::test]
    async fn a_changed_folder_takes_new_backups_and_lists_only_its_own() {
        let fixture = fixture();
        fixture.service.create(BackupReason::Manual).await.unwrap();
        let other = fixture.folder.with_file_name("elsewhere");
        let text = other.to_string_lossy().into_owned();
        let moved = BackupSettings::new(true, 24, 7, Some(&text)).unwrap();
        assert_eq!(
            fixture.service.guarded_change(&moved).await.unwrap(),
            Some(GuardedChange::Folder)
        );
        let overview = fixture.service.set_settings(moved, None).await.unwrap();
        assert_eq!(overview.backups, Vec::new());
        fixture.service.create(BackupReason::Manual).await.unwrap();
        assert_eq!(fixture.files.names(&other).len(), 1);
        assert_eq!(fixture.files.names(&fixture.folder).len(), 1);
    }

    #[tokio::test]
    async fn downloads_take_only_listed_names() {
        let fixture = fixture();
        let made = fixture.service.create(BackupReason::Manual).await.unwrap();
        let path = fixture.service.file(&made.name.to_string()).await.unwrap();
        assert_eq!(path, fixture.folder.join(made.name.to_string()));
        for name in ["../nullradix.db", "nullradix.db"] {
            assert_eq!(
                fixture.service.file(name).await.unwrap_err().code(),
                "backup-not-found"
            );
        }
        let absent = BackupName::new(Timestamp::from_millis(1), BackupReason::Manual);
        assert_eq!(
            fixture
                .service
                .file(&absent.to_string())
                .await
                .unwrap_err()
                .code(),
            "backup-not-found"
        );
    }

    #[test]
    fn only_a_terminal_names_a_path() {
        let path = if cfg!(windows) {
            r"C:\old\nullradix.db"
        } else {
            "/old/nullradix.db"
        };
        assert_eq!(
            BackupService::source(path, RestoreAsker::Terminal).unwrap(),
            RestoreSource::Path(PathBuf::from(path))
        );
        let refused = BackupService::source(path, RestoreAsker::Person).unwrap_err();
        assert_eq!(refused.code(), "backup-name-invalid");
        assert_eq!(refused.fields()[0].field, "file");
        let relative = BackupService::source("old.db", RestoreAsker::Terminal).unwrap_err();
        assert_eq!(relative.code(), "backup-name-invalid");
        let long = format!("{path}{}", "x".repeat(SOURCE_MAX));
        let error = BackupService::source(&long, RestoreAsker::Terminal).unwrap_err();
        assert!(error.message().contains("longer"));
        let just = &long[..SOURCE_MAX];
        assert!(BackupService::source(just, RestoreAsker::Terminal).is_ok());
        let refused = settings_from(true, 0, 7, 7, None).unwrap_err();
        let safety = settings_from(true, 24, 7, 0, None).unwrap_err();
        assert_eq!(safety.fields()[0].field, "keepSafety");
        assert_eq!(refused.code(), "backup-settings-invalid");
        assert_eq!(refused.fields()[0].field, "intervalHours");
        let name = "nullradix-20251129-101500-123-manual.db";
        assert!(matches!(
            BackupService::source(name, RestoreAsker::Person),
            Ok(RestoreSource::Name(_))
        ));
    }

    async fn made(fixture: &Fixture) -> BackupName {
        fixture
            .service
            .create(BackupReason::Manual)
            .await
            .unwrap()
            .name
    }

    #[tokio::test]
    async fn a_restore_needs_the_typed_name() {
        let fixture = fixture();
        let name = made(&fixture).await;
        let error = fixture
            .service
            .request_restore(RestoreSource::Name(name.clone()), "yes")
            .await
            .unwrap_err();
        assert_eq!(error.code(), "backup-confirm-mismatch");
        assert_eq!(error.fields()[0].field, "confirm");
        assert!(fixture.service.take_restore().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_restore_waits_for_running_work_to_end() {
        let fixture = fixture();
        let name = made(&fixture).await;
        fixture.runs.0.store(2, Ordering::SeqCst);
        let error = fixture
            .service
            .request_restore(RestoreSource::Name(name.clone()), &name.to_string())
            .await
            .unwrap_err();
        assert_eq!(error.code(), "backup-restore-runs-active");
        assert_eq!(error.kind(), ErrorKind::Conflict);
        assert!(!fixture.service.overview().await.unwrap().restoring);
    }

    #[tokio::test]
    async fn a_checked_copy_waits_for_the_swap_and_only_one_at_a_time() {
        let fixture = fixture();
        let name = made(&fixture).await;
        let text = name.to_string();
        let request = fixture
            .service
            .request_restore(RestoreSource::Name(name.clone()), &text)
            .await
            .unwrap();
        assert_eq!(request.source, text);
        assert_eq!(request.schema, 7);
        assert!(fixture.files.exists(&request.staged).await.unwrap());
        assert!(fixture.service.overview().await.unwrap().restoring);
        let again = fixture
            .service
            .request_restore(RestoreSource::Name(name), &text)
            .await
            .unwrap_err();
        assert_eq!(again.code(), "backup-restore-pending");
        assert_eq!(fixture.service.take_restore().await.unwrap(), Some(request));
        assert_eq!(fixture.service.take_restore().await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_second_request_waits_out_the_one_still_staging() {
        let fixture = fixture();
        let name = made(&fixture).await;
        let text = name.to_string();
        fixture.files.hold.store(true, Ordering::SeqCst);
        let first = fixture
            .service
            .request_restore(RestoreSource::Name(name.clone()), &text);
        let second = async {
            fixture.files.staging.notified().await;
            assert!(fixture.service.overview().await.unwrap().restoring);
            let refused = fixture
                .service
                .request_restore(RestoreSource::Name(name.clone()), &text)
                .await
                .unwrap_err();
            assert!(fixture.service.take_restore().await.unwrap().is_none());
            fixture.files.release.notify_one();
            refused
        };
        let (first, refused) = tokio::join!(first, second);
        assert_eq!(refused.code(), "backup-restore-pending");
        assert_eq!(
            fixture.service.take_restore().await.unwrap(),
            Some(first.unwrap())
        );
    }

    #[tokio::test]
    async fn unusable_files_are_refused_with_their_reason() {
        let fixture = fixture();
        let name = made(&fixture).await;
        let text = name.to_string();
        for (unusable, code) in [
            (
                Unusable::Damaged(String::from("bad page")),
                "backup-damaged",
            ),
            (Unusable::Foreign, "backup-foreign"),
            (Unusable::Unfinished, "backup-unfinished"),
            (Unusable::Newer { version: 99 }, "backup-newer"),
        ] {
            fixture
                .files
                .verdicts
                .lock()
                .push(Verdict::Unusable(unusable));
            let error = fixture
                .service
                .request_restore(RestoreSource::Name(name.clone()), &text)
                .await
                .unwrap_err();
            assert_eq!(error.code(), code);
            assert_eq!(error.fields()[0].field, "file");
        }
        assert!(fixture.service.take_restore().await.unwrap().is_none());
        // a refused copy frees the staging for the next request
        let request = fixture
            .service
            .request_restore(RestoreSource::Name(name), &text)
            .await
            .unwrap();
        assert_eq!(fixture.service.take_restore().await.unwrap(), Some(request));
    }

    #[tokio::test]
    async fn a_missing_backup_or_a_network_file_is_refused() {
        let fixture = fixture();
        let absent = BackupName::new(Timestamp::from_millis(5), BackupReason::Manual);
        let error = fixture
            .service
            .request_restore(RestoreSource::Name(absent.clone()), &absent.to_string())
            .await
            .unwrap_err();
        assert_eq!(error.code(), "backup-not-found");
        let share = PathBuf::from("//nas/old/nullradix.db");
        let error = fixture
            .service
            .request_restore(RestoreSource::Path(share), "nullradix.db")
            .await
            .unwrap_err();
        assert_eq!(error.code(), "network-path-refused");
        assert_eq!(error.fields()[0].field, "file");
    }

    #[tokio::test]
    async fn a_local_file_is_confirmed_by_its_file_name() {
        let fixture = fixture();
        let path = fixture.folder.with_file_name("old.db");
        fixture.files.files.lock().insert(path.clone(), 42);
        let request = fixture
            .service
            .request_restore(RestoreSource::Path(path), "old.db")
            .await
            .unwrap();
        assert_eq!(request.source, "old.db");
    }

    #[tokio::test]
    async fn the_last_restore_survives_its_record() {
        let fixture = fixture();
        let restore = LastRestore {
            at: Timestamp::from_millis(9),
            source: String::from("nullradix-20251129-101500-123-manual.db"),
            outcome: RestoreOutcome::Failed,
            detail: String::from("the database did not open"),
            safety: Some(String::from("nullradix-20251129-101600-000-pre-restore.db")),
        };
        fixture.service.record_restore(&restore).await.unwrap();
        assert_eq!(
            fixture.service.overview().await.unwrap().last_restore,
            Some(restore.clone())
        );
        assert_eq!(
            LastRestore::parse(&restore.to_json().to_string()),
            Some(restore)
        );
        assert_eq!(LastRestore::parse(r#"{"at":1}"#), None);
    }

    #[test]
    fn stored_settings_round_trip_and_bad_ones_are_refused() {
        let settings = BackupSettings::new(
            false,
            12,
            3,
            Some(&std::env::temp_dir().join("srv").to_string_lossy()),
        )
        .unwrap();
        assert_eq!(
            parse_settings(&settings_json(&settings).to_string()),
            Some(settings)
        );
        for text in [
            "",
            "[]",
            r#"{"enabled":true,"intervalHours":0,"keep":7}"#,
            r#"{"enabled":true,"intervalHours":24,"keep":7,"folder":3}"#,
            r#"{"enabled":"yes","intervalHours":24,"keep":7}"#,
        ] {
            assert_eq!(parse_settings(text), None, "{text}");
        }
    }

    #[tokio::test]
    async fn lowering_keep_and_stopping_the_schedule_are_guarded_but_raising_is_not() {
        let fixture = fixture();
        let change = |enabled, keep| {
            let settings = BackupSettings::new(enabled, 24, keep, None).unwrap();
            let service = &fixture.service;
            async move { service.guarded_change(&settings).await.unwrap() }
        };
        assert_eq!(change(true, 6).await, Some(GuardedChange::Keep));
        assert_eq!(change(false, 7).await, Some(GuardedChange::Schedule));
        let fewer_safety = BackupSettings::new(true, 24, 7, None)
            .unwrap()
            .with_keep_safety(3)
            .unwrap();
        assert_eq!(
            fixture.service.guarded_change(&fewer_safety).await.unwrap(),
            Some(GuardedChange::KeepSafety)
        );
        assert_eq!(change(true, 8).await, None);
        assert_eq!(change(true, 7).await, None);
        let off = BackupSettings::new(false, 24, 7, None).unwrap();
        fixture.service.set_settings(off, None).await.unwrap();
        assert_eq!(change(true, 7).await, None);
    }

    /// A store whose stored folder reaches a host the configuration no longer allows.
    async fn refused_folder() -> Fixture {
        let fixture = fixture_with(NetworkShares::new(["nas"]));
        let nas = BackupSettings::new(true, 1, 7, Some("//nas/backups")).unwrap();
        fixture.service.set_settings(nas, None).await.unwrap();
        let refused = fixture_with(NetworkShares::default());
        *refused.settings.settings.lock() = fixture.settings.settings.lock().clone();
        refused
    }

    #[tokio::test]
    async fn a_stored_share_no_longer_allowed_is_touched_nowhere() {
        let fixture = refused_folder().await;
        let name = BackupName::new(Timestamp::from_millis(START), BackupReason::Manual);
        fixture
            .files
            .files
            .lock()
            .insert(PathBuf::from("//nas/backups").join(name.to_string()), 1);
        let overview = fixture.service.overview().await.unwrap();
        assert_eq!(overview.backups, Vec::new());
        assert!(overview.folder_problem.unwrap().contains("nas"));
        let created = fixture.service.create(BackupReason::Manual).await;
        assert_eq!(created.unwrap_err().code(), "network-path-refused");
        let file = fixture.service.file(&name.to_string()).await;
        assert_eq!(file.unwrap_err().code(), "network-path-refused");
        let restore = fixture
            .service
            .request_restore(RestoreSource::Name(name.clone()), &name.to_string())
            .await;
        assert_eq!(restore.unwrap_err().code(), "network-path-refused");
        let deleted = fixture.service.delete(&name.to_string()).await;
        assert_eq!(deleted.unwrap_err().code(), "network-path-refused");
        assert_eq!(*fixture.files.calls.lock(), Vec::<PathBuf>::new());
        let scheduled = fixture.service.run_schedule().await;
        assert_eq!(scheduled.unwrap_err().code(), "network-path-refused");
        let failure = fixture.service.overview().await.unwrap().last_failure;
        assert!(failure.unwrap().detail.contains("nas"));
        assert_eq!(*fixture.files.calls.lock(), Vec::<PathBuf>::new());
    }

    #[tokio::test]
    async fn a_scheduled_backup_that_works_again_clears_the_failure() {
        let fixture = fixture();
        fixture
            .files
            .verdicts
            .lock()
            .push(Verdict::Unusable(Unusable::Damaged(String::from("page 3"))));
        assert!(fixture.service.run_schedule().await.is_err());
        let failure = fixture.service.overview().await.unwrap().last_failure;
        assert_eq!(failure.unwrap().at, Timestamp::from_millis(START));
        assert!(fixture.service.run_schedule().await.unwrap().is_some());
        assert_eq!(fixture.service.overview().await.unwrap().last_failure, None);
    }

    #[tokio::test]
    async fn a_dropped_request_frees_the_staging() {
        use futures_util::FutureExt;
        let fixture = fixture();
        let name = made(&fixture).await;
        let text = name.to_string();
        fixture.files.hold.store(true, Ordering::SeqCst);
        let request = fixture
            .service
            .request_restore(RestoreSource::Name(name.clone()), &text);
        // one poll reaches the staging, then the caller gives up
        assert!(request.now_or_never().is_none());
        assert!(!fixture.service.overview().await.unwrap().restoring);
        let again = fixture
            .service
            .request_restore(RestoreSource::Name(name), &text)
            .await;
        assert!(again.is_ok());
    }

    #[tokio::test]
    async fn a_stop_drops_a_waiting_restore_and_takes_no_new_one() {
        let fixture = fixture();
        let name = made(&fixture).await;
        let text = name.to_string();
        let staged = fixture
            .service
            .request_restore(RestoreSource::Name(name.clone()), &text)
            .await
            .unwrap();
        fixture.service.stop_restores();
        // the round ends: nothing to swap, and the dropped restore is recorded with its copy gone
        assert_eq!(fixture.service.take_restore().await.unwrap(), None);
        let last = fixture
            .service
            .overview()
            .await
            .unwrap()
            .last_restore
            .unwrap();
        assert_eq!(last.outcome, RestoreOutcome::Refused);
        assert_eq!(last.detail, RESTORE_STOPPED);
        assert!(fixture.files.calls.lock().contains(&staged.staged));
        let refused = fixture
            .service
            .request_restore(RestoreSource::Name(name), &text)
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "daemon-stopping");
    }

    #[tokio::test]
    async fn a_stop_while_staging_wins_over_the_restore() {
        let fixture = fixture();
        let name = made(&fixture).await;
        let text = name.to_string();
        fixture.files.hold.store(true, Ordering::SeqCst);
        let request = fixture
            .service
            .request_restore(RestoreSource::Name(name), &text);
        let stop = async {
            fixture.files.staging.notified().await;
            fixture.service.stop_restores();
            fixture.files.release.notify_one();
        };
        let (staged, ()) = tokio::join!(request, stop);
        assert_eq!(staged.unwrap_err().code(), "daemon-stopping");
        assert_eq!(fixture.service.take_restore().await.unwrap(), None);
        // the copy made while the stop came is gone
        let staging = fixture.folder.with_file_name("restore");
        assert_eq!(fixture.files.names(&staging), Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_dropped_restore_is_recorded_even_when_its_copy_stays() {
        let fixture = fixture();
        let name = made(&fixture).await;
        let text = name.to_string();
        fixture
            .service
            .request_restore(RestoreSource::Name(name), &text)
            .await
            .unwrap();
        fixture.service.stop_restores();
        fixture.files.refuse_removal.store(true, Ordering::SeqCst);
        assert!(fixture.service.take_restore().await.is_err());
        let last = fixture
            .service
            .overview()
            .await
            .unwrap()
            .last_restore
            .unwrap();
        assert_eq!(last.detail, RESTORE_STOPPED);
    }

    #[tokio::test]
    async fn a_folder_of_another_data_folder_is_refused() {
        let fixture = fixture();
        let chosen = fixture.folder.with_file_name("shared");
        let settings = BackupSettings::new(true, 24, 7, Some(&chosen.to_string_lossy())).unwrap();
        fixture.service.set_settings(settings, None).await.unwrap();
        fixture
            .files
            .owners
            .lock()
            .insert(chosen.clone(), String::from("/data/two"));
        let created = fixture.service.create(BackupReason::Manual).await;
        assert_eq!(created.unwrap_err().code(), "backup-folder-taken");
        let overview = fixture.service.overview().await.unwrap();
        assert!(overview.folder_problem.unwrap().contains("/data/two"));
        let name = BackupName::new(Timestamp::from_millis(START), BackupReason::Manual);
        let file = fixture.service.file(&name.to_string()).await;
        assert_eq!(file.unwrap_err().code(), "backup-folder-taken");
        assert_eq!(fixture.files.names(&chosen), Vec::<String>::new());
    }

    #[tokio::test]
    async fn the_first_backup_claims_a_chosen_folder() {
        let fixture = fixture();
        let chosen = fixture.folder.with_file_name("chosen");
        let settings = BackupSettings::new(true, 24, 7, Some(&chosen.to_string_lossy())).unwrap();
        fixture.service.set_settings(settings, None).await.unwrap();
        fixture.service.create(BackupReason::Manual).await.unwrap();
        assert_eq!(
            fixture.files.owners.lock().get(&chosen).cloned(),
            Some(String::from("/data/one"))
        );
    }

    #[tokio::test]
    async fn a_backup_may_go_to_the_default_folder_whatever_the_settings_name() {
        let fixture = fixture();
        let chosen = fixture.folder.with_file_name("chosen");
        let settings = BackupSettings::new(true, 24, 7, Some(&chosen.to_string_lossy())).unwrap();
        fixture.service.set_settings(settings, None).await.unwrap();
        fixture
            .service
            .create_in(BackupReason::PreMigration, BackupFolder::Default)
            .await
            .unwrap();
        assert_eq!(fixture.files.names(&fixture.folder).len(), 1);
        assert_eq!(fixture.files.names(&chosen), Vec::<String>::new());
    }

    #[tokio::test]
    async fn the_default_folder_is_never_marked_and_works_after_a_move() {
        let fixture = fixture();
        // a mark of where the data folder lay before it was copied or moved
        fixture
            .files
            .owners
            .lock()
            .insert(fixture.folder.clone(), String::from("/old/place/data"));
        fixture.service.create(BackupReason::Manual).await.unwrap();
        let overview = fixture.service.overview().await.unwrap();
        assert_eq!(overview.folder_problem, None);
        assert_eq!(overview.backups.len(), 1);
        assert_eq!(
            fixture.files.owners.lock().get(&fixture.folder).cloned(),
            Some(String::from("/old/place/data"))
        );
    }

    #[tokio::test]
    async fn manual_backups_leave_the_copies_before_an_update_and_a_restore() {
        let fixture = fixture();
        fixture
            .service
            .create(BackupReason::PreMigration)
            .await
            .unwrap();
        fixture
            .service
            .create(BackupReason::PreRestore)
            .await
            .unwrap();
        for _ in 0..8 {
            fixture.advance(HOUR);
            fixture.service.create(BackupReason::Manual).await.unwrap();
        }
        let reasons: Vec<BackupReason> = fixture
            .service
            .overview()
            .await
            .unwrap()
            .backups
            .iter()
            .map(|backup| backup.name.reason())
            .collect();
        assert_eq!(reasons.len(), 9);
        assert!(reasons.contains(&BackupReason::PreMigration));
        assert!(reasons.contains(&BackupReason::PreRestore));
    }

    #[tokio::test]
    async fn deleting_takes_only_listed_names() {
        let fixture = fixture();
        let made = made(&fixture).await;
        fixture.service.delete(&made.to_string()).await.unwrap();
        assert_eq!(fixture.files.names(&fixture.folder), Vec::<String>::new());
        let again = fixture.service.delete(&made.to_string()).await;
        assert_eq!(again.unwrap_err().code(), "backup-not-found");
        let foreign = fixture.service.delete("../nullradix.db").await;
        assert_eq!(foreign.unwrap_err().code(), "backup-not-found");
    }

    #[tokio::test(start_paused = true)]
    async fn the_schedule_runs_at_start_and_stops_when_told() {
        let fixture = fixture();
        let settings = fixture.settings.clone();
        let service = Arc::new(fixture.service);
        let stop = CancellationToken::new();
        let task = spawn_schedule(service.clone(), stop.clone());
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(fixture.files.names(&fixture.folder).len(), 1);
        stop.cancel();
        task.await.unwrap();
        assert!(settings.restore.lock().is_none());
    }
}
