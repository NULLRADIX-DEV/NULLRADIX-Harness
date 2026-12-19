//! What the dispatcher is doing, and the controls for it: switch, pause, resume, pass now.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use nullradix_domain::{
    Account, Actor, AgentKind, Board, DispatcherConfig, DispatcherPhase, Id, MergeJob, MergePhase,
    PlanStep, PlannedTicket, Run, TicketEstimate, TicketRecord, TicketStatus, Timestamp, Version,
    choose_profile, idle_reason, phase, plan_steps, run_agent, unlocks,
};

use super::accounts::{
    AccountPick, AccountPicker, AccountRequest, Chosen, PauseReason, PickContext, PickMode,
};
use super::candidates::{Candidate, Candidates};
use super::checks::CheckingTicket;
use super::codex_cli::{CodexCli, CodexCliState};
use super::estimates::{ConfirmInput, EstimateService, SplitInput};
use super::local_time::LocalTime;
use super::merge_jobs::MergeJobRepository;
use super::pass::{DispatchPass, PassReport, idle_message};
use super::planning::PlanningRuns;
use super::research::{ResearchAutomation, ResearchRuns};
use super::start::{StartOutcome, TicketStarter};
use super::state::DispatcherStateService;
use super::titles::SubjectTitles;
use crate::accounts::AccountService;
use crate::boards::{self, BoardRepository};
use crate::budgets::BudgetService;
use crate::dispatcher_config::DispatcherConfigService;
use crate::runs::{RunFilter, RunService};
use crate::teams::TeamService;
use crate::tickets::{TicketService, TicketView, WriteOptions};
use crate::worktrees::WorktreeRepository;
use crate::{AppError, Clock};
use nullradix_domain::{QuestionKey, RunKind, TicketKey};

/// How the work of a ticket began when a person started it.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkStart {
    Started(Box<Run>),
    /// The setup commands run in the background; the run starts when they succeed.
    SettingUp,
}

/// The refusal of a start by hand while the dispatcher is paused.
pub(super) fn dispatcher_paused() -> AppError {
    AppError::conflict(
        "dispatch-paused",
        "the dispatcher is paused - resume it or wait for the pause to end",
    )
}

/// The refusal of a start held by a reached budget; `reason` names the budget.
pub(super) fn budget_reached(reason: String) -> AppError {
    AppError::conflict("budget-reached", reason)
}

/// The refusal of a start when no account is free; `reason` is the text of the choice.
pub(super) fn no_account_free(reason: String) -> AppError {
    AppError::conflict("dispatch-no-account", reason)
}

/// The refusal of a move that would start a run while one holds the ticket.
fn run_under_way(record: &TicketRecord, what: &str) -> AppError {
    AppError::conflict(
        "ticket-run-under-way",
        format!(
            "{} has {what} - wait until it has ended and been evaluated",
            record.key
        ),
    )
}

/// Runs of a ticket looked at to find one not ended.
const RUNS_LOOKED_AT: u32 = 20;

/// Whether the work of the ticket starts with a Codex run.
fn runs_on_codex(config: &DispatcherConfig, candidate: &Candidate) -> bool {
    let record = candidate.ticket().record();
    let level = candidate.build.map(|build| build.level);
    let choice = choose_profile(config, &record.labels, record.priority, &record.plan, level);
    run_agent(config, &choice.profile, &record.labels).agent == AgentKind::Codex
}

/// A planned ticket with the reason the dispatcher does or does not take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketReadiness {
    pub key: String,
    pub title: String,
    /// `ready`, `ready - waits for a free place`, or what is missing.
    pub reason: String,
    /// Planned or done tickets it waits for, directly or for their merge.
    pub waits_on: Vec<String>,
    /// The dispatcher takes it now or once a place is free.
    pub ready: bool,
    /// Something to know that does not stop it, such as an old Codex CLI.
    pub note: Option<String>,
}

/// A run of the dispatcher not ended, with what the overview shows beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveRun {
    pub run: Run,
    /// Slug of the account the run uses.
    pub account: Option<String>,
    /// Planned tickets waiting for its ticket, also through others.
    pub unlocks: usize,
    /// Title of its ticket or question; none once the subject is gone.
    pub title: Option<String>,
}

