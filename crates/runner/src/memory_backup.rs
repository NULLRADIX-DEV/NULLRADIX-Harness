//! The folder of the memory backup and its git, on this machine.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::memory::{
    BACKUP_ROOT, BackupFile, BackupFolder, COMMIT_EMAIL, COMMIT_MESSAGE, COMMIT_NAME, FILE_MAX,
    FILES_MAX, Synced,
};
use nullradix_app::worktrees::git_failed;

use crate::git::path_key;

/// How long a local git call may take; a push gets longer.
const LOCAL_LIMIT: Duration = Duration::from_secs(120);
const PUSH_LIMIT: Duration = Duration::from_secs(180);

/// Runs the backup folder with the git of this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalMemoryBackup;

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

/// Git with argv and no shell; a call that hangs is killed, a prompt for a password fails.
async fn git_output(cwd: &Path, args: &[&str], limit: Duration) -> Result<Output, AppError> {
    git_env(cwd, args, limit, &[]).await
}

/// Like `git_output`, with variables that win over the environment of the daemon.
async fn git_env(
    cwd: &Path,
    args: &[&str],
    limit: Duration,
    env: &[(&str, &str)],
) -> Result<Output, AppError> {
    let mut command = tokio::process::Command::new("git");
    command
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .envs(env.iter().copied())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    match tokio::time::timeout(limit, command.output()).await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(error)) => Err(git_failed(args, &error.to_string())),
        Err(_) => Err(git_failed(args, "git did not answer in time")),
    }
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// Trimmed standard output; the error output when git fails.
async fn git(cwd: &Path, args: &[&str], limit: Duration) -> Result<String, AppError> {
    let output = git_output(cwd, args, limit).await?;
    if output.status.success() {
        return Ok(text_of(&output.stdout));
    }
    let stderr = text_of(&output.stderr);
    let detail = if stderr.is_empty() {
        format!("exit code {}", output.status.code().unwrap_or(-1))
    } else {
        stderr
    };
    Err(git_failed(args, &detail))
}

/// Like `git`, as the backup author whatever the environment says.
async fn git_as_backup(cwd: &Path, args: &[&str]) -> Result<String, AppError> {
    let env = [
        ("GIT_AUTHOR_NAME", COMMIT_NAME),
        ("GIT_AUTHOR_EMAIL", COMMIT_EMAIL),
        ("GIT_COMMITTER_NAME", COMMIT_NAME),
        ("GIT_COMMITTER_EMAIL", COMMIT_EMAIL),
    ];
    let output = git_env(cwd, args, LOCAL_LIMIT, &env).await?;
    if output.status.success() {
        return Ok(text_of(&output.stdout));
    }
    Err(git_failed(args, &text_of(&output.stderr)))
}

/// The top of the work tree `cwd` lies in; none outside one.
async fn toplevel(cwd: &Path) -> Option<String> {
    let output = git_output(cwd, &["rev-parse", "--show-toplevel"], LOCAL_LIMIT)
        .await
        .ok()?;
    let text = text_of(&output.stdout);
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn same_folder(a: &str, b: &Path) -> bool {
    let ignore_case = cfg!(windows);
    path_key(Path::new(a), ignore_case) == path_key(b, ignore_case)
}

/// A path below the root that stays below it.
fn below_root(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        // links are never followed
        if kind.is_dir() {
            walk(&entry.path(), &path, out);
        } else if kind.is_file() && Path::new(&name).extension().is_some_and(|e| e == "md") {
            out.push((path, entry.path()));
        }
    }
}

/// Removes empty folders below `dir`, `dir` itself stays.
fn prune(dir: &Path) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            prune(&entry.path());
            // fails while the folder holds something, which is the point
            let _ = fs::remove_dir(entry.path());
        }
    }
}

