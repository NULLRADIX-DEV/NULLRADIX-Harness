//! Git backup of memory: one Markdown file per entry in a folder the person names.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{
    Id, MemoryKind, MemoryScope, MemorySource, MemorySourceKind, MemoryState, Timestamp,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::transfer::{RenderError, TITLE, render};
use super::{
    ImportOptions, ImportReport, MemoryActor, MemoryService, MemoryView, ScopeFilter, field,
};
use crate::memory_secrets::{record_fields, scan_fields};
use crate::memory_sources::MemorySourceRepository;
use crate::{AppError, Change, ChangeFeed, ChangeSignal, Clock, Entity, IdGenerator};

/// Prefix of the backup branches, one per computer; nothing of the person's is ever touched.
pub const BACKUP_BRANCH: &str = "nullradix-memory";
/// Message of every backup commit.
pub const COMMIT_MESSAGE: &str = "memory backup";
/// Author and committer of every backup commit.
pub const COMMIT_NAME: &str = "NULLRADIX";
pub const COMMIT_EMAIL: &str = "memory@nullradix.invalid";
/// Remote a push goes to until the person names another.
pub const REMOTE_DEFAULT: &str = "origin";
/// Quiet time after the last change before a backup starts.
pub const DEBOUNCE: Duration = Duration::from_secs(30);
/// A backup starts at most this long after the first change that waits.
pub const DEBOUNCE_MAX: Duration = Duration::from_mins(5);
/// Time between the end of a backup and the start of the next.
pub const MIN_GAP: Duration = Duration::from_secs(60);
/// Time before a failed backup is tried again.
pub const RETRY_AFTER: Duration = Duration::from_mins(10);
/// How long a running backup may finish when the daemon stops.
pub const STOP_GRACE: Duration = Duration::from_secs(10);
/// Largest file of one entry in bytes.
pub const FILE_MAX: usize = 1024 * 1024;
/// Most files a backup folder is read for.
pub const FILES_MAX: usize = 50_000;

/// Entity id of the backup rows in the change feed; the feed takes only UUIDs.
pub const BACKUP_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_6d65_6d62_616b);
/// Code of a push the remote refused because its branch holds commits this one lacks.
pub const PUSH_REJECTED: &str = "memory-backup-push-rejected";
/// The remote branch of this computer holds entries the memory lacks; import it first.
pub const IMPORT_FIRST: &str = "memory-backup-import-first";
const SETTINGS_KEY: &str = "memory-backup";
const MACHINE_KEY: &str = "memory-backup-machine";
const MACHINE_CHARS_MAX: usize = 40;
const STATUS_KEY: &str = "memory-backup-status";
const FOLDER_CHARS_MAX: usize = 1024;
const REMOTE_CHARS_MAX: usize = 64;
const ERROR_CHARS_MAX: usize = 600;

/// What the person set; stored as one JSON row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupSettings {
    /// Absolute path of the git work tree or of an empty or new folder; none until set.
    pub path: Option<String>,
    pub enabled: bool,
    /// Push to `remote` after a commit; off until the person turns it on.
    pub push: bool,
    pub remote: String,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            path: None,
            enabled: false,
            push: false,
            remote: String::from(REMOTE_DEFAULT),
        }
    }
}

fn invalid(name: &str, message: &str) -> AppError {
    field("memory-backup-invalid", name, message.to_owned())
}

impl BackupSettings {
    /// The settings with trimmed text, or the first field that does not fit.
    pub fn checked(mut self) -> Result<Self, AppError> {
        self.path = self
            .path
            .map(|path| path.trim().to_owned())
            .filter(|path| !path.is_empty());
        if let Some(path) = &self.path {
            if path.chars().count() > FOLDER_CHARS_MAX {
                return Err(invalid(
                    "path",
                    "the folder path has more than 1024 characters",
                ));
            }
            if path.chars().any(char::is_control) {
                return Err(invalid("path", "the folder path holds a control character"));
            }
            if !std::path::Path::new(path).is_absolute() {
                return Err(invalid("path", "the folder path is not absolute"));
            }
        }
        let remote = self.remote.trim().to_owned();
        let fits = (1..=REMOTE_CHARS_MAX).contains(&remote.chars().count())
            && remote
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            && !remote.starts_with(['-', '.']);
        if !fits {
            return Err(invalid(
                "remote",
                "the remote name has 1 to 64 letters, digits, dots, dashes or underscores and \
                 does not start with a dash or dot",
            ));
        }
        self.remote = remote;
        if self.enabled && self.path.is_none() {
            return Err(invalid(
                "path",
                "name a folder before turning the backup on",
            ));
        }
        Ok(self)
    }
}

/// How the last backups went; stored as one JSON row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoredStatus {
    pub last_run_at: Option<i64>,
    /// The last commit the backup made, or the newest one of its branch.
    pub last_commit: Option<String>,
    pub last_commit_at: Option<i64>,
    pub last_push_at: Option<i64>,
    /// The commit the last push reached.
    pub pushed_commit: Option<String>,
    pub last_error: Option<String>,
    /// The remote branch of this computer has entries the memory lacks; they come in by import.
    pub import_first: bool,
    /// Something to know that is no failure.
    pub warning: Option<String>,
    /// Files the last run held, one per entry.
    pub entries: u64,
    /// Entries the last run left out because they seem to hold a secret.
    pub skipped_secrets: u64,
}