/// A merge job still to be processed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedMerge {
    pub id: Id<MergeJob>,
    /// The ticket owning the worktree.
    pub ticket: Option<String>,
    pub phase: MergePhase,
    pub branch: String,
    /// None: the branch the main checkout has checked out.
    pub target: Option<String>,
    /// Why it waits: a busy checkout or the files of a conflict.
    pub note: Option<String>,
    pub since: Timestamp,
}

/// An account the dispatcher keeps runs off until a moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PausedAccount {
    pub account: Id<Account>,
    pub slug: String,
    pub until: Timestamp,
    pub reason: PauseReason,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DispatcherStatus {
    pub enabled: bool,
    pub phase: DispatcherPhase,
    pub message: String,
    pub paused_until: Option<Timestamp>,
    pub wip: i64,
    /// Tickets being worked on: running work and merge runs and setups under way.
    pub active: usize,
    /// Running planning runs; they do not count for the limit.
    pub planning: usize,
    /// Runs of the dispatcher not ended.
    pub runs: Vec<Run>,
    pub tickets: Vec<TicketReadiness>,
    pub last_pass_at: Option<Timestamp>,
    pub last_errors: Vec<String>,
    /// When the scheduler passes next, if one runs.
    pub next_pass_at: Option<Timestamp>,
    pub agent_prefix: String,
    pub board: Option<Id<Board>>,
    pub version: Version,
}

/// The status with what the overview dialog shows beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct DispatcherOverview {
    /// The status; `runs` repeats its runs with what is shown beside them.
    pub status: DispatcherStatus,
    pub runs: Vec<ActiveRun>,
    /// The planned tickets in steps by their dependencies.
    pub steps: Vec<PlanStep>,
    pub merges: Vec<QueuedMerge>,
    pub account_pauses: Vec<PausedAccount>,
    /// Whether the dispatcher takes tickets of the board; none without a board.
    pub board_dispatches: Option<bool>,
    pub research: ResearchOverview,
    /// Tickets whose project checks run now, by key.
    pub checks: Vec<CheckingTicket>,
}

/// The research runs and their automation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResearchOverview {
    pub active: usize,
    pub wip: i64,
    pub auto: bool,
    pub max_per_day: i64,
    pub automation: ResearchAutomation,
}

/// How long a pause lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseFor {
    Minutes(u32),
    Until(Timestamp),
}

/// A planned ticket with its reason and what the overview groups it by.
fn readiness_row(candidate: &Candidate, reason: String, ready: bool) -> TicketReadiness {
    let record = candidate.ticket().record();
    let waits_on = candidate
        .not_ready
        .as_ref()
        .map_or_else(Vec::new, |reason| {
            reason.waits_on().iter().map(ToString::to_string).collect()
        });
    TicketReadiness {
        key: record.key.to_string(),
        title: record.title.as_str().to_owned(),
        reason,
        waits_on,
        ready,
        note: None,
    }
}

pub struct DispatcherService {
    tickets: Arc<TicketService>,
    research: Arc<ResearchRuns>,
    planning: Arc<PlanningRuns>,
    estimates: Arc<EstimateService>,
    config: Arc<DispatcherConfigService>,
    codex_cli: Arc<CodexCli>,
    state: Arc<DispatcherStateService>,
    pass: Arc<DispatchPass>,
    candidates: Arc<Candidates>,
    starter: Arc<TicketStarter>,
    accounts: Arc<AccountPicker>,
    runs: Arc<RunService>,
    boards: Arc<dyn BoardRepository>,
    account_list: Arc<AccountService>,
    titles: Arc<dyn SubjectTitles>,
    merge_jobs: Arc<dyn MergeJobRepository>,
    worktrees: Arc<dyn WorktreeRepository>,
    budgets: Arc<BudgetService>,
    teams: Arc<TeamService>,
    clock: Arc<dyn Clock>,
    local: Arc<dyn LocalTime>,
    /// Time between passes of the scheduler; none when no scheduler runs.
    interval: Option<Duration>,
}

impl std::fmt::Debug for DispatcherService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DispatcherService").finish_non_exhaustive()
    }
}