/// Writes `files` below `root` and removes the other Markdown files there.
fn write_files(root: &Path, files: &[BackupFile]) -> Result<(), AppError> {
    let wanted: HashSet<&str> = files.iter().map(|file| file.path.as_str()).collect();
    let mut present = Vec::new();
    walk(root, "", &mut present);
    for (path, full) in present {
        if !wanted.contains(path.as_str()) {
            fs::remove_file(&full).map_err(AppError::internal)?;
        }
    }
    for file in files {
        if !below_root(&file.path) {
            return Err(refused(format!(
                "the file path {} is not usable",
                file.path
            )));
        }
        let full = root.join(&file.path);
        if fs::read_to_string(&full).is_ok_and(|text| text == file.text) {
            continue;
        }
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(AppError::internal)?;
        }
        fs::write(&full, &file.text).map_err(AppError::internal)?;
    }
    prune(root);
    Ok(())
}

#[async_trait]
impl BackupFolder for LocalMemoryBackup {
    async fn check(&self, folder: &str) -> Result<(), AppError> {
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

    async fn sync(&self, folder: &str, files: Vec<BackupFile>) -> Result<Synced, AppError> {
        let path = PathBuf::from(folder);
        let existing = path.clone();
        let repo = blocking(move || {
            fs::create_dir_all(&existing).map_err(AppError::internal)?;
            Ok::<bool, AppError>(existing.join(".git").exists())
        })
        .await??;
        if !repo {
            git(&path, &["init"], LOCAL_LIMIT).await?;
        }
        let root = path.join(BACKUP_ROOT);
        blocking(move || write_files(&root, &files)).await??;
        git(&path, &["add", "-A", "--", BACKUP_ROOT], LOCAL_LIMIT).await?;
        let staged = git_output(
            &path,
            &["diff", "--cached", "--quiet", "--", BACKUP_ROOT],
            LOCAL_LIMIT,
        )
        .await?;
        let committed = match staged.status.code() {
            Some(0) => false,
            Some(1) => {
                // only the backup folder is committed, whatever else is staged
                let name = format!("user.name={COMMIT_NAME}");
                let email = format!("user.email={COMMIT_EMAIL}");
                git_as_backup(
                    &path,
                    &[
                        "-c",
                        &name,
                        "-c",
                        &email,
                        "-c",
                        "commit.gpgsign=false",
                        "commit",
                        "-m",
                        COMMIT_MESSAGE,
                        "--only",
                        "--",
                        BACKUP_ROOT,
                    ],
                )
                .await?;
                true
            }
            _ => {
                return Err(git_failed(
                    &["diff", "--cached", "--quiet"],
                    &text_of(&staged.stderr),
                ));
            }
        };
        let commit = git_output(
            &path,
            &["log", "-1", "--format=%H", "--", BACKUP_ROOT],
            LOCAL_LIMIT,
        )
        .await?;
        let hash = text_of(&commit.stdout);
        Ok(Synced {
            committed,
            commit: (commit.status.success() && !hash.is_empty()).then_some(hash),
        })
    }

    async fn push(&self, folder: &str, remote: &str) -> Result<String, AppError> {
        let path = PathBuf::from(folder);
        git(&path, &["push", "--", remote, "HEAD"], PUSH_LIMIT).await?;
        git(&path, &["rev-parse", "HEAD"], LOCAL_LIMIT).await
    }

    async fn read(&self, folder: &str) -> Result<Vec<BackupFile>, AppError> {
        let root = PathBuf::from(folder).join(BACKUP_ROOT);
        blocking(move || {
            let mut found = Vec::new();
            walk(&root, "", &mut found);
            found.sort();
            let mut files = Vec::new();
            for (path, full) in found.into_iter().take(FILES_MAX) {
                let small = fs::metadata(&full).is_ok_and(|meta| meta.len() <= FILE_MAX as u64);
                if let (true, Ok(text)) = (small, fs::read_to_string(&full)) {
                    files.push(BackupFile { path, text });
                }
            }
            files
        })
        .await
    }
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

    #[tokio::test]
    async fn a_new_folder_becomes_a_repository_with_one_commit_per_change() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("backup");
        let name = folder.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        backup.check(&name).await.unwrap();
        let first = backup
            .sync(
                &name,
                vec![file("General/a-1.md", "one"), file("ARC/b-2.md", "two")],
            )
            .await
            .unwrap();
        assert!(first.committed);
        let hash = first.commit.clone().unwrap();
        assert_eq!(hash, git_ok(&folder, &["rev-parse", "HEAD"]));
        assert_eq!(
            git_ok(&folder, &["log", "-1", "--format=%an <%ae>|%s"]),
            format!("{COMMIT_NAME} <{COMMIT_EMAIL}>|{COMMIT_MESSAGE}")
        );
        let same = backup
            .sync(
                &name,
                vec![file("General/a-1.md", "one"), file("ARC/b-2.md", "two")],
            )
            .await
            .unwrap();
        assert!(!same.committed);
        assert_eq!(same.commit.as_deref(), Some(hash.as_str()));
        let gone = backup
            .sync(&name, vec![file("General/a-1.md", "uno")])
            .await
            .unwrap();
        assert!(gone.committed);
        assert!(!folder.join(BACKUP_ROOT).join("ARC").exists());
        assert_eq!(git_ok(&folder, &["rev-list", "--count", "HEAD"]), "2");
        assert_eq!(
            backup.read(&name).await.unwrap(),
            vec![file("General/a-1.md", "uno")]
        );
        backup.check(&name).await.unwrap();
    }