/// The stored status and what only the running daemon knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupStatus {
    pub stored: StoredStatus,
    /// A change waits for its backup.
    pub pending: bool,
    pub running: bool,
}

/// Settings and status together, and the branch of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupState {
    pub settings: BackupSettings,
    pub status: BackupStatus,
    /// Full name of the branch only this computer writes.
    pub branch: String,
}

/// A backup branch of one computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupBranch {
    /// The computer: the part of the branch name after [`BACKUP_BRANCH`] and a slash.
    pub name: String,
    /// The reference the files are read from.
    pub reference: String,
    pub commit: String,
    /// Time of the newest commit in milliseconds.
    pub committed_at: i64,
    /// Files of the branch, one per entry.
    pub entries: u64,
}

/// The backup branches a folder knows, newest first, and which one is this computer's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupBranches {
    pub own: String,
    pub items: Vec<BackupBranch>,
}

/// One file of the backup: its path in the branch with `/`, and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupFile {
    pub path: String,
    pub text: String,
}

/// What a write into the folder did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Synced {
    /// A commit was made now.
    pub committed: bool,
    /// The newest commit of the backup branch; none when there is none.
    pub commit: Option<String>,
}

/// What a push reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pushed {
    /// The commit the remote branch has now.
    pub commit: String,
    /// The remote tip the push had to merge first, when the remote was ahead.
    pub merged: Option<String>,
}

/// The folder and its git; the runner implements it with the git of this machine.
#[async_trait]
pub trait BackupFolder: Send + Sync {
    /// Refuses a folder that is neither a git work tree nor empty or new outside a repository.
    async fn check(&self, folder: &str) -> Result<(), AppError>;
    /// Commits `files` to `branch`, continuing the `remote` one; `known` ids guard its entries.
    async fn sync(
        &self,
        folder: &str,
        branch: &str,
        remote: Option<&str>,
        known: Option<&HashSet<String>>,
        files: Vec<BackupFile>,
    ) -> Result<Synced, AppError>;
    /// Pushes only `branch`; `known` is the memory's entry ids as for `sync`.
    async fn push(
        &self,
        folder: &str,
        remote: &str,
        branch: &str,
        known: Option<&HashSet<String>>,
    ) -> Result<Pushed, AppError>;
    /// Fetches the backup branches of the remote, if it can, and lists them with the local ones.
    async fn branches(&self, folder: &str, remote: &str) -> Result<Vec<BackupBranch>, AppError>;
    /// One backup branch by its computer name, local or fetched, whichever is newer.
    async fn branch(
        &self,
        folder: &str,
        remote: &str,
        name: &str,
    ) -> Result<Option<BackupBranch>, AppError>;
    /// The Markdown files below `reference`; files over [`FILE_MAX`] stay out.
    async fn read(&self, folder: &str, reference: &str) -> Result<Vec<BackupFile>, AppError>;
}

/// Two rows of the settings table.
#[async_trait]
pub trait BackupSettingsStore: Send + Sync {
    async fn read(&self, key: &str) -> Result<Option<String>, AppError>;
    async fn write(&self, key: &str, value: &str, at: Timestamp) -> Result<Change, AppError>;
    /// The ids of every entry the memory holds, in any state.
    async fn entry_ids(&self) -> Result<HashSet<String>, AppError>;
}

/// Everything the backup needs from outside.
pub struct BackupParts {
    pub memory: Arc<MemoryService>,
    pub sources: Arc<dyn MemorySourceRepository>,
    pub folder: Arc<dyn BackupFolder>,
    pub store: Arc<dyn BackupSettingsStore>,
    pub feed: Arc<dyn ChangeFeed>,
    pub clock: Arc<dyn Clock>,
    pub signal: ChangeSignal,
    /// The data folder of the daemon; a backup folder may not touch it.
    pub data_dir: String,
    /// Name of this computer; it makes the name of its branch readable.
    pub host: String,
    pub ids: Arc<dyn IdGenerator>,
}

/// The waits of the backup; a test shortens them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub debounce: Duration,
    pub debounce_max: Duration,
    pub min_gap: Duration,
    pub retry_after: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            debounce: DEBOUNCE,
            debounce_max: DEBOUNCE_MAX,
            min_gap: MIN_GAP,
            retry_after: RETRY_AFTER,
        }
    }
}

/// When a waiting backup starts: after the quiet time, within the maximum, not before the floor.
#[must_use]
pub fn due(timing: &Timing, first: Instant, last: Instant, not_before: Option<Instant>) -> Instant {
    let at = (last + timing.debounce).min(first + timing.debounce_max);
    not_before.map_or(at, |floor| at.max(floor))
}

#[derive(Default)]
struct Runtime {
    /// The first and the last change a backup waits for.
    waiting: Option<(Instant, Instant)>,
    not_before: Option<Instant>,
    running: bool,
}

