//! Branch names of a checkout, offered for a ticket's target branch, and making one.

use std::path::Path;

use nullradix_app::AppError;
use nullradix_app::repositories::{BranchCreation, MAX_BRANCHES};
use nullradix_app::review::check_branch;

use crate::worktree::{ensure_target, git, has_ref};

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

/// Makes the local branch `name` as `ensure_target` does; a clash in case is refused.
pub(crate) async fn create(root: &str, name: &str) -> Result<BranchCreation, AppError> {
    check_branch(name)?;
    let root = Path::new(root);
    if let Some(existing) = case_clash(root, name).await? {
        return Ok(BranchCreation::CaseClash { existing });
    }
    if has_ref(root, &format!("refs/heads/{name}")).await? {
        return Ok(BranchCreation::Existed);
    }
    let remote = has_ref(root, &format!("refs/remotes/origin/{name}")).await?;
    if !remote && !has_ref(root, "HEAD^{commit}").await? {
        return Ok(BranchCreation::NoCommit);
    }
    Ok(match ensure_target(root, name).await? {
        Some(from) => BranchCreation::Created { from },
        None => BranchCreation::Existed,
    })
}

/// A local branch equal to `name` in everything but case, unless `name` itself exists.
async fn case_clash(root: &Path, name: &str) -> Result<Option<String>, AppError> {
    let count = format!("--count={MAX_BRANCHES}");
    let wanted = format!("refs/heads/{name}");
    let listed = git(
        root,
        &[
            "for-each-ref",
            "--ignore-case",
            &count,
            "--format=%(refname)",
            &wanted,
        ],
    )
    .await?;
    Ok(clashing(&listed, &wanted))
}

/// The listed reference equal to `wanted` in everything but case; none when `wanted` is listed.
fn clashing(listed: &str, wanted: &str) -> Option<String> {
    let lower = wanted.to_lowercase();
    let mut clash = None;
    for line in listed.lines() {
        if line == wanted {
            return None;
        }
        if clash.is_none() && line.to_lowercase() == lower {
            clash = line.strip_prefix("refs/heads/").map(str::to_owned);
        }
    }
    clash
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
    use crate::worktree::attempt;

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

    async fn repository(dir: &Path) {
        run(dir, &["init", "-q", "-b", "main"]).await;
        run(dir, &["commit", "-q", "--allow-empty", "-m", "base"]).await;
    }

    fn at(dir: &tempfile::TempDir) -> String {
        dir.path().to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn a_branch_starts_from_the_checked_out_one_and_stays_local() {
        let dir = tempfile::tempdir().unwrap();
        repository(dir.path()).await;
        run(dir.path(), &["checkout", "-q", "-b", "work"]).await;
        let made = create(&at(&dir), "release/1").await.unwrap();
        assert_eq!(
            made,
            BranchCreation::Created {
                from: String::from("work")
            }
        );
        let listed = branches(&at(&dir)).await.unwrap();
        assert_eq!(listed, ["main", "release/1", "work"]);
        let current = git(dir.path(), &["branch", "--show-current"])
            .await
            .unwrap();
        assert_eq!(current, "work");
    }

    #[tokio::test]
    async fn a_detached_head_names_its_short_hash() {
        let dir = tempfile::tempdir().unwrap();
        repository(dir.path()).await;
        run(dir.path(), &["checkout", "-q", "--detach"]).await;
        let short = git(dir.path(), &["rev-parse", "--short", "HEAD"])
            .await
            .unwrap();
        let made = create(&at(&dir), "release/1").await.unwrap();
        assert_eq!(made, BranchCreation::Created { from: short });
    }

    #[tokio::test]
    async fn a_branch_of_the_origin_follows_it_without_an_upstream() {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        repository(&origin).await;
        run(&origin, &["branch", "release/2"]).await;
        run(dir.path(), &["clone", "-q", "origin", "clone"]).await;
        let clone = dir.path().join("clone");
        let made = create(&clone.to_string_lossy(), "release/2").await.unwrap();
        assert_eq!(
            made,
            BranchCreation::Created {
                from: String::from("origin/release/2")
            }
        );
        let tip = git(&clone, &["rev-parse", "refs/heads/release/2"])
            .await
            .unwrap();
        let remote = git(&clone, &["rev-parse", "refs/remotes/origin/release/2"])
            .await
            .unwrap();
        assert_eq!(tip, remote);
        let upstream = attempt(&clone, &["config", "branch.release/2.merge"])
            .await
            .unwrap();
        assert_eq!(upstream, None);
    }

    #[tokio::test]
    async fn an_existing_branch_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        repository(dir.path()).await;
        assert_eq!(
            create(&at(&dir), "main").await.unwrap(),
            BranchCreation::Existed
        );
    }

    #[tokio::test]
    async fn a_name_that_differs_only_in_case_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        repository(dir.path()).await;
        run(dir.path(), &["branch", "release/1"]).await;
        assert_eq!(
            create(&at(&dir), "Release/1").await.unwrap(),
            BranchCreation::CaseClash {
                existing: String::from("release/1")
            }
        );
        assert_eq!(branches(&at(&dir)).await.unwrap(), ["main", "release/1"]);
    }

    #[test]
    fn an_exact_spelling_among_the_listed_ones_is_no_clash() {
        let both = "refs/heads/RELEASE/1\nrefs/heads/release/1";
        assert_eq!(clashing(both, "refs/heads/release/1"), None);
        assert_eq!(
            clashing(both, "refs/heads/Release/1").as_deref(),
            Some("RELEASE/1")
        );
        assert_eq!(
            clashing("refs/heads/release/1/x", "refs/heads/release/1"),
            None
        );
        assert_eq!(clashing("", "refs/heads/release/1"), None);
    }

    #[tokio::test]
    async fn a_repository_without_a_commit_has_nothing_to_branch_from() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "-q", "-b", "main"]).await;
        assert_eq!(
            create(&at(&dir), "release/1").await.unwrap(),
            BranchCreation::NoCommit
        );
        assert_eq!(branches(&at(&dir)).await.unwrap(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_name_git_could_read_as_an_option_never_reaches_git() {
        let dir = tempfile::tempdir().unwrap();
        repository(dir.path()).await;
        for name in ["-x", "a b", "x..y", ""] {
            let error = create(&at(&dir), name).await.unwrap_err();
            assert_eq!(error.code(), "review-branch-invalid", "{name:?}");
        }
        assert_eq!(branches(&at(&dir)).await.unwrap(), ["main"]);
    }

    #[tokio::test]
    async fn a_folder_outside_git_cannot_get_a_branch() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone");
        let error = create(&missing.to_string_lossy(), "next")
            .await
            .unwrap_err();
        assert_eq!(error.code(), "git-failed");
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