    #[tokio::test]
    async fn the_rest_of_the_repository_is_neither_committed_nor_touched() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().to_path_buf();
        let name = folder.to_string_lossy().into_owned();
        git_ok(&folder, &["init"]);
        fs::write(folder.join("notes.txt"), "mine").unwrap();
        fs::write(folder.join("staged.txt"), "staged").unwrap();
        git_ok(&folder, &["add", "staged.txt"]);
        fs::create_dir_all(folder.join(BACKUP_ROOT)).unwrap();
        fs::write(folder.join(BACKUP_ROOT).join("keep.txt"), "not markdown").unwrap();
        fs::write(folder.join(BACKUP_ROOT).join("old.md"), "stale").unwrap();
        let synced = LocalMemoryBackup
            .sync(&name, vec![file("General/a-1.md", "one")])
            .await
            .unwrap();
        assert!(synced.committed);
        let committed = git_ok(&folder, &["show", "--name-only", "--format=", "HEAD"]);
        assert_eq!(
            committed.lines().collect::<Vec<_>>(),
            vec![
                "nullradix-memory/General/a-1.md",
                "nullradix-memory/keep.txt"
            ]
        );
        assert_eq!(
            fs::read_to_string(folder.join("notes.txt")).unwrap(),
            "mine"
        );
        assert!(!folder.join(BACKUP_ROOT).join("old.md").exists());
        assert!(git_ok(&folder, &["status", "--short"]).contains("A  staged.txt"));
    }

    #[tokio::test]
    async fn folders_that_cannot_hold_a_backup_are_refused() {
        let temp = tempfile::tempdir().unwrap();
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
    }

    #[tokio::test]
    async fn a_push_goes_to_the_named_remote_and_a_missing_one_fails() {
        let temp = tempfile::tempdir().unwrap();
        let bare = temp.path().join("remote.git");
        fs::create_dir_all(&bare).unwrap();
        git_ok(&bare, &["init", "--bare"]);
        let folder = temp.path().join("work");
        let name = folder.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        let synced = backup
            .sync(&name, vec![file("General/a-1.md", "one")])
            .await
            .unwrap();
        assert!(backup.push(&name, "origin").await.is_err());
        git_ok(
            &folder,
            &["remote", "add", "origin", &bare.to_string_lossy()],
        );
        let pushed = backup.push(&name, "origin").await.unwrap();
        assert_eq!(Some(pushed), synced.commit);
        let on_remote = git_ok(&bare, &["rev-list", "--all", "--count"]);
        assert_eq!(on_remote, "1");
    }
}
