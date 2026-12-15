//! The planned tickets of every board with the reason, if any, the dispatcher does not take them.

use std::collections::HashMap;
use std::sync::Arc;

use nullradix_domain::estimate;
use nullradix_domain::{
    Board, DispatcherConfig, EstimateFacts, EstimateState, Id, NotReady, Project, ReadinessFacts,
    ReadinessMode, RepositoryFact, Ticket, TicketKey, TicketStatus, not_ready,
};

use super::estimate_store::EstimateRepository;
use crate::AppError;
use crate::boards::BoardRepository;
use crate::budgets::BudgetService;
use crate::projects::ProjectRepository;
use crate::repositories::RunnerService;
use crate::tickets::{TicketFilter, TicketService, TicketView};

/// A planned ticket and what keeps the dispatcher from taking it.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub view: TicketView,
    pub board: Id<Board>,
    /// Main checkout of the board's repository on the local runner.
    pub root: Option<String>,
    pub not_ready: Option<NotReady>,
    /// The state of the estimate of the ticket; none while it has none.
    pub estimate: Option<EstimateState>,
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
    estimates: Arc<dyn EstimateRepository>,
    projects: Arc<dyn ProjectRepository>,
}

impl std::fmt::Debug for Candidates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Candidates").finish_non_exhaustive()
    }
}

impl Candidates {
    #[must_use]
    pub fn new(
        tickets: Arc<TicketService>,
        boards: Arc<dyn BoardRepository>,
        runners: Arc<RunnerService>,
        budgets: Arc<BudgetService>,
        estimates: Arc<dyn EstimateRepository>,
        projects: Arc<dyn ProjectRepository>,
    ) -> Self {
        Self {
            tickets,
            boards,
            runners,
            budgets,
            estimates,
            projects,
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
        // one read of every estimate and one of the projects, whatever the number of tickets
        let (states, confirm) = self.estimate_facts(config).await?;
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
                // an estimate of an older plan counts as stale before the pass marks it
                let state = states.get(&record.id).map(|(state, hash)| {
                    let now = estimate::plan_hash(
                        &record.plan,
                        &record.acceptance,
                        record.title.as_str(),
                    );
                    if *hash == now {
                        *state
                    } else {
                        EstimateState::Stale
                    }
                });
                let facts = ReadinessFacts {
                    status: record.status,
                    assignee: record.assignee.as_deref(),
                    needs_planning: record.needs_planning,
                    labels: &record.labels,
                    priority: record.priority,
                    plan: &record.plan,
                    handbook: &record.handbook,
                    acceptance: &record.acceptance,
                    depends_open: &view.depends_open,
                    depends_unmerged: &unmerged,
                    open_questions: &questions,
                    board_dispatch: board.dispatch_enabled(),
                    repository: fact.clone(),
                    estimate: EstimateFacts {
                        state,
                        project_confirm: confirm.get(&record.project).copied().unwrap_or(true),
                    },
                };
                let held = || {
                    holds
                        .projects
                        .get(record.key.project().as_str())
                        .map(|text| NotReady::BudgetReached(text.clone()))
                };
                // a reached budget stops the estimate too, which the pass would start otherwise
                let reason = not_ready(config, &facts, mode);
                let reason = if reason.as_ref().is_none_or(NotReady::is_estimate_wait) {
                    held().or(reason)
                } else {
                    reason
                };
                found.push(Candidate {
                    not_ready: reason,
                    view: view.clone(),
                    board: board.id(),
                    root: root.clone(),
                    estimate: facts.estimate.state,
                });
            }
        }
        Ok(found)
    }

    /// The estimate state of every planned ticket and the confirm switch of every project.
    async fn estimate_facts(
        &self,
        config: &DispatcherConfig,
    ) -> Result<
        (
            HashMap<Id<Ticket>, (EstimateState, String)>,
            HashMap<Id<Project>, bool>,
        ),
        AppError,
    > {
        if !config.estimator.enabled {
            return Ok((HashMap::new(), HashMap::new()));
        }
        let states = self
            .estimates
            .planned_states()
            .await?
            .into_iter()
            .map(|(ticket, state, hash)| (ticket, (state, hash)))
            .collect();
        let confirm = self
            .projects
            .list()
            .await?
            .into_iter()
            .map(|project| (project.id(), project.estimate_confirm()))
            .collect();
        Ok((states, confirm))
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