/// Everything the service works with.
pub struct ControlParts {
    pub tickets: Arc<TicketService>,
    pub research: Arc<ResearchRuns>,
    pub planning: Arc<PlanningRuns>,
    pub estimates: Arc<EstimateService>,
    pub config: Arc<DispatcherConfigService>,
    pub codex_cli: Arc<CodexCli>,
    pub state: Arc<DispatcherStateService>,
    pub pass: Arc<DispatchPass>,
    pub candidates: Arc<Candidates>,
    pub starter: Arc<TicketStarter>,
    pub accounts: Arc<AccountPicker>,
    pub runs: Arc<RunService>,
    pub boards: Arc<dyn BoardRepository>,
    pub account_list: Arc<AccountService>,
    pub titles: Arc<dyn SubjectTitles>,
    pub merge_jobs: Arc<dyn MergeJobRepository>,
    pub worktrees: Arc<dyn WorktreeRepository>,
    pub budgets: Arc<BudgetService>,
    pub teams: Arc<TeamService>,
    pub clock: Arc<dyn Clock>,
    pub local: Arc<dyn LocalTime>,
    pub interval: Option<Duration>,
}

impl DispatcherService {
    #[must_use]
    pub fn new(parts: ControlParts) -> Self {
        Self {
            tickets: parts.tickets,
            research: parts.research,
            planning: parts.planning,
            estimates: parts.estimates,
            config: parts.config,
            codex_cli: parts.codex_cli,
            state: parts.state,
            pass: parts.pass,
            candidates: parts.candidates,
            starter: parts.starter,
            accounts: parts.accounts,
            runs: parts.runs,
            boards: parts.boards,
            account_list: parts.account_list,
            titles: parts.titles,
            merge_jobs: parts.merge_jobs,
            worktrees: parts.worktrees,
            budgets: parts.budgets,
            teams: parts.teams,
            clock: parts.clock,
            local: parts.local,
            interval: parts.interval,
        }
    }

    /// The teams, for the stop and resume of a person.
    #[must_use]
    pub const fn teams(&self) -> &Arc<TeamService> {
        &self.teams
    }

    /// Whether the Codex CLI is installed, and which version.
    #[must_use]
    pub const fn codex_cli(&self) -> &Arc<CodexCli> {
        &self.codex_cli
    }

    /// The pass, for slices putting their steps in or taking its lock.
    #[must_use]
    pub const fn pass(&self) -> &Arc<DispatchPass> {
        &self.pass
    }

    /// The account of a run started by hand; Codex needs one for its home, Claude keeps its own.
    pub async fn pick_run_account(
        &self,
        profile: Option<&str>,
        kind: RunKind,
    ) -> Result<Option<Chosen>, AppError> {
        let config = self.config.get().await?.config;
        let name = super::runs::profile_name(&config, profile, kind);
        if config.profile(name).is_none() || run_agent(&config, name, &[]).agent != AgentKind::Codex
        {
            return Ok(None);
        }
        let request = AccountRequest::for_profile(&config, name);
        match self
            .accounts
            .pick(&request, &config, PickMode::Start)
            .await?
        {
            AccountPick::Picked(chosen) => Ok(Some(chosen)),
            AccountPick::Waiting { reason, .. } => Err(no_account_free(reason)),
        }
    }

    /// Keeps how full the account of a run started by hand was.
    pub async fn record_run_start(&self, run: Id<Run>, chosen: &Chosen) {
        self.accounts.record_start(run, chosen).await;
    }

    /// Starts the research of an open question at once, whatever the switch or the window say.
    pub async fn start_research(&self, question: &str) -> Result<Run, AppError> {
        self.research.start_manual(question).await
    }

    /// Starts the planning of a ticket at once, whatever the switch or the window say.
    pub async fn start_planning(&self, ticket: &str) -> Result<Run, AppError> {
        self.planning.start_manual(ticket).await
    }

    /// [`Self::start_planning`] for a caller holding `pass.exclusive`; it takes no lock.
    async fn start_planning_locked(&self, ticket: &str) -> Result<Run, AppError> {
        self.planning.start_manual_locked(ticket).await
    }

