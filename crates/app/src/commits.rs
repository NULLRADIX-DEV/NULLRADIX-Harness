//! The commits of a ticket branch, as the ticket timeline lists them.

use nullradix_domain::Timestamp;

/// Commits a read lists at most; a branch with more shows the newest ones.
pub const MAX_BRANCH_COMMITS: usize = 50;

/// Why a ticket without a branch has no commits to list.
pub const NO_BRANCH_NO_COMMIT: &str = "the ticket has no branch and no merged commit";

/// One commit of a ticket branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchCommit {
    pub hash: String,
    pub author: String,
    pub at: Timestamp,
    pub subject: String,
}

/// Which commits a runner reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitRange {
    /// The branch since its target, or since the head of the checkout without one.
    Branch {
        branch: String,
        target: Option<String>,
    },
    /// What a merge brought in and its kept branch gained; a squash lists the branch, not itself.
    Merged {
        commit: String,
        kept: Option<KeptBranch>,
    },
}

/// A branch the merge kept; unlike legacy, which read the merge alone, its newer commits count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptBranch {
    pub name: String,
    /// The branch the ticket merges into; what it holds is no news of the branch.
    pub target: Option<String>,
}

/// Where a runner finds the commits: its main checkout and the range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitRequest {
    pub root: String,
    pub range: CommitRange,
}

/// What a runner found for a [`CommitRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitsRead {
    /// The newest commits first, at most [`MAX_BRANCH_COMMITS`].
    Commits(Vec<BranchCommit>),
    /// The branch or the commit is not in the repository.
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitsStatus {
    Ok,
    /// There is nothing to read: no branch, no merged commit or no checkout.
    Unavailable,
    /// Git could not read the commits or a name looks like an option; legacy: unavailable.
    Failed,
}

/// The commits of a ticket and, when they cannot be read, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchCommitsView {
    pub status: CommitsStatus,
    pub commits: Vec<BranchCommit>,
    pub reason: Option<String>,
}

impl BranchCommitsView {
    #[must_use]
    pub fn found(commits: Vec<BranchCommit>) -> Self {
        Self {
            status: CommitsStatus::Ok,
            commits,
            reason: None,
        }
    }

    #[must_use]
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::without(CommitsStatus::Unavailable, reason)
    }

    #[must_use]
    pub fn failed(reason: impl Into<String>) -> Self {
        Self::without(CommitsStatus::Failed, reason)
    }

    fn without(status: CommitsStatus, reason: impl Into<String>) -> Self {
        Self {
            status,
            commits: Vec::new(),
            reason: Some(reason.into()),
        }
    }
}

/// Whether the text is a commit id git reads as such: 4 to 40 hex digits.
#[must_use]
pub fn is_commit_id(text: &str) -> bool {
    (4..=40).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_four_to_forty_hex_digits_are_a_commit_id() {
        for id in ["abcd", "ABCDEF0123", &"a".repeat(40)] {
            assert!(is_commit_id(id), "{id}");
        }
        for id in [
            "",
            "abc",
            &"a".repeat(41),
            "--all",
            "abcg",
            "ab cd",
            "abc\n",
        ] {
            assert!(!is_commit_id(id), "{id:?}");
        }
    }
}
