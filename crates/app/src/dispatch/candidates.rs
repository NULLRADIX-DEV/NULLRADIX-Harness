//! The planned tickets of every board with the reason, if any, the dispatcher does not take them.

use std::collections::HashMap;
use std::sync::Arc;

use nullradix_domain::{
    AgentKind, Board, DispatcherConfig, Id, NotReady, ReadinessFacts, ReadinessMode,
    RepositoryFact, Ticket, TicketKey, TicketStatus, choose_profile, label_agent, not_ready,
    run_agent,
};

use super::agent_holds::{AgentHolds, agent_command};
use crate::boards::BoardRepository;
use crate::budgets::BudgetService;
use crate::repositories::RunnerService;
use crate::tickets::{TicketFilter, TicketService, TicketView};
use crate::{AppError, Clock};

/// A planned ticket and what keeps the dispatcher from taking it.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub view: TicketView,
    pub board: Id<Board>,
    /// Main checkout of the board's repository on the local runner.
    pub root: Option<String>,
    pub not_ready: Option<NotReady>,
}

impl Candidate {
    #[must_use]
    pub fn key(&self) -> &TicketKey {
        self.view.ticket.key()
    }

    #[must_use]
    pub fn ticket(&self) -> &Ticket {
        &self.view.ticket
    }
}

pub struct Candidates {
    tickets: Arc<TicketService>,
    boards: Arc<dyn BoardRepository>,
    runners: Arc<RunnerService>,
    budgets: Arc<BudgetService>,
    clock: Arc<dyn Clock>,
    holds: Arc<AgentHolds>,
}

impl std::fmt::Debug for Candidates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Candidates").finish_non_exhaustive()
    }
}

/// The reason the agent a ticket would run with is held, if it is.
fn held_agent<'a>(
    config: &DispatcherConfig,
    record: &nullradix_domain::TicketRecord,
    holds: &'a [(AgentKind, String)],
) -> Option<&'a str> {
    if holds.is_empty() {
        return None;
    }
    let choice = choose_profile(config, &record.labels, record.priority, &record.plan);
    // an escalation may change the agent; the start looks at it then
    let pinned = label_agent(&record.labels).is_some()
        || !config.escalate
        || !config.ladder.contains(&choice.profile);
    if !pinned {
        return None;
    }
    let agent = run_agent(config, &choice.profile, &record.labels).agent;
    holds
        .iter()
        .find(|(held, _)| *held == agent)
        .map(|(_, text)| text.as_str())
}

impl Candidates {
    #[must_use]
    pub fn new(
        tickets: Arc<TicketService>,
        boards: Arc<dyn BoardRepository>,
        runners: Arc<RunnerService>,
        budgets: Arc<BudgetService>,
        clock: Arc<dyn Clock>,
        holds: Arc<AgentHolds>,
    ) -> Self {
        Self {
            tickets,
            boards,
            runners,
            budgets,
            clock,
            holds,
        }
    }

    /// Where a board's repository stands on the local runner, with its main checkout.
    async fn repository(
        &self,
        board: &Board,
    ) -> Result<(RepositoryFact, Option<String>), AppError> {
        let Some(repository) = board.repository() else {
            return Ok((RepositoryFact::Missing, None));
        };
        let local = self.runners.local().id();
        let Some(root) = self.runners.root(local, repository).await? else {
            return Ok((RepositoryFact::NoCheckout, None));
        };
        let exists = self
            .runners
            .folders_exist(local, std::slice::from_ref(&root))
            .await?;
        if exists.first().copied().unwrap_or(false) {
            Ok((RepositoryFact::Present, Some(root)))
        } else {
            Ok((RepositoryFact::FolderGone(root), None))
        }
    }

    /// Planned tickets, urgent first then by number, board after board; `only` narrows to one.
    pub async fn scan(
        &self,
        config: &DispatcherConfig,
        only: Option<Id<Board>>,
    ) -> Result<Vec<Candidate>, AppError> {
        self.scan_as(config, only, ReadinessMode::Dispatcher).await
    }

    /// Like [`Self::scan`], with readiness judged for whoever starts the run.
    pub async fn scan_as(
        &self,
        config: &DispatcherConfig,
        only: Option<Id<Board>>,
        mode: ReadinessMode,
    ) -> Result<Vec<Candidate>, AppError> {
        let holds = self.budgets.holds_now().await?;
        let now = self.clock.now();
        let agent_holds: Vec<(AgentKind, String)> = AgentKind::ALL
            .into_iter()
            .filter_map(|agent| {
                let text = self
                    .holds
                    .active(agent, now, agent_command(config, agent))?;
                Some((agent, text))
            })
            .collect();
        let boards = self.boards.list(None).await?;
        let views = self.tickets.list(&TicketFilter::default()).await?;
        let merged: HashMap<&TicketKey, bool> = views
            .iter()
            .map(|view| {
                let record = view.ticket.record();
                (
                    &record.key,
                    record.status == TicketStatus::Done && record.branch.is_some(),
                )
            })
            .collect();
        let mut found = Vec::new();
        for summary in &boards {
            let board = &summary.board;
            if only.is_some_and(|wanted| wanted != board.id()) {
                continue;
            }
            let (fact, root) = self.repository(board).await?;
            let mut planned: Vec<&TicketView> = views
                .iter()
                .filter(|view| {
                    let record = view.ticket.record();
                    record.board == board.id() && record.status == TicketStatus::Planned
                })
                .collect();
            planned.sort_by_key(|view| {
                let record = view.ticket.record();
                (record.priority.rank(), record.key.number())
            });
            for view in planned {
                let record = view.ticket.record();
                let unmerged: Vec<TicketKey> = record
                    .depends_on
                    .iter()
                    .filter(|key| merged.get(key).copied().unwrap_or(false))
                    .cloned()
                    .collect();
                let questions: Vec<String> = view
                    .open_questions
                    .iter()
                    .map(|question| question.key.to_string())
                    .collect();
                let facts = ReadinessFacts {
                    status: record.status,
                    assignee: record.assignee.as_deref(),
                    needs_planning: record.needs_planning,
                    labels: &record.labels,
                    plan: &record.plan,
                    handbook: &record.handbook,
                    acceptance: &record.acceptance,
                    depends_open: &view.depends_open,
                    depends_unmerged: &unmerged,
                    open_questions: &questions,
                    board_dispatch: board.dispatch_enabled(),
                    repository: fact.clone(),
                    agent_held: held_agent(config, record, &agent_holds),
                };
                let held = || {
                    holds
                        .projects
                        .get(record.key.project().as_str())
                        .map(|text| NotReady::BudgetReached(text.clone()))
                };
                found.push(Candidate {
                    not_ready: not_ready(config, &facts, mode).or_else(held),
                    view: view.clone(),
                    board: board.id(),
                    root: root.clone(),
                });
            }
        }
        Ok(found)
    }

    /// The ticket as it is now, with its readiness; none when it is no longer planned.
    pub async fn fresh(
        &self,
        config: &DispatcherConfig,
        key: &TicketKey,
        mode: ReadinessMode,
    ) -> Result<Option<Candidate>, AppError> {
        Ok(self
            .scan_as(config, None, mode)
            .await?
            .into_iter()
            .find(|candidate| candidate.key() == key))
    }
}
