//! Detached worktrees of research and plan runs; removed only at their expected place.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::dispatch::detached::{
    DetachedCreate, DetachedCreated, DetachedPurpose, DetachedRemove, DetachedRemoved,
    DetachedWorktreePort, detached_path, detached_ref_invalid, detached_ref_valid,
    detached_subject,
};

use nullradix_domain::NetworkShares;

use crate::cleanup::{blocking, remove_links};
use crate::entries::{drop_entry, entry_at, held_by_stale, stale_holder};
use crate::git::local_key;
use crate::worktree::{LONG_PATHS, attempt, ensure_long_paths, exists, git};

/// Runs git on this machine for detached worktrees.
#[derive(Debug, Clone)]
pub struct LocalDetached {
    plugin: Option<String>,
    shares: NetworkShares,
}

impl LocalDetached {
    /// Worktrees get the plugin with this id switched on; `None` leaves them alone.
    #[must_use]
    pub fn new(plugin: Option<String>) -> Self {
        Self {
            plugin,
            shares: NetworkShares::default(),
        }
    }

    /// Lets checkouts on these hosts be used.
    #[must_use]
    pub fn with_network_shares(mut self, shares: NetworkShares) -> Self {
        self.shares = shares;
        self
    }
}

/// Whether `path` is exactly where the worktree of its subject lies beside `root`.
async fn own_place(root: &str, purpose: DetachedPurpose, path: &str) -> Result<bool, AppError> {
    let Some(subject) = detached_subject(purpose, path) else {
        return Ok(false);
    };
    let expected = detached_path(root, purpose, &subject);
    let path = path.to_owned();
    blocking(move || local_key(Path::new(&path)) == local_key(Path::new(&expected))).await
}

/// What a builder folder holds that no commit has, with its branch; none when it is clean.
async fn unsaved_work(folder: &Path) -> Result<Option<String>, AppError> {
    let status = attempt(
        folder,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--untracked-files=all",
        ],
    )
    .await?;
    // a folder git cannot read is kept as well: nothing is known of what is in it
    let Some(text) = status else {
        return Ok(Some(String::from(
            "the status of the folder could not be read, so it is kept",
        )));
    };
    if text.is_empty() {
        return Ok(None);
    }
    let branch = attempt(folder, &["branch", "--show-current"])
        .await?
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| String::from("no branch"));
    Ok(Some(format!(
        "uncommitted or untracked changes are kept (branch {branch})"
    )))
}

async fn remove(request: &DetachedRemove) -> Result<DetachedRemoved, AppError> {
    let label = request.purpose.label();
    if !own_place(&request.root, request.purpose, &request.path).await? {
        return Ok(DetachedRemoved::Kept(format!(
            "{} is not a {label} - not removed",
            request.path
        )));
    }
    let folder = PathBuf::from(&request.path);
    let present = exists(folder.clone()).await?;
    if present
        && request.purpose == DetachedPurpose::Build
        && let Some(why) = unsaved_work(&folder).await?
    {
        return Ok(DetachedRemoved::Kept(why));
    }
    if present {
        // links go first, as git could follow a junction and delete what it points to
        let links = blocking(move || remove_links(&folder)).await?;
        if !links.is_empty() {
            let names: Vec<String> = links
                .iter()
                .map(|link| link.to_string_lossy().into_owned())
                .collect();
            return Ok(DetachedRemoved::Kept(format!(
                "{label} {} not removed: its links could not be removed ({})",
                request.path,
                names.join(", ")
            )));
        }
    }
    let root = Path::new(&request.root);
    // git drops the entry of a missing folder with it, and only this entry, spelled as git has it
    let listed = entry_at(root, &request.path).await?;
    let spelled = listed
        .as_ref()
        .map_or(request.path.as_str(), |entry| entry.path.as_str());
    let args: &[&str] = if present {
        &["worktree", "remove", "--force", spelled]
    } else {
        &["worktree", "remove", spelled]
    };
    match git(root, args).await {
        Ok(_) => Ok(DetachedRemoved::Removed),
        Err(error) => {
            let still_listed = entry_at(root, &request.path).await?.is_some();
            if still_listed || exists(PathBuf::from(&request.path)).await? {
                Ok(DetachedRemoved::Kept(format!(
                    "{label} {} not removed: {}",
                    request.path,
                    error.message()
                )))
            } else {
                Ok(DetachedRemoved::Removed)
            }
        }
    }
}

