//! The git side of a merge, run where the repository is: merge, squash, branch delete.

use async_trait::async_trait;
use nullradix_domain::{HoldKind, MergeStrategy};

use crate::AppError;

/// One branch to merge; paths are local to the runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRequest {
    /// Main checkout of the repository.
    pub root: String,
    pub branch: String,
    /// The branch to merge into; none merges into what the main checkout has checked out.
    pub target: Option<String>,
    pub message: String,
    pub strategy: MergeStrategy,
}

/// What a merge came to; a conflict is already undone and nothing is half merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    Merged {
        /// The branch merged into.
        into: String,
        /// Short id of the new head of `into`.
        commit: String,
        /// Where the merged branch stood; deleting the branch needs exactly this tip.
        tip: String,
        /// A merge worktree not closable again.
        warning: Option<String>,
    },
    Conflict {
        files: Vec<String>,
    },
    /// Nothing changed; the reason says why git or the checkout did not take the merge.
    Refused {
        reason: String,
    },
    /// Nothing changed; the folder cannot take the merge now but will once it is clean.
    Held {
        kind: HoldKind,
        /// The folder, as in "the main checkout".
        place: String,
        text: String,
    },
}

/// What `abort_merge` found in the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HalfMerge {
    /// The merge of the expected head was under way and is undone.
    Undone,
    /// No merge was under way.
    Absent,
    /// A merge of another head is under way; it was left alone. Holds that head.
    Foreign(String),
}

/// The branch a merge goes into and the commit it stands at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetTip {
    pub into: String,
    pub tip: String,
}

/// What a merge session left behind, judged by [`MergeGit::session_resolved`].
#[derive(Debug, Clone, Copy)]
pub struct SessionCheck<'a> {
    pub root: &'a str,
    /// The target commit the branch has to contain now.
    pub target_head: &'a str,
    /// The branch commit from before the session; it has to stay in the branch.
    pub branch_tip: Option<&'a str>,
    pub branch: &'a str,
    /// The folder the session ran in.
    pub folder: &'a str,
}

/// How a merge session left the branch and its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionVerdict {
    Resolved,
    /// The target commit is not in the branch.
    TargetMissing,
    /// The branch commit from before the session is not in the branch any more.
    WorkLost,
    /// The folder is gone, has local changes or a git action under way.
    Unclean,
    /// Files changed by the session still holding conflict markers.
    Markers(Vec<String>),
    /// The target commit is not a commit id.
    BadCommit(String),
}

/// A branch whose merge the target holds already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedEarlier {
    pub into: String,
    pub commit: String,
}

/// The merged branch to delete, only while it still stands where it was merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteBranch {
    pub root: String,
    pub branch: String,
    pub tip: String,
    pub into: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchDeletion {
    Deleted,
    /// The branch stays; the reason says why.
    Kept(String),
}

#[async_trait]
pub trait MergeGit: Send + Sync {
    /// Creates a missing target branch locally; says where it came from, if it did.
    async fn ensure_target(&self, root: &str, target: &str) -> Result<Option<String>, AppError>;
    /// The commit the branch points at; none when it does not exist.
    async fn branch_tip(&self, root: &str, branch: &str) -> Result<Option<String>, AppError>;
    /// The local branches whose name starts with `prefix`, such as `team/ARC-1/`.
    async fn branches_under(&self, _root: &str, _prefix: &str) -> Result<Vec<String>, AppError> {
        Ok(Vec::new())
    }
    /// Whether the branch is in the target already, as an ancestor or by its squash trailer.
    async fn integrated(
        &self,
        root: &str,
        branch: &str,
        target: Option<&str>,
    ) -> Result<bool, AppError>;
    /// Whether the branch is gone but its merge is in the target already.
    async fn merged_earlier(
        &self,
        root: &str,
        branch: &str,
        target: Option<&str>,
    ) -> Result<Option<MergedEarlier>, AppError>;
    /// The target and its commit; without a target the branch the main checkout has checked out.
    async fn target_tip(
        &self,
        root: &str,
        target: Option<&str>,
    ) -> Result<Option<TargetTip>, AppError>;
    /// Whether a merge session left the branch with the target in it, its work kept and no markers.
    async fn session_resolved(&self, check: &SessionCheck<'_>) -> Result<SessionVerdict, AppError>;
    /// Whether the commit is in the branch.
    async fn branch_contains(
        &self,
        root: &str,
        branch: &str,
        commit: &str,
    ) -> Result<bool, AppError>;
    /// Merges where the target is checked out, or in a merge worktree; a conflict is undone.
    async fn merge(&self, request: &MergeRequest) -> Result<MergeOutcome, AppError>;
    /// Deletes the branch when it is merged, still at `tip` and checked out nowhere.
    async fn delete_merged(&self, request: &DeleteBranch) -> Result<BranchDeletion, AppError>;
    /// Undoes the merge of `head` left under way in the folder; another merge stays.
    async fn abort_merge(&self, folder: &str, head: &str) -> Result<HalfMerge, AppError>;
    /// Whether the folder holds no local changes and no merge under way.
    async fn clean(&self, folder: &str) -> Result<bool, AppError>;
}
