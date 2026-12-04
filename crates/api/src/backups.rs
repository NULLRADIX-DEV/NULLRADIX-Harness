//! Database backups: the list, a backup now, downloads, settings and the restore.

use axum::Json;
use axum::body::Body;
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use nullradix_app::AppError;
use nullradix_app::auth::{Principal, TokenKind, decision_needs_person};
use nullradix_app::backups::{
    BackupEntry, BackupOverview, BackupService, LastRestore, RestoreAsker, RestoreOutcome,
    settings_from,
};
use nullradix_app::secrets::service::VaultStatus;
use nullradix_domain::backup::BackupReason;
use nullradix_domain::{Timestamp, Version};
use serde::{Deserialize, Serialize};
use tokio_util::io::ReaderStream;
use utoipa::ToSchema;

use crate::auth::{AgentContext, command_writer, refuse_agent};
use crate::{API_PREFIX, ApiError, ApiJson, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BackupReasonDto {
    Scheduled,
    Manual,
    PreMigration,
    PreRestore,
}

impl From<BackupReason> for BackupReasonDto {
    fn from(reason: BackupReason) -> Self {
        match reason {
            BackupReason::Scheduled => Self::Scheduled,
            BackupReason::Manual => Self::Manual,
            BackupReason::PreMigration => Self::PreMigration,
            BackupReason::PreRestore => Self::PreRestore,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackupDto {
    /// File name, also the key for download and restore.
    pub name: String,
    pub reason: BackupReasonDto,
    pub created_at: i64,
    /// Bytes.
    pub size: u64,
}

impl From<BackupEntry> for BackupDto {
    fn from(entry: BackupEntry) -> Self {
        Self {
            name: entry.name.to_string(),
            reason: entry.name.reason().into(),
            created_at: entry.name.at().as_millis(),
            size: entry.size,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackupSettingsDto {
    /// Scheduled backups on or off; the backup before migrations always happens.
    pub enabled: bool,
    pub interval_hours: u32,
    /// Manual and scheduled backups kept; older ones of these are removed.
    pub keep: u32,
    /// Backups before a migration or a restore kept; other backups never remove them.
    pub keep_safety: u32,
    /// Absolute folder, `null` for the default below the data folder.
    pub folder: Option<String>,
    /// `null` while nothing is stored and the defaults apply.
    pub version: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RestoreOutcomeDto {
    Restored,
    Refused,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LastRestoreDto {
    pub at: i64,
    pub source: String,
    pub outcome: RestoreOutcomeDto,
    pub detail: String,
    /// The backup of the database the restore replaced.
    pub safety: Option<String>,
    /// Whether this machine holds the data key; `null` unless restored or the store is silent.
    pub vault_key_present: Option<bool>,
}

impl LastRestoreDto {
    fn new(restore: LastRestore, vault_key_present: Option<bool>) -> Self {
        let restored = restore.outcome == RestoreOutcome::Restored;
        Self {
            at: restore.at.as_millis(),
            source: restore.source,
            outcome: match restore.outcome {
                RestoreOutcome::Restored => RestoreOutcomeDto::Restored,
                RestoreOutcome::Refused => RestoreOutcomeDto::Refused,
                RestoreOutcome::Failed => RestoreOutcomeDto::Failed,
            },
            detail: restore.detail,
            safety: restore.safety,
            vault_key_present: vault_key_present.filter(|_| restored),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackupsDto {
    pub settings: BackupSettingsDto,
    /// The folder backups go to now.
    pub folder: String,
    /// Why the folder is not used, such as a share host no longer allowed; the list is empty then.
    pub folder_problem: Option<String>,
    /// Newest first.
    pub items: Vec<BackupDto>,
    /// When the next scheduled backup is due, `null` when the schedule is off.
    pub next_due: Option<i64>,
    pub last_restore: Option<LastRestoreDto>,
    /// The last scheduled backup that failed, until one works again.
    pub last_failure: Option<BackupFailureDto>,
    /// A restore waits for the daemon to stop and swap the database.
    pub restoring: bool,
}

impl BackupsDto {
    fn new(overview: BackupOverview, vault_key_present: Option<bool>) -> Self {
        Self {
            settings: BackupSettingsDto {
                enabled: overview.settings.enabled(),
                interval_hours: overview.settings.interval_hours(),
                keep: overview.settings.keep(),
                keep_safety: overview.settings.keep_safety(),
                folder: overview.settings.folder().map(str::to_owned),
                version: overview.version.map(Version::value),
            },
            folder: overview.folder.to_string_lossy().into_owned(),
            folder_problem: overview.folder_problem,
            items: overview.backups.into_iter().map(BackupDto::from).collect(),
            next_due: overview.next_due.map(Timestamp::as_millis),
            last_restore: overview
                .last_restore
                .map(|restore| LastRestoreDto::new(restore, vault_key_present)),
            last_failure: overview.last_failure.map(|failure| BackupFailureDto {
                at: failure.at.as_millis(),
                detail: failure.detail,
            }),
            restoring: overview.restoring,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackupFailureDto {
    pub at: i64,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetBackupSettings {
    pub enabled: bool,
    pub interval_hours: u32,
    pub keep: u32,
    pub keep_safety: u32,
    /// Absolute folder; `null` or blank for the default.
    #[serde(default)]
    pub folder: Option<String>,
    /// The version read; leave it out while no settings are stored.
    #[serde(default)]
    pub version: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestoreBackup {
    /// A backup name; a token outside runs may give an absolute path to a local file.
    pub file: String,
    /// The backup name again, or the file name of the path, typed by the person.
    pub confirm: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RestoreStarted {
    pub source: String,
    /// Newest migration of the backup; an older schema is migrated after the swap.
    pub schema: i64,
}

/// The overview as the API shows it; the data key is looked up only when a restore happened.
async fn present(state: &ApiState, overview: BackupOverview) -> BackupsDto {
    let vault_key_present = if overview.last_restore.is_some() {
        state
            .accounts
            .secrets_status()
            .await
            .ok()
            .and_then(VaultStatus::key_present)
    } else {
        None
    };
    BackupsDto::new(overview, vault_key_present)
}

fn needs_person(action: &'static str) -> impl FnOnce() -> AppError {
    move || decision_needs_person(action)
}

#[utoipa::path(
    get,
    path = "/backups",
    tag = "backups",
    description = "The backup list and settings. A backup holds the encrypted secrets but never the data key; it stays in this machine's key store.",
    responses((status = 200, body = BackupsDto), (status = 401, body = Problem))
)]
pub(crate) async fn list_backups(
    State(state): State<ApiState>,
) -> Result<Json<BackupsDto>, ApiError> {
    Ok(Json(present(&state, state.backups.overview().await?).await))
}

#[utoipa::path(
    post,
    path = "/backups",
    tag = "backups",
    description = "Takes a backup now. It holds stored tokens only as ciphertext and never the data key, which stays in this machine's key store; a backup made before tokens moved into the database holds none, so they must be entered again after a restore.",
    responses(
        (status = 201, body = BackupDto,
            headers(("Location" = String, description = "URL of the backup file"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 422, description = "`network-path-refused` for a folder on an unlisted host", body = Problem),
        (status = 503, description = "`backup-check-failed`: the copy failed its integrity check", body = Problem),
    )
)]
pub(crate) async fn create_backup(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
) -> Result<(StatusCode, HeaderMap, Json<BackupDto>), ApiError> {
    refuse_agent(context, needs_person("making a backup"))?;
    let backup = BackupDto::from(state.backups.create(BackupReason::Manual).await?);
    let mut headers = HeaderMap::new();
    let location = format!("{API_PREFIX}/backups/{}/file", backup.name);
    if let Ok(value) = HeaderValue::from_str(&location) {
        headers.insert(header::LOCATION, value);
    }
    Ok((StatusCode::CREATED, headers, Json(backup)))
}

#[utoipa::path(
    get,
    path = "/backups/{name}/file",
    tag = "backups",
    params(("name" = String, Path, description = "Backup name")),
    responses(
        (status = 200, description = "The database file", content_type = "application/vnd.sqlite3"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`backup-not-found`", body = Problem),
    )
)]
pub(crate) async fn backup_file(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    refuse_agent(context, needs_person("downloading a backup"))?;
    let path = state.backups.file(&name).await?;
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(AppError::internal)?;
    let disposition = format!("attachment; filename=\"{name}\"");
    Ok((
        [
            (
                header::CONTENT_TYPE,
                String::from("application/vnd.sqlite3"),
            ),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, String::from("no-store")),
        ],
        Body::from_stream(ReaderStream::new(file)),
    )
        .into_response())
}

#[utoipa::path(
    delete,
    path = "/backups/{name}",
    tag = "backups",
    params(("name" = String, Path, description = "Backup name")),
    responses(
        (status = 204, description = "The backup file is gone"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for agents, `command-change-needs-person` for tokens, `step-up-required` without a confirmation", body = Problem),
        (status = 404, description = "`backup-not-found`", body = Problem),
        (status = 422, description = "`network-path-refused` for a folder on a host no longer allowed", body = Problem),
    )
)]
pub(crate) async fn delete_backup(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    refuse_agent(context, needs_person("deleting a backup"))?;
    if let Some(refusal) = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?
    {
        return Err(refusal.error(&["name"]).into());
    }
    state.backups.delete(&name).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    put,
    path = "/settings/backups",
    tag = "backups",
    request_body = SetBackupSettings,
    responses(
        (status = 200, body = BackupsDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for agents; a new folder, fewer backups or safety backups to keep or switching the schedule off need the person in the app: `command-change-needs-person` for tokens, `step-up-required` without a confirmation, naming the field", body = Problem),
        (status = 409, description = "`version-conflict`", body = Problem),
        (status = 422, description = "`backup-settings-invalid` or `network-path-refused`, naming the field", body = Problem),
    )
)]
pub(crate) async fn set_backup_settings(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiJson(input): ApiJson<SetBackupSettings>,
) -> Result<Json<BackupsDto>, ApiError> {
    refuse_agent(context, needs_person("changing the backup settings"))?;
    let settings = settings_from(
        input.enabled,
        input.interval_hours,
        input.keep,
        input.keep_safety,
        input.folder.as_deref(),
    )?;
    let expected = input.version.map(AppError::client_version).transpose()?;
    if let Some(change) = state.backups.guarded_change(&settings).await?
        && let Some(refusal) = state
            .auth
            .command_refusal(command_writer(&principal, context))
            .await?
    {
        return Err(refusal.error(&[change.field()]).into());
    }
    let overview = state.backups.set_settings(settings, expected).await?;
    Ok(Json(present(&state, overview).await))
}

#[utoipa::path(
    post,
    path = "/backups/restore",
    tag = "backups",
    description = "Restores a backup. The data key is not part of a backup: on another machine or profile stored tokens cannot be read until the secrets are reset and the tokens entered again (see `vaultKeyPresent` of the last restore), and a backup made before tokens moved into the database holds none.",
    request_body = RestoreBackup,
    responses(
        (status = 202, description = "Checked and staged; the daemon stops, swaps the database and starts again, with the dispatcher off", body = RestoreStarted),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for agents, `step-up-required` for a session without a confirmation", body = Problem),
        (status = 404, description = "`backup-not-found`", body = Problem),
        (status = 409, description = "`backup-restore-runs-active` while runs write, `backup-restore-pending` while one waits", body = Problem),
        (status = 422, description = "`backup-confirm-mismatch`, `backup-name-invalid`, `backup-damaged`, `backup-foreign`, `backup-unfinished`, `backup-newer` or `network-path-refused`, naming the field", body = Problem),
    )
)]
pub(crate) async fn restore_backup(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiJson(input): ApiJson<RestoreBackup>,
) -> Result<(StatusCode, Json<RestoreStarted>), ApiError> {
    refuse_agent(context, needs_person("a restore"))?;
    let asker = match principal {
        Principal::Session { .. } => {
            if let Some(refusal) = state
                .auth
                .command_refusal(command_writer(&principal, context))
                .await?
            {
                return Err(refusal.error(&["confirm"]).into());
            }
            RestoreAsker::Person
        }
        Principal::Token {
            kind: TokenKind::Cli,
            ..
        } => RestoreAsker::Terminal,
    };
    let source = BackupService::source(&input.file, asker)?;
    let request = state
        .backups
        .request_restore(source, &input.confirm)
        .await?;
    tracing::warn!(source = %request.source, "restore requested, the daemon restarts");
    state.shutdown.cancel();
    Ok((
        StatusCode::ACCEPTED,
        Json(RestoreStarted {
            source: request.source,
            schema: request.schema,
        }),
    ))
}

#[cfg(test)]
mod tests;
