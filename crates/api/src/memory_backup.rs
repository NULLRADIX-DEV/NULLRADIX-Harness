//! The git backup of memory: settings, status, a backup now and an import from the folder.

use axum::Json;
use axum::extract::{Extension, Query, State};
use axum::http::HeaderMap;
use nullradix_app::memory::{BackupSettings, BackupState};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use nullradix_app::auth::Principal;

use crate::auth::{AgentContext, command_writer};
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
    /// The remote branch of this computer has entries the memory lacks; import it first.
    pub import_first: bool,
    /// Something to know that is no failure.
    pub warning: Option<String>,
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
    /// The branch only this computer writes: `nullradix-memory/` and the name of this computer.
    pub branch: String,
}

/// The backup branch of one computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryBackupBranchDto {
    /// The computer: the name of its branch after `nullradix-memory/`.
    pub name: String,
    /// This is the branch of this computer.
    pub own: bool,
    /// Unix milliseconds of its newest commit.
    pub last_commit_at: i64,
    /// Entry files in it.
    pub entries: u64,
}

/// The backup branches of the folder, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryBackupBranchesDto {
    /// The name of this computer.
    pub own: String,
    pub items: Vec<MemoryBackupBranchDto>,
}

/// Which branch to import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemoryBackupImportDto {
    /// The name of a computer; without it the newest branch of another computer.
    pub branch: Option<String>,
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
                import_first: stored.import_first,
                warning: stored.warning,
                entries: stored.entries,
                skipped_secrets: stored.skipped_secrets,
            },
            branch: state.branch,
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
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent; a new folder, push turned on or a new remote need the person in the app: `command-change-needs-person` for tokens, `step-up-required` without a confirmation, naming the field", body = Problem),
        (status = 422, description = "`memory-backup-invalid`: a field does not fit, or the folder is the data folder, a file, not empty without being a git work tree, or inside another repository", body = Problem),
    )
)]
pub(crate) async fn put_memory_backup(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<MemoryBackupSettingsDto>,
) -> Result<Json<MemoryBackupDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let settings: BackupSettings = input.into();
    // where memory goes is a command field: a token or an agent could send it off the machine
    if let Some(field) = state.memory_backup.guarded_change(&settings).await?
        && let Some(refusal) = state
            .auth
            .command_refusal(command_writer(&principal, context))
            .await?
    {
        return Err(refusal.error(&[field]).into());
    }
    let backup = state.memory_backup.set_settings(&person, settings).await?;
    Ok(Json(backup.into()))
}

/// What a run may be told.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(crate) struct MemoryBackupRunQuery {
    /// Skip the check for remote entries the memory lacks, this once; the person in the app only.
    anyway: bool,
}

#[utoipa::path(
    post,
    path = "/memory/backup/run",
    tag = "memory",
    params(MemoryBackupRunQuery),
    responses(
        (status = 200, description = "The backup ran now; its outcome is in the status", body = MemoryBackupDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent; `anyway` needs the person in the app: `command-change-needs-person` for tokens, `step-up-required` without a confirmation", body = Problem),
        (status = 409, description = "`memory-backup-running`: a backup or import is running right now; `memory-backup-import-first`: the remote branch of this computer has entries the memory does not know, import it or run with `anyway`", body = Problem),
        (status = 422, description = "`memory-backup-invalid`: no folder is named", body = Problem),
        (status = 502, description = "`memory-backup-push-failed`: the commit is made but the push failed; `memory-backup-push-rejected`: the remote branch holds commits of another PC", body = Problem),
    )
)]
pub(crate) async fn run_memory_backup(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    Query(query): Query<MemoryBackupRunQuery>,
) -> Result<Json<MemoryBackupDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    // writing over remote entries the memory lacks needs the person in the app, like a new remote
    if query.anyway
        && let Some(refusal) = state
            .auth
            .command_refusal(command_writer(&principal, context))
            .await?
    {
        return Err(refusal.error(&["anyway"]).into());
    }
    let state = state.memory_backup.run_now(&person, query.anyway).await?;
    Ok(Json(state.into()))
}

#[utoipa::path(
    get,
    path = "/memory/backup/branches",
    tag = "memory",
    description = "Fetches the backup branches of the remote, which may take a while, and lists them with the local ones, newest first.",
    responses(
        (status = 200, body = MemoryBackupBranchesDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 409, description = "`memory-backup-running`: a backup or import is running right now", body = Problem),
        (status = 422, description = "`memory-backup-invalid`: no folder is named", body = Problem),
    )
)]
pub(crate) async fn list_memory_backup_branches(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
) -> Result<Json<MemoryBackupBranchesDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let branches = state.memory_backup.branches(&person).await?;
    let items = branches
        .items
        .into_iter()
        .map(|branch| MemoryBackupBranchDto {
            own: branch.name == branches.own,
            name: branch.name,
            last_commit_at: branch.committed_at,
            entries: branch.entries,
        })
        .collect();
    Ok(Json(MemoryBackupBranchesDto {
        own: branches.own,
        items,
    }))
}

