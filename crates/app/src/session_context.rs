//! What a starting Claude Code session reads from the memory: General plus its project.

use std::sync::Arc;
use std::time::Duration;

use crate::AppError;
use crate::boards::BoardService;
use crate::memory::MemoryService;

const MEMORY_LINE: &str = "NULLRADIX memory: write notes worth keeping with the memory_propose \
    tool of the NULLRADIX memory server instead of local memory files.";
const CODE_LINE: &str = "NULLRADIX code map: ask the code_* tools of the NULLRADIX memory server \
    about code structure before you read code.";

/// The hook waits 2 s for the daemon; finding the folder runs git, so the build gets less.
const WAIT: Duration = Duration::from_millis(1500);

/// Builds the text a session start adds, with the section a run prompt carries.
pub struct SessionContext {
    memory: Arc<MemoryService>,
    boards: Arc<BoardService>,
    wait: Duration,
}

impl std::fmt::Debug for SessionContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionContext").finish_non_exhaustive()
    }
}

impl SessionContext {
    #[must_use]
    pub fn new(memory: Arc<MemoryService>, boards: Arc<BoardService>) -> Self {
        Self {
            memory,
            boards,
            wait: WAIT,
        }
    }

    /// Gives up after `wait` instead of the default.
    #[must_use]
    pub fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// Two hint lines, then the Memory section of General and the project holding `cwd`, if any.
    pub async fn text(&self, cwd: &str) -> Result<String, AppError> {
        tokio::time::timeout(self.wait, self.build(cwd))
            .await
            .unwrap_or_else(|_| {
                Err(AppError::unavailable(
                    "session-context-slow",
                    "the memory of the session took too long",
                ))
            })
    }

    async fn build(&self, cwd: &str) -> Result<String, AppError> {
        let project = self.boards.local_project_at(cwd).await?;
        let section = self.memory.prompt_section(project, None).await?;
        let mut text = format!("{MEMORY_LINE}\n{CODE_LINE}\n");
        if let Some(section) = section {
            text.push('\n');
            text.push_str(&section);
        }
        Ok(text.trim_end().to_owned())
    }
}
