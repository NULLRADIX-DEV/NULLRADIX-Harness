//! The planned tickets of every board with the reason, if any, the dispatcher does not take them.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use nullradix_domain::estimate;
use nullradix_domain::{
    AgentKind, Board, BuildEstimate, DispatcherConfig, EstimateFacts, EstimateMode, EstimateState,
    Id, Level, NotReady, Project, ReadinessFacts, ReadinessMode, RepositoryFact, TeamChoice,
    TeamTemplate, Ticket, TicketKey, TicketStatus, choose_profile, choose_team, label_agent,
    not_ready, run_agent,
};

use super::agent_holds::{AgentHolds, agent_command};
use super::estimate_store::{EstimateRepository, PlannedState};
use crate::boards::BoardRepository;
use crate::budgets::{BudgetHolds, BudgetService};
use crate::projects::ProjectRepository;
use crate::repositories::RunnerService;
use crate::teams::{CodeTemplates, TeamRepository, TeamStartPolicy, TeamTemplateSource};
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
    /// The state of the estimate of the ticket; none while it has none.
    pub estimate: Option<EstimateState>,
    /// The level and budget the build takes from a proposed or confirmed estimate.
    pub build: Option<BuildEstimate>,
    /// The template a team starts from; none keeps the ticket with one agent.
    pub team: Option<TeamTemplate>,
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

/// The stored state, or stale when the plan changed since the estimate.
fn current_state(stored: &PlannedState, ticket: &Ticket) -> EstimateState {
    let record = ticket.record();
    let now = estimate::plan_hash(&record.plan, &record.acceptance, record.title.as_str());
    if stored.plan_hash == now {
        stored.state
    } else {
        EstimateState::Stale
    }
}

/// The level and budget of a current estimate a build starts from; others give the build nothing.
fn build_of(
    (stored, state): (&PlannedState, EstimateState),
    mode: ReadinessMode,
) -> Option<BuildEstimate> {
    let usable = match mode {
        ReadinessMode::Dispatcher => state == EstimateState::Confirmed,
        ReadinessMode::Person => {
            matches!(state, EstimateState::Proposed | EstimateState::Confirmed)
        }
    };
    if !usable {
        return None;
    }
    Some(BuildEstimate {
        level: stored.level?,
        minutes: stored.minutes,
        budget_minutes: stored.budget_minutes,
    })
}

/// The agents whose program is missing right now, and the clock their holds run on.
#[derive(Clone)]
pub struct HeldAgents {
    clock: Arc<dyn Clock>,
    holds: Arc<AgentHolds>,
}

impl HeldAgents {
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>, holds: Arc<AgentHolds>) -> Self {
        Self { clock, holds }
    }

    fn active(&self, config: &DispatcherConfig) -> Vec<(AgentKind, String)> {
        let now = self.clock.now();
        AgentKind::ALL
            .into_iter()
            .filter_map(|agent| {
                let text = self
                    .holds
                    .active(agent, now, agent_command(config, agent))?;
                Some((agent, text))
            })
            .collect()
    }
}

pub struct Candidates {
    tickets: Arc<TicketService>,
    boards: Arc<dyn BoardRepository>,
    runners: Arc<RunnerService>,
    budgets: Arc<BudgetService>,
    estimates: Arc<dyn EstimateRepository>,
    projects: Arc<dyn ProjectRepository>,
    watch: HeldAgents,
    teams: Arc<dyn TeamTemplateSource>,
    policy: TeamStartPolicy,
    /// The teams that are not over, so their tickets are never taken again.
    active: Option<Arc<dyn TeamRepository>>,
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
    level: Option<Level>,
) -> Option<&'a str> {
    if holds.is_empty() {
        return None;
    }
    let choice = choose_profile(config, &record.labels, record.priority, &record.plan, level);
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

/// The mode of an estimate a person or the dispatcher confirmed.
fn confirmed_of(found: Option<(&PlannedState, EstimateState)>) -> Option<EstimateMode> {
    found
        .filter(|(_, state)| *state == EstimateState::Confirmed)
        .and_then(|(stored, _)| stored.mode)
}

