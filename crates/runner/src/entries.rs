//! Entries of git's worktree list: found by folder, dropped one by one, never all at once.

use std::path::{Path, PathBuf};

use nullradix_app::AppError;

use crate::cleanup::blocking;
use crate::git::local_key;
use crate::worktree::{exists, git};

/// One worktree git lists, with the path spelled as git spells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub path: String,
    pub branch: Option<String>,
}

/// Every entry of the checkout, in git's order.
pub(crate) async fn entries(root: &Path) -> Result<Vec<Entry>, AppError> {
    let list = git(root, &["worktree", "list", "--porcelain"]).await?;
    let mut found = Vec::new();
    for block in list.split("\n\n") {
        let mut path = None;
        let mut branch = None;
        for line in block.lines().map(|line| line.trim_end_matches('\r')) {
            if let Some(text) = line.strip_prefix("worktree ") {
                path = Some(text.trim().to_owned());
            } else if let Some(name) = line.strip_prefix("branch refs/heads/") {
                branch = Some(name.to_owned());
            }
        }
        if let Some(path) = path {
            found.push(Entry { path, branch });
        }
    }
    Ok(found)
}

/// The entry git lists for this folder, whatever the spelling of the folder.
pub(crate) async fn entry_at(root: &Path, path: &str) -> Result<Option<Entry>, AppError> {
    let all = entries(root).await?;
    let path = PathBuf::from(path);
    blocking(move || {
        let wanted = local_key(&path);
        all.into_iter()
            .find(|entry| local_key(Path::new(&entry.path)) == wanted)
    })
    .await
}

/// Drops the entry of a folder that is gone, as git spells it; false when git refused it.
pub(crate) async fn drop_entry(root: &Path, path: &str) -> Result<bool, AppError> {
    let Some(entry) = entry_at(root, path).await? else {
        return Ok(true);
    };
    Ok(git(root, &["worktree", "remove", &entry.path])
        .await
        .is_ok())
}

/// The entry of another folder that holds the branch while its own folder is gone.
pub(crate) async fn stale_holder(
    root: &Path,
    branch: &str,
    own: &str,
) -> Result<Option<Entry>, AppError> {
    let wanted = local_key(Path::new(own));
    for entry in entries(root).await? {
        if entry.branch.as_deref() != Some(branch) {
            continue;
        }
        let gone = !exists(PathBuf::from(&entry.path)).await?;
        if gone && local_key(Path::new(&entry.path)) != wanted {
            return Ok(Some(entry));
        }
    }
    Ok(None)
}

/// The refusal that names a stale entry holding a branch and how a person frees it.
pub(crate) fn held_by_stale(branch: &str, entry: &Entry) -> AppError {
    AppError::invalid(
        "worktree-branch-held",
        format!(
            "branch {branch} is held by the entry {} of a folder that is gone; free it with \
             `git worktree remove {}` or `git worktree prune`, then try again",
            entry.path, entry.path
        ),
    )
}
