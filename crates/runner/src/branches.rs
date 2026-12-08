//! Branch names of a checkout, offered for a ticket's target branch, and making one.

use std::path::Path;

use nullradix_app::AppError;
use nullradix_app::boards::branch_name_empty;
use nullradix_app::repositories::{BranchCreation, MAX_BRANCHES};
use nullradix_app::tickets::invalid;
use nullradix_domain::TargetBranch;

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
    let name = target(name)?;
    let name = name.as_str();
    let root = Path::new(root);
    let local = listed(root, "refs/heads", "refs/heads/").await?;
    let remote = listed(root, "refs/remotes/origin", "refs/remotes/origin/").await?;
    if let Some(existing) = case_clash(&local, &remote, name) {
        return Ok(BranchCreation::CaseClash { existing });
    }
    if has_ref(root, &format!("refs/heads/{name}")).await? {
        return Ok(BranchCreation::Existed);
    }
    let from_origin = has_ref(root, &format!("refs/remotes/origin/{name}")).await?;
    if !from_origin && !has_ref(root, "HEAD^{commit}").await? {
        return Ok(BranchCreation::NoCommit);
    }
    Ok(match ensure_target(root, name).await? {
        Some(from) => BranchCreation::Created { from },
        None => BranchCreation::Existed,
    })
}

/// The name as a ticket's target branch takes it; the same rules keep git from reading an option.
fn target(name: &str) -> Result<TargetBranch, AppError> {
    TargetBranch::parse(name)
        .map_err(|error| invalid(&error))?
        .ok_or_else(branch_name_empty)
}

/// Names below `prefix` without `strip`, at most [`MAX_BRANCHES`]; a remote's HEAD is none.
async fn listed(root: &Path, prefix: &str, strip: &str) -> Result<Vec<String>, AppError> {
    let count = format!("--count={MAX_BRANCHES}");
    let output = git(
        root,
        &["for-each-ref", &count, "--format=%(refname)", prefix],
    )
    .await?;
    Ok(output
        .lines()
        .filter_map(|line| line.strip_prefix(strip))
        .filter(|name| *name != "HEAD")
        .map(str::to_owned)
        .collect())
}

/// A branch equal to `name` in folders or name but for case; file systems and git may differ.
fn case_clash(local: &[String], remote: &[String], name: &str) -> Option<String> {
    if local.iter().any(|existing| existing == name) {
        return None;
    }
    let wanted: Vec<&str> = name.split('/').collect();
    let local_clash = local.iter().find(|existing| {
        let parts: Vec<&str> = existing.split('/').collect();
        let same = parts
            .iter()
            .zip(&wanted)
            .take_while(|(have, want)| have == want)
            .count();
        match (parts.get(same), wanted.get(same)) {
            (Some(have), Some(want)) if have.to_lowercase() == want.to_lowercase() => {
                // a branch with the name's own spelling of this folder exists, so nothing folds
                !local
                    .iter()
                    .any(|other| shares_folder(other, &wanted[..=same]))
            }
            _ => false,
        }
    });
    if let Some(existing) = local_clash {
        return Some(existing.clone());
    }
    if remote.iter().any(|existing| existing == name) {
        return None;
    }
    let lower = name.to_lowercase();
    remote
        .iter()
        .find(|existing| existing.to_lowercase() == lower)
        .cloned()
}

/// Whether `branch` starts with exactly these folders (or is exactly them).
fn shares_folder(branch: &str, folders: &[&str]) -> bool {
    let mut parts = branch.split('/');
    folders.iter().all(|folder| parts.next() == Some(*folder))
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

    #[tokio::test]
    async fn a_folder_in_another_case_is_refused_before_git_writes_into_it() {
        let dir = tempfile::tempdir().unwrap();
        repository(dir.path()).await;
        run(dir.path(), &["branch", "release/1"]).await;
        assert_eq!(
            create(&at(&dir), "Release/2").await.unwrap(),
            BranchCreation::CaseClash {
                existing: String::from("release/1")
            }
        );
        assert_eq!(branches(&at(&dir)).await.unwrap(), ["main", "release/1"]);
        assert_eq!(
            create(&at(&dir), "release/2").await.unwrap(),
            BranchCreation::Created {
                from: String::from("main")
            }
        );
    }

    #[tokio::test]
    async fn a_remote_branch_in_another_case_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        repository(&origin).await;
        run(&origin, &["branch", "release/1"]).await;
        run(dir.path(), &["clone", "-q", "origin", "clone"]).await;
        let clone = dir.path().join("clone").to_string_lossy().into_owned();
        assert_eq!(
            create(&clone, "Release/1").await.unwrap(),
            BranchCreation::CaseClash {
                existing: String::from("release/1")
            }
        );
        assert_eq!(branches(&clone).await.unwrap(), ["main", "release/1"]);
    }

    fn names(listed: &[&str]) -> Vec<String> {
        listed.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn case_is_compared_per_folder_and_with_unicode() {
        let local = names(&["release/1", "feature/x"]);
        let clash = |name| case_clash(&local, &[], name);
        assert_eq!(clash("Release/2").as_deref(), Some("release/1"));
        assert_eq!(clash("release/Two"), None);
        assert_eq!(clash("release/1/a"), None);
        assert_eq!(clash("FEATURE/x").as_deref(), Some("feature/x"));
        assert_eq!(clash("other/x"), None);
        let umlaut = names(&["\u{e4}x"]);
        assert_eq!(
            case_clash(&umlaut, &[], "\u{c4}x").as_deref(),
            Some("\u{e4}x")
        );
    }

    #[test]
    fn an_exact_spelling_of_the_name_or_its_folder_is_no_clash() {
        let both = names(&["RELEASE/1", "release/1"]);
        assert_eq!(case_clash(&both, &[], "release/1"), None);
        assert_eq!(
            case_clash(&both, &[], "Release/1").as_deref(),
            Some("RELEASE/1")
        );
        let folders = names(&["RELEASE/1", "release/1"]);
        assert_eq!(case_clash(&folders, &[], "release/2"), None);
        assert_eq!(case_clash(&[], &[], "release/1"), None);
    }

    #[test]
    fn a_remote_clashes_only_when_the_exact_name_is_not_there_too() {
        let remote = names(&["release/1", "Release/1"]);
        assert_eq!(case_clash(&[], &remote, "release/1"), None);
        let only = names(&["release/1"]);
        assert_eq!(
            case_clash(&[], &only, "RELEASE/1").as_deref(),
            Some("release/1")
        );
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
        for name in ["-x", "a b", "x..y", "ticket/x"] {
            let error = create(&at(&dir), name).await.unwrap_err();
            assert_eq!(error.code(), "target-branch-invalid", "{name:?}");
        }
        let blank = create(&at(&dir), " ").await.unwrap_err();
        assert_eq!(blank.code(), "branch-name-empty");
        assert_eq!(branches(&at(&dir)).await.unwrap(), ["main"]);
    }

    #[tokio::test]
    async fn the_rules_are_those_of_a_ticket_target_not_of_a_review() {
        let spaced = "a\u{a0}b";
        assert_eq!(target(spaced).unwrap().as_str(), spaced);
        let wide = "\u{e4}".repeat(201);
        assert_eq!(wide.len(), 402);
        assert_eq!(target(&wide).unwrap().as_str(), wide);
        let dir = tempfile::tempdir().unwrap();
        repository(dir.path()).await;
        let made = create(&at(&dir), spaced).await.unwrap();
        assert_eq!(
            made,
            BranchCreation::Created {
                from: String::from("main")
            }
        );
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
