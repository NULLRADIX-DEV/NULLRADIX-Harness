//! The git backup of memory: settings, status, a backup now and an import from the folder.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::HeaderMap;
use nullradix_app::memory::{BackupSettings, BackupState};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::AgentContext;
use crate::memory::actor;
use crate::memory_sources::MemoryImportDto;
use crate::{ApiError, ApiJson, ApiState, Problem};

/// What the person set for the backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemoryBackupSettingsDto {
    /// Absolute path of a git work tree or of an empty or new folder; none until set.
    pub path: Option<String>,
    /// Write the backup after memory changes.
    pub enabled: bool,
    /// Push to `remote` after a commit; off until turned on.
    pub push: bool,
    /// Name of the git remote a push goes to; `origin` by default.
    pub remote: String,
}

impl From<BackupSettings> for MemoryBackupSettingsDto {
    fn from(settings: BackupSettings) -> Self {
        Self {
            path: settings.path,
            enabled: settings.enabled,
            push: settings.push,
            remote: settings.remote,
        }
    }
}

impl From<MemoryBackupSettingsDto> for BackupSettings {
    fn from(settings: MemoryBackupSettingsDto) -> Self {
        Self {
            path: settings.path,
            enabled: settings.enabled,
            push: settings.push,
            remote: settings.remote,
        }
    }
}

/// How the backups went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryBackupStatusDto {
    /// A change waits for its backup (started 30 seconds after the last change).
    pub pending: bool,
    pub running: bool,
    /// Unix milliseconds of the last backup run.
    pub last_run_at: Option<i64>,
    /// The last commit the backup made, or the last commit touching its folder.
    pub last_commit: Option<String>,
    pub last_commit_at: Option<i64>,
    pub last_push_at: Option<i64>,
    /// Why the last run failed; none when it worked.
    pub last_error: Option<String>,
    /// Entry files the last run held.
    pub entries: u64,
    /// Entries the last run left out because they seem to hold a secret.
    pub skipped_secrets: u64,
}

/// Settings and status of the backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryBackupDto {
    pub settings: MemoryBackupSettingsDto,
    pub status: MemoryBackupStatusDto,
}

impl From<BackupState> for MemoryBackupDto {
    fn from(state: BackupState) -> Self {
        let status = state.status;
        let stored = status.stored;
        Self {
            settings: state.settings.into(),
            status: MemoryBackupStatusDto {
                pending: status.pending,
                running: status.running,
                last_run_at: stored.last_run_at,
                last_commit: stored.last_commit,
                last_commit_at: stored.last_commit_at,
                last_push_at: stored.last_push_at,
                last_error: stored.last_error,
                entries: stored.entries,
                skipped_secrets: stored.skipped_secrets,
            },
        }
    }
}

#[utoipa::path(
    get,
    path = "/memory/backup",
    tag = "memory",
    responses(
        (status = 200, body = MemoryBackupDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
    )
)]
pub(crate) async fn get_memory_backup(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryBackupDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    Ok(Json(state.memory_backup.state(&person).await?.into()))
}

#[utoipa::path(
    put,
    path = "/memory/backup",
    tag = "memory",
    request_body = MemoryBackupSettingsDto,
    responses(
        (status = 200, description = "The settings are stored; turning the backup on starts one", body = MemoryBackupDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 422, description = "`memory-backup-invalid`: a field does not fit, or the folder is the data folder, a file, not empty without being a git work tree, or inside another repository", body = Problem),
    )
)]
pub(crate) async fn put_memory_backup(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<MemoryBackupSettingsDto>,
) -> Result<Json<MemoryBackupDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let backup = state
        .memory_backup
        .set_settings(&person, input.into())
        .await?;
    Ok(Json(backup.into()))
}

#[utoipa::path(
    post,
    path = "/memory/backup/run",
    tag = "memory",
    responses(
        (status = 200, description = "The backup ran now; its outcome is in the status", body = MemoryBackupDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 409, description = "`memory-backup-running`: a backup or import is running right now", body = Problem),
        (status = 422, description = "`memory-backup-invalid`: no folder is named", body = Problem),
        (status = 502, description = "`memory-backup-push-failed`: the commit is made but the push failed", body = Problem),
    )
)]
pub(crate) async fn run_memory_backup(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryBackupDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    Ok(Json(state.memory_backup.run_now(&person).await?.into()))
}

#[utoipa::path(
    post,
    path = "/memory/backup/import",
    tag = "memory",
    responses(
        (status = 200, description = "The files below the backup folder are imported like any Markdown export: entries are updated by id and the others added", body = MemoryImportDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 409, description = "`memory-backup-running`: a backup or import is running right now", body = Problem),
        (status = 422, description = "`memory-backup-invalid`: no folder is named", body = Problem),
    )
)]
pub(crate) async fn import_memory_backup(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryImportDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    Ok(Json(state.memory_backup.import(&person).await?.into()))
}