#[async_trait]
impl DetachedWorktreePort for LocalDetached {
    async fn create(&self, request: &DetachedCreate) -> Result<DetachedCreated, AppError> {
        crate::git::refuse_networks(&self.shares, &[&request.root])?;
        if !detached_ref_valid(&request.at) {
            return Err(detached_ref_invalid(&request.at));
        }
        let path = detached_path(&request.root, request.purpose, &request.subject);
        if exists(PathBuf::from(&path)).await? {
            let cleared = remove(&DetachedRemove {
                root: request.root.clone(),
                purpose: request.purpose,
                path: path.clone(),
            })
            .await?;
            if let DetachedRemoved::Kept(reason) = cleared {
                return Ok(DetachedCreated::Busy { path, reason });
            }
            if exists(PathBuf::from(&path)).await? {
                let reason = String::from("the folder is still there after its removal");
                return Ok(DetachedCreated::Busy { path, reason });
            }
        }
        let root = Path::new(&request.root);
        // a folder deleted by hand leaves our own entry, which would hold its branch
        if !drop_entry(root, &path).await? {
            let reason = String::from("git still lists the entry of a missing folder");
            return Ok(DetachedCreated::Busy { path, reason });
        }
        if let Some(branch) = request.branch.as_deref()
            && let Some(entry) = stale_holder(root, branch, &path).await?
        {
            return Err(held_by_stale(branch, &entry));
        }
        let long_paths_enabled = ensure_long_paths(root, cfg!(windows)).await?;
        let mut args: Vec<&str> = LONG_PATHS.to_vec();
        match (&request.branch, request.existing) {
            (Some(branch), true) => args.extend(["worktree", "add", &path, branch]),
            (Some(branch), false) => {
                args.extend(["worktree", "add", "-B", branch, &path, &request.at]);
            }
            (None, _) => args.extend(["worktree", "add", "--detach", &path, &request.at]),
        }
        git(root, &args).await?;
        crate::plugin::enable(Path::new(&path), self.plugin.as_deref()).await;
        Ok(DetachedCreated::Created {
            path,
            long_paths_enabled,
        })
    }

    async fn remove(&self, request: &DetachedRemove) -> Result<DetachedRemoved, AppError> {
        crate::git::refuse_networks(&self.shares, &[&request.root, &request.path])?;
        remove(request).await
    }

    async fn list(&self, root: &str, purpose: DetachedPurpose) -> Result<Vec<String>, AppError> {
        self.listed(root, purpose, true).await
    }

    async fn list_missing(
        &self,
        root: &str,
        purpose: DetachedPurpose,
    ) -> Result<Vec<String>, AppError> {
        self.listed(root, purpose, false).await
    }
}

