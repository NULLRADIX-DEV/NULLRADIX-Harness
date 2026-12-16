//! The folder of the memory backup and its git, on this machine; the backup is a branch of its own.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use std::time::Duration;
use tokio::io::AsyncWriteExt;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::memory::{
    BACKUP_BRANCH, BackupBranch, BackupFile, BackupFolder, COMMIT_EMAIL, COMMIT_MESSAGE,
    COMMIT_NAME, FILE_MAX, FILES_MAX, IMPORT_FIRST, PUSH_REJECTED, Pushed, Synced,
};
use nullradix_app::worktrees::git_failed;

use crate::git::path_key;

/// How long a local git call may take; a push gets longer.
const LOCAL_LIMIT: Duration = Duration::from_secs(120);
const PUSH_LIMIT: Duration = Duration::from_secs(180);
/// Most bytes of files one import reads from the branch.
const READ_MAX: u64 = 64 * 1024 * 1024;
/// Most branches one listing keeps, the newest first.
const BRANCHES_MAX: usize = 100;
/// A folder inside the git directory that holds the temporary tree and index of one backup.
const WORK_DIR: &str = "nullradix-memory-work";

/// Runs the backup folder with the git of this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalMemoryBackup;

fn is_markdown(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

fn branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

/// The references of the backup branches: local ones and those of the remote.
fn local_prefix() -> String {
    format!("refs/heads/{BACKUP_BRANCH}/")
}

fn tracking_prefix(remote: &str) -> String {
    format!("refs/remotes/{remote}/{BACKUP_BRANCH}/")
}

fn refused(message: impl Into<String>) -> AppError {
    let message = message.into();
    AppError::invalid("memory-backup-invalid", message.clone()).with_fields(vec![
        nullradix_app::FieldProblem {
            field: String::from("path"),
            message,
        },
    ])
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(AppError::internal)
}

/// Variables that would send git somewhere else or change its answers.
fn foreign_variable(name: &str) -> bool {
    matches!(
        name,
        "GIT_DIR"
            | "GIT_WORK_TREE"
            | "GIT_INDEX_FILE"
            | "GIT_COMMON_DIR"
            | "GIT_CONFIG_PARAMETERS"
            | "GIT_CONFIG_COUNT"
            | "GIT_OBJECT_DIRECTORY"
            | "GIT_ALTERNATE_OBJECT_DIRECTORIES"
            | "GIT_NAMESPACE"
            | "GIT_CEILING_DIRECTORIES"
    ) || name.starts_with("GIT_CONFIG_KEY_")
        || name.starts_with("GIT_CONFIG_VALUE_")
}

/// Git with argv and no shell, without hooks, prompts and the variables of the daemon.
fn git_command(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> tokio::process::Command {
    let mut command = tokio::process::Command::new("git");
    // a hooks folder that never exists: no hook of the person runs
    let no_hooks = format!(
        "core.hooksPath={}",
        cwd.join("nullradix-no-hooks-here").to_string_lossy()
    );
    command
        .args(["-c", "core.longpaths=true", "-c", no_hooks.as_str()])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(["-c", "core.fsmonitor=false", "-c", "gc.auto=0"])
        .args(["-c", "maintenance.auto=false"])
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(foreign_variable) {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .envs(env.iter().copied());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Runs git; a call that hangs is killed and a prompt for a password fails.
async fn git_output(
    cwd: &Path,
    args: &[&str],
    limit: Duration,
    env: &[(&str, &str)],
) -> Result<Output, AppError> {
    let mut command = git_command(cwd, args, env);
    match tokio::time::timeout(limit, command.output()).await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(error)) => Err(git_failed(args, &error.to_string())),
        Err(_) => Err(git_failed(args, "git did not answer in time")),
    }
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

fn failure(args: &[&str], output: &Output) -> AppError {
    let stderr = text_of(&output.stderr);
    let detail = if stderr.is_empty() {
        format!("exit code {}", output.status.code().unwrap_or(-1))
    } else {
        stderr
    };
    git_failed(args, &detail)
}

/// Trimmed standard output; the error output when git fails.
async fn git_with(
    cwd: &Path,
    args: &[&str],
    limit: Duration,
    env: &[(&str, &str)],
) -> Result<String, AppError> {
    let output = git_output(cwd, args, limit, env).await?;
    if output.status.success() {
        Ok(text_of(&output.stdout))
    } else {
        Err(failure(args, &output))
    }
}

async fn git(cwd: &Path, args: &[&str]) -> Result<String, AppError> {
    git_with(cwd, args, LOCAL_LIMIT, &[]).await
}

/// The commit a reference names; none when it does not exist.
async fn commit_of(cwd: &Path, reference: &str) -> Result<Option<String>, AppError> {
    let spec = format!("{reference}^{{commit}}");
    let args = ["rev-parse", "--verify", "--quiet", spec.as_str()];
    let output = git_output(cwd, &args, LOCAL_LIMIT, &[]).await?;
    match output.status.code() {
        Some(0) => Ok(Some(text_of(&output.stdout))),
        Some(1) => Ok(None),
        _ => Err(failure(&args, &output)),
    }
}

/// Brings the backup branches of the remote into their tracking references.
async fn fetch(cwd: &Path, remote: &str) -> Result<(), AppError> {
    let spec = format!("+{}*:{}*", local_prefix(), tracking_prefix(remote));
    git_with(
        cwd,
        &[
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--prune",
            "--",
            remote,
            &spec,
        ],
        PUSH_LIMIT,
        &[],
    )
    .await
    .map(|_| ())
}

/// The remote tip of a computer's branch; an earlier fetch stands in when it is out of reach.
async fn fetch_own(cwd: &Path, remote: &str, branch: &str) -> Result<Option<String>, AppError> {
    let tracking = format!("{}{branch}", tracking_prefix(remote));
    let spec = format!("+{}:{tracking}", branch_ref(branch));
    let args = [
        "fetch",
        "--no-tags",
        "--no-recurse-submodules",
        "--no-write-fetch-head",
        "--",
        remote,
        spec.as_str(),
    ];
    let output = git_output(cwd, &args, PUSH_LIMIT, &[]).await?;
    if output.status.success() {
        return commit_of(cwd, &tracking).await;
    }
    if text_of(&output.stderr).contains("couldn't find remote ref") {
        return Ok(None);
    }
    tracing::warn!(error = %failure(&args, &output), "cannot fetch the backup branch of this computer");
    commit_of(cwd, &tracking).await
}

fn rejected(branch: &str, error: &AppError) -> AppError {
    AppError::bad_gateway(
        PUSH_REJECTED,
        format!(
            "the remote branch {branch} holds commits this computer lacks and merging them failed: {}",
            error.message()
        ),
    )
}

/// Whether `old` is `new` or one of its ancestors.
async fn is_ancestor(cwd: &Path, old: &str, new: &str) -> Result<bool, AppError> {
    let args = ["merge-base", "--is-ancestor", old, new];
    let output = git_output(cwd, &args, LOCAL_LIMIT, &[]).await?;
    Ok(output.status.success())
}

/// The id of an entry file: the UUID that ends its name; none for any other file.
fn entry_id(path: &str) -> Option<&str> {
    let name = path.strip_suffix(".md")?.rsplit('/').next()?;
    let id = name.get(name.len().checked_sub(36)?..)?;
    let shape = id.bytes().enumerate().all(|(place, byte)| match place {
        8 | 13 | 18 | 23 => byte == b'-',
        _ => byte.is_ascii_hexdigit(),
    });
    shape.then_some(id)
}

/// The ids of the entry files of a commit.
async fn entry_ids(cwd: &Path, commit: &str) -> Result<HashSet<String>, AppError> {
    let args = ["ls-tree", "-r", "--name-only", "-z", commit];
    let output = git_output(cwd, &args, LOCAL_LIMIT, &[]).await?;
    if !output.status.success() {
        return Err(failure(&args, &output));
    }
    let listing = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok(listing
        .split('\0')
        .filter_map(entry_id)
        .map(str::to_lowercase)
        .collect())
}

/// The newest commit both have; none when unrelated; any other git failure is an error.
async fn merge_base(cwd: &Path, a: &str, b: &str) -> Result<Option<String>, AppError> {
    let args = ["merge-base", a, b];
    let output = git_output(cwd, &args, LOCAL_LIMIT, &[]).await?;
    if output.status.success() {
        return Ok(Some(text_of(&output.stdout)).filter(|text| !text.is_empty()));
    }
    // git says "no common ancestor" with exit code 1 and no message
    if output.status.code() == Some(1) && output.stderr.is_empty() {
        return Ok(None);
    }
    Err(failure(&args, &output))
}

/// Refuses a tree over a remote tip with entries the memory does not know; none without `known`.
async fn keep_entries(
    cwd: &Path,
    tip: &str,
    base: Option<&str>,
    known: Option<&HashSet<String>>,
    have: &HashSet<String>,
) -> Result<(), AppError> {
    let Some(known) = known else {
        return Ok(());
    };
    let before = match base {
        Some(base) => entry_ids(cwd, base).await?,
        None => HashSet::new(),
    };
    let lacking = entry_ids(cwd, tip)
        .await?
        .into_iter()
        .any(|id| !before.contains(&id) && !known.contains(&id) && !have.contains(&id));
    if lacking {
        return Err(AppError::conflict(
            IMPORT_FIRST,
            "the remote branch of this computer has entries the memory lacks; import it first",
        ));
    }
    Ok(())
}

/// Merges the remote branch into the local one with the local tree; returns the tip merged.
async fn heal(
    cwd: &Path,
    remote: &str,
    branch: &str,
    known: Option<&HashSet<String>>,
) -> Result<Option<String>, AppError> {
    let reference = branch_ref(branch);
    let (Some(local), Some(theirs)) = (
        commit_of(cwd, &reference).await?,
        fetch_own(cwd, remote, branch).await?,
    ) else {
        return Ok(None);
    };
    // a remote tip the local branch holds already is no reason to merge
    if is_ancestor(cwd, &theirs, &local).await? {
        return Ok(None);
    }
    // only the entries the remote added since the common base count
    let base = merge_base(cwd, &theirs, &local).await?;
    let have = entry_ids(cwd, &local).await?;
    keep_entries(cwd, &theirs, base.as_deref(), known, &have).await?;
    let tree = git(cwd, &["rev-parse", &format!("{local}^{{tree}}")]).await?;
    let env = [
        ("GIT_AUTHOR_NAME", COMMIT_NAME),
        ("GIT_AUTHOR_EMAIL", COMMIT_EMAIL),
        ("GIT_COMMITTER_NAME", COMMIT_NAME),
        ("GIT_COMMITTER_EMAIL", COMMIT_EMAIL),
    ];
    let args = [
        "commit-tree",
        tree.as_str(),
        "-p",
        theirs.as_str(),
        "-p",
        local.as_str(),
        "-m",
        COMMIT_MESSAGE,
    ];
    let merged = git_with(cwd, &args, LOCAL_LIMIT, &env).await?;
    git(cwd, &["update-ref", &reference, &merged, &local]).await?;
    Ok(Some(theirs))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The backup branches the patterns name, one per computer, the newest first.
async fn collect(
    cwd: &Path,
    remote: &str,
    patterns: &[String],
    limit: usize,
) -> Result<Vec<BackupBranch>, AppError> {
    let (local, tracked) = (local_prefix(), tracking_prefix(remote));
    let mut args = vec![
        "for-each-ref",
        "--sort=-committerdate",
        "--format=%(refname)%09%(objectname)%09%(committerdate:unix)",
    ];
    args.extend(patterns.iter().map(String::as_str));
    let listing = git_with(cwd, &args, LOCAL_LIMIT, &[]).await?;
    let mut found: Vec<BackupBranch> = Vec::new();
    for line in listing.lines() {
        let mut parts = line.split('\t');
        let (Some(reference), Some(commit), Some(time)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let name = reference
            .strip_prefix(local.as_str())
            .or_else(|| reference.strip_prefix(tracked.as_str()))
            .unwrap_or_default();
        if !valid_name(name) {
            continue;
        }
        let seconds: i64 = time.parse().unwrap_or(0);
        // newest first, so the first of a computer is its newest of local and fetched
        if found.iter().any(|known| known.name == name) {
            continue;
        }
        found.push(BackupBranch {
            name: name.to_owned(),
            reference: reference.to_owned(),
            commit: commit.to_owned(),
            committed_at: seconds * 1000,
            entries: 0,
        });
        if found.len() >= limit {
            break;
        }
    }
    for branch in &mut found {
        let names = git(cwd, &["ls-tree", "-r", "--name-only", &branch.reference]).await?;
        let markdown = names.lines().filter(|name| is_markdown(name));
        branch.entries = markdown.take(FILES_MAX).count() as u64;
    }
    Ok(found)
}

/// The top of the work tree `cwd` lies in; none outside one.
async fn toplevel(cwd: &Path) -> Option<String> {
    let output = git_output(cwd, &["rev-parse", "--show-toplevel"], LOCAL_LIMIT, &[])
        .await
        .ok()?;
    let text = text_of(&output.stdout);
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn same_folder(a: &str, b: &Path) -> bool {
    let ignore_case = cfg!(windows);
    path_key(Path::new(a), ignore_case) == path_key(b, ignore_case)
}

/// A path in the branch that stays below its root.
fn below_root(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Removes the folder, and writes `files` below `dir/tree`.
fn write_tree(dir: &Path, files: &[BackupFile]) -> Result<(), AppError> {
    if dir.exists() {
        fs::remove_dir_all(dir).map_err(AppError::internal)?;
    }
    let tree = dir.join("tree");
    fs::create_dir_all(&tree).map_err(AppError::internal)?;
    for file in files {
        if !below_root(&file.path) {
            return Err(refused(format!(
                "the file path {} is not usable",
                file.path
            )));
        }
        let full = tree.join(&file.path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(AppError::internal)?;
        }
        fs::write(&full, &file.text).map_err(AppError::internal)?;
    }
    Ok(())
}

async fn check_folder(folder: &str) -> Result<(), AppError> {
    let path = PathBuf::from(folder);
    let probe = path.clone();
    let state = blocking(move || {
        let meta = fs::metadata(&probe);
        match meta {
            Ok(meta) if !meta.is_dir() => Err("the path is a file, not a folder"),
            Ok(_) => {
                if probe.join(".git").exists() {
                    Ok((true, probe))
                } else if fs::read_dir(&probe).is_ok_and(|mut read| read.next().is_some()) {
                    Err("the folder is not a git work tree and not empty")
                } else {
                    Ok((false, probe))
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut parent = probe.parent();
                while let Some(dir) = parent {
                    if dir.is_dir() {
                        return Ok((false, dir.to_path_buf()));
                    }
                    parent = dir.parent();
                }
                Err("the folder and its parents do not exist")
            }
            Err(_) => Err("the folder cannot be read"),
        }
    })
    .await?
    .map_err(refused)?;
    let (is_repo, probe) = state;
    let top = toplevel(&probe).await;
    match (is_repo, top) {
        (true, Some(top)) if same_folder(&top, &probe) => Ok(()),
        (true, _) => Err(refused(
            "the folder holds a .git entry but is not the top of a working git work tree",
        )),
        (false, Some(_)) => Err(refused(
            "the folder lies inside another git repository; name its top or a new folder",
        )),
        (false, None) => Ok(()),
    }
}

/// The tree of `files` as an object of the repository, built in a temporary index.
async fn write_tree_object(gitdir: &Path, files: Vec<BackupFile>) -> Result<String, AppError> {
    let dir = gitdir.join(WORK_DIR);
    let target = dir.clone();
    blocking(move || write_tree(&target, &files)).await??;
    let tree = dir.join("tree");
    let index_file = dir.join("index");
    let (dot_git, work, index) = (
        gitdir.to_string_lossy().into_owned(),
        tree.to_string_lossy().into_owned(),
        index_file.to_string_lossy().into_owned(),
    );
    let env = [
        ("GIT_DIR", dot_git.as_str()),
        ("GIT_WORK_TREE", work.as_str()),
        ("GIT_INDEX_FILE", index.as_str()),
    ];
    let built = async {
        git_with(&tree, &["add", "-A", "-f"], LOCAL_LIMIT, &env).await?;
        git_with(&tree, &["write-tree"], LOCAL_LIMIT, &env).await
    }
    .await;
    // the folder is ours; failing to remove it only leaves a scratch folder for the next run
    let _ = blocking(move || fs::remove_dir_all(&dir)).await;
    built
}

#[async_trait]
impl BackupFolder for LocalMemoryBackup {
    async fn check(&self, folder: &str) -> Result<(), AppError> {
        check_folder(folder).await
    }

    async fn sync(
        &self,
        folder: &str,
        branch: &str,
        remote: Option<&str>,
        known: Option<&HashSet<String>>,
        files: Vec<BackupFile>,
    ) -> Result<Synced, AppError> {
        let path = PathBuf::from(folder);
        let probe = path.clone();
        if !blocking(move || probe.join(".git").exists()).await? {
            // the folder may have changed since it was named
            check_folder(folder).await?;
            let made = path.clone();
            blocking(move || fs::create_dir_all(&made))
                .await?
                .map_err(AppError::internal)?;
            git(&path, &["init"]).await?;
        }
        let gitdir = PathBuf::from(git(&path, &["rev-parse", "--absolute-git-dir"]).await?);
        let reference = branch_ref(branch);
        if checked_out(&path, &reference).await? {
            return Err(refused(format!(
                "the branch {branch} is checked out in a work tree of the folder; check out another"
            )));
        }
        let common = git(
            &path,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?;
        let stale = PathBuf::from(common).join(format!("{reference}.lock"));
        blocking(move || remove_stale_lock(&stale)).await?;
        let local = commit_of(&path, &reference).await?;
        let old = local.as_deref().unwrap_or("");
        // a restored computer has no local branch, but its own lineage may wait on the remote
        let base = match (&local, remote) {
            (None, Some(remote)) => fetch_own(&path, remote, branch).await?,
            _ => local.clone(),
        };
        if base.is_none() && files.is_empty() {
            return Ok(Synced::default());
        }
        // a restored memory may be older than the remote branch: its entries are not to be lost
        if local.is_none()
            && let Some(tip) = &base
        {
            let have: HashSet<String> = files
                .iter()
                .filter_map(|file| entry_id(&file.path))
                .map(str::to_lowercase)
                .collect();
            keep_entries(&path, tip, None, known, &have).await?;
        }
        let tree = write_tree_object(&gitdir, files).await?;
        if let Some(parent) = &base {
            let same = git(&path, &["rev-parse", &format!("{parent}^{{tree}}")]).await? == tree;
            if same {
                if local.is_none() {
                    git(&path, &["update-ref", &reference, parent, old]).await?;
                }
                return Ok(Synced {
                    committed: false,
                    commit: Some(parent.clone()),
                });
            }
        }
        let env = [
            ("GIT_AUTHOR_NAME", COMMIT_NAME),
            ("GIT_AUTHOR_EMAIL", COMMIT_EMAIL),
            ("GIT_COMMITTER_NAME", COMMIT_NAME),
            ("GIT_COMMITTER_EMAIL", COMMIT_EMAIL),
        ];
        let mut args = vec!["commit-tree", tree.as_str()];
        if let Some(parent) = &base {
            args.extend(["-p", parent.as_str()]);
        }
        args.extend(["-m", COMMIT_MESSAGE]);
        let commit = git_with(&path, &args, LOCAL_LIMIT, &env).await?;
        git(&path, &["update-ref", &reference, &commit, old]).await?;
        Ok(Synced {
            committed: true,
            commit: Some(commit),
        })
    }

    async fn push(
        &self,
        folder: &str,
        remote: &str,
        branch: &str,
        known: Option<&HashSet<String>>,
    ) -> Result<Pushed, AppError> {
        let path = PathBuf::from(folder);
        let reference = branch_ref(branch);
        let spec = format!("{reference}:{reference}");
        let args = ["push", "--no-verify", "--", remote, spec.as_str()];
        let output = git_output(&path, &args, PUSH_LIMIT, &[]).await?;
        if output.status.success() {
            let commit = git(&path, &["rev-parse", &reference]).await?;
            return Ok(Pushed {
                commit,
                merged: None,
            });
        }
        let error = failure(&args, &output);
        let stderr = text_of(&output.stderr);
        if !(stderr.contains("non-fast-forward") || stderr.contains("fetch first")) {
            return Err(error);
        }
        // the remote holds commits of this branch the folder lacks: merge them, keep this tree
        let Some(merged) = heal(&path, remote, branch, known).await? else {
            return Err(rejected(branch, &error));
        };
        let output = git_output(&path, &args, PUSH_LIMIT, &[]).await?;
        if !output.status.success() {
            return Err(rejected(branch, &failure(&args, &output)));
        }
        let commit = git(&path, &["rev-parse", &reference]).await?;
        Ok(Pushed {
            commit,
            merged: Some(merged),
        })
    }

    async fn branches(&self, folder: &str, remote: &str) -> Result<Vec<BackupBranch>, AppError> {
        let path = PathBuf::from(folder);
        // a remote that is away or missing still leaves the local branches to list
        if let Err(error) = fetch(&path, remote).await {
            tracing::warn!(%error, "cannot fetch the memory backup branches");
        }
        collect(
            &path,
            remote,
            &[local_prefix(), tracking_prefix(remote)],
            BRANCHES_MAX,
        )
        .await
    }

    async fn branch(
        &self,
        folder: &str,
        remote: &str,
        name: &str,
    ) -> Result<Option<BackupBranch>, AppError> {
        if !valid_name(name) {
            return Ok(None);
        }
        let path = PathBuf::from(folder);
        if let Err(error) = fetch(&path, remote).await {
            tracing::warn!(%error, "cannot fetch the memory backup branches");
        }
        let local = collect(&path, remote, &[format!("{}{name}", local_prefix())], 1).await?;
        let fetched = collect(
            &path,
            remote,
            &[format!("{}{name}", tracking_prefix(remote))],
            1,
        )
        .await?;
        let (Some(mine), Some(theirs)) = (local.first(), fetched.first()) else {
            return Ok(local.into_iter().chain(fetched).next());
        };
        // two lines that went apart: the fetched one holds what this folder lacks
        let into_theirs = is_ancestor(&path, &mine.commit, &theirs.commit).await?;
        let into_mine = is_ancestor(&path, &theirs.commit, &mine.commit).await?;
        let newest = if into_mine && !into_theirs {
            mine
        } else {
            theirs
        };
        Ok(Some(newest.clone()))
    }

    async fn read(&self, folder: &str, reference: &str) -> Result<Vec<BackupFile>, AppError> {
        let path = PathBuf::from(folder);
        let known = reference.starts_with(&local_prefix())
            || (reference.starts_with("refs/remotes/")
                && reference.contains(&format!("/{BACKUP_BRANCH}/")));
        if !known {
            return Err(refused("that is not a backup branch"));
        }
        let listing = git_output(
            &path,
            &["ls-tree", "-r", "-l", "-z", reference],
            LOCAL_LIMIT,
            &[],
        )
        .await?;
        if !listing.status.success() {
            return Err(failure(&["ls-tree"], &listing));
        }
        let mut wanted = Vec::new();
        let mut total = 0;
        for line in listing.stdout.split(|byte| *byte == 0) {
            let line = String::from_utf8_lossy(line);
            let Some((meta, name)) = line.split_once('\t') else {
                continue;
            };
            let mut fields = meta.split_whitespace();
            let (_, kind, id, size) = (fields.next(), fields.next(), fields.next(), fields.next());
            let (Some("blob"), Some(id), Some(Ok(size))) = (kind, id, size.map(str::parse::<u64>))
            else {
                continue;
            };
            let markdown = Path::new(name).extension().is_some_and(|e| e == "md");
            if !markdown || !below_root(name) || size > FILE_MAX as u64 || total + size > READ_MAX {
                continue;
            }
            total += size;
            wanted.push((name.to_owned(), id.to_owned()));
            if wanted.len() >= FILES_MAX {
                break;
            }
        }
        wanted.sort();
        contents(&path, wanted).await
    }
}

/// Whether `reference` is checked out in the folder or in a linked work tree.
async fn checked_out(cwd: &Path, reference: &str) -> Result<bool, AppError> {
    let listing = git(cwd, &["worktree", "list", "--porcelain"]).await?;
    let wanted = format!("branch {reference}");
    Ok(listing.lines().any(|line| line.trim() == wanted))
}

/// Removes a lock file of our own reference that is older than a backup may run.
fn remove_stale_lock(lock: &Path) {
    let old = fs::metadata(lock)
        .and_then(|meta| meta.modified())
        .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > LOCAL_LIMIT));
    if old {
        // a lock somebody else holds right now is not that old
        let _ = fs::remove_file(lock);
    }
}

/// The text of the blobs, read with one `git cat-file --batch`.
async fn contents(cwd: &Path, wanted: Vec<(String, String)>) -> Result<Vec<BackupFile>, AppError> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let mut command = git_command(cwd, &["cat-file", "--batch"], &[]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().map_err(AppError::internal)?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| AppError::internal(std::io::Error::other("no stdin")))?;
    let ids = wanted
        .iter()
        .map(|(_, id)| id.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let feeder = tokio::spawn(async move {
        let _ = stdin.write_all(ids.as_bytes()).await;
    });
    let output = tokio::time::timeout(LOCAL_LIMIT, child.wait_with_output())
        .await
        .map_err(|_| git_failed(&["cat-file"], "git did not answer in time"))?
        .map_err(AppError::internal)?;
    let _ = feeder.await;
    let mut files = Vec::new();
    let mut rest = output.stdout.as_slice();
    for (name, _) in wanted {
        let Some(end) = rest.iter().position(|byte| *byte == b'\n') else {
            break;
        };
        let header = String::from_utf8_lossy(&rest[..end]).into_owned();
        rest = &rest[end + 1..];
        let size = header
            .rsplit(' ')
            .next()
            .and_then(|n| n.parse::<usize>().ok());
        let Some(size) = size.filter(|size| *size <= rest.len()) else {
            continue;
        };
        if let Ok(text) = String::from_utf8(rest[..size].to_vec()) {
            files.push(BackupFile { path: name, text });
        }
        rest = rest.get(size + 1..).unwrap_or_default();
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> BackupFile {
        BackupFile {
            path: path.to_owned(),
            text: text.to_owned(),
        }
    }

    fn git_ok(dir: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        text_of(&output.stdout)
    }

    fn person_repo(dir: &Path) {
        git_ok(dir, &["init", "-b", "work"]);
        for (key, value) in [("user.name", "Me"), ("user.email", "me@example.com")] {
            git_ok(dir, &["config", key, value]);
        }
        fs::write(dir.join("a.txt"), "a").unwrap();
        git_ok(dir, &["add", "a.txt"]);
        git_ok(dir, &["commit", "-m", "mine"]);
    }

    fn failing_hooks(dir: &Path) {
        for hook in [
            "pre-commit",
            "commit-msg",
            "pre-push",
            "reference-transaction",
        ] {
            let path = dir.join(".git").join("hooks").join(hook);
            fs::write(path, "#!/bin/sh\necho hook ran > hook-ran.txt\nexit 1\n").unwrap();
        }
    }

    fn bare(dir: &Path) -> PathBuf {
        let remote = dir.join("remote.git");
        fs::create_dir_all(&remote).unwrap();
        git_ok(&remote, &["init", "--bare"]);
        remote
    }

    fn names(dir: &Path, reference: &str) -> Vec<String> {
        let list = git_ok(dir, &["ls-tree", "-r", "--name-only", reference]);
        list.lines().map(str::to_owned).collect()
    }

    const A: &str = "nullradix-memory/pc-a-1111aaaa";
    const B: &str = "nullradix-memory/pc-b-2222bbbb";

    #[test]
    fn only_paths_that_stay_below_the_root_are_written() {
        assert!(below_root("General/a.md"));
        assert!(!below_root("../a.md"));
        assert!(!below_root("/a.md"));
        assert!(!below_root("a//b.md"));
        assert!(!below_root("C:/a.md"));
        assert!(!below_root("a\\b.md"));
        assert!(!below_root(""));
    }

    #[test]
    fn variables_that_redirect_git_are_dropped() {
        assert!(foreign_variable("GIT_CONFIG_PARAMETERS"));
        assert!(foreign_variable("GIT_CONFIG_COUNT"));
        assert!(foreign_variable("GIT_CONFIG_KEY_0"));
        assert!(foreign_variable("GIT_CONFIG_VALUE_12"));
        assert!(foreign_variable("GIT_OBJECT_DIRECTORY"));
        assert!(foreign_variable("GIT_NAMESPACE"));
        assert!(!foreign_variable("GIT_SSH_COMMAND"));
    }

    #[test]
    fn a_lock_file_is_removed_only_when_it_is_old() {
        let temp = nullradix_testkit::tempdir();
        let lock = temp.path().join("x.lock");
        fs::write(&lock, "").unwrap();
        remove_stale_lock(&lock);
        assert!(lock.exists(), "a fresh lock may belong to a running git");
        let old = std::time::SystemTime::now() - LOCAL_LIMIT - Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&lock)
            .unwrap()
            .set_modified(old)
            .unwrap();
        remove_stale_lock(&lock);
        assert!(!lock.exists());
    }

    #[tokio::test]
    async fn a_new_folder_becomes_a_repository_with_one_commit_per_change() {
        let temp = nullradix_testkit::tempdir();
        let folder = temp.path().join("backup");
        let name = folder.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        backup.check(&name).await.unwrap();
        let none = backup.sync(&name, A, None, None, Vec::new()).await.unwrap();
        assert_eq!(none, Synced::default());
        let first = backup
            .sync(
                &name,
                A,
                None,
                None,
                vec![file("General/a-1.md", "one"), file("ARC/b-2.md", "two")],
            )
            .await
            .unwrap();
        assert!(first.committed);
        let hash = first.commit.clone().unwrap();
        assert_eq!(hash, git_ok(&folder, &["rev-parse", A]));
        assert_eq!(
            git_ok(&folder, &["log", "-1", "--format=%an <%ae>|%cn|%s", A]),
            format!("{COMMIT_NAME} <{COMMIT_EMAIL}>|{COMMIT_NAME}|{COMMIT_MESSAGE}")
        );
        assert_eq!(names(&folder, A), ["ARC/b-2.md", "General/a-1.md"]);
        let same = backup
            .sync(
                &name,
                A,
                None,
                None,
                vec![file("General/a-1.md", "one"), file("ARC/b-2.md", "two")],
            )
            .await
            .unwrap();
        assert!(!same.committed);
        assert_eq!(same.commit.as_deref(), Some(hash.as_str()));
        let gone = backup
            .sync(&name, A, None, None, vec![file("General/a-1.md", "uno")])
            .await
            .unwrap();
        assert!(gone.committed);
        assert_eq!(names(&folder, A), ["General/a-1.md"]);
        assert_eq!(git_ok(&folder, &["rev-list", "--count", A]), "2");
        assert!(!folder.join(".git").join(WORK_DIR).exists());
        backup.check(&name).await.unwrap();
    }

    #[tokio::test]
    async fn the_branch_of_the_person_their_index_and_files_and_their_hooks_stay_as_they_are() {
        let temp = nullradix_testkit::tempdir();
        let folder = temp.path().to_path_buf();
        let name = folder.to_string_lossy().into_owned();
        person_repo(&folder);
        failing_hooks(&folder);
        fs::write(folder.join("notes.txt"), "mine").unwrap();
        fs::write(folder.join("staged.txt"), "staged").unwrap();
        git_ok(&folder, &["add", "staged.txt"]);
        let remote = bare(temp.path());
        git_ok(
            &folder,
            &["remote", "add", "origin", &remote.to_string_lossy()],
        );
        let (head, status) = (
            git_ok(&folder, &["rev-parse", "HEAD"]),
            git_ok(&folder, &["status", "--short"]),
        );
        let backup = LocalMemoryBackup;
        let synced = backup
            .sync(&name, A, None, None, vec![file("General/a-1.md", "one")])
            .await
            .unwrap();
        assert!(synced.committed);
        backup.push(&name, "origin", A, None).await.unwrap();
        assert_eq!(git_ok(&folder, &["rev-parse", "HEAD"]), head);
        assert_eq!(git_ok(&folder, &["branch", "--show-current"]), "work");
        assert_eq!(git_ok(&folder, &["status", "--short"]), status);
        assert!(status.contains("A  staged.txt"));
        assert_eq!(
            fs::read_to_string(folder.join("notes.txt")).unwrap(),
            "mine"
        );
        assert!(!folder.join("General").exists());
        assert!(!folder.join("hook-ran.txt").exists());
        // only the backup branch reaches the remote, not the commits of the person
        assert_eq!(
            git_ok(&remote, &["for-each-ref", "--format=%(refname)"]),
            format!("refs/heads/{A}")
        );
    }

    #[tokio::test]
    async fn a_branch_checked_out_in_a_linked_work_tree_is_not_written() {
        let temp = nullradix_testkit::tempdir();
        let folder = temp.path().join("main");
        fs::create_dir_all(&folder).unwrap();
        person_repo(&folder);
        let name = folder.to_string_lossy().into_owned();
        let linked = temp.path().join("linked");
        git_ok(
            &folder,
            &["worktree", "add", "-b", A, &linked.to_string_lossy()],
        );
        let error = LocalMemoryBackup
            .sync(&name, A, None, None, vec![file("General/a-1.md", "one")])
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-backup-invalid");
        // another computer's branch is no concern of this one
        LocalMemoryBackup
            .sync(&name, B, None, None, vec![file("General/a-1.md", "one")])
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn folders_that_cannot_hold_a_backup_are_refused() {
        let temp = nullradix_testkit::tempdir();
        let backup = LocalMemoryBackup;
        let full = temp.path().join("full");
        fs::create_dir_all(&full).unwrap();
        fs::write(full.join("x.txt"), "x").unwrap();
        let error = backup.check(&full.to_string_lossy()).await.unwrap_err();
        assert_eq!(error.code(), "memory-backup-invalid");
        let file_path = full.join("x.txt");
        assert!(backup.check(&file_path.to_string_lossy()).await.is_err());
        let repo = temp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        git_ok(&repo, &["init"]);
        let inside = repo.join("sub");
        fs::create_dir_all(&inside).unwrap();
        assert!(backup.check(&inside.to_string_lossy()).await.is_err());
        assert!(
            backup
                .check(&repo.join("new").to_string_lossy())
                .await
                .is_err()
        );
        backup.check(&repo.to_string_lossy()).await.unwrap();
        // a folder that lost its git directory is checked again before it is initialised
        let gone = full.to_string_lossy().into_owned();
        let sync = backup
            .sync(&gone, A, None, None, vec![file("General/a-1.md", "one")])
            .await;
        assert!(sync.is_err());
    }

    #[tokio::test]
    async fn a_push_sends_the_backup_branch_and_a_missing_remote_fails() {
        let temp = nullradix_testkit::tempdir();
        let remote = bare(temp.path());
        let folder = temp.path().join("work");
        let name = folder.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        let synced = backup
            .sync(&name, A, None, None, vec![file("General/a-1.md", "one")])
            .await
            .unwrap();
        assert!(backup.push(&name, "origin", A, None).await.is_err());
        git_ok(
            &folder,
            &["remote", "add", "origin", &remote.to_string_lossy()],
        );
        let pushed = backup.push(&name, "origin", A, None).await.unwrap().commit;
        assert_eq!(Some(pushed), synced.commit);
        assert_eq!(names(&remote, A), ["General/a-1.md"]);
    }

    #[tokio::test]
    async fn each_computer_pushes_its_own_branch_and_one_imports_the_branch_of_the_other() {
        let temp = nullradix_testkit::tempdir();
        let remote = bare(temp.path());
        let url = remote.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        let one = temp.path().join("one");
        let two = temp.path().join("two");
        let (one_name, two_name) = (
            one.to_string_lossy().into_owned(),
            two.to_string_lossy().into_owned(),
        );
        // both computers back up their own entries and push without a rejection
        backup
            .sync(
                &one_name,
                A,
                None,
                None,
                vec![file("General/a-1.md", "from a")],
            )
            .await
            .unwrap();
        git_ok(&one, &["remote", "add", "origin", &url]);
        backup.push(&one_name, "origin", A, None).await.unwrap();
        backup
            .sync(
                &two_name,
                B,
                None,
                None,
                vec![file("General/b-2.md", "from b")],
            )
            .await
            .unwrap();
        git_ok(&two, &["remote", "add", "origin", &url]);
        backup.push(&two_name, "origin", B, None).await.unwrap();
        // the second one sees both branches and reads the first without a checkout
        let listed = backup.branches(&two_name, "origin").await.unwrap();
        let mut found: Vec<&str> = listed.iter().map(|b| b.name.as_str()).collect();
        found.sort_unstable();
        assert_eq!(found, ["pc-a-1111aaaa", "pc-b-2222bbbb"]);
        assert!(listed.iter().all(|branch| branch.entries == 1));
        let theirs = listed.iter().find(|b| b.name == "pc-a-1111aaaa").unwrap();
        assert_eq!(
            backup.read(&two_name, &theirs.reference).await.unwrap(),
            vec![file("General/a-1.md", "from a")]
        );
        assert!(!two.join("General").exists());
        let direct = backup
            .branch(&two_name, "origin", "pc-a-1111aaaa")
            .await
            .unwrap();
        assert_eq!(
            direct
                .map(|branch| (branch.entries, branch.reference))
                .unwrap()
                .0,
            1
        );
        assert!(
            backup
                .branch(&two_name, "origin", "pc-z-0000")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            backup
                .branch(&two_name, "origin", "../x")
                .await
                .unwrap()
                .is_none()
        );
        // its own backups never change the branch of the other one, nor the other way round
        backup
            .sync(
                &two_name,
                B,
                None,
                None,
                vec![
                    file("General/b-2.md", "from b"),
                    file("General/c-3.md", "c"),
                ],
            )
            .await
            .unwrap();
        backup.push(&two_name, "origin", B, None).await.unwrap();
        assert_eq!(names(&remote, A), ["General/a-1.md"]);
        assert_eq!(names(&remote, B), ["General/b-2.md", "General/c-3.md"]);
        assert_eq!(names(&two, B), ["General/b-2.md", "General/c-3.md"]);
        // only branches of the backup can be read
        assert!(backup.read(&two_name, "refs/heads/work").await.is_err());
    }
    fn eid(n: u8) -> String {
        format!("00000000-0000-4000-8000-0000000000{n:02}")
    }

    fn entry(folder: &str, slug: &str, n: u8, text: &str) -> BackupFile {
        file(&format!("{folder}/{slug}-{}.md", eid(n)), text)
    }

    fn known(ids: &[u8]) -> HashSet<String> {
        ids.iter().map(|n| eid(*n)).collect()
    }

    fn paths(files: &[BackupFile]) -> Vec<String> {
        let mut found: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
        found.sort();
        found
    }

    /// A folder holding this computer's branch with `files`, pushed to `url`.
    async fn pushed(dir: &Path, name: &str, url: &str, files: Vec<BackupFile>) -> String {
        let folder = dir.join(name);
        let text = folder.to_string_lossy().into_owned();
        LocalMemoryBackup
            .sync(&text, A, None, None, files)
            .await
            .unwrap();
        git_ok(&folder, &["remote", "add", "origin", url]);
        LocalMemoryBackup
            .push(&text, "origin", A, None)
            .await
            .unwrap()
            .commit
    }

    #[tokio::test]
    async fn a_restored_computer_continues_its_branch_from_the_remote() {
        let temp = nullradix_testkit::tempdir();
        let remote = bare(temp.path());
        let url = remote.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        let one = vec![entry("General", "one", 1, "one")];
        let ids = known(&[1, 2]);
        // a remote that is not there leaves the local backup, as a root commit
        let old = temp.path().join("old");
        let old_name = old.to_string_lossy().into_owned();
        let first = backup
            .sync(&old_name, A, Some("origin"), Some(&ids), one.clone())
            .await
            .unwrap();
        assert!(first.committed);
        git_ok(&old, &["remote", "add", "origin", &url]);
        backup
            .push(&old_name, "origin", A, Some(&ids))
            .await
            .unwrap();
        // a fresh folder of the same computer has no local branch, but the remote has one
        let fresh = temp.path().join("fresh");
        let fresh_name = fresh.to_string_lossy().into_owned();
        backup.check(&fresh_name).await.unwrap();
        backup
            .sync(
                &fresh_name,
                B,
                None,
                None,
                vec![entry("General", "z", 9, "z")],
            )
            .await
            .unwrap();
        git_ok(&fresh, &["remote", "add", "origin", &url]);
        let one = vec![entry("General", "one", 1, "one")];
        let same = backup
            .sync(&fresh_name, A, Some("origin"), Some(&ids), one.clone())
            .await
            .unwrap();
        assert!(!same.committed);
        assert_eq!(same.commit, first.commit);
        let mut more = one;
        more.push(entry("General", "two", 2, "two"));
        let next = backup
            .sync(&fresh_name, A, Some("origin"), Some(&ids), more.clone())
            .await
            .unwrap();
        assert!(next.committed);
        assert_eq!(
            git_ok(&fresh, &["rev-parse", &format!("{A}~1")]),
            first.commit.unwrap()
        );
        let tip = backup
            .push(&fresh_name, "origin", A, Some(&ids))
            .await
            .unwrap()
            .commit;
        assert_eq!(Some(tip), next.commit);
        assert_eq!(names(&remote, A), paths(&more));
        // a remote without the branch of this computer leaves it a new root
        let other = temp.path().join("other");
        let other_name = other.to_string_lossy().into_owned();
        backup
            .sync(
                &other_name,
                B,
                None,
                None,
                vec![entry("General", "b", 3, "b")],
            )
            .await
            .unwrap();
        git_ok(&other, &["remote", "add", "origin", &url]);
        git_ok(&other, &["update-ref", "-d", &branch_ref(B)]);
        let root = backup
            .sync(
                &other_name,
                B,
                Some("origin"),
                Some(&ids),
                vec![entry("General", "b", 3, "b")],
            )
            .await
            .unwrap();
        assert!(root.committed);
        assert_eq!(git_ok(&other, &["rev-list", "--count", B]), "1");
    }

    #[tokio::test]
    async fn a_restore_goes_on_by_entry_ids_and_stops_for_an_entry_the_memory_does_not_know() {
        let temp = nullradix_testkit::tempdir();
        let remote = bare(temp.path());
        let url = remote.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        let tip = pushed(
            temp.path(),
            "old",
            &url,
            vec![
                entry("General", "one", 1, "one"),
                entry("ARC", "two", 2, "two"),
                entry("ARC", "three", 3, "three"),
            ],
        )
        .await;
        let fresh = temp.path().join("fresh");
        let fresh_name = fresh.to_string_lossy().into_owned();
        backup
            .sync(
                &fresh_name,
                B,
                None,
                None,
                vec![entry("General", "z", 9, "z")],
            )
            .await
            .unwrap();
        git_ok(&fresh, &["remote", "add", "origin", &url]);
        // entry 1 is retitled and moved, 2 is archived, 3 is secret-flagged: all still known
        let all = known(&[1, 2, 3]);
        let moved = vec![entry("ARC", "renamed", 1, "one, moved")];
        // an entry the memory does not know at all asks for the import first
        let lacking = known(&[1, 2]);
        let error = backup
            .sync(
                &fresh_name,
                A,
                Some("origin"),
                Some(&lacking),
                moved.clone(),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), IMPORT_FIRST);
        assert_eq!(git_ok(&fresh, &["branch", "--list", A]), "");
        // backing up anyway skips the check
        let anyway = backup
            .sync(&fresh_name, A, Some("origin"), None, moved.clone())
            .await
            .unwrap();
        assert!(anyway.committed);
        git_ok(&fresh, &["update-ref", "-d", &branch_ref(A)]);
        let next = backup
            .sync(&fresh_name, A, Some("origin"), Some(&all), moved.clone())
            .await
            .unwrap();
        assert!(next.committed);
        assert_eq!(git_ok(&fresh, &["rev-parse", &format!("{A}~1")]), tip);
        assert_eq!(
            git_ok(&fresh, &["ls-tree", "-r", "--name-only", A]),
            paths(&moved)[0]
        );
    }

    #[tokio::test]
    async fn a_push_that_merges_goes_on_after_a_local_deletion_but_not_over_new_remote_entries() {
        let temp = nullradix_testkit::tempdir();
        let remote = bare(temp.path());
        let url = remote.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        let both = vec![
            entry("General", "one", 1, "one"),
            entry("General", "two", 2, "two"),
        ];
        pushed(temp.path(), "mine", &url, both.clone()).await;
        let mine = temp.path().join("mine");
        let mine_name = mine.to_string_lossy().into_owned();
        // a second copy of the line, pushed first
        let other = temp.path().join("other");
        let other_name = other.to_string_lossy().into_owned();
        fs::create_dir_all(&other).unwrap();
        git_ok(&other, &["init"]);
        git_ok(&other, &["remote", "add", "origin", &url]);
        let fetch_spec = format!("+refs/heads/{A}:refs/heads/{A}");
        git_ok(&other, &["fetch", "origin", &fetch_spec]);
        let changed = vec![entry("General", "one", 1, "one, edited"), both[1].clone()];
        backup
            .sync(&other_name, A, None, None, changed)
            .await
            .unwrap();
        backup.push(&other_name, "origin", A, None).await.unwrap();
        // this computer deleted entry 2 meanwhile; the remote only edited: no import needed
        let ids = known(&[1]);
        let kept = vec![both[0].clone()];
        backup
            .sync(&mine_name, A, None, Some(&ids), kept.clone())
            .await
            .unwrap();
        let healed = backup
            .push(&mine_name, "origin", A, Some(&ids))
            .await
            .unwrap();
        assert!(healed.merged.is_some());
        assert_eq!(names(&remote, A), paths(&kept));
        // the other copy adds entry 3, which this memory does not know
        let more = vec![both[0].clone(), entry("General", "three", 3, "three")];
        backup
            .sync(&other_name, A, Some("origin"), None, more)
            .await
            .unwrap();
        backup.push(&other_name, "origin", A, None).await.unwrap();
        backup
            .sync(
                &mine_name,
                A,
                None,
                Some(&ids),
                vec![both[0].clone(), both[1].clone()],
            )
            .await
            .unwrap();
        let local = git_ok(&mine, &["rev-parse", A]);
        let error = backup
            .push(&mine_name, "origin", A, Some(&ids))
            .await
            .unwrap_err();
        assert_eq!(error.code(), IMPORT_FIRST);
        assert_eq!(git_ok(&mine, &["rev-parse", A]), local);
        // once the memory knows it, or when told to go on anyway, the push merges
        let healed = backup
            .push(&mine_name, "origin", A, Some(&known(&[1, 2, 3])))
            .await
            .unwrap();
        assert!(healed.merged.is_some());
    }

    #[tokio::test]
    async fn merge_base_tells_unrelated_histories_from_a_git_failure() {
        let temp = nullradix_testkit::tempdir();
        let dir = temp.path();
        person_repo(dir);
        git_ok(dir, &["checkout", "--orphan", "other"]);
        fs::write(dir.join("b.txt"), "b").unwrap();
        git_ok(dir, &["add", "b.txt"]);
        git_ok(dir, &["commit", "-m", "other"]);
        let mine = git_ok(dir, &["rev-parse", "work"]);
        let other = git_ok(dir, &["rev-parse", "other"]);
        assert_eq!(
            merge_base(dir, &mine, &mine).await.unwrap(),
            Some(mine.clone())
        );
        assert_eq!(merge_base(dir, &mine, &other).await.unwrap(), None);
        let broken = merge_base(dir, &mine, "refs/heads/missing")
            .await
            .unwrap_err();
        assert!(
            broken.message().contains("merge-base"),
            "{}",
            broken.message()
        );
    }

    #[tokio::test]
    async fn a_rejected_push_of_the_own_branch_merges_unrelated_lines_by_entry_ids() {
        let temp = nullradix_testkit::tempdir();
        let remote = bare(temp.path());
        let url = remote.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        let before = pushed(
            temp.path(),
            "old",
            &url,
            vec![entry("General", "one", 1, "one")],
        )
        .await;
        // a restored computer backed up while push was off: its branch is a new root
        let fresh = temp.path().join("fresh");
        let fresh_name = fresh.to_string_lossy().into_owned();
        let files = vec![
            entry("General", "one", 1, "one"),
            entry("General", "nine", 9, "nine"),
        ];
        let local = backup
            .sync(&fresh_name, A, None, None, files.clone())
            .await
            .unwrap();
        git_ok(&fresh, &["remote", "add", "origin", &url]);
        let ids = known(&[1, 9]);
        let pushed = backup
            .push(&fresh_name, "origin", A, Some(&ids))
            .await
            .unwrap();
        assert_ne!(Some(pushed.commit.clone()), local.commit);
        assert_eq!(pushed.merged.as_deref(), Some(before.as_str()));
        assert_eq!(names(&remote, A), paths(&files));
        let parents = git_ok(&fresh, &["rev-list", "--parents", "-n1", A]);
        let parents: Vec<&str> = parents.split(' ').collect();
        assert_eq!(
            parents,
            [
                pushed.commit.as_str(),
                before.as_str(),
                local.commit.as_deref().unwrap()
            ]
        );
        // the next backup goes on from the merge
        let next = backup
            .sync(&fresh_name, A, Some("origin"), Some(&ids), files)
            .await
            .unwrap();
        assert!(!next.committed);
        assert_eq!(next.commit.as_deref(), Some(pushed.commit.as_str()));
    }

    #[test]
    fn an_entry_id_is_the_uuid_that_ends_the_file_name() {
        let id = eid(7);
        assert_eq!(
            entry_id(&format!("General/a-title-{id}.md")),
            Some(id.as_str())
        );
        assert_eq!(
            entry_id(&format!("ARC/boards/b/{id}.md")),
            Some(id.as_str())
        );
        assert_eq!(entry_id("General/notes.md"), None);
        assert_eq!(entry_id(&format!("General/a-{id}.txt")), None);
        assert_eq!(
            entry_id("General/0000000g-0000-4000-8000-000000000007.md"),
            None
        );
    }

    #[tokio::test]
    async fn a_diverged_branch_of_the_same_name_is_merged_keeping_this_computers_tree() {
        let temp = nullradix_testkit::tempdir();
        let remote = bare(temp.path());
        let url = remote.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        let two = temp.path().join("two");
        let two_name = two.to_string_lossy().into_owned();
        let both = vec![file("General/b-2.md", "b"), file("General/c-3.md", "c")];
        backup.sync(&two_name, B, None, None, both).await.unwrap();
        git_ok(&two, &["remote", "add", "origin", &url]);
        backup.push(&two_name, "origin", B, None).await.unwrap();
        let three = temp.path().join("three");
        let three_name = three.to_string_lossy().into_owned();
        backup
            .sync(
                &three_name,
                B,
                None,
                None,
                vec![
                    file("General/b-2.md", "b"),
                    file("General/c-3.md", "c"),
                    file("General/x-9.md", "x"),
                ],
            )
            .await
            .unwrap();
        git_ok(&three, &["remote", "add", "origin", &url]);
        let pushed = backup
            .push(&three_name, "origin", B, None)
            .await
            .unwrap()
            .commit;
        assert_eq!(pushed, git_ok(&three, &["rev-parse", B]));
        assert_eq!(
            names(&remote, B),
            ["General/b-2.md", "General/c-3.md", "General/x-9.md"]
        );
        assert_eq!(
            git_ok(&three, &["rev-list", "--parents", "-n1", B])
                .split(' ')
                .count(),
            3
        );
        let two_tip = git_ok(&two, &["rev-parse", B]);
        git_ok(&three, &["merge-base", "--is-ancestor", &two_tip, B]);
    }
}