pub struct MemoryBackupService {
    parts: BackupParts,
    timing: Timing,
    runtime: Mutex<Runtime>,
    /// One backup or import at a time.
    busy: tokio::sync::Mutex<()>,
    wake: tokio::sync::Notify,
}

impl std::fmt::Debug for MemoryBackupService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryBackupService")
            .finish_non_exhaustive()
    }
}

fn normal(path: &str) -> String {
    let text = path.replace('\\', "/").to_lowercase();
    text.trim_end_matches('/').to_owned()
}

/// Whether `inner` is `outer` or below it, by their spelling.
fn inside(inner: &str, outer: &str) -> bool {
    let (inner, outer) = (normal(inner), normal(outer));
    !outer.is_empty() && (inner == outer || inner.starts_with(&format!("{outer}/")))
}

/// The path with the nearest existing parent resolved, so links and `..` cannot hide a folder.
fn resolve(path: &str) -> String {
    let mut rest = Vec::new();
    let mut current = std::path::PathBuf::from(path);
    loop {
        if let Ok(mut base) = std::fs::canonicalize(&current) {
            base.extend(rest.iter().rev());
            return base.to_string_lossy().into_owned();
        }
        match (current.file_name().map(ToOwned::to_owned), current.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                current = parent.to_path_buf();
            }
            _ => return path.to_owned(),
        }
    }
}

/// Whether a folder is, holds or lies in the data folder, by spelling and as resolved.
async fn touches(path: &str, data_dir: &str) -> Result<bool, AppError> {
    let (path, data_dir) = (path.to_owned(), data_dir.to_owned());
    tokio::task::spawn_blocking(move || {
        let both = |a: &str, b: &str| inside(a, b) || inside(b, a);
        both(&path, &data_dir) || both(&resolve(&path), &resolve(&data_dir))
    })
    .await
    .map_err(AppError::internal)
}

fn data_dir_refused() -> AppError {
    invalid(
        "path",
        "the folder is the NULLRADIX data folder or holds or lies in it",
    )
}

/// The stored name of this computer's branch and the host it was made for.
#[derive(Serialize, Deserialize)]
struct Machine {
    name: String,
    host: String,
}

/// The name of a computer's branch: its host name in `[a-z0-9-]` and the tail of an id.
fn machine_label(host: &str, id: &str) -> String {
    let mut name = String::new();
    for c in host.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let name: String = name.trim_matches('-').chars().take(30).collect();
    let name = name.trim_end_matches('-');
    let name = if name.is_empty() { "pc" } else { name };
    let tail: Vec<char> = id.chars().rev().take(8).collect();
    let label = format!("{name}-{}", tail.iter().rev().collect::<String>());
    label.chars().take(MACHINE_CHARS_MAX).collect()
}

/// Whether text is a name [`machine_label`] could have made.
fn is_machine_name(text: &str) -> bool {
    (1..=MACHINE_CHARS_MAX).contains(&text.len())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !text.starts_with('-')
}

fn cut(text: &str) -> String {
    text.chars().take(ERROR_CHARS_MAX).collect()
}

fn running() -> AppError {
    AppError::conflict(
        "memory-backup-running",
        "a backup or import is running right now",
    )
}

fn no_folder() -> AppError {
    invalid("path", "name a folder first")
}

/// The slug of a title: lowercase letters and digits with single dashes, at most 40 characters.
fn slug(title: &str) -> String {
    let mut text = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            text.push(c);
        } else if !text.ends_with('-') {
            text.push('-');
        }
    }
    let text: String = text.trim_matches('-').chars().take(40).collect();
    let text = text.trim_end_matches('-');
    if text.is_empty() {
        String::from("entry")
    } else {
        text.to_owned()
    }
}

/// Names Windows takes for devices, with or without an extension and in any case.
fn reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|digit| {
                digit.len() == 1 && digit.starts_with(|c: char| c.is_ascii_digit())
            })
        })
}

/// A folder name for a project key; `General` is taken by the General scope.
fn project_folder(key: &str) -> Option<String> {
    let text: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if text.is_empty() || text.chars().all(|c| c == '_') {
        return None;
    }
    if text.eq_ignore_ascii_case("general") || reserved_name(&text) {
        return Some(format!("project-{text}"));
    }
    Some(text)
}

/// The file of an active entry below the backup root; none when its project has no usable key.
fn file_path(view: &MemoryView) -> Option<String> {
    let record = view.entry.record();
    let mut path = match record.scope {
        MemoryScope::Global => String::from("General"),
        MemoryScope::Project(_) => project_folder(view.project_key.as_deref()?)?,
        MemoryScope::Board { board, .. } => format!(
            "{}/boards/{}",
            project_folder(view.project_key.as_deref()?)?,
            board
        ),
    };
    if record.kind == MemoryKind::Journal {
        path.push_str("/journal");
    }
    Some(format!("{path}/{}-{}.md", slug(&record.title), record.id))
}

/// The files of a backup and what was left out.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Built {
    pub files: Vec<BackupFile>,
    pub skipped_secrets: u64,
}

