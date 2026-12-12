//! What a session and a run of a project get from the memory, and the budget that shapes it.

use nullradix_domain::{
    CONTEXT_BUDGET_DEFAULT, CONTEXT_BUDGET_MAX, CONTEXT_BUDGET_MIN, ContextPart, Id, MemoryContext,
    PartForm, Project, SectionLimit, estimate_tokens,
};

use uuid::Uuid;

use super::{MemoryActor, MemoryService, field};
use crate::AppError;
use crate::session_context::{CONTEXT_MAX, assemble, section_limit};

/// Entity id of the budgets row in the change feed; the feed takes only UUIDs.
pub const CONTEXT_BUDGET_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_6d65_6d63_7478);

/// Parts a preview names as its largest.
pub const LARGEST_PARTS: usize = 8;
/// Bytes a run prompt may spend on the Memory section.
const RUN_LIMIT: usize = 32 * 1024;

/// One text a start of work gets, with what went into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextText {
    /// Exactly what is handed over; empty when nothing is.
    pub text: String,
    /// Estimated tokens of the text, one per four characters.
    pub tokens: usize,
    /// UTF-16 units for a session, bytes for a run.
    pub size: usize,
    /// The most `size` may be, as it is counted.
    pub limit: usize,
    /// Entries shown in full.
    pub full: usize,
    /// Entries shown as one index line.
    pub lines: usize,
    /// Entries that fit neither way.
    pub left_out: usize,
    /// The parts taking the most tokens, largest first.
    pub largest: Vec<ContextPart>,
}

/// The budget of a project for the full part of its context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextBudget {
    pub tokens: usize,
    /// False while the default applies.
    pub custom: bool,
}

/// The context of a session and of a run in one project, as they are built right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPreview {
    pub project: Id<Project>,
    pub budget: ContextBudget,
    /// The hint lines and the Memory section; the code map hint comes on top at a real start.
    pub session: ContextText,
    /// The Memory section a run prompt carries, without board entries.
    pub run: ContextText,
}

fn shown(context: &MemoryContext, text: String, size: usize, limit: usize) -> ContextText {
    let count = |form| {
        context
            .parts
            .iter()
            .filter(|part| part.form == form)
            .count()
    };
    let mut largest = context.parts.clone();
    largest.sort_by_key(|part| (std::cmp::Reverse(part.tokens), part.id));
    largest.truncate(LARGEST_PARTS);
    ContextText {
        tokens: estimate_tokens(&text),
        text,
        size,
        limit,
        full: count(PartForm::Full),
        lines: count(PartForm::Line),
        left_out: context.left_out,
        largest,
    }
}

/// The text of a budget request, refused outside the range.
pub fn context_budget_value(tokens: usize) -> Result<usize, AppError> {
    if (CONTEXT_BUDGET_MIN..=CONTEXT_BUDGET_MAX).contains(&tokens) {
        return Ok(tokens);
    }
    Err(field(
        "memory-budget-invalid",
        "budget",
        format!("the budget is {CONTEXT_BUDGET_MIN} to {CONTEXT_BUDGET_MAX} tokens"),
    ))
}

impl MemoryService {
    async fn known_project(&self, project: Id<Project>) -> Result<(), AppError> {
        match self.projects.get(project).await? {
            Some(_) => Ok(()),
            None => Err(AppError::not_found(
                "project-not-found",
                format!("there is no project {project}"),
            )),
        }
    }

    /// What a session and a run of the project get; only the person looks.
    pub async fn context_preview(
        &self,
        actor: &MemoryActor,
        project: Id<Project>,
    ) -> Result<ContextPreview, AppError> {
        actor.require_person("reading the context preview")?;
        self.known_project(project).await?;
        let custom = self.repository.context_budget(project).await?;
        let for_session = self
            .context_within(Some(project), None, section_limit())
            .await?;
        let session = for_session
            .text
            .as_deref()
            .map(|section| assemble(None, Some(section)));
        let for_run = self
            .context_within(Some(project), None, SectionLimit::PROMPT)
            .await?;
        let run = for_run.text.clone().unwrap_or_default();
        let session = session.unwrap_or_else(|| assemble(None, None));
        let (session_size, run_size) = (session.encode_utf16().count(), run.len());
        Ok(ContextPreview {
            project,
            budget: ContextBudget {
                tokens: custom.unwrap_or(CONTEXT_BUDGET_DEFAULT),
                custom: custom.is_some(),
            },
            session: shown(&for_session, session, session_size, CONTEXT_MAX),
            run: shown(&for_run, run, run_size, RUN_LIMIT),
        })
    }

    /// Sets the budget of a project, or clears it with none; only the person does.
    pub async fn set_context_budget(
        &self,
        actor: &MemoryActor,
        project: Id<Project>,
        budget: Option<usize>,
    ) -> Result<ContextBudget, AppError> {
        actor.require_person("changing the context budget")?;
        let budget = budget.map(context_budget_value).transpose()?;
        self.known_project(project).await?;
        if let Some(change) = self
            .repository
            .set_context_budget(project, budget, self.clock.now())
            .await?
        {
            self.signal.notify(&change);
        }
        Ok(ContextBudget {
            tokens: budget.unwrap_or(CONTEXT_BUDGET_DEFAULT),
            custom: budget.is_some(),
        })
    }
}
