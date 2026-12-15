//! What a starting Claude Code session reads from the memory: General plus its project.

use std::sync::Arc;
use std::time::Duration;

use nullradix_domain::{CheckoutPath, SectionLimit};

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
/// Store reads running at once in this service, not per user; more go without the memory.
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

/// What a Codex run reads first; it fires no session hook. Only a writing run is told to write.
#[must_use]
pub fn run_hint(writes: bool) -> String {
    if writes {
        hint_lines()
    } else {
        CODE_LINE.to_owned()
    }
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
        let began = tokio::time::Instant::now();
        // the folder is read with git; a plain timeout drops that and kills the process
        let Ok(checkout) =
            tokio::time::timeout(self.wait, self.boards.local_checkout_at(cwd)).await
        else {
            return Err(too_slow());
        };
        let memory = self.memory.clone();
        let boards = self.boards.clone();
        let left = self.wait.saturating_sub(began.elapsed());
        if left.is_zero() {
            // a read started now would hold a slot for nothing
            return Err(too_slow());
        }
        // a late read ends in the background: dropping it mid-query would drop the connection
        match self
            .builds
            .within(left, async move { read(&memory, &boards, checkout).await })
            .await
        {
            Ok(section) => section,
            Err(late) => {
                tracing::debug!(?late, "the memory of the session was not ready in time");
                Err(too_slow())
            }
        }
    }
}

fn too_slow() -> AppError {
    AppError::unavailable(
        "session-context-slow",
        "the memory of the session took too long",
    )
}

/// The store part: the project of the checkout and its Memory section.
async fn read(
    memory: &MemoryService,
    boards: &BoardService,
    checkout: Option<CheckoutPath>,
) -> Result<Option<String>, AppError> {
    let project = match checkout {
        Some(checkout) => boards.local_project_of(&checkout).await?,
        None => None,
    };
    memory.section_within(project, None, section_limit()).await
}

/// What the Memory section of a session may take: the hints and the code hint keep their room.
#[must_use]
pub fn section_limit() -> SectionLimit {
    // two newlines before and after the section leave the rest of the text its room
    let used = utf16(&hint_lines()) + CODE_HINT_ROOM + 4;
    SectionLimit::utf16(CONTEXT_MAX.saturating_sub(used))
}