/// One file per active entry; skills, scripts, secrets and keyless project entries stay out.
pub(super) fn build(
    views: &[MemoryView],
    skipped_sources: &HashSet<Id<MemorySource>>,
) -> Result<Built, AppError> {
    let mut built = Built::default();
    for view in views {
        let record = view.entry.record();
        let from_files = record
            .source
            .as_ref()
            .is_some_and(|source| skipped_sources.contains(&source.source));
        if record.state != MemoryState::Active || from_files {
            continue;
        }
        let Some(path) = file_path(view) else {
            continue;
        };
        let fields = record_fields(record);
        let hit = scan_fields(fields.iter().map(|(name, text)| (*name, text.as_str())));
        if let Some(hit) = hit {
            tracing::info!(
                entry = %record.id,
                field = hit.field,
                kind = hit.kind.as_str(),
                "the memory backup skips a secret"
            );
            built.skipped_secrets += 1;
            continue;
        }
        match render(std::slice::from_ref(view), FILE_MAX) {
            Ok(text) => built.files.push(BackupFile { path, text }),
            Err(RenderError::TooLarge) => {}
            Err(RenderError::Json(error)) => return Err(AppError::internal(error)),
        }
    }
    built.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(built)
}

impl MemoryBackupService {
    #[must_use]
    pub fn new(parts: BackupParts) -> Self {
        Self {
            parts,
            timing: Timing::default(),
            runtime: Mutex::new(Runtime::default()),
            busy: tokio::sync::Mutex::new(()),
            wake: tokio::sync::Notify::new(),
        }
    }

