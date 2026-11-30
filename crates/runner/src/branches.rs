//! Branch names of a checkout, offered for a ticket's target branch.

use std::path::Path;

use nullradix_app::AppError;
use nullradix_app::repositories::MAX_BRANCHES;

use crate::worktree::git;

/// Local branches and those of every remote without the remote's name, sorted, each once.
pub(crate) async fn branches(root: &str) -> Result<Vec<String>, AppError> {
    let count = format!("--count={MAX_BRANCHES}");
    let listed = git(
        Path::new(root),
        &[
            "for-each-ref",
            &count,
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )
    .await?;
    let mut names: Vec<String> = listed.lines().filter_map(branch_name).collect();
    names.sort();
    names.dedup();
    Ok(names)
}

/// `refs/heads/main` and `refs/remotes/origin/main` are both `main`; a remote's HEAD is none.
fn branch_name(reference: &str) -> Option<String> {
    if let Some(local) = reference.strip_prefix("refs/heads/") {
        return Some(local.to_owned());
    }
    let (_, name) = reference.strip_prefix("refs/remotes/")?.split_once('/')?;
    (name != "HEAD").then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [&str; 6] = [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "-c",
        "commit.gpgsign=false",
    ];

    async fn run(dir: &Path, args: &[&str]) {
        let with_identity: Vec<&str> = IDENTITY
            .iter()
            .copied()
            .chain(args.iter().copied())
            .collect();
        git(dir, &with_identity).await.unwrap();
    }

    #[tokio::test]
    async fn lists_at_most_the_cap_of_branches() {
        use std::fmt::Write as _;
        use tokio::io::AsyncWriteExt;
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "-q", "-b", "main"]).await;
        run(dir.path(), &["commit", "-q", "--allow-empty", "-m", "base"]).await;
        let head = git(dir.path(), &["rev-parse", "HEAD"]).await.unwrap();
        let refs = (0..MAX_BRANCHES).fold(String::new(), |mut refs, at| {
            writeln!(refs, "create refs/heads/b{at:04} {head}").unwrap();
            refs
        });
        let mut update = tokio::process::Command::new("git")
            .args(["update-ref", "--stdin"])
            .current_dir(dir.path())
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = update.stdin.take().unwrap();
        input.write_all(refs.as_bytes()).await.unwrap();
        drop(input);
        assert!(update.wait().await.unwrap().success());
        let listed = branches(&dir.path().to_string_lossy()).await.unwrap();
        // main and the created ones are one more than the cap
        assert_eq!(listed.len(), MAX_BRANCHES);
    }

    #[tokio::test]
    async fn lists_local_and_remote_branches_once_without_the_remote_head() {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        run(&origin, &["init", "-q", "-b", "main"]).await;
        run(&origin, &["commit", "-q", "--allow-empty", "-m", "base"]).await;
        run(&origin, &["branch", "release/2"]).await;
        run(dir.path(), &["clone", "-q", "origin", "clone"]).await;
        let clone = dir.path().join("clone");
        run(&clone, &["branch", "ticket/arc-1"]).await;
        assert_eq!(
            branches(&clone.to_string_lossy()).await.unwrap(),
            ["main", "release/2", "ticket/arc-1"]
        );
    }

    #[tokio::test]
    async fn a_fresh_repository_has_no_branch_yet() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "-q", "-b", "main"]).await;
        let listed = branches(&dir.path().to_string_lossy()).await.unwrap();
        assert_eq!(listed, Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_folder_outside_git_fails() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone");
        assert!(branches(&missing.to_string_lossy()).await.is_err());
    }

    #[test]
    fn reference_names_lose_their_prefix_and_remote() {
        assert_eq!(
            branch_name("refs/heads/feature/x").as_deref(),
            Some("feature/x")
        );
        assert_eq!(
            branch_name("refs/remotes/origin/feature/x").as_deref(),
            Some("feature/x")
        );
        assert_eq!(branch_name("refs/remotes/origin/HEAD"), None);
        assert_eq!(branch_name("refs/tags/v1"), None);
    }
}