#[utoipa::path(
    post,
    path = "/memory/backup/import",
    tag = "memory",
    request_body = MemoryBackupImportDto,
    responses(
        (status = 200, description = "The files of the chosen branch nullradix-memory/<computer> are imported like any Markdown export: entries are updated by id and the others added as active. Without a branch it is the newest of another computer, never this one's. Each file is one unit: one that fails counts as skipped and the rest go on", body = MemoryImportDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 409, description = "`memory-backup-running`: a backup or import is running right now", body = Problem),
        (status = 422, description = "`memory-backup-invalid`: no folder is named, or no such branch", body = Problem),
    )
)]
pub(crate) async fn import_memory_backup(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<MemoryBackupImportDto>,
) -> Result<Json<MemoryImportDto>, ApiError> {
    let person = actor(&state, context, &headers).await?;
    let report = state
        .memory_backup
        .import(&person, input.branch.as_deref())
        .await?;
    Ok(Json(report.into()))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};

    use crate::tests::{TestApi, as_person, bearer, open_session, send, test_api};

    async fn put(api: &TestApi, cookie: Option<&str>, body: &Value) -> (u16, Value) {
        let request =
            Request::put("/api/v1/memory/backup").header("content-type", "application/json");
        let request = match cookie {
            Some(cookie) => as_person(request, cookie),
            None => bearer(request, &api.token),
        };
        let (status, _, json) = send(
            &api.router,
            request.body(Body::from(body.to_string())).unwrap(),
        )
        .await;
        (status.as_u16(), json)
    }

    fn settings(path: &str, push: bool, remote: &str) -> Value {
        json!({ "path": path, "enabled": false, "push": push, "remote": remote })
    }

    async fn confirmed(api: &TestApi) -> String {
        let cookie = open_session(api).await;
        let code = api.auth.create_step_up_code().unwrap();
        let request = as_person(Request::post("/api/v1/auth/step-up"), &cookie)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "code": code.expose() }).to_string()))
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 200);
        cookie
    }

    #[tokio::test]
    async fn where_memory_goes_needs_a_confirmed_person_but_the_rest_does_not() {
        let api = test_api().await;
        let folder = nullradix_testkit::tempdir();
        let path = folder.path().join("backup").to_string_lossy().into_owned();
        let named = settings(&path, false, "origin");
        let (status, json) = put(&api, None, &named).await;
        assert_eq!(
            (status, json["code"].as_str()),
            (403, Some("command-change-needs-person"))
        );
        assert_eq!(json["errors"][0]["field"], "path");
        let plain = open_session(&api).await;
        let (status, json) = put(&api, Some(&plain), &named).await;
        assert_eq!(
            (status, json["code"].as_str()),
            (403, Some("step-up-required"))
        );
        let cookie = confirmed(&api).await;
        assert_eq!(put(&api, Some(&cookie), &named).await.0, 200);
        // the same folder switched on and off needs nothing more
        let mut on = named.clone();
        on["enabled"] = json!(true);
        assert_eq!(put(&api, None, &on).await.0, 200);
        // push turned on or another remote does
        for (body, field) in [
            (settings(&path, true, "origin"), "push"),
            (settings(&path, false, "backup"), "remote"),
        ] {
            let (status, json) = put(&api, None, &body).await;
            assert_eq!(
                (status, json["code"].as_str()),
                (403, Some("command-change-needs-person"))
            );
            assert_eq!(json["errors"][0]["field"], field);
            let (status, json) = put(&api, Some(&plain), &body).await;
            assert_eq!(
                (status, json["code"].as_str()),
                (403, Some("step-up-required"))
            );
            assert_eq!(put(&api, Some(&cookie), &body).await.0, 200);
            assert_eq!(put(&api, Some(&cookie), &named).await.0, 200);
        }
        // switching the backup on while it pushes sends memory out as well
        let mut pushing = settings(&path, true, "origin");
        assert_eq!(put(&api, Some(&cookie), &pushing).await.0, 200);
        assert_eq!(put(&api, Some(&cookie), &named).await.0, 200);
        pushing["enabled"] = json!(true);
        let (status, json) = put(&api, None, &pushing).await;
        assert_eq!(
            (status, json["code"].as_str()),
            (403, Some("command-change-needs-person"))
        );
        assert_eq!(json["errors"][0]["field"], "push");
        assert_eq!(put(&api, Some(&cookie), &pushing).await.0, 200);
        assert_eq!(put(&api, Some(&cookie), &named).await.0, 200);
    }

    #[tokio::test]
    async fn the_branch_of_this_computer_is_named_in_the_state() {
        let api = test_api().await;
        let folder = nullradix_testkit::tempdir();
        let path = folder.path().join("backup").to_string_lossy().into_owned();
        let cookie = confirmed(&api).await;
        let (status, saved) = put(&api, Some(&cookie), &settings(&path, false, "origin")).await;
        assert_eq!(status, 200);
        let branch = saved["branch"].as_str().unwrap();
        assert!(branch.starts_with("nullradix-memory/test-pc-"), "{branch}");
    }
    #[tokio::test]
    async fn backing_up_anyway_needs_a_confirmed_person_but_a_plain_run_does_not() {
        let api = test_api().await;
        let folder = nullradix_testkit::tempdir();
        let path = folder.path().join("backup").to_string_lossy().into_owned();
        let cookie = confirmed(&api).await;
        assert_eq!(
            put(&api, Some(&cookie), &settings(&path, false, "origin"))
                .await
                .0,
            200
        );
        let run = |cookie: Option<&str>, query: &str| {
            let request = Request::post(format!("/api/v1/memory/backup/run{query}"));
            let request = match cookie {
                Some(cookie) => as_person(request, cookie),
                None => bearer(request, &api.token),
            };
            send(&api.router, request.body(Body::empty()).unwrap())
        };
        let (status, _, json) = run(None, "?anyway=true").await;
        assert_eq!(
            (status.as_u16(), json["code"].as_str()),
            (403, Some("command-change-needs-person"))
        );
        assert_eq!(json["errors"][0]["field"], "anyway");
        let plain = open_session(&api).await;
        let (status, _, json) = run(Some(&plain), "?anyway=true").await;
        assert_eq!(
            (status.as_u16(), json["code"].as_str()),
            (403, Some("step-up-required"))
        );
        assert_eq!(run(Some(&plain), "").await.0.as_u16(), 200);
        assert_eq!(run(Some(&cookie), "?anyway=true").await.0.as_u16(), 200);
    }
}