    /// Starts an estimate of a planned ticket by hand, whatever the pass would do.
    pub async fn start_estimate(&self, ticket: &str) -> Result<TicketEstimate, AppError> {
        self.pass
            .exclusive(|| self.estimates.start_manual(ticket))
            .await
    }

    /// The estimate of a ticket; never writes.
    pub async fn estimate(&self, ticket: &str) -> Result<TicketEstimate, AppError> {
        self.estimates.read(ticket).await
    }

    /// A person confirms the estimate of a ticket; the version it was read at guards the write.
    pub async fn confirm_estimate(
        &self,
        ticket: &str,
        input: ConfirmInput,
        by: &str,
    ) -> Result<TicketEstimate, AppError> {
        self.estimates.confirm(ticket, input, by).await
    }

    /// A person splits a ticket into the parts they give; the original is not needed after.
    pub async fn split_estimate(
        &self,
        ticket: &str,
        input: SplitInput,
        actor: &Actor,
    ) -> Result<Vec<TicketView>, AppError> {
        self.pass
            .exclusive(|| self.estimates.split(ticket, input, actor))
            .await
    }

    /// Starts the work of a planned ticket by hand; a pause, a busy folder or no account stop it.
    pub async fn start_work(&self, ticket: &str) -> Result<WorkStart, AppError> {
        self.pass.exclusive(|| self.start_work_locked(ticket)).await
    }

    /// [`Self::start_work`] for a caller holding `pass.exclusive`; it takes no lock.
    async fn start_work_locked(&self, ticket: &str) -> Result<WorkStart, AppError> {
        let config = self.config.get().await?.config;
        let state = self.state.get().await?;
        let now = self.clock.now();
        if state.paused_until(now).is_some() {
            return Err(dispatcher_paused());
        }
        if let Some(reason) = self.budgets.holds(now).await?.all {
            return Err(budget_reached(reason));
        }
        match self.starter.start_by_hand(ticket, &config).await? {
            StartOutcome::Started(id) => {
                // the person took the proposal as it is by starting the build
                self.estimates.confirm_by_start(ticket).await?;
                Ok(WorkStart::Started(Box::new(self.runs.get(id).await?)))
            }
            StartOutcome::SettingUp => {
                // the deferred run builds on the proposal, so the person confirms it now
                self.estimates.confirm_by_start(ticket).await?;
                Ok(WorkStart::SettingUp)
            }
            StartOutcome::NotReady(reason) | StartOutcome::Skipped(reason) => {
                Err(AppError::invalid("work-not-ready", reason))
            }
            StartOutcome::FolderBusy(reason) => Err(AppError::conflict("work-folder-busy", reason)),
            StartOutcome::WaitsForAccount(reason) => Err(no_account_free(reason)),
            StartOutcome::BudgetReached(reason) => Err(budget_reached(reason)),
            StartOutcome::Conflict(reason) => {
                Err(AppError::conflict("work-start-conflict", reason))
            }
            StartOutcome::ShuttingDown => Err(AppError::unavailable(
                "work-start-failed",
                "the daemon is shutting down",
            )),
            StartOutcome::Failed(reason) => Err(AppError::unavailable("work-start-failed", reason)),
        }
    }

    /// A person moves a ticket into In Planning or In Progress and starts its run.
    pub async fn move_by_person(
        &self,
        key: &str,
        to: TicketStatus,
        expected: Option<Version>,
        actor: &Actor,
    ) -> Result<TicketView, AppError> {
        self.pass
            .exclusive(|| self.move_by_person_locked(key, to, expected, actor))
            .await
    }

