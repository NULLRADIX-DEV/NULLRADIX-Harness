//! The project checks of a worktree, run on the runner holding it.

use async_trait::async_trait;
use nullradix_domain::{CheckReport, CheckStep};
use tokio_util::sync::CancellationToken;

use crate::AppError;

/// Check steps to run in one worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRequest {
    /// The worktree folder; the folder of a step is relative to it.
    pub root: String,
    pub steps: Vec<CheckStep>,
    pub git_bash: Option<String>,
}

#[async_trait]
pub trait CheckPort: Send + Sync {
    /// Runs the steps in order; a failed required step skips the rest; none when cancelled.
    async fn run(
        &self,
        request: &CheckRequest,
        cancel: &CancellationToken,
    ) -> Result<Option<CheckReport>, AppError>;
}