    /// Replaces the waits.
    #[must_use]
    pub fn with_timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }

    async fn settings(&self) -> Result<BackupSettings, AppError> {
        let text = self.parts.store.read(SETTINGS_KEY).await?;
        Ok(text
            .and_then(|text| serde_json::from_str::<BackupSettings>(&text).ok())
            .unwrap_or_default())
    }

    /// The name of this computer's branch; made on first use and kept.
    async fn machine(&self) -> Result<String, AppError> {
        let stored = self.parts.store.read(MACHINE_KEY).await?;
        let host = self.parts.host.trim().to_lowercase();
        let known = stored.and_then(|text| serde_json::from_str::<Machine>(&text).ok());
        if let Some(known) = known
            && is_machine_name(&known.name)
        {
            // no host name known now, or none stored before: the name stays
            if host.is_empty() || known.host == host {
                return Ok(known.name);
            }
            if known.host.is_empty() {
                let value = serde_json::to_string(&Machine {
                    name: known.name.clone(),
                    host,
                })
                .map_err(AppError::internal)?;
                self.save(MACHINE_KEY, value).await?;
                return Ok(known.name);
            }
            // another host than the stored one: restored or copied, so this computer starts anew
        }
        let id = self.parts.ids.next_uuid().simple().to_string();
        let name = machine_label(&host, &id);
        let value = serde_json::to_string(&Machine {
            name: name.clone(),
            host,
        })
        .map_err(AppError::internal)?;
        self.save(MACHINE_KEY, value).await?;
        Ok(name)
    }

    async fn stored_status(&self) -> Result<StoredStatus, AppError> {
        let text = self.parts.store.read(STATUS_KEY).await?;
        Ok(text
            .and_then(|text| serde_json::from_str::<StoredStatus>(&text).ok())
            .unwrap_or_default())
    }

    async fn save(&self, key: &str, text: String) -> Result<(), AppError> {
        let change = self
            .parts
            .store
            .write(key, &text, self.parts.clock.now())
            .await?;
        self.parts.signal.notify(&change);
        Ok(())
    }

    async fn save_status(&self, status: &StoredStatus) -> Result<(), AppError> {
        self.save(
            STATUS_KEY,
            serde_json::to_string(status).map_err(AppError::internal)?,
        )
        .await
    }

    fn status_of(&self, stored: StoredStatus) -> BackupStatus {
        let runtime = self.runtime.lock();
        BackupStatus {
            stored,
            pending: runtime.waiting.is_some(),
            running: runtime.running,
        }
    }

    /// Settings and status; the person only.
    pub async fn state(&self, actor: &MemoryActor) -> Result<BackupState, AppError> {
        actor.require_person("reading the memory backup")?;
        Ok(BackupState {
            settings: self.settings().await?,
            status: self.status_of(self.stored_status().await?),
            branch: format!("{BACKUP_BRANCH}/{}", self.machine().await?),
        })
    }

    /// Stores new settings; a changed folder is checked first. Turning it on starts a backup.
    pub async fn set_settings(
        &self,
        actor: &MemoryActor,
        settings: BackupSettings,
    ) -> Result<BackupState, AppError> {
        actor.require_person("changing the memory backup")?;
        let settings = settings.checked()?;
        let before = self.settings().await?;
        if let Some(path) = &settings.path {
            if touches(path, &self.parts.data_dir).await? {
                return Err(data_dir_refused());
            }
            if before.path.as_ref() != Some(path) {
                self.parts.folder.check(path).await?;
            }
        }
        let text = serde_json::to_string(&settings).map_err(AppError::internal)?;
        self.save(SETTINGS_KEY, text).await?;
        if settings.enabled && (!before.enabled || before.path != settings.path) {
            self.mark_changed();
        }
        if !settings.enabled {
            self.runtime.lock().waiting = None;
        }
        self.wake.notify_one();
        self.state(actor).await
    }

    /// The first field that sends memory elsewhere and needs a confirmation.
    pub async fn guarded_change(
        &self,
        next: &BackupSettings,
    ) -> Result<Option<&'static str>, AppError> {
        let next = next.clone().checked()?;
        let before = self.settings().await?;
        Ok(if before.path != next.path {
            Some("path")
        } else if !before.push && next.push {
            Some("push")
        } else if before.remote != next.remote {
            Some("remote")
        } else if !before.enabled && next.enabled && next.push {
            Some("enabled")
        } else {
            None
        })
    }

    fn mark_changed(&self) {
        let now = Instant::now();
        let mut runtime = self.runtime.lock();
        let first = runtime.waiting.map_or(now, |(first, _)| first);
        runtime.waiting = Some((first, now));
    }

    fn next_due(&self) -> Option<Instant> {
        let runtime = self.runtime.lock();
        runtime
            .waiting
            .map(|(first, last)| due(&self.timing, first, last, runtime.not_before))
    }

    /// Writes the backup now, the person only; `anyway` skips the remote entry check once.
    pub async fn run_now(
        &self,
        actor: &MemoryActor,
        anyway: bool,
    ) -> Result<BackupState, AppError> {
        actor.require_person("backing up memory")?;
        if self.settings().await?.path.is_none() {
            return Err(no_folder());
        }
        self.execute(true, anyway).await?;
        self.state(actor).await
    }

    /// The backup branches of the folder, newest first; fetches them from the remote first.
    pub async fn branches(&self, actor: &MemoryActor) -> Result<BackupBranches, AppError> {
        actor.require_person("reading the memory backup branches")?;
        let settings = self.settings().await?;
        let path = settings.path.ok_or_else(no_folder)?;
        let _busy = self.busy.try_lock().map_err(|_| running())?;
        let mut items = self.parts.folder.branches(&path, &settings.remote).await?;
        items.sort_by(|a, b| {
            b.committed_at
                .cmp(&a.committed_at)
                .then(a.name.cmp(&b.name))
        });
        Ok(BackupBranches {
            own: self.machine().await?,
            items,
        })
    }

    /// Imports a backup branch through the normal import; default is the newest other computer.
    pub async fn import(
        &self,
        actor: &MemoryActor,
        choice: Option<&str>,
    ) -> Result<ImportReport, AppError> {
        actor.require_person("importing the memory backup")?;
        let settings = self.settings().await?;
        let path = settings.path.ok_or_else(no_folder)?;
        let _busy = self.busy.try_lock().map_err(|_| running())?;
        if choice.is_some_and(|name| !is_machine_name(name)) {
            return Err(invalid("branch", "the branch name does not fit"));
        }
        let picked = if let Some(name) = choice {
            self.parts
                .folder
                .branch(&path, &settings.remote, name)
                .await?
        } else {
            let own = self.machine().await?;
            let mut items = self.parts.folder.branches(&path, &settings.remote).await?;
            items.sort_by_key(|a| std::cmp::Reverse(a.committed_at));
            items.into_iter().find(|branch| branch.name != own)
        };
        let Some(picked) = picked else {
            return Err(invalid(
                "branch",
                "no such backup branch; another computer has to back up and push first",
            ));
        };
        let files = self.parts.folder.read(&path, &picked.reference).await?;
        let mut total = ImportReport::default();
        for file in files {
            if !file.text.trim_start().starts_with(TITLE.trim_end()) {
                total.skipped += 1;
                continue;
            }
            // each file is one unit; one that fails is counted as skipped and the rest go on
            let imported = self
                .parts
                .memory
                .import_with(actor, file.text.into_bytes(), &ImportOptions::default())
                .await;
            let report = match imported {
                Ok(report) => report,
                Err(error) => {
                    tracing::warn!(%error, path = %file.path, "a memory backup file was not imported");
                    total.skipped += 1;
                    continue;
                }
            };
            total.added += report.added;
            total.updated += report.updated;
            total.unchanged += report.unchanged;
            total.skipped += report.skipped;
            total.skipped_secrets += report.skipped_secrets;
        }
        Ok(total)
    }

    /// One backup, recorded in the status whether it worked or not.
    async fn execute(&self, manual: bool, anyway: bool) -> Result<(), AppError> {
        let _busy = self.busy.try_lock().map_err(|_| running())?;
        {
            let mut runtime = self.runtime.lock();
            runtime.running = true;
            runtime.waiting = None;
        }
        self.wake.notify_one();
        let mut status = self.stored_status().await.unwrap_or_default();
        let outcome = self.backup(manual, anyway, &mut status).await;
        status.last_run_at = Some(self.parts.clock.now().as_millis());
        status.last_error = outcome.as_ref().err().map(|error| cut(error.message()));
        status.import_first = outcome
            .as_ref()
            .err()
            .is_some_and(|error| error.code() == IMPORT_FIRST);
        {
            let mut runtime = self.runtime.lock();
            let now = Instant::now();
            runtime.running = false;
            let wait = if outcome.is_ok() {
                self.timing.min_gap
            } else {
                self.timing.retry_after
            };
            runtime.not_before = Some(now + wait);
            // these wait for the next change, a retry would change nothing
            let rejected = outcome
                .as_ref()
                .err()
                .is_some_and(|error| [PUSH_REJECTED, IMPORT_FIRST].contains(&error.code()));
            if outcome.is_err() && !rejected {
                runtime.waiting = Some((now, now));
            }
        }
        if let Err(error) = self.save_status(&status).await {
            tracing::warn!(%error, "cannot store the memory backup status");
        }
        outcome
    }

    async fn backup(
        &self,
        manual: bool,
        anyway: bool,
        status: &mut StoredStatus,
    ) -> Result<(), AppError> {
        let settings = self.settings().await?;
        let path = settings.path.clone().ok_or_else(no_folder)?;
        let views = self
            .parts
            .memory
            .repository
            .export_entries(ScopeFilter::Any)
            .await?;
        let skipped: HashSet<Id<MemorySource>> = self
            .parts
            .sources
            .list()
            .await?
            .into_iter()
            .filter(|view| {
                matches!(
                    view.source.record().kind,
                    MemorySourceKind::Skills | MemorySourceKind::Scripts
                )
            })
            .map(|view| view.source.id())
            .collect();
        let built = tokio::task::spawn_blocking(move || build(&views, &skipped))
            .await
            .map_err(AppError::internal)??;
        status.entries = built.files.len() as u64;
        status.skipped_secrets = built.skipped_secrets;
        let branch = format!("{BACKUP_BRANCH}/{}", self.machine().await?);
        let known = if anyway {
            None
        } else {
            Some(self.parts.store.entry_ids().await?)
        };
        let synced = self
            .parts
            .folder
            .sync(
                &path,
                &branch,
                settings.push.then_some(settings.remote.as_str()),
                known.as_ref(),
                built.files,
            )
            .await?;
        if synced.committed {
            status.last_commit_at = Some(self.parts.clock.now().as_millis());
        }
        if synced.commit.is_some() {
            status.last_commit.clone_from(&synced.commit);
        }
        let behind = synced.commit.is_some() && synced.commit != status.pushed_commit;
        if settings.push && (synced.committed || manual || behind) {
            let pushed = self
                .parts
                .folder
                .push(&path, &settings.remote, &branch, known.as_ref())
                .await
                .map_err(|error| {
                    if error.code() == IMPORT_FIRST {
                        return error;
                    }
                    let code = if error.code() == PUSH_REJECTED {
                        PUSH_REJECTED
                    } else {
                        "memory-backup-push-failed"
                    };
                    AppError::bad_gateway(
                        code,
                        format!(
                            "the commit is made, but the push failed: {}",
                            error.message()
                        ),
                    )
                })?;
            // a push that had to merge the remote branch of this computer made a newer commit
            if status.last_commit.as_ref() != Some(&pushed.commit) {
                status.last_commit = Some(pushed.commit.clone());
                status.last_commit_at = Some(self.parts.clock.now().as_millis());
            }
            status.warning = pushed
                .merged
                .filter(|tip| {
                    status
                        .pushed_commit
                        .as_ref()
                        .is_some_and(|last| last != tip)
                })
                .map(|_| String::from("Another computer writes the branch of this computer."));
            status.pushed_commit = Some(pushed.commit);
            status.last_push_at = Some(self.parts.clock.now().as_millis());
        }
        Ok(())
    }

    async fn enabled(&self) -> bool {
        self.settings()
            .await
            .is_ok_and(|settings| settings.enabled && settings.path.is_some())
    }

    /// Marks a backup as waiting when the feed holds a memory change after `seen`.
    async fn scan_changes(&self, seen: &mut i64) {
        loop {
            let page = match self.parts.feed.changes_since(*seen, 500).await {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "cannot read the changes for the memory backup");
                    return;
                }
            };
            let Some(last) = page.last() else {
                return;
            };
            *seen = last.seq;
            let touched = page.iter().any(|change| change.entity == Entity::Memory);
            if touched && self.enabled().await {
                self.mark_changed();
            }
            if page.len() < 500 {
                return;
            }
        }
    }

    /// Backs up after memory changes, debounced, until `stop` fires.
    pub fn spawn(self: &Arc<Self>, stop: CancellationToken) -> tokio::task::JoinHandle<()> {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let mut head = this.parts.signal.subscribe();
            let mut seen = this.parts.feed.head().await.unwrap_or_else(|error| {
                tracing::warn!(%error, "cannot read the change head for the memory backup");
                0
            });
            // changes made while the daemon was off
            if this.enabled().await {
                this.mark_changed();
            }
            loop {
                let due = this.next_due();
                tokio::select! {
                    biased;
                    () = stop.cancelled() => return,
                    () = this.wake.notified() => {}
                    changed = head.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        this.scan_changes(&mut seen).await;
                    }
                    () = async {
                        match due {
                            Some(at) => tokio::time::sleep_until(at).await,
                            None => std::future::pending().await,
                        }
                    } => {
                        // a running backup is never dropped half way; it gets a bounded time
                        let run = this.tick();
                        tokio::pin!(run);
                        tokio::select! {
                            () = &mut run => {}
                            () = stop.cancelled() => {
                                let _ = tokio::time::timeout(STOP_GRACE, &mut run).await;
                                return;
                            }
                        }
                    }
                }
            }
        })
    }

    async fn tick(&self) {
        if !self.enabled().await {
            self.runtime.lock().waiting = None;
            return;
        }
        if let Err(error) = self.execute(false, false).await
            && error.code() != "memory-backup-running"
        {
            tracing::warn!(%error, "the memory backup failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{MemoryDraft, MemoryEntry, Validity};

    use super::*;

    fn view(n: u128, scope: MemoryScope, key: Option<&str>, title: &str, body: &str) -> MemoryView {
        view_of(n, scope, key, MemoryKind::Rule, title, body)
    }

    fn view_of(
        n: u128,
        scope: MemoryScope,
        key: Option<&str>,
        kind: MemoryKind,
        title: &str,
        body: &str,
    ) -> MemoryView {
        let draft =
            MemoryDraft::new::<&str>(scope, kind, title, body, &[], false, Validity::default())
                .unwrap();
        MemoryView {
            entry: MemoryEntry::by_person(
                Id::from_uuid(Uuid::from_u128(n)),
                draft,
                Timestamp::from_millis(1),
            ),
            project_key: key.map(str::to_owned),
        }
    }

    fn project() -> Id<nullradix_domain::Project> {
        Id::from_uuid(Uuid::from_u128(0x10))
    }

    #[test]
    fn slugs_hold_lowercase_letters_digits_and_single_dashes() {
        assert_eq!(slug("Use  the Rust-way!"), "use-the-rust-way");
        assert_eq!(slug("***"), "entry");
        assert_eq!(slug("  Arger mit ../etc "), "arger-mit-etc");
        assert_eq!(slug(&"a".repeat(100)).len(), 40);
        assert_eq!(slug(&format!("{} b", "a".repeat(39))), "a".repeat(39));
    }

    #[test]
    fn project_folders_are_safe_names_and_never_take_the_general_folder() {
        assert_eq!(project_folder("ARC").as_deref(), Some("ARC"));
        assert_eq!(project_folder("A/B..").as_deref(), Some("A_B__"));
        assert_eq!(project_folder("..").as_deref(), None);
        assert_eq!(project_folder("").as_deref(), None);
        assert_eq!(
            project_folder("general").as_deref(),
            Some("project-general")
        );
    }

    #[test]
    fn the_branch_of_a_computer_is_a_safe_name_from_its_host_and_an_id() {
        let id = "89abcdef0123456789abcdef01234567";
        assert_eq!(machine_label("My PC_\u{c4}rger", id), "my-pc-rger-01234567");
        assert_eq!(machine_label("", id), "pc-01234567");
        assert_eq!(machine_label("--", id), "pc-01234567");
        let long = machine_label(&"x".repeat(200), id);
        assert!(long.len() <= MACHINE_CHARS_MAX, "{long}");
        for label in [
            machine_label("a/b..c", id),
            long,
            machine_label("\u{dc}", id),
        ] {
            assert!(is_machine_name(&label), "{label}");
        }
        for bad in ["", "-a", "A", "a/b", "a.b", "a b", &"x".repeat(41)] {
            assert!(!is_machine_name(bad), "{bad}");
        }
    }

    #[test]
    fn windows_device_names_never_become_a_folder() {
        for key in ["CON", "con", "Aux", "NUL", "prn", "COM1", "lpt9", "Com0"] {
            assert_eq!(project_folder(key), Some(format!("project-{key}")), "{key}");
        }
        // a dot is not kept in a folder name, so a device name with an extension is no device
        assert_eq!(project_folder("CON.txt").as_deref(), Some("CON_txt"));
        for key in ["CONS", "COM10", "COMX", "LPT", "AUXILIARY"] {
            assert_eq!(project_folder(key).as_deref(), Some(key), "{key}");
        }
    }

    #[tokio::test]
    async fn the_data_folder_is_found_behind_dots_and_missing_parents() {
        let base = std::env::temp_dir().join(format!("nullradix-touch-{}", std::process::id()));
        let data = base.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let data_dir = data.to_string_lossy().into_owned();
        let sneaky = format!("{}/../data/sub/new", base.join("other").to_string_lossy());
        std::fs::create_dir_all(base.join("other")).unwrap();
        let hits = touches(&sneaky, &data_dir).await.unwrap();
        let fine = touches(&base.join("elsewhere").to_string_lossy(), &data_dir)
            .await
            .unwrap();
        std::fs::remove_dir_all(&base).unwrap();
        assert!(hits, "{sneaky}");
        assert!(!fine);
    }

    #[test]
    fn files_sit_in_general_or_a_project_folder_and_journal_days_in_journal() {
        let board = Id::from_uuid(Uuid::from_u128(0x20));
        let general = view(1, MemoryScope::Global, None, "Be kind", "x");
        let id = general.entry.record().id;
        assert_eq!(
            file_path(&general),
            Some(format!("General/be-kind-{id}.md"))
        );
        let own = view(2, MemoryScope::Project(project()), Some("ARC"), "Tabs", "x");
        assert!(file_path(&own).unwrap().starts_with("ARC/tabs-"));
        let on_board = view(
            3,
            MemoryScope::Board {
                project: project(),
                board,
            },
            Some("ARC"),
            "Tabs",
            "x",
        );
        assert!(
            file_path(&on_board)
                .unwrap()
                .starts_with(&format!("ARC/boards/{board}/tabs-"))
        );
        let day = view_of(
            4,
            MemoryScope::Project(project()),
            Some("ARC"),
            MemoryKind::Journal,
            "2026-12-13",
            "- 10:00 run: x",
        );
        assert!(
            file_path(&day)
                .unwrap()
                .starts_with("ARC/journal/2026-12-13-")
        );
        assert_eq!(
            file_path(&view(5, MemoryScope::Project(project()), None, "T", "x")),
            None
        );
    }

    #[test]
    fn the_build_keeps_active_entries_and_leaves_secrets_and_other_states_out() {
        let mut archived = view(2, MemoryScope::Global, None, "Old", "x");
        archived.entry = archived
            .entry
            .archived(Timestamp::from_millis(2))
            .expect("an active entry archives");
        let secret = view(
            3,
            MemoryScope::Global,
            None,
            "Token",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEAx7\n-----END RSA PRIVATE KEY-----",
        );
        let kept = view(1, MemoryScope::Global, None, "Keep", "fine");
        let built = build(&[kept, archived, secret], &HashSet::new()).unwrap();
        assert_eq!(built.files.len(), 1);
        assert_eq!(built.skipped_secrets, 1);
        assert!(built.files[0].text.starts_with(TITLE));
        assert!(built.files[0].text.contains("\"title\":\"Keep\""));
    }

    #[test]
    fn a_file_holds_one_block_the_import_reads_back() {
        let built = build(
            &[view(
                1,
                MemoryScope::Global,
                None,
                "Keep",
                "line one\nline two",
            )],
            &HashSet::new(),
        )
        .unwrap();
        let text = &built.files[0].text;
        assert_eq!(text.matches("<!-- memory ").count(), 1);
        assert_eq!(text.matches("<!-- /memory").count(), 1);
        assert!(text.contains("line one\nline two"));
    }

    #[test]
    fn settings_are_trimmed_and_refuse_what_cannot_work() {
        let folder = std::env::temp_dir().to_string_lossy().into_owned();
        let ok = BackupSettings {
            path: Some(format!("  {folder}  ")),
            enabled: true,
            remote: String::from(" backup "),
            ..BackupSettings::default()
        }
        .checked()
        .unwrap();
        assert_eq!(ok.path.as_deref(), Some(folder.as_str()));
        assert_eq!(ok.remote, "backup");
        let bad = |settings: BackupSettings| settings.checked().unwrap_err();
        let base = BackupSettings::default();
        let relative = bad(BackupSettings {
            path: Some(String::from("rel/dir")),
            ..base.clone()
        });
        assert_eq!(relative.fields()[0].field, "path");
        let control = bad(BackupSettings {
            path: Some(format!("{folder}\u{7}x")),
            ..base.clone()
        });
        assert_eq!(control.fields()[0].field, "path");
        let long = bad(BackupSettings {
            path: Some("/".repeat(1025)),
            ..base.clone()
        });
        assert_eq!(long.fields()[0].field, "path");
        for remote in ["", "-x", ".x", "a b", "a/b", &"r".repeat(65)] {
            let error = bad(BackupSettings {
                remote: remote.to_owned(),
                ..base.clone()
            });
            assert_eq!(error.fields()[0].field, "remote", "{remote:?}");
        }
        let nowhere = bad(BackupSettings {
            enabled: true,
            ..base
        });
        assert_eq!(nowhere.fields()[0].field, "path");
        assert_eq!(BackupSettings::default().remote, "origin");
        assert!(!BackupSettings::default().push);
    }

    #[test]
    fn a_folder_in_or_around_the_data_folder_is_refused_by_spelling() {
        assert!(inside("C:\\Data\\nr", "c:/data/NR/"));
        assert!(inside("/data/nr/backup", "/data/nr"));
        assert!(!inside("/data/nr2", "/data/nr"));
        assert!(!inside("/data", "/data/nr"));
        assert!(!inside("/x", ""));
    }

    #[tokio::test(start_paused = true)]
    async fn a_backup_waits_for_quiet_but_not_longer_than_five_minutes() {
        let timing = Timing::default();
        let first = Instant::now();
        assert_eq!(due(&timing, first, first, None), first + DEBOUNCE);
        let later = first + Duration::from_secs(20);
        assert_eq!(due(&timing, first, later, None), later + DEBOUNCE);
        // changes every 20 seconds do not postpone it for good
        let busy = first + Duration::from_secs(290);
        assert_eq!(due(&timing, first, busy, None), first + DEBOUNCE_MAX);
        // never sooner than a minute after the last backup
        let floor = first + Duration::from_secs(60);
        assert_eq!(due(&timing, first, first, Some(floor)), floor);
        assert_eq!(due(&timing, first, first, Some(first)), first + DEBOUNCE);
    }
}