    async fn move_by_person_locked(
        &self,
        key: &str,
        to: TicketStatus,
        expected: Option<Version>,
        actor: &Actor,
    ) -> Result<TicketView, AppError> {
        if !matches!(to, TicketStatus::InPlanning | TicketStatus::InProgress) {
            return Err(AppError::invalid(
                "move-starts-no-run",
                format!("a move into {} starts no run", to.as_str()),
            ));
        }
        let detail = self.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        if expected.is_some_and(|version| version != record.version) {
            return Err(AppError::version_conflict("ticket", &record.key));
        }
        if let Some(what) = self.holding_run(&detail.view.ticket).await? {
            return Err(run_under_way(record, &what));
        }
        if to == TicketStatus::InProgress {
            self.start_work_locked(key).await?;
            return Ok(self.tickets.get(key).await?.view);
        }
        if record.status == TicketStatus::InPlanning {
            return Err(run_under_way(record, "a planning under way"));
        }
        self.start_planning_locked(key).await?;
        self.tickets
            .move_to(
                key,
                Some(to.as_str()),
                None,
                actor,
                None,
                WriteOptions {
                    by_person: true,
                    ..WriteOptions::default()
                },
            )
            .await
    }

    /// What holds the ticket: a run not evaluated yet, a setup, checks or a merge under way.
    async fn holding_run(
        &self,
        ticket: &nullradix_domain::Ticket,
    ) -> Result<Option<String>, AppError> {
        let key = ticket.record().key.to_string();
        let filter = RunFilter {
            subject_key: Some(key.clone()),
            ..RunFilter::default()
        };
        for run in self.runs.find(&filter, RUNS_LOOKED_AT).await? {
            if let Some(dispatch) = run.dispatch()
                && (run.status().is_active() || run.outcome().is_none())
            {
                return Ok(Some(format!(
                    "a {} run that is not evaluated yet",
                    dispatch.kind.as_str()
                )));
            }
        }
        if self.starter.launching_keys().contains(&key) {
            return Ok(Some(String::from("a setup or checks under way")));
        }
        let merging = self
            .merge_jobs
            .of_ticket(ticket.id())
            .await?
            .iter()
            .any(|stored| stored.job.record().phase.active());
        Ok(merging.then(|| String::from("a merge under way")))
    }

    /// Whether the dispatcher takes tickets of the board; none without a board.
    async fn check_board(&self, board: Option<Id<Board>>) -> Result<Option<bool>, AppError> {
        let Some(id) = board else {
            return Ok(None);
        };
        let found = self
            .boards
            .get(id)
            .await?
            .ok_or_else(|| boards::not_found(id))?;
        Ok(Some(found.board.dispatch_enabled()))
    }

    /// Why no account is free for a ready ticket, in the words of the start; none when one is.
    async fn waits_for_account(
        &self,
        context: &PickContext,
        config: &DispatcherConfig,
        candidate: &Candidate,
    ) -> Result<Option<String>, AppError> {
        let record = candidate.ticket().record();
        let level = candidate.build.map(|build| build.level);
        let choice = choose_profile(config, &record.labels, record.priority, &record.plan, level);
        let request = AccountRequest::for_ticket(config, &choice, &record.labels).with_fallback(
            config,
            &choice.profile,
            &record.labels,
        );
        Ok(
            match self
                .accounts
                .pick_in(context, &request, config, PickMode::Preview)
                .await?
            {
                AccountPick::Waiting { reason, .. } => Some(format!("waits - {reason}")),
                AccountPick::Picked(_) => None,
            },
        )
    }

    pub async fn status(&self, board: Option<Id<Board>>) -> Result<DispatcherStatus, AppError> {
        self.check_board(board).await?;
        Ok(self.read_status(board).await?.0)
    }

    /// The status with the planned steps, workers, merge queue, pauses and research.
    pub async fn overview(&self, board: Option<Id<Board>>) -> Result<DispatcherOverview, AppError> {
        let board_dispatches = self.check_board(board).await?;
        let (status, config) = self.read_status(board).await?;
        let (steps, runs, account_pauses) = self.around(&status.tickets, &status.runs).await?;
        let merges = self.queued_merges().await?;
        let research = self.research_overview(&config, &runs).await?;
        Ok(DispatcherOverview {
            status,
            runs,
            steps,
            merges,
            account_pauses,
            board_dispatches,
            research,
            checks: self.starter.checking(),
        })
    }

