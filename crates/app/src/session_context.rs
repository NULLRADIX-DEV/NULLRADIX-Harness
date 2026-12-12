//! What a starting Claude Code session reads from the memory: General plus its project.

use std::sync::Arc;
use std::time::Duration;

use nullradix_domain::SectionLimit;

use crate::AppError;
use crate::boards::BoardService;
use crate::late_work::LateWork;
use crate::memory::MemoryService;

const MEMORY_LINE: &str = "NULLRADIX memory: write notes worth keeping with the memory_propose \
    tool of the NULLRADIX memory server instead of local memory files.";
const CODE_HINT_PREFIX: &str = "NULLRADIX code map: ";
const CODE_LINE: &str = "NULLRADIX code map: ask the code_* tools of the NULLRADIX memory server \
    about code structure before you read code.";

/// Claude Code keeps 10,000 characters (UTF-16 units) of a hook context and files the rest away.
pub const CONTEXT_MAX: usize = 9_500;
/// What the code map hint may take; its longest form is a little over 600 characters.
const CODE_HINT_ROOM: usize = 700;

/// The CLI waits 2 s for the whole answer; this leaves the rest of the start its share.
const WAIT: Duration = Duration::from_millis(800);
/// Builds that may run at once, late ones included; a start finding all busy goes without.
const BUILDS: usize = 8;

/// Builds the text a session start adds, with the section a run prompt carries.
pub struct SessionContext {
    memory: Arc<MemoryService>,
    boards: Arc<BoardService>,
    wait: Duration,
    builds: LateWork,
}

impl std::fmt::Debug for SessionContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionContext").finish_non_exhaustive()
    }
}

fn hint_lines() -> String {
    format!("{MEMORY_LINE}\n{CODE_LINE}")
}

fn utf16(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The code map hint of a start that gets no memory text, such as a run; it names itself.
#[must_use]
pub fn alone(code_hint: &str) -> String {
    format!("{CODE_HINT_PREFIX}{code_hint}")
}

/// The hint lines, the code map hint if it fits its room, then the Memory section.
#[must_use]
pub fn assemble(code_hint: Option<&str>, section: Option<&str>) -> String {
    let mut text = hint_lines();
    if let Some(hint) = code_hint.filter(|hint| utf16(hint) <= CODE_HINT_ROOM) {
        text.push('\n');
        text.push_str(hint.trim());
    }
    if let Some(section) = section {
        text.push_str("\n\n");
        text.push_str(section);
    }
    text.trim_end().to_owned()
}

impl SessionContext {
    #[must_use]
    pub fn new(memory: Arc<MemoryService>, boards: Arc<BoardService>) -> Self {
        Self {
            memory,
            boards,
            wait: WAIT,
            builds: LateWork::new(BUILDS),
        }
    }

    /// Gives up after `wait` instead of the default.
    #[must_use]
    pub fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// The Memory section of General and the project holding `cwd`, sized to leave the hints room.
    pub async fn section(&self, cwd: &str) -> Result<Option<String>, AppError> {
        let memory = self.memory.clone();
        let boards = self.boards.clone();
        let cwd = cwd.to_owned();
        // a late build ends in the background: dropping it mid-query would drop the connection
        match self
            .builds
            .within(
                self.wait,
                async move { build(&memory, &boards, &cwd).await },
            )
            .await
        {
            Ok(section) => section,
            Err(late) => {
                tracing::debug!(?late, "the memory of the session was not ready in time");
                Err(AppError::unavailable(
                    "session-context-slow",
                    "the memory of the session took too long",
                ))
            }
        }
    }
}

async fn build(
    memory: &MemoryService,
    boards: &BoardService,
    cwd: &str,
) -> Result<Option<String>, AppError> {
    let project = boards.local_project_at(cwd).await?;
    // two newlines before and after the section leave the rest of the text its room
    let used = utf16(&hint_lines()) + CODE_HINT_ROOM + 4;
    let limit = SectionLimit::utf16(CONTEXT_MAX.saturating_sub(used));
    memory.section_within(project, None, limit).await
}