/// The reason a ticket waits for, with a reached budget or an active team added to it.
fn hold_of(
    reason: Option<NotReady>,
    record: &nullradix_domain::TicketRecord,
    holds: &BudgetHolds,
    with_team: &HashSet<String>,
) -> Option<NotReady> {
    // a reached budget stops the estimate too, which the pass would start otherwise
    let reason = if reason.as_ref().is_none_or(NotReady::is_estimate_wait) {
        let held = holds
            .projects
            .get(record.key.project().as_str())
            .map(|text| NotReady::BudgetReached(text.clone()));
        held.or(reason)
    } else {
        reason
    };
    reason.or_else(|| {
        with_team
            .contains(&record.key.to_string())
            .then_some(NotReady::TeamActive)
    })
}

/// Which tickets are done with a branch, so their dependents wait for the merge.
fn merged_of(views: &[TicketView]) -> HashMap<&TicketKey, bool> {
    views
        .iter()
        .map(|view| {
            let record = view.ticket.record();
            (
                &record.key,
                record.status == TicketStatus::Done && record.branch.is_some(),
            )
        })
        .collect()
}

/// The template a ticket starts a team from; none for a ticket worked on alone.
fn team_of(
    labels: &[String],
    confirmed: Option<EstimateMode>,
    by_default: bool,
    templates: &[TeamTemplate],
) -> Option<TeamTemplate> {
    match choose_team(labels, confirmed, by_default) {
        TeamChoice::Single => None,
        TeamChoice::Team {
            template: Some(name),
        } => templates
            .iter()
            .find(|template| template.name == name)
            .cloned(),
        // an automatic choice never takes a default that cannot start
        TeamChoice::Team { template: None } => {
            let first = templates.first()?;
            if let Err(error) = first.validate() {
                tracing::info!(
                    template = %first.name,
                    error = %error,
                    "the default team template cannot start; the ticket runs single"
                );
                return None;
            }
            Some(first.clone())
        }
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
        watch: HeldAgents,
    ) -> Self {
        Self {
            tickets,
            boards,
            runners,
            budgets,
            estimates,
            projects,
            watch,
            teams: Arc::new(CodeTemplates),
            policy: TeamStartPolicy::default(),
            active: None,
        }
    }

    /// Takes the team templates and the by-default switch from `source`.
    #[must_use]
    pub fn with_team_source(mut self, source: Arc<dyn TeamTemplateSource>) -> Self {
        self.teams = source;
        self
    }

    /// Whether estimates and the by-default switch start teams, besides the labels.
    #[must_use]
    pub fn with_team_policy(mut self, policy: TeamStartPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Keeps the tickets with an active team from being taken.
    #[must_use]
    pub fn with_active_teams(mut self, teams: Arc<dyn TeamRepository>) -> Self {
        self.active = Some(teams);
        self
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
        let agent_holds = self.watch.active(config);
        let boards = self.boards.list(None).await?;
        let views = self.tickets.list(&TicketFilter::default()).await?;
        let merged = merged_of(&views);
        let with_team = match &self.active {
            Some(teams) => teams.active_ticket_keys().await?,
            None => HashSet::new(),
        };
        let mut found = Vec::new();
        for summary in &boards {
            let board = &summary.board;
            if only.is_some_and(|wanted| wanted != board.id()) {
                continue;
            }
            let (fact, root) = self.repository(board).await?;
            let (templates, by_default) = self.team_facts(board.project()).await;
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
                let stored = states.get(&record.id);
                let state = stored.map(|found| current_state(found, &view.ticket));
                let build = stored.zip(state).and_then(|pair| build_of(pair, mode));
                let confirmed_mode =
                    confirmed_of(stored.zip(state)).filter(|_| self.policy.automatic);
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
                    estimate: EstimateFacts {
                        state,
                        project_confirm: confirm.get(&record.project).copied().unwrap_or(true),
                        build,
                    },
                    agent_held: held_agent(
                        config,
                        record,
                        &agent_holds,
                        build.map(|found| found.level),
                    ),
                    team_templates: &templates,
                };
                let reason = not_ready(config, &facts, mode);
                let reason = hold_of(reason, record, &holds, &with_team);
                let team = team_of(&record.labels, confirmed_mode, by_default, &templates);
                found.push(Candidate {
                    not_ready: reason,
                    view: view.clone(),
                    board: board.id(),
                    root: root.clone(),
                    estimate: facts.estimate.state,
                    build,
                    team,
                });
            }
        }
        Ok(found)
    }

    /// The team templates of a project and its team switch; a store that fails leaves no teams.
    async fn team_facts(&self, project: Id<Project>) -> (Vec<TeamTemplate>, bool) {
        let templates = self.teams.templates(project).await.unwrap_or_else(|error| {
            tracing::warn!(error = %error.message(), "team templates were not read");
            Vec::new()
        });
        let by_default = self.policy.automatic
            && self
                .teams
                .by_default(project)
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(error = %error.message(), "the team switch was not read");
                    false
                });
        (templates, by_default)
    }

    /// The estimate state of every planned ticket and the confirm switch of every project.
    async fn estimate_facts(
        &self,
        config: &DispatcherConfig,
    ) -> Result<
        (
            HashMap<Id<Ticket>, PlannedState>,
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
            .map(|found| (found.ticket, found))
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

#[cfg(test)]
mod tests {
    use nullradix_domain::Level;

    use super::*;

    fn stored(level: Option<Level>) -> PlannedState {
        PlannedState {
            ticket: Id::from_uuid(uuid::Uuid::from_u128(1)),
            state: EstimateState::Confirmed,
            plan_hash: String::from("0123456789abcdef"),
            level,
            minutes: Some(25),
            budget_minutes: Some(40),
            mode: None,
        }
    }

    #[test]
    fn an_automatic_team_never_takes_a_default_template_that_cannot_start() {
        let mut broken = nullradix_domain::team::default_template();
        broken.members[0].profile = Some(nullradix_domain::PROFILE_GONE.to_owned());
        let good = nullradix_domain::team::default_template();
        let none: [String; 0] = [];
        assert!(team_of(&none, None, true, &[broken.clone()]).is_none());
        assert!(team_of(&none, Some(EstimateMode::Team), false, &[broken.clone()]).is_none());
        assert!(team_of(&none, None, true, &[good]).is_some());
        // a label that names the template keeps it, so the readiness check can say why not
        let label = vec![format!("team:{}", broken.name)];
        assert!(team_of(&label, None, false, &[broken]).is_some());
    }
    #[test]
    fn only_a_current_proposal_or_confirmation_with_a_level_gives_a_build_its_level() {
        let found = stored(Some(Level::Strong));
        for state in [EstimateState::Proposed, EstimateState::Confirmed] {
            let build = build_of((&found, state), ReadinessMode::Person).unwrap();
            assert_eq!(build.level, Level::Strong);
            assert_eq!((build.minutes, build.budget_minutes), (Some(25), Some(40)));
        }
        for mode in [ReadinessMode::Dispatcher, ReadinessMode::Person] {
            for state in [
                EstimateState::Running,
                EstimateState::Failed,
                EstimateState::Stale,
            ] {
                assert_eq!(build_of((&found, state), mode), None, "{state:?}");
            }
            let none = build_of((&stored(None), EstimateState::Confirmed), mode);
            assert_eq!(none, None);
        }
        // the dispatcher never builds on a proposal nobody confirmed
        let proposed = build_of((&found, EstimateState::Proposed), ReadinessMode::Dispatcher);
        assert_eq!(proposed, None);
        let confirmed = build_of(
            (&found, EstimateState::Confirmed),
            ReadinessMode::Dispatcher,
        );
        assert!(confirmed.is_some());
    }
}
