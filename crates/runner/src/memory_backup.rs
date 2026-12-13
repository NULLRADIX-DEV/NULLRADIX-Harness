//! The folder of the memory backup and its git, on this machine; the backup is a branch of its own.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use std::time::Duration;
use tokio::io::AsyncWriteExt;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::memory::{
    BACKUP_BRANCH, BackupFile, BackupFolder, COMMIT_EMAIL, COMMIT_MESSAGE, COMMIT_NAME, FILE_MAX,
    FILES_MAX, PUSH_REJECTED, Synced,
};
use nullradix_app::worktrees::git_failed;

use crate::git::path_key;

/// How long a local git call may take; a push gets longer.
const LOCAL_LIMIT: Duration = Duration::from_secs(120);
const PUSH_LIMIT: Duration = Duration::from_secs(180);
/// Most bytes of files one import reads from the branch.
const READ_MAX: u64 = 64 * 1024 * 1024;
/// A folder inside the git directory that holds the temporary tree and index of one backup.
const WORK_DIR: &str = "nullradix-memory-work";

/// Runs the backup folder with the git of this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalMemoryBackup;

fn branch_ref() -> String {
    format!("refs/heads/{BACKUP_BRANCH}")
}

fn tracking_ref(remote: &str) -> String {
    format!("refs/remotes/{remote}/{BACKUP_BRANCH}")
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
    command
        .args([
            "-c",
            "core.longpaths=true",
            "-c",
            "core.hooksPath=nullradix-no-hooks",
        ])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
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

/// Brings the branch of the remote into the tracking reference; whether it worked.
async fn fetch(cwd: &Path, remote: &str) -> Result<(), AppError> {
    let spec = format!("+{}:{}", branch_ref(), tracking_ref(remote));
    git_with(
        cwd,
        &[
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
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
        remote: Option<&str>,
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
        let head = git_output(
            &path,
            &["symbolic-ref", "--quiet", "HEAD"],
            LOCAL_LIMIT,
            &[],
        )
        .await?;
        if text_of(&head.stdout) == branch_ref() {
            return Err(refused(format!(
                "the branch {BACKUP_BRANCH} is checked out in the folder; check out another branch"
            )));
        }
        let local = commit_of(&path, &branch_ref()).await?;
        let mut parent = local.clone();
        if let Some(remote) = remote {
            // a remote that is away is no reason to stop backing up
            if let Err(error) = fetch(&path, remote).await {
                tracing::warn!(%error, "cannot fetch the memory backup branch");
            }
            if let Some(tracked) = commit_of(&path, &tracking_ref(remote)).await? {
                let ahead = match &local {
                    None => true,
                    Some(local) if *local == tracked => false,
                    Some(local) => {
                        let args = [
                            "merge-base",
                            "--is-ancestor",
                            local.as_str(),
                            tracked.as_str(),
                        ];
                        git_output(&path, &args, LOCAL_LIMIT, &[])
                            .await?
                            .status
                            .success()
                    }
                };
                if ahead {
                    parent = Some(tracked);
                }
            }
        }
        if parent.is_none() && files.is_empty() {
            return Ok(Synced::default());
        }
        let tree = write_tree_object(&gitdir, files).await?;
        let old = local.as_deref().unwrap_or("");
        if let Some(parent) = &parent {
            let same = git(&path, &["rev-parse", &format!("{parent}^{{tree}}")]).await? == tree;
            if same {
                if local.as_deref() != Some(parent.as_str()) {
                    git(&path, &["update-ref", &branch_ref(), parent, old]).await?;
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
        if let Some(parent) = &parent {
            args.extend(["-p", parent.as_str()]);
        }
        args.extend(["-m", COMMIT_MESSAGE]);
        let commit = git_with(&path, &args, LOCAL_LIMIT, &env).await?;
        git(&path, &["update-ref", &branch_ref(), &commit, old]).await?;
        Ok(Synced {
            committed: true,
            commit: Some(commit),
        })
    }

    async fn push(&self, folder: &str, remote: &str) -> Result<String, AppError> {
        let path = PathBuf::from(folder);
        let spec = format!("{}:{}", branch_ref(), branch_ref());
        let args = ["push", "--no-verify", "--", remote, spec.as_str()];
        let output = git_output(&path, &args, PUSH_LIMIT, &[]).await?;
        if !output.status.success() {
            let error = failure(&args, &output);
            let stderr = text_of(&output.stderr);
            let rejected = stderr.contains("non-fast-forward") || stderr.contains("fetch first");
            return Err(if rejected {
                AppError::bad_gateway(
                    PUSH_REJECTED,
                    format!(
                        "the remote has commits of the branch {BACKUP_BRANCH} this PC lacks, \
                         probably from another PC; import them first: {}",
                        error.message()
                    ),
                )
            } else {
                error
            });
        }
        git(&path, &["rev-parse", &branch_ref()]).await
    }

    async fn read(&self, folder: &str, remote: &str) -> Result<Vec<BackupFile>, AppError> {
        let path = PathBuf::from(folder);
        let fetched = fetch(&path, remote).await;
        let tracked = tracking_ref(remote);
        let reference = if commit_of(&path, &tracked).await?.is_some() {
            tracked
        } else if commit_of(&path, &branch_ref()).await?.is_some() {
            branch_ref()
        } else {
            return Err(match fetched {
                Err(error) => error,
                Ok(()) => refused(format!("the branch {BACKUP_BRANCH} does not exist yet")),
            });
        };
        let listing = git_output(
            &path,
            &["ls-tree", "-r", "-l", "-z", &reference],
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

    #[tokio::test]
    async fn a_new_folder_becomes_a_repository_with_one_commit_per_change() {
        let temp = nullradix_testkit::tempdir();
        let folder = temp.path().join("backup");
        let name = folder.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        backup.check(&name).await.unwrap();
        let none = backup.sync(&name, None, Vec::new()).await.unwrap();
        assert_eq!(none, Synced::default());
        let first = backup
            .sync(
                &name,
                None,
                vec![file("General/a-1.md", "one"), file("ARC/b-2.md", "two")],
            )
            .await
            .unwrap();
        assert!(first.committed);
        let hash = first.commit.clone().unwrap();
        assert_eq!(hash, git_ok(&folder, &["rev-parse", BACKUP_BRANCH]));
        assert_eq!(
            git_ok(
                &folder,
                &["log", "-1", "--format=%an <%ae>|%cn|%s", BACKUP_BRANCH]
            ),
            format!("{COMMIT_NAME} <{COMMIT_EMAIL}>|{COMMIT_NAME}|{COMMIT_MESSAGE}")
        );
        assert_eq!(
            names(&folder, BACKUP_BRANCH),
            ["ARC/b-2.md", "General/a-1.md"]
        );
        let same = backup
            .sync(
                &name,
                None,
                vec![file("General/a-1.md", "one"), file("ARC/b-2.md", "two")],
            )
            .await
            .unwrap();
        assert!(!same.committed);
        assert_eq!(same.commit.as_deref(), Some(hash.as_str()));
        let gone = backup
            .sync(&name, None, vec![file("General/a-1.md", "uno")])
            .await
            .unwrap();
        assert!(gone.committed);
        assert_eq!(names(&folder, BACKUP_BRANCH), ["General/a-1.md"]);
        assert_eq!(
            git_ok(&folder, &["rev-list", "--count", BACKUP_BRANCH]),
            "2"
        );
        assert_eq!(
            backup.read(&name, "origin").await.unwrap(),
            vec![file("General/a-1.md", "uno")]
        );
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
            .sync(&name, None, vec![file("General/a-1.md", "one")])
            .await
            .unwrap();
        assert!(synced.committed);
        backup.push(&name, "origin").await.unwrap();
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
            "refs/heads/nullradix-memory"
        );
    }

    #[tokio::test]
    async fn the_branch_cannot_be_written_while_it_is_checked_out() {
        let temp = nullradix_testkit::tempdir();
        let folder = temp.path().to_path_buf();
        let name = folder.to_string_lossy().into_owned();
        git_ok(&folder, &["init", "-b", BACKUP_BRANCH]);
        let error = LocalMemoryBackup
            .sync(&name, None, vec![file("General/a-1.md", "one")])
            .await
            .unwrap_err();
        assert_eq!(error.code(), "memory-backup-invalid");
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
            .sync(&gone, None, vec![file("General/a-1.md", "one")])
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
            .sync(&name, None, vec![file("General/a-1.md", "one")])
            .await
            .unwrap();
        assert!(backup.push(&name, "origin").await.is_err());
        git_ok(
            &folder,
            &["remote", "add", "origin", &remote.to_string_lossy()],
        );
        let pushed = backup.push(&name, "origin").await.unwrap();
        assert_eq!(Some(pushed), synced.commit);
        assert_eq!(names(&remote, BACKUP_BRANCH), ["General/a-1.md"]);
    }

    #[tokio::test]
    async fn a_second_pc_builds_on_the_remote_and_a_diverged_push_is_told_apart() {
        let temp = nullradix_testkit::tempdir();
        let remote = bare(temp.path());
        let url = remote.to_string_lossy().into_owned();
        let backup = LocalMemoryBackup;
        let first = temp.path().join("first");
        let first_name = first.to_string_lossy().into_owned();
        backup
            .sync(&first_name, None, vec![file("General/a-1.md", "one")])
            .await
            .unwrap();
        git_ok(&first, &["remote", "add", "origin", &url]);
        backup.push(&first_name, "origin").await.unwrap();
        // the other PC imports from the remote branch without a checkout
        let second = temp.path().join("second");
        let second_name = second.to_string_lossy().into_owned();
        fs::create_dir_all(&second).unwrap();
        git_ok(&second, &["init"]);
        git_ok(&second, &["remote", "add", "origin", &url]);
        assert_eq!(
            backup.read(&second_name, "origin").await.unwrap(),
            vec![file("General/a-1.md", "one")]
        );
        assert!(!second.join("General").exists());
        // its own backup builds on the commit of the remote and pushes fast forward
        let next = backup
            .sync(
                &second_name,
                Some("origin"),
                vec![file("General/a-1.md", "one"), file("General/b-2.md", "two")],
            )
            .await
            .unwrap();
        assert_eq!(
            git_ok(&second, &["rev-list", "--count", BACKUP_BRANCH]),
            "2"
        );
        backup.push(&second_name, "origin").await.unwrap();
        assert_eq!(
            Some(git_ok(&remote, &["rev-parse", BACKUP_BRANCH])),
            next.commit
        );
        // the first PC changes without having fetched: its push is rejected
        backup
            .sync(&first_name, None, vec![file("General/c-3.md", "three")])
            .await
            .unwrap();
        let error = backup.push(&first_name, "origin").await.unwrap_err();
        assert_eq!(error.code(), PUSH_REJECTED);
    }
}