impl LocalDetached {
    /// Our own entries of git's list, whose folder is there or is gone.
    async fn listed(
        &self,
        root: &str,
        purpose: DetachedPurpose,
        present: bool,
    ) -> Result<Vec<String>, AppError> {
        crate::git::refuse_networks(&self.shares, &[root])?;
        let Some(list) = attempt(Path::new(root), &["worktree", "list", "--porcelain"]).await?
        else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        for path in list
            .lines()
            .filter_map(|line| line.trim_end_matches('\r').strip_prefix("worktree "))
        {
            if own_place(root, purpose, path).await?
                && exists(PathBuf::from(path)).await? == present
                && let Some(subject) = detached_subject(purpose, path)
            {
                // our own spelling, as the runs carry it; git writes the real path of a link
                found.push(detached_path(root, purpose, &subject));
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::{Command, Stdio};

    use super::*;

    fn git_sync(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn text(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    fn keys(paths: &[String]) -> Vec<String> {
        paths
            .iter()
            .map(|path| local_key(Path::new(path)))
            .collect()
    }

    fn repository(dir: &Path) -> PathBuf {
        let root = dir.join("arches");
        fs::create_dir_all(&root).unwrap();
        git_sync(&root, &["init", "-q", "-b", "main"]);
        git_sync(&root, &["commit", "-q", "--allow-empty", "-m", "one"]);
        root
    }

    fn create(root: &Path, subject: &str, at: &str) -> DetachedCreate {
        DetachedCreate {
            root: text(root),
            purpose: DetachedPurpose::Research,
            subject: subject.to_owned(),
            at: at.to_owned(),
            branch: None,
            existing: false,
        }
    }

    fn created_path(created: DetachedCreated) -> String {
        match created {
            DetachedCreated::Created { path, .. } => path,
            DetachedCreated::Busy { path, .. } => panic!("busy: {path}"),
        }
    }

    #[tokio::test]
    async fn a_detached_worktree_has_the_plugin_and_stays_clean() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let at = git_sync(&root, &["rev-parse", "HEAD"]);
        let created = LocalDetached::new(Some(crate::plugin::tests::ID.to_owned()))
            .create(&create(&root, "ARC-Q0009", &at))
            .await
            .unwrap();
        crate::plugin::tests::assert_enabled(Path::new(&created_path(created)));
    }

    #[tokio::test]
    async fn adds_a_detached_folder_beside_the_checkout_and_removes_only_it() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let first = git_sync(&root, &["rev-parse", "HEAD"]);
        git_sync(&root, &["commit", "-q", "--allow-empty", "-m", "two"]);
        let created = LocalDetached::new(None)
            .create(&create(&root, "ARC-Q0007", &first))
            .await
            .unwrap();
        let path = created_path(created);
        assert_eq!(
            path,
            text(
                &dir.path()
                    .join("arches-worktrees")
                    .join("research-ARC-Q0007")
            )
        );
        let folder = PathBuf::from(&path);
        assert_eq!(git_sync(&folder, &["rev-parse", "HEAD"]), first);
        assert_eq!(git_sync(&folder, &["branch", "--show-current"]), "");
        assert!(!git_sync(&root, &["branch", "--list"]).contains("research"));
        fs::write(folder.join("research.json"), "{}").unwrap();
        let listed = LocalDetached::new(None)
            .list(&text(&root), DetachedPurpose::Research)
            .await
            .unwrap();
        assert_eq!(keys(&listed), keys(std::slice::from_ref(&path)));
        let removed = LocalDetached::new(None)
            .remove(&DetachedRemove {
                root: text(&root),
                purpose: DetachedPurpose::Research,
                path: path.clone(),
            })
            .await
            .unwrap();
        assert_eq!(removed, DetachedRemoved::Removed);
        assert!(!folder.exists());
        assert!(!git_sync(&root, &["worktree", "list"]).contains("research-ARC-Q0007"));
        assert!(root.exists());
    }

    #[tokio::test]
    async fn a_rest_of_an_earlier_run_is_replaced() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let first = created_path(
            LocalDetached::new(None)
                .create(&create(&root, "ARC-Q0001", "HEAD"))
                .await
                .unwrap(),
        );
        fs::write(Path::new(&first).join("research.json"), "old").unwrap();
        let second = created_path(
            LocalDetached::new(None)
                .create(&create(&root, "ARC-Q0001", "HEAD"))
                .await
                .unwrap(),
        );
        assert_eq!(second, first);
        assert!(!Path::new(&second).join("research.json").exists());
    }

    #[tokio::test]
    async fn a_folder_that_is_not_a_worktree_stays_and_is_reported_busy() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let place = dir
            .path()
            .join("arches-worktrees")
            .join("research-ARC-Q0002");
        fs::create_dir_all(&place).unwrap();
        fs::write(place.join("mine.txt"), "keep").unwrap();
        let created = LocalDetached::new(None)
            .create(&create(&root, "ARC-Q0002", "HEAD"))
            .await
            .unwrap();
        let DetachedCreated::Busy { reason, .. } = created else {
            panic!("not busy: {created:?}");
        };
        assert_ne!(reason, "");
        assert!(place.join("mine.txt").exists());
    }

    #[tokio::test]
    async fn folders_outside_the_expected_place_are_never_removed() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let remove = |path: String| DetachedRemove {
            root: text(&root),
            purpose: DetachedPurpose::Research,
            path,
        };
        let other = dir.path().join("other");
        let elsewhere = dir.path().join("research-ARC-Q0003");
        let wrong_prefix = dir.path().join("arches-worktrees").join("plan-ARC-7");
        for folder in [&other, &elsewhere, &wrong_prefix] {
            fs::create_dir_all(folder).unwrap();
            let kept = LocalDetached::new(None)
                .remove(&remove(text(folder)))
                .await
                .unwrap();
            assert!(matches!(kept, DetachedRemoved::Kept(_)), "{folder:?}");
            assert!(folder.exists());
        }
        let main = LocalDetached::new(None)
            .remove(&remove(text(&root)))
            .await
            .unwrap();
        assert!(matches!(main, DetachedRemoved::Kept(_)));
        assert!(root.join(".git").exists());
    }

