//! Entries of git's worktree list: found by folder, dropped one by one, never all at once.

use std::path::{Path, PathBuf};

use nullradix_app::AppError;
use nullradix_app::worktrees::worktree_branch_held;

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
    Ok(parse_entries(&list))
}

/// Each `worktree` line starts an entry; its `branch` line comes before the next one.
fn parse_entries(list: &str) -> Vec<Entry> {
    let mut found: Vec<Entry> = Vec::new();
    for line in list.lines().map(|line| line.trim_end_matches('\r')) {
        if let Some(path) = line.strip_prefix("worktree ") {
            found.push(Entry {
                path: path.to_owned(),
                branch: None,
            });
        } else if let Some(name) = line.strip_prefix("branch refs/heads/")
            && let Some(last) = found.last_mut()
        {
            last.branch = Some(name.to_owned());
        }
    }
    found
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
    let own = PathBuf::from(own);
    let wanted = blocking(move || local_key(&own)).await?;
    for entry in entries(root).await? {
        if entry.branch.as_deref() != Some(branch) {
            continue;
        }
        let path = PathBuf::from(&entry.path);
        if exists(path.clone()).await? {
            continue;
        }
        if blocking(move || local_key(&path)).await? != wanted {
            return Ok(Some(entry));
        }
    }
    Ok(None)
}

/// The refusal that names a stale entry holding a branch.
pub(crate) fn held_by_stale(branch: &str, entry: &Entry) -> AppError {
    worktree_branch_held(branch, &entry.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_start_at_each_worktree_line_whatever_the_line_ends_or_blank_lines() {
        let list = "worktree /r\r\nHEAD abc\r\nbranch refs/heads/main\r\n\r\n\
                    worktree /w/a \r\nHEAD def\r\ndetached\r\nworktree /w/b\nbranch refs/heads/t/1\n";
        let found = parse_entries(list);
        let seen: Vec<(&str, Option<&str>)> = found
            .iter()
            .map(|entry| (entry.path.as_str(), entry.branch.as_deref()))
            .collect();
        assert_eq!(
            seen,
            [("/r", Some("main")), ("/w/a ", None), ("/w/b", Some("t/1"))]
        );
    }
}