    /// The status with the configuration it was read under.
    async fn read_status(
        &self,
        board: Option<Id<Board>>,
    ) -> Result<(DispatcherStatus, DispatcherConfig), AppError> {
        let config = self.config.get().await?.config;
        let state = self.state.get().await?;
        let now = self.clock.now();
        let enabled = state.enabled(config.enabled);
        let paused_until = state.paused_until(now);
        let minute = self.local.minute_of_day(now).await;
        let holds = self.budgets.holds(now).await?;
        let idle = idle_reason(
            enabled,
            paused_until,
            holds.all.as_deref(),
            config.window.as_ref(),
            now,
            minute,
        );
        // read first: a setup ending meanwhile has its run in the list read afterwards
        let launching = self.starter.launching_places().await?;
        let runs: Vec<Run> = self
            .runs
            .active()
            .await?
            .into_iter()
            .filter(|run| run.dispatch().is_some())
            .collect();
        let working = self.starter.busy_places(&runs).await?;
        let active = working + launching;
        let planning = runs
            .iter()
            .filter_map(Run::dispatch)
            .filter(|dispatch| dispatch.kind == RunKind::Plan)
            .count();
        let mut free = config.wip - i64::try_from(active).unwrap_or(i64::MAX);
        let mut tickets = Vec::new();
        // read once, and only when a ticket of a Codex run is ready
        let mut cli: Option<CodexCliState> = None;
        let context = self.accounts.load(None, PickMode::Preview).await?;
        for candidate in self.candidates.scan(&config, board).await? {
            let (reason, ready) = match &candidate.not_ready {
                Some(reason) => (reason.to_string(), false),
                // with no account free the ticket waits without taking a place
                None => match self
                    .waits_for_account(&context, &config, &candidate)
                    .await?
                {
                    Some(waits) => (waits, false),
                    None if free > 0 => {
                        free -= 1;
                        (String::from("ready"), true)
                    }
                    None => (String::from("ready - waits for a free place"), true),
                },
            };
            let mut row = readiness_row(&candidate, reason, ready);
            if ready && runs_on_codex(&config, &candidate) {
                if cli.is_none() {
                    cli = Some(self.codex_cli.state().await?);
                }
                row.note = cli.as_ref().and_then(CodexCliState::outdated_note);
            }
            tickets.push(row);
        }
        let last = self.pass.last_report().or_else(|| {
            state
                .record()
                .last_pass
                .as_deref()
                .and_then(PassReport::from_json)
        });
        let message = match &idle {
            Some(reason) => idle_message(reason),
            None if active > 0 => format!("{active} ticket(s) in progress"),
            // the last pass started nothing because no account was free
            None => last
                .as_ref()
                .and_then(|report| report.waiting.clone())
                .unwrap_or_else(|| String::from("Idle")),
        };
        let last_pass_at = last
            .as_ref()
            .map(|report| Timestamp::from_millis(report.at));
        let next_pass_at = last_pass_at
            .zip(self.interval)
            .and_then(|(at, interval)| at.checked_add(interval));
        let status = DispatcherStatus {
            enabled,
            phase: phase(idle.as_ref(), active),
            message,
            paused_until,
            wip: config.wip,
            active,
            planning,
            runs,
            tickets,
            last_pass_at,
            last_errors: last.map_or_else(Vec::new, |report| report.errors),
            next_pass_at,
            agent_prefix: config.agent_prefix.clone(),
            board,
            version: state.record().version,
        };
        Ok((status, config))
    }

    /// The steps of the planned tickets, the runs with account and unlocks, the account pauses.
    async fn around(
        &self,
        tickets: &[TicketReadiness],
        runs: &[Run],
    ) -> Result<(Vec<PlanStep>, Vec<ActiveRun>, Vec<PausedAccount>), AppError> {
        let planned: Vec<PlannedTicket> = tickets
            .iter()
            .map(|ticket| PlannedTicket {
                key: ticket.key.clone(),
                waits_on: ticket.waits_on.clone(),
                ready: ticket.ready,
            })
            .collect();
        let steps = plan_steps(&planned);
        let accounts = self.account_list.list().await?;
        let slug_of = |id: Id<Account>| {
            accounts
                .iter()
                .find(|account| account.id() == id)
                .map(|account| account.slug().as_str().to_owned())
        };
        let titles = self.titles_of(runs).await?;
        let mut active = Vec::with_capacity(runs.len());
        for run in runs {
            let dispatch = run.dispatch();
            let account = dispatch
                .and_then(|dispatch| dispatch.account)
                .and_then(|id| slug_of(Id::from_uuid(id)));
            let key = dispatch.and_then(|dispatch| dispatch.subject_key.as_deref());
            let unlocks = key.map_or(0, |key| unlocks(key, &planned));
            let title = key.and_then(|key| titles.get(key).cloned());
            active.push(ActiveRun {
                run: run.clone(),
                account,
                unlocks,
                title,
            });
        }
        let runs = active;
        let account_pauses = self
            .accounts
            .pauses()
            .active()
            .await?
            .into_iter()
            .map(|pause| PausedAccount {
                account: pause.account,
                slug: slug_of(pause.account).unwrap_or_else(|| pause.account.to_string()),
                until: pause.until,
                reason: pause.reason,
            })
            .collect();
        Ok((steps, runs, account_pauses))
    }