    #[tokio::test]
    async fn a_missing_folder_counts_as_removed_and_its_entry_is_pruned() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let path = created_path(
            LocalDetached::new(None)
                .create(&create(&root, "ARC-Q0004", "HEAD"))
                .await
                .unwrap(),
        );
        fs::remove_dir_all(&path).unwrap();
        let removed = LocalDetached::new(None)
            .remove(&DetachedRemove {
                root: text(&root),
                purpose: DetachedPurpose::Research,
                path,
            })
            .await
            .unwrap();
        assert_eq!(removed, DetachedRemoved::Removed);
        assert!(!git_sync(&root, &["worktree", "list"]).contains("research-ARC-Q0004"));
    }

    #[tokio::test]
    async fn a_ref_that_looks_like_an_option_is_refused_before_git_runs() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let error = LocalDetached::new(None)
            .create(&create(&root, "ARC-Q0005", "--orphan"))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "git-ref-invalid");
        assert!(!dir.path().join("arches-worktrees").exists());
    }

    #[tokio::test]
    async fn a_ref_that_does_not_exist_fails_and_leaves_no_folder() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let error = LocalDetached::new(None)
            .create(&create(&root, "ARC-Q0006", "nope"))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "git-failed");
        assert!(
            !dir.path()
                .join("arches-worktrees")
                .join("research-ARC-Q0006")
                .exists()
        );
    }

    #[tokio::test]
    async fn a_build_folder_starts_a_branch_at_the_commit_and_removal_keeps_it() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let at = git_sync(&root, &["rev-parse", "HEAD"]);
        let port = LocalDetached::new(None);
        let request = DetachedCreate {
            purpose: DetachedPurpose::Build,
            branch: Some(String::from("team/ARC-1/1")),
            ..create(&root, "ARC-1-1", &at)
        };
        let path = created_path(port.create(&request).await.unwrap());
        assert!(path.ends_with("build-ARC-1-1"), "{path}");
        let folder = Path::new(&path);
        assert_eq!(
            git_sync(folder, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "team/ARC-1/1"
        );
        assert_eq!(git_sync(folder, &["rev-parse", "HEAD"]), at);
        let removed = port
            .remove(&DetachedRemove {
                root: text(&root),
                purpose: DetachedPurpose::Build,
                path: path.clone(),
            })
            .await
            .unwrap();
        assert_eq!(removed, DetachedRemoved::Removed);
        assert!(!folder.exists());
        // the branch is no folder: it stays for a person to merge or delete
        assert!(git_sync(&root, &["branch", "--list", "team/ARC-1/1"]).contains("team/ARC-1/1"));
    }

    #[tokio::test]
    async fn an_existing_branch_is_checked_out_as_it_is_and_a_deleted_folder_is_not_listed() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let at = git_sync(&root, &["rev-parse", "HEAD"]);
        let port = LocalDetached::new(None);
        let request = DetachedCreate {
            purpose: DetachedPurpose::Build,
            branch: Some(String::from("team/ARC-1/1")),
            ..create(&root, "ARC-1-1", &at)
        };
        let path = created_path(port.create(&request).await.unwrap());
        fs::write(Path::new(&path).join("work.txt"), "work\n").unwrap();
        git_sync(Path::new(&path), &["add", "work.txt"]);
        git_sync(Path::new(&path), &["commit", "-q", "-m", "work"]);
        let tip = git_sync(Path::new(&path), &["rev-parse", "HEAD"]);
        // the folder is deleted by hand: it is no kept folder
        fs::remove_dir_all(&path).unwrap();
        let listed = port
            .list(&text(&root), DetachedPurpose::Build)
            .await
            .unwrap();
        assert!(listed.is_empty(), "{listed:?}");
        // the filter alone hides it: listing prunes no entry, not even a foreign one
        let foreign = dir.path().join("foreign");
        git_sync(
            &root,
            &["worktree", "add", "-q", "--detach", &text(&foreign), &at],
        );
        fs::remove_dir_all(&foreign).unwrap();
        let _ = port
            .list(&text(&root), DetachedPurpose::Build)
            .await
            .unwrap();
        let entries = git_sync(&root, &["worktree", "list", "--porcelain"]);
        assert!(entries.contains("foreign"), "{entries}");
        assert!(entries.contains("build-ARC-1-1"), "{entries}");
        // an existing branch comes back with its commits, a reset one would not
        let again = DetachedCreate {
            existing: true,
            ..request.clone()
        };
        let path = created_path(port.create(&again).await.unwrap());
        assert_eq!(git_sync(Path::new(&path), &["rev-parse", "HEAD"]), tip);
        assert_ne!(tip, at);
        let entries = git_sync(&root, &["worktree", "list", "--porcelain"]);
        assert!(entries.contains("foreign"), "{entries}");
        // removing our own folder drops our entry and leaves the foreign one
        let removed = port
            .remove(&DetachedRemove {
                root: text(&root),
                purpose: DetachedPurpose::Build,
                path: path.clone(),
            })
            .await
            .unwrap();
        assert_eq!(removed, DetachedRemoved::Removed);
        let entries = git_sync(&root, &["worktree", "list", "--porcelain"]);
        assert!(
            entries.contains("foreign") && !entries.contains("build-ARC-1-1"),
            "{entries}"
        );
    }

    #[tokio::test]
    async fn a_build_folder_with_unsaved_work_is_kept_and_a_clean_one_is_removed() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let at = git_sync(&root, &["rev-parse", "HEAD"]);
        let port = LocalDetached::new(None);
        let request = DetachedCreate {
            purpose: DetachedPurpose::Build,
            branch: Some(String::from("team/ARC-1/1")),
            ..create(&root, "ARC-1-1", &at)
        };
        let path = created_path(port.create(&request).await.unwrap());
        let remove = DetachedRemove {
            root: text(&root),
            purpose: DetachedPurpose::Build,
            path: path.clone(),
        };
        for name in ["untracked.txt", "tracked.txt"] {
            fs::write(Path::new(&path).join(name), "work\n").unwrap();
        }
        git_sync(Path::new(&path), &["add", "tracked.txt"]);
        let kept = port.remove(&remove).await.unwrap();
        let DetachedRemoved::Kept(reason) = kept else {
            panic!("a dirty folder was removed");
        };
        assert!(reason.contains("team/ARC-1/1"), "{reason}");
        assert!(Path::new(&path).join("untracked.txt").is_file());
        // committed and clean, it goes
        git_sync(Path::new(&path), &["add", "untracked.txt"]);
        git_sync(Path::new(&path), &["commit", "-q", "-m", "work"]);
        assert_eq!(
            port.remove(&remove).await.unwrap(),
            DetachedRemoved::Removed
        );
        assert!(!Path::new(&path).exists());
    }

    #[tokio::test]
    async fn an_existing_branch_held_by_a_foreign_stale_entry_is_named() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let at = git_sync(&root, &["rev-parse", "HEAD"]);
        git_sync(&root, &["branch", "team/ARC-2/1", &at]);
        let foreign = dir.path().join("foreign");
        git_sync(
            &root,
            &["worktree", "add", "-q", &text(&foreign), "team/ARC-2/1"],
        );
        fs::remove_dir_all(&foreign).unwrap();
        let request = DetachedCreate {
            purpose: DetachedPurpose::Build,
            branch: Some(String::from("team/ARC-2/1")),
            existing: true,
            ..create(&root, "ARC-2-1", &at)
        };
        let error = LocalDetached::new(None)
            .create(&request)
            .await
            .map(|_| ())
            .unwrap_err();
        assert_eq!(error.code(), "worktree-branch-held");
        assert!(error.message().contains("foreign"), "{}", error.message());
        let entries = git_sync(&root, &["worktree", "list", "--porcelain"]);
        assert!(entries.contains("foreign"), "{entries}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_root_reached_through_a_link_still_frees_our_entry() {
        let dir = nullradix_testkit::tempdir();
        let real = dir.path().join("real");
        fs::create_dir_all(&real).unwrap();
        let root = repository(&real);
        let at = git_sync(&root, &["rev-parse", "HEAD"]);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let linked = link.join("arches");
        let port = LocalDetached::new(None);
        let request = DetachedCreate {
            purpose: DetachedPurpose::Build,
            branch: Some(String::from("team/ARC-1/1")),
            ..create(&root, "ARC-1-1", &at)
        };
        let path = created_path(port.create(&request).await.unwrap());
        fs::remove_dir_all(&path).unwrap();
        // the same checkout through its link spells every path differently
        let through = detached_path(&text(&linked), DetachedPurpose::Build, "ARC-1-1");
        let removed = port
            .remove(&DetachedRemove {
                root: text(&linked),
                purpose: DetachedPurpose::Build,
                path: through,
            })
            .await
            .unwrap();
        assert_eq!(removed, DetachedRemoved::Removed);
        git_sync(&root, &["branch", "-D", "team/ARC-1/1"]);
    }

    #[tokio::test]
    async fn an_own_entry_of_a_folder_deleted_by_hand_is_listed_and_freed_without_force() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let at = git_sync(&root, &["rev-parse", "HEAD"]);
        let port = LocalDetached::new(None);
        let request = DetachedCreate {
            purpose: DetachedPurpose::Build,
            branch: Some(String::from("team/ARC-1/1")),
            ..create(&root, "ARC-1-1", &at)
        };
        let path = created_path(port.create(&request).await.unwrap());
        fs::remove_dir_all(&path).unwrap();
        let missing = port
            .list_missing(&text(&root), DetachedPurpose::Build)
            .await
            .unwrap();
        assert_eq!(keys(&missing), keys(std::slice::from_ref(&path)));
        let removed = port
            .remove(&DetachedRemove {
                root: text(&root),
                purpose: DetachedPurpose::Build,
                path,
            })
            .await
            .unwrap();
        assert_eq!(removed, DetachedRemoved::Removed);
        // the branch is free again: git refuses to delete one a worktree still holds
        git_sync(&root, &["branch", "-D", "team/ARC-1/1"]);
        let missing = port
            .list_missing(&text(&root), DetachedPurpose::Build)
            .await
            .unwrap();
        assert_eq!(missing, Vec::<String>::new());
    }

    #[tokio::test]
    async fn plan_and_research_folders_are_listed_apart() {
        let dir = nullradix_testkit::tempdir();
        let root = repository(dir.path());
        let research = created_path(
            LocalDetached::new(None)
                .create(&create(&root, "ARC-Q0008", "HEAD"))
                .await
                .unwrap(),
        );
        let plan = created_path(
            LocalDetached::new(None)
                .create(&DetachedCreate {
                    purpose: DetachedPurpose::Plan,
                    ..create(&root, "ARC-0008", "HEAD")
                })
                .await
                .unwrap(),
        );
        let research_list = LocalDetached::new(None)
            .list(&text(&root), DetachedPurpose::Research)
            .await
            .unwrap();
        let plan_list = LocalDetached::new(None)
            .list(&text(&root), DetachedPurpose::Plan)
            .await
            .unwrap();
        assert_eq!(keys(&research_list), keys(&[research]));
        assert_eq!(keys(&plan_list), keys(&[plan]));
    }

    /// A junction on Windows, needing no privileges; a symlink elsewhere.
    fn link_dir(target: &Path, link: &Path) {
        #[cfg(windows)]
        {
            let output = Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(output.status.success(), "mklink /J");
        }
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[tokio::test]
    async fn a_root_behind_a_link_lists_the_folders_in_the_spelling_of_the_runs() {
        let dir = nullradix_testkit::tempdir();
        let base = fs::canonicalize(dir.path()).unwrap();
        let base = PathBuf::from(base.to_string_lossy().trim_start_matches(r"\\?\"));
        let real = base.join("real");
        fs::create_dir_all(&real).unwrap();
        repository(&real);
        let linked = base.join("linked");
        link_dir(&real, &linked);
        created_path(
            LocalDetached::new(None)
                .create(&create(&real.join("arches"), "ARC-Q0009", "HEAD"))
                .await
                .unwrap(),
        );
        let root = linked.join("arches");
        let path = detached_path(&text(&root), DetachedPurpose::Research, "ARC-Q0009");
        let listed = LocalDetached::new(None)
            .list(&text(&root), DetachedPurpose::Research)
            .await
            .unwrap();
        assert_eq!(listed, vec![path]);
    }

    #[tokio::test]
    async fn a_checkout_on_an_unlisted_share_is_refused_by_every_call() {
        let port = LocalDetached::new(None);
        let root = String::from("//srv/share/arches");
        let code = |error: AppError| error.code();
        let create = DetachedCreate {
            root: root.clone(),
            purpose: DetachedPurpose::Research,
            subject: String::from("ARC-Q0001"),
            at: String::from("main"),
            branch: None,
            existing: false,
        };
        assert_eq!(
            code(port.create(&create).await.unwrap_err()),
            "network-path-refused"
        );
        let remove = DetachedRemove {
            root: String::from("/work/arches"),
            purpose: DetachedPurpose::Research,
            path: String::from("//srv/share/arches-research/ARC-Q0001"),
        };
        assert_eq!(
            code(port.remove(&remove).await.unwrap_err()),
            "network-path-refused"
        );
        assert_eq!(
            code(
                port.list(&root, DetachedPurpose::Research)
                    .await
                    .unwrap_err()
            ),
            "network-path-refused"
        );
    }
}