    /// Titles of the runs' subjects in one read; a bad key or a gone subject has none.
    async fn titles_of(&self, runs: &[Run]) -> Result<HashMap<String, String>, AppError> {
        let mut tickets = Vec::new();
        let mut questions = Vec::new();
        let mut held = Vec::new();
        for dispatch in runs.iter().filter_map(Run::dispatch) {
            let Some(key) = dispatch.subject_key.as_deref() else {
                continue;
            };
            if dispatch.kind.is_about_question() {
                if let Ok(parsed) = QuestionKey::parse(key) {
                    held.push((key.to_owned(), parsed.to_string()));
                    questions.push(parsed);
                }
            } else if let Ok(parsed) = TicketKey::parse(key) {
                held.push((key.to_owned(), parsed.to_string()));
                tickets.push(parsed);
            }
        }
        let found = self.titles.titles(&tickets, &questions).await?;
        Ok(held
            .into_iter()
            .filter_map(|(key, canonical)| Some((key, found.get(&canonical)?.clone())))
            .collect())
    }

    async fn research_overview(
        &self,
        config: &DispatcherConfig,
        runs: &[ActiveRun],
    ) -> Result<ResearchOverview, AppError> {
        let active = runs
            .iter()
            .filter_map(|active| active.run.dispatch())
            .filter(|dispatch| dispatch.kind == RunKind::Research)
            .count();
        Ok(ResearchOverview {
            active,
            wip: config.research.wip,
            auto: config.research.auto,
            max_per_day: config.research.max_per_day,
            automation: self.research.automation().await?,
        })
    }

    /// Open merge jobs with their branch, oldest first.
    async fn queued_merges(&self) -> Result<Vec<QueuedMerge>, AppError> {
        let mut out = Vec::new();
        for job in self.merge_jobs.open().await? {
            let record = job.record();
            let Some(entry) = self.worktrees.get(record.worktree).await? else {
                continue;
            };
            out.push(QueuedMerge {
                id: record.id,
                ticket: entry.owner().map(|owner| owner.key.to_string()),
                phase: record.phase,
                branch: entry.worktree.record().branch.as_str().to_owned(),
                target: record.target_branch.clone(),
                note: record.held_by.clone().or_else(|| record.problem.clone()),
                since: record.since,
            });
        }
        Ok(out)
    }

    /// Turns starting new tickets on or off, whatever the configuration says.
    pub async fn set_enabled(&self, enabled: bool) -> Result<DispatcherStatus, AppError> {
        self.state.set_enabled(Some(enabled)).await?;
        self.accounts.holds().clear();
        self.status(None).await
    }

    pub async fn pause(&self, how: PauseFor) -> Result<DispatcherStatus, AppError> {
        match how {
            PauseFor::Minutes(minutes) => self.state.pause_for(minutes).await?,
            PauseFor::Until(until) => self.state.pause_until(until).await?,
        };
        self.status(None).await
    }

    pub async fn resume(&self) -> Result<DispatcherStatus, AppError> {
        self.state.resume().await?;
        self.accounts.pauses().resume_all().await?;
        self.accounts.holds().clear();
        self.status(None).await
    }

    /// Runs one pass now, or joins the running one; a pass serves every board.
    pub async fn run_pass(&self) -> PassReport {
        self.pass.run().await
    }
}
